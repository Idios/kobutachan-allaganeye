//! L6 rule-based streak scoring (port of `allaganeye/highlights/scoring.py`, `#1049`).

use std::collections::BTreeMap;

use serde_json::{json, Value};

use crate::error::{AllaganEyeError, Result};
use crate::export::clips::HighlightRef;
use crate::pipeline::metadata::round_decimals;

/// Default chaining window in seconds (`+-10s` per L6 design spec §1 Q2).
pub const DEFAULT_WINDOW_SECONDS: f64 = 10.0;
/// Default KO event weight.
pub const DEFAULT_KO_WEIGHT: f64 = 1.0;
/// Default ASSIST event weight (`0.35x` KO).
pub const DEFAULT_ASSIST_WEIGHT: f64 = 0.35;
/// Default length saturation constant (`w / (w + saturation)`).
pub const DEFAULT_SATURATION: f64 = 1.5;
/// Default density saturation (`events / s`).
pub const DEFAULT_FULL_DENSITY: f64 = 0.25;
/// Default weight of the length term (`1 - length_share` goes to density).
pub const DEFAULT_LENGTH_SHARE: f64 = 0.7;

/// Normalized indicator event kind (variant order matches Python string sort `"assist" < "ko"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SignalKind {
    Assist,
    Ko,
}

impl SignalKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Assist => "assist",
            Self::Ko => "ko",
        }
    }
}

/// Minimal event record needed for L6 scoring (`position`/`signal_id`/`match_index` are provenance).
#[derive(Debug, Clone, PartialEq)]
pub struct ScoringEvent {
    pub kind: SignalKind,
    pub start: f64,
    pub end: f64,
    pub position: Option<usize>,
    pub signal_id: String,
    pub match_index: Option<i64>,
}

impl ScoringEvent {
    /// Construct from a `metadata.events[]` signal entry; returns `None` for unknown `signal_id` or non-finite times.
    pub fn from_signal(
        signal_id: &str,
        timestamp: f64,
        end: f64,
        position: Option<usize>,
        match_index: Option<i64>,
    ) -> Option<Self> {
        let kind = match signal_id {
            "ko_indicator" => SignalKind::Ko,
            "assist_indicator" => SignalKind::Assist,
            _ => return None,
        };
        if !timestamp.is_finite() || !end.is_finite() {
            return None;
        }
        Some(Self {
            kind,
            start: timestamp,
            end: end.max(timestamp),
            position,
            signal_id: signal_id.to_string(),
            match_index,
        })
    }
}

/// Rule-based scoring weights.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScoringWeights {
    pub ko: f64,
    pub assist: f64,
    pub saturation: f64,
    pub full_density: f64,
    pub length_share: f64,
}

/// Default L6 scoring weights.
pub const DEFAULT_WEIGHTS: ScoringWeights = ScoringWeights {
    ko: DEFAULT_KO_WEIGHT,
    assist: DEFAULT_ASSIST_WEIGHT,
    saturation: DEFAULT_SATURATION,
    full_density: DEFAULT_FULL_DENSITY,
    length_share: DEFAULT_LENGTH_SHARE,
};

impl Default for ScoringWeights {
    fn default() -> Self {
        DEFAULT_WEIGHTS
    }
}

impl ScoringWeights {
    /// Validate weight constraints matching Python `ScoringWeights.__post_init__`.
    pub fn validate(&self) -> Result<()> {
        for (name, val) in [
            ("ko", self.ko),
            ("assist", self.assist),
            ("saturation", self.saturation),
            ("full_density", self.full_density),
            ("length_share", self.length_share),
        ] {
            if !val.is_finite() {
                return Err(AllaganEyeError::config_validation(format!(
                    "weights.{name} must be finite"
                )));
            }
        }
        if self.ko < 0.0 || self.assist < 0.0 {
            return Err(AllaganEyeError::config_validation(
                "weights must be non-negative",
            ));
        }
        if self.saturation <= 0.0 || self.full_density <= 0.0 {
            return Err(AllaganEyeError::config_validation(
                "saturation / full_density must be positive",
            ));
        }
        if !(0.0..=1.0).contains(&self.length_share) {
            return Err(AllaganEyeError::config_validation(
                "length_share must be within [0, 1]",
            ));
        }
        Ok(())
    }

    /// Construct and validate custom [`ScoringWeights`].
    pub fn new(
        ko: f64,
        assist: f64,
        saturation: f64,
        full_density: f64,
        length_share: f64,
    ) -> Result<Self> {
        let w = Self {
            ko,
            assist,
            saturation,
            full_density,
            length_share,
        };
        w.validate()?;
        Ok(w)
    }
}

/// Time-windowed chain of events sorted by start timestamp.
#[derive(Debug, Clone, PartialEq)]
pub struct Streak {
    pub events: Vec<ScoringEvent>,
}

impl Streak {
    pub fn size(&self) -> usize {
        self.events.len()
    }

    pub fn start(&self) -> f64 {
        self.events[0].start
    }

    pub fn end(&self) -> f64 {
        self.events
            .iter()
            .map(|e| e.end)
            .fold(f64::NEG_INFINITY, f64::max)
    }

    /// Difference between last and first event start timestamp (`0.0` for a single event).
    pub fn span_seconds(&self) -> f64 {
        self.events[self.events.len() - 1].start - self.events[0].start
    }

    pub fn ko_count(&self) -> usize {
        self.events
            .iter()
            .filter(|e| e.kind == SignalKind::Ko)
            .count()
    }

    pub fn assist_count(&self) -> usize {
        self.size() - self.ko_count()
    }

    pub fn match_index(&self) -> Option<i64> {
        self.events.iter().find_map(|e| e.match_index)
    }

    pub fn positions(&self) -> Vec<usize> {
        self.events.iter().filter_map(|e| e.position).collect()
    }

    pub fn signal_ids(&self) -> Vec<String> {
        let mut seen: Vec<String> = Vec::new();
        for e in &self.events {
            if !e.signal_id.is_empty() && !seen.contains(&e.signal_id) {
                seen.push(e.signal_id.clone());
            }
        }
        seen
    }
}

/// A [`Streak`] paired with its 0..1 score.
#[derive(Debug, Clone, PartialEq)]
pub struct ScoredStreak {
    pub streak: Streak,
    pub score: f64,
}

/// Wire entry for `metadata.highlights[]` (`index` is 1-based).
#[derive(Debug, Clone, PartialEq)]
pub struct Highlight {
    pub index: usize,
    pub match_index: Option<i64>,
    pub start: f64,
    pub end: f64,
    pub score: f64,
    pub event_positions: Vec<usize>,
    pub signal_ids: Vec<String>,
}

impl Highlight {
    /// Convert to `metadata.json` wire payload (`start`/`end` rounded to 2 decimals).
    pub fn to_payload(&self) -> Value {
        json!({
            "index": self.index,
            "match_index": self.match_index,
            "start": round_decimals(self.start, 2),
            "end": round_decimals(self.end, 2),
            "score": self.score,
            "event_positions": self.event_positions,
            "signal_ids": self.signal_ids,
        })
    }

    /// Borrow-free conversion to [`HighlightRef`] for [`crate::export::clips::plan_highlight_clips`].
    pub fn to_highlight_ref(&self) -> HighlightRef {
        HighlightRef {
            event_positions: self.event_positions.clone(),
            score: self.score,
        }
    }
}

fn validate_window(window_seconds: f64) -> Result<()> {
    if !window_seconds.is_finite() || window_seconds < 0.0 {
        return Err(AllaganEyeError::config_validation(
            "window_seconds must be a finite non-negative number",
        ));
    }
    Ok(())
}

fn match_sort_key(mi: Option<i64>) -> (u8, i64) {
    match mi {
        None => (0, -1),
        Some(v) => (1, v),
    }
}

fn pos_sort_key(pos: Option<usize>) -> (u8, usize) {
    match pos {
        None => (0, 0),
        Some(v) => (1, v),
    }
}

/// Chain events within `window_seconds` inside each `match_index` partition, independent of input order.
pub fn group_streaks(events: &[ScoringEvent], window_seconds: f64) -> Result<Vec<Streak>> {
    validate_window(window_seconds)?;

    let mut finite: Vec<ScoringEvent> = events
        .iter()
        .filter(|e| e.start.is_finite())
        .cloned()
        .collect();
    finite.sort_by(|a, b| {
        a.start
            .total_cmp(&b.start)
            .then_with(|| a.end.total_cmp(&b.end))
            .then_with(|| a.kind.cmp(&b.kind))
            .then_with(|| pos_sort_key(a.position).cmp(&pos_sort_key(b.position)))
    });

    let mut partitions: BTreeMap<Option<i64>, Vec<ScoringEvent>> = BTreeMap::new();
    for ev in finite {
        partitions.entry(ev.match_index).or_default().push(ev);
    }

    let mut groups: Vec<Vec<ScoringEvent>> = Vec::new();
    for (_, partition) in partitions {
        let mut current: Vec<ScoringEvent> = Vec::new();
        for ev in partition {
            if let Some(last) = current.last() {
                if ev.start - last.start <= window_seconds {
                    current.push(ev);
                    continue;
                }
            }
            if !current.is_empty() {
                groups.push(current);
            }
            current = vec![ev];
        }
        if !current.is_empty() {
            groups.push(current);
        }
    }

    groups.sort_by(|a, b| {
        let fa = &a[0];
        let fb = &b[0];
        fa.start
            .total_cmp(&fb.start)
            .then_with(|| match_sort_key(fa.match_index).cmp(&match_sort_key(fb.match_index)))
            .then_with(|| pos_sort_key(fa.position).cmp(&pos_sort_key(fb.position)))
            .then_with(|| fa.end.total_cmp(&fb.end))
            .then_with(|| fa.kind.cmp(&fb.kind))
    });

    Ok(groups
        .into_iter()
        .map(|events| Streak { events })
        .collect())
}

/// Score a single [`Streak`] into `0.0..=1.0` rounded to 3 decimals (overflow-safe normalization).
pub fn score_streak(
    streak: &Streak,
    window_seconds: f64,
    weights: &ScoringWeights,
) -> Result<f64> {
    if streak.events.is_empty() {
        return Err(AllaganEyeError::config_validation("empty streak"));
    }
    validate_window(window_seconds)?;
    weights.validate()?;

    let ko_n = streak.ko_count();
    let assist_n = streak.assist_count();

    let mut scale = weights.saturation;
    if ko_n > 0 {
        scale = scale.max(weights.ko);
    }
    if assist_n > 0 {
        scale = scale.max(weights.assist);
    }
    let mut weighted = 0.0;
    if ko_n > 0 {
        weighted += (weights.ko / scale) * (ko_n as f64);
    }
    if assist_n > 0 {
        weighted += (weights.assist / scale) * (assist_n as f64);
    }
    let saturation = weights.saturation / scale;
    let length_term = if weighted + saturation <= 0.0 {
        0.0
    } else {
        weighted / (weighted + saturation)
    };

    let denominator = (streak.span_seconds() + window_seconds).max(1e-6);
    let density = (streak.size() as f64) / denominator;
    let density_term = (density / weights.full_density).min(1.0);

    let share = weights.length_share;
    let value = share * length_term + (1.0 - share) * density_term;
    Ok(round_decimals(value.clamp(0.0, 1.0), 3))
}

/// Group and score events while preserving chronological occurrence order.
pub fn score_events(
    events: &[ScoringEvent],
    window_seconds: f64,
    weights: &ScoringWeights,
) -> Result<Vec<ScoredStreak>> {
    let streaks = group_streaks(events, window_seconds)?;
    let mut out = Vec::with_capacity(streaks.len());
    for streak in streaks {
        let score = score_streak(&streak, window_seconds, weights)?;
        out.push(ScoredStreak { streak, score });
    }
    Ok(out)
}

/// Sort scored streaks by descending score, breaking ties by ascending start timestamp.
pub fn rank_streaks(scored: &[ScoredStreak]) -> Vec<ScoredStreak> {
    let mut out = scored.to_vec();
    out.sort_by(|a, b| {
        (-a.score)
            .total_cmp(&(-b.score))
            .then_with(|| a.streak.start().total_cmp(&b.streak.start()))
    });
    out
}

/// Convert scored streaks into 1-based ranked [`Highlight`] entries.
pub fn to_highlights(scored: &[ScoredStreak]) -> Vec<Highlight> {
    rank_streaks(scored)
        .into_iter()
        .enumerate()
        .map(|(i, item)| Highlight {
            index: i + 1,
            match_index: item.streak.match_index(),
            start: item.streak.start(),
            end: item.streak.end(),
            score: item.score,
            event_positions: item.streak.positions(),
            signal_ids: item.streak.signal_ids(),
        })
        .collect()
}

fn finite_float(value: Option<&Value>) -> Option<f64> {
    let Value::Number(n) = value? else {
        return None;
    };
    let f = n.as_f64()?;
    f.is_finite().then_some(f)
}

fn parse_match_index(value: Option<&Value>) -> Option<i64> {
    let Value::Number(n) = value? else {
        return None;
    };
    if let Some(i) = n.as_i64() {
        return Some(i);
    }
    if let Some(u) = n.as_u64() {
        return i64::try_from(u).ok();
    }
    let f = n.as_f64()?;
    // `i64::MAX as f64` rounds up to 2^63, so strict `<` rejects values outside `i64`.
    if f.is_finite() && f.fract() == 0.0 && f >= (i64::MIN as f64) && f < (i64::MAX as f64) {
        Some(f as i64)
    } else {
        None
    }
}

/// Extract [`ScoringEvent`] entries from `metadata.events[]` with 1-based positions, ignoring unknown/malformed entries.
pub fn scoring_events_from_metadata(events: &[Value]) -> Vec<ScoringEvent> {
    let mut converted = Vec::new();
    for (idx0, raw) in events.iter().enumerate() {
        let Some(obj) = raw.as_object() else {
            continue;
        };
        let Some(signal_id) = obj.get("signal_id").and_then(Value::as_str) else {
            continue;
        };
        let (Some(timestamp), Some(end)) = (
            finite_float(obj.get("timestamp")),
            finite_float(obj.get("end")),
        ) else {
            continue;
        };
        let match_index = parse_match_index(obj.get("match_index"));
        if let Some(ev) =
            ScoringEvent::from_signal(signal_id, timestamp, end, Some(idx0 + 1), match_index)
        {
            converted.push(ev);
        }
    }
    converted
}
