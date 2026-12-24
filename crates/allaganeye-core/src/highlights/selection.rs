//! L7 score-driven highlight selection and clip ranking
//! (port of `allaganeye/highlights/selection.py`, `#135`).

use std::collections::{HashMap, HashSet};

use serde_json::{json, Value};

use crate::error::{AllaganEyeError, Result};
use crate::export::clips::{Clip, ClipPlan};
use crate::highlights::scoring::{
    score_events, scoring_events_from_metadata, to_highlights, Highlight, DEFAULT_WEIGHTS,
};
use crate::pipeline::metadata::round_decimals;

/// Build ranked [`Highlight`] entries from `metadata.events[]` using L6 scoring.
pub fn highlights_from_events(events: &[Value], window_seconds: f64) -> Result<Vec<Highlight>> {
    let scoring_events = scoring_events_from_metadata(events);
    let scored = score_events(&scoring_events, window_seconds, &DEFAULT_WEIGHTS)?;
    Ok(to_highlights(&scored))
}

/// Build wire-format `highlights[]` JSON payloads for metadata write-back.
pub fn highlight_payloads(events: &[Value], window_seconds: f64) -> Result<Vec<Value>> {
    Ok(highlights_from_events(events, window_seconds)?
        .into_iter()
        .map(|h| h.to_payload())
        .collect())
}

fn finite_number(value: Option<&Value>, min: Option<f64>, max: Option<f64>) -> Option<f64> {
    let Value::Number(n) = value? else {
        return None;
    };
    let f = n.as_f64()?;
    if !f.is_finite() {
        return None;
    }
    if min.is_some_and(|lo| f < lo) || max.is_some_and(|hi| f > hi) {
        return None;
    }
    Some(f)
}

fn int_at_least(value: Option<&Value>, minimum: i64) -> Option<i64> {
    let Value::Number(n) = value? else {
        return None;
    };
    let number = if let Some(i) = n.as_i64() {
        i
    } else if let Some(u) = n.as_u64() {
        i64::try_from(u).ok()?
    } else {
        let f = n.as_f64()?;
        // `i64::MAX as f64` rounds up to 2^63, so strict `>=` rejects values outside `i64`.
        if !f.is_finite() || f.fract() != 0.0 || f < (i64::MIN as f64) || f >= (i64::MAX as f64) {
            return None;
        }
        f as i64
    };
    (number >= minimum).then_some(number)
}

/// Sanitize raw `highlights[]` JSON, keeping only schema-valid entries and stripping unknown fields.
pub fn sanitize_highlights(value: &Value, events: Option<&[Value]>) -> Vec<Value> {
    let Some(entries) = value.as_array() else {
        return Vec::new();
    };
    let event_count = events.map(|e| e.len());
    let mut kept = Vec::new();

    for entry in entries {
        let Some(obj) = entry.as_object() else {
            continue;
        };
        let Some(index) = int_at_least(obj.get("index"), 1) else {
            continue;
        };
        let match_index = match obj.get("match_index") {
            None | Some(Value::Null) => None,
            Some(v) => match int_at_least(Some(v), 1) {
                Some(mi) => Some(mi),
                None => continue,
            },
        };
        let (Some(start), Some(end), Some(score)) = (
            finite_number(obj.get("start"), Some(0.0), None),
            finite_number(obj.get("end"), Some(0.0), None),
            finite_number(obj.get("score"), Some(0.0), Some(1.0)),
        ) else {
            continue;
        };
        if end < start {
            continue;
        }

        let Some(raw_positions) = obj.get("event_positions").and_then(Value::as_array) else {
            continue;
        };
        if raw_positions.is_empty() {
            continue;
        }
        let mut positions: Vec<usize> = Vec::with_capacity(raw_positions.len());
        let mut seen_pos: HashSet<usize> = HashSet::with_capacity(raw_positions.len());
        let mut positions_ok = true;
        for rp in raw_positions {
            let Some(p_i64) = int_at_least(Some(rp), 1) else {
                positions_ok = false;
                break;
            };
            let Ok(p) = usize::try_from(p_i64) else {
                positions_ok = false;
                break;
            };
            if !seen_pos.insert(p) || event_count.is_some_and(|n| p > n) {
                positions_ok = false;
                break;
            }
            positions.push(p);
        }
        if !positions_ok {
            continue;
        }

        let Some(raw_signals) = obj.get("signal_ids").and_then(Value::as_array) else {
            continue;
        };
        let mut signals: Vec<String> = Vec::with_capacity(raw_signals.len());
        let mut signals_ok = true;
        for rs in raw_signals {
            match rs.as_str() {
                Some(s) if !s.is_empty() => signals.push(s.to_string()),
                _ => {
                    signals_ok = false;
                    break;
                }
            }
        }
        if !signals_ok {
            continue;
        }

        kept.push(json!({
            "index": index,
            "match_index": match_index,
            "start": round_decimals(start, 2),
            "end": round_decimals(end, 2),
            "score": score,
            "event_positions": positions,
            "signal_ids": signals,
        }));
    }

    kept
}

/// Load and sanitize `payload["highlights"]`; returns `None` when absent or all entries are invalid.
pub fn load_highlights(payload: &Value, events: Option<&[Value]>) -> Option<Vec<Highlight>> {
    let raw = payload.get("highlights")?;
    if !raw.is_array() {
        return None;
    }
    let sanitized = sanitize_highlights(raw, events);
    if sanitized.is_empty() {
        return None;
    }
    Some(
        sanitized
            .into_iter()
            .map(|entry| Highlight {
                index: entry["index"].as_u64().unwrap() as usize,
                match_index: entry["match_index"].as_i64(),
                start: entry["start"].as_f64().unwrap(),
                end: entry["end"].as_f64().unwrap(),
                score: entry["score"].as_f64().unwrap(),
                event_positions: entry["event_positions"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_u64().unwrap() as usize)
                    .collect(),
                signal_ids: entry["signal_ids"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_str().unwrap().to_string())
                    .collect(),
            })
            .collect(),
    )
}

/// Order planned clips by descending highlight score, renumber 1..=N, and optionally keep `top` clips.
pub fn rank_clips(
    plan: &ClipPlan,
    highlights: &[Highlight],
    top: Option<usize>,
) -> Result<ClipPlan> {
    if top == Some(0) {
        return Err(AllaganEyeError::config_validation("top must be >= 1"));
    }

    let mut best_by_position: HashMap<usize, f64> = HashMap::new();
    for hl in highlights {
        for &pos in &hl.event_positions {
            best_by_position
                .entry(pos)
                .and_modify(|prev| {
                    if hl.score > *prev {
                        *prev = hl.score;
                    }
                })
                .or_insert(hl.score);
        }
    }

    let mut scored: Vec<(&Clip, f64)> = plan
        .clips
        .iter()
        .map(|clip| {
            let score = clip
                .event_indexes
                .iter()
                .map(|p| best_by_position.get(p).copied().unwrap_or(0.0))
                .fold(0.0_f64, f64::max);
            (clip, score)
        })
        .collect();

    scored.sort_by(|a, b| {
        (-a.1)
            .total_cmp(&(-b.1))
            .then_with(|| a.0.match_index.cmp(&b.0.match_index))
            .then_with(|| a.0.start.total_cmp(&b.0.start))
            .then_with(|| a.0.end.total_cmp(&b.0.end))
            .then_with(|| a.0.index.cmp(&b.0.index))
    });
    if let Some(limit) = top {
        scored.truncate(limit);
    }

    let clips: Vec<Clip> = scored
        .into_iter()
        .enumerate()
        .map(|(i, (clip, score))| {
            let mut next = clip.clone();
            next.index = i + 1;
            next.rank = Some(i + 1);
            next.score = Some(score);
            next
        })
        .collect();

    let merged_events = clips
        .iter()
        .map(|c| c.event_indexes.len().saturating_sub(c.excluded_events.len() + 1))
        .sum();
    Ok(ClipPlan {
        clips,
        outside_events: plan.outside_events,
        merged_events,
    })
}

#[cfg(test)]
mod tests {
    use super::int_at_least;
    use serde_json::json;

    #[test]
    fn int_at_least_handles_exact_i64_float_bounds() {
        let min_f64 = json!(i64::MIN as f64);
        assert_eq!(int_at_least(Some(&min_f64), i64::MIN), Some(i64::MIN));
        let below_min = json!(-1e20_f64);
        assert_eq!(int_at_least(Some(&below_min), i64::MIN), None);
        let at_2p63 = json!(9_223_372_036_854_775_808.0_f64);
        assert_eq!(int_at_least(Some(&at_2p63), 1), None);
        let frac = json!(1.5_f64);
        assert_eq!(int_at_least(Some(&frac), 1), None);
    }
}
