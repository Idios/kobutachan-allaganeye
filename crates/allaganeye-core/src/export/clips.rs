//! L4/L7 event-to-clip planning pure functions (port of `allaganeye/export/clips.py`,
//! `#135` / `#1050` / `#1131` / `#1139` / `#1229`).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde_json::Value;

use crate::error::{AllaganEyeError, Result};
use crate::pipeline::metadata::round_decimals;

/// Default seconds prepended before an event start.
pub const DEFAULT_PRE_SECONDS: f64 = 10.0;
/// Default seconds appended after an event end.
pub const DEFAULT_POST_SECONDS: f64 = 10.0;
/// Default additional merge gap (effective merge threshold is `max(gap, pre + post)`).
pub const DEFAULT_GAP_SECONDS: f64 = 0.0;

const MAX_LABEL_LEN: usize = 32;

/// One planned clip window in absolute recording seconds (`index` is 1-based).
#[derive(Debug, Clone, PartialEq)]
pub struct Clip {
    pub index: usize,
    pub match_index: i64,
    pub start: f64,
    pub end: f64,
    pub signal_ids: Vec<String>,
    pub event_indexes: Vec<usize>,
    pub score: Option<f64>,
    pub rank: Option<usize>,
    pub excluded_events: Vec<(usize, f64)>,
}

impl Clip {
    /// Clip length in seconds.
    pub fn duration(&self) -> f64 {
        self.end - self.start
    }

    /// Filename-safe `{type}` label derived from [`Self::signal_ids`].
    pub fn type_label(&self) -> String {
        clip_type_label(&self.signal_ids)
    }
}

/// Complete clip plan ordered by `(match_index, start, end)`.
#[derive(Debug, Clone, PartialEq)]
pub struct ClipPlan {
    pub clips: Vec<Clip>,
    pub outside_events: usize,
    pub merged_events: usize,
}

/// Lightweight highlight reference accepted by [`plan_highlight_clips`].
#[derive(Debug, Clone, PartialEq)]
pub struct HighlightRef {
    pub event_positions: Vec<usize>,
    pub score: f64,
}

/// Pre-split candidate clip unit with protected `core_start..=core_end` interval.
#[derive(Debug, Clone, PartialEq)]
pub struct ClipUnit {
    pub match_index: i64,
    pub start: f64,
    pub end: f64,
    pub signal_ids: Vec<String>,
    pub positions: Vec<usize>,
    pub core_start: f64,
    pub core_end: f64,
    pub excluded_events: Vec<(usize, f64)>,
}

fn sanitize_signal_label(signal_id: &str) -> String {
    let mut out = String::new();
    let mut prev_unsafe = false;
    for ch in signal_id.to_lowercase().chars() {
        if ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_' {
            if prev_unsafe && !out.is_empty() {
                out.push('_');
            }
            out.push(ch);
            prev_unsafe = false;
        } else {
            prev_unsafe = true;
        }
    }
    let trimmed = out.trim_matches('_');
    if trimmed.is_empty() {
        "unknown".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Build a filename-safe type label from `signal_ids` (`ko` / `assist` / sanitized unknown).
pub fn clip_type_label<S: AsRef<str>>(signal_ids: &[S]) -> String {
    let mut labels: Vec<String> = Vec::new();
    for raw in signal_ids {
        let short = match raw.as_ref() {
            "ko_indicator" => "ko".to_string(),
            "assist_indicator" => "assist".to_string(),
            other => sanitize_signal_label(other),
        };
        if !labels.contains(&short) {
            labels.push(short);
        }
    }
    if labels.is_empty() {
        return "clip".to_string();
    }
    labels.sort();
    labels.join("_").chars().take(MAX_LABEL_LEN).collect()
}

/// Keep only clips containing at least one 1-based position in `event_indexes`,
/// preserving original `Clip::index` numbering (`#1131 Q2 C`).
pub fn filter_clips(plan: &ClipPlan, event_indexes: &[usize]) -> ClipPlan {
    if event_indexes.is_empty() {
        return plan.clone();
    }
    let wanted: HashSet<usize> = event_indexes.iter().copied().collect();
    let kept: Vec<Clip> = plan
        .clips
        .iter()
        .filter(|clip| clip.event_indexes.iter().any(|p| wanted.contains(p)))
        .cloned()
        .collect();
    let merged_events = kept
        .iter()
        .map(|c| c.event_indexes.len().saturating_sub(c.excluded_events.len() + 1))
        .sum();
    ClipPlan {
        clips: kept,
        outside_events: plan.outside_events,
        merged_events,
    }
}

fn finite_seconds(value: Option<&Value>) -> Option<f64> {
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

fn match_spans(matches: &[Value]) -> HashMap<i64, (f64, f64)> {
    let mut spans = HashMap::new();
    for m in matches {
        let Some(obj) = m.as_object() else { continue };
        let (Some(idx), Some(start), Some(end)) = (
            parse_match_index(obj.get("index")),
            finite_seconds(obj.get("start_time")),
            finite_seconds(obj.get("end_time")),
        ) else {
            continue;
        };
        if end > start {
            spans.insert(idx, (start, end));
        }
    }
    spans
}

fn round2(val: f64) -> f64 {
    round_decimals(val, 2)
}

fn to_cents(val: f64) -> i64 {
    (val * 100.0).round_ties_even() as i64
}

struct EventRecord {
    match_index: i64,
    start_s: f64,
    end_s: f64,
    signal_id: String,
    explicit: bool,
    event_start: f64,
    event_end: f64,
}

fn parse_event_records(
    events: &[Value],
    spans: &HashMap<i64, (f64, f64)>,
) -> (BTreeMap<usize, EventRecord>, usize) {
    let mut records = BTreeMap::new();
    let mut outside = 0;
    for (idx0, event) in events.iter().enumerate() {
        let position = idx0 + 1;
        let Some(obj) = event.as_object() else {
            outside += 1;
            continue;
        };
        let timestamp = finite_seconds(obj.get("timestamp"));
        let end = match obj.get("end") {
            None | Some(Value::Null) => timestamp,
            Some(v) => finite_seconds(Some(v)),
        };
        let signal_id = obj.get("signal_id").and_then(Value::as_str);
        let match_index = parse_match_index(obj.get("match_index"));
        let (Some(ts), Some(end_raw), Some(sig), Some(mi)) =
            (timestamp, end, signal_id, match_index)
        else {
            outside += 1;
            continue;
        };
        if sig.is_empty() || !spans.contains_key(&mi) {
            outside += 1;
            continue;
        }
        let event_end = end_raw.max(ts);
        let (mut start_s, mut end_s, mut explicit) = (ts, event_end, false);
        if let (Some(cs), Some(ce)) = (
            finite_seconds(obj.get("clip_start")),
            finite_seconds(obj.get("clip_end")),
        ) {
            let (span_start, span_end) = spans[&mi];
            if ce > cs && 0.0_f64.max(span_start).max(cs) < span_end.min(ce) {
                start_s = cs;
                end_s = ce;
                explicit = true;
            }
        }
        records.insert(
            position,
            EventRecord {
                match_index: mi,
                start_s,
                end_s,
                signal_id: sig.to_string(),
                explicit,
                event_start: ts,
                event_end,
            },
        );
    }
    (records, outside)
}

struct RawClip {
    match_index: i64,
    start: f64,
    end: f64,
    signal_ids: Vec<String>,
    event_indexes: Vec<usize>,
}

/// Plan event clips with proximity bundling (`max(gap, pre + post)`) and match clamping.
pub fn plan_clips(events: &[Value], matches: &[Value], pre: f64, post: f64, gap: f64) -> ClipPlan {
    let spans = match_spans(matches);
    let (records, outside) = parse_event_records(events, &spans);
    let mut ordered: Vec<(i64, f64, f64, String, usize)> = Vec::new();
    let mut explicit: Vec<(i64, f64, f64, String, usize)> = Vec::new();
    for (position, rec) in records {
        if rec.explicit {
            explicit.push((rec.match_index, rec.start_s, rec.end_s, rec.signal_id, position));
        } else {
            ordered.push((rec.match_index, rec.start_s, rec.end_s, rec.signal_id, position));
        }
    }

    ordered.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.total_cmp(&b.1))
            .then_with(|| a.2.total_cmp(&b.2))
    });

    struct Group {
        match_index: i64,
        start: f64,
        end: f64,
        signal_ids: Vec<String>,
        events: usize,
        positions: Vec<usize>,
    }

    let merge_threshold = gap.max(pre + post);
    let mut groups: Vec<Group> = Vec::new();
    for (match_index, start_s, end_s, signal_id, position) in ordered {
        if let Some(cur) = groups.last_mut() {
            if cur.match_index == match_index && start_s - cur.end <= merge_threshold {
                cur.end = cur.end.max(end_s);
                if !cur.signal_ids.contains(&signal_id) {
                    cur.signal_ids.push(signal_id);
                }
                cur.events += 1;
                cur.positions.push(position);
                continue;
            }
        }
        groups.push(Group {
            match_index,
            start: start_s,
            end: end_s,
            signal_ids: vec![signal_id],
            events: 1,
            positions: vec![position],
        });
    }

    let mut raw_clips: Vec<RawClip> = Vec::new();
    for g in &groups {
        let (span_start, span_end) = spans[&g.match_index];
        let start = round2(0.0_f64.max(span_start).max(g.start - pre));
        let end = round2(span_end.min(g.end + post));
        if end <= start {
            continue;
        }
        let mut sigs = g.signal_ids.clone();
        sigs.sort();
        let mut pos = g.positions.clone();
        pos.sort_unstable();
        raw_clips.push(RawClip {
            match_index: g.match_index,
            start,
            end,
            signal_ids: sigs,
            event_indexes: pos,
        });
    }
    for (match_index, start_s, end_s, signal_id, position) in explicit {
        let (span_start, span_end) = spans[&match_index];
        let start = round2(0.0_f64.max(span_start).max(start_s));
        let end = round2(span_end.min(end_s));
        if end <= start {
            continue;
        }
        raw_clips.push(RawClip {
            match_index,
            start,
            end,
            signal_ids: vec![signal_id],
            event_indexes: vec![position],
        });
    }

    raw_clips.sort_by(|a, b| {
        a.match_index
            .cmp(&b.match_index)
            .then_with(|| a.start.total_cmp(&b.start))
            .then_with(|| a.end.total_cmp(&b.end))
    });
    let clips = raw_clips
        .into_iter()
        .enumerate()
        .map(|(i, rc)| Clip {
            index: i + 1,
            match_index: rc.match_index,
            start: rc.start,
            end: rc.end,
            signal_ids: rc.signal_ids,
            event_indexes: rc.event_indexes,
            score: None,
            rank: None,
            excluded_events: Vec::new(),
        })
        .collect();
    let merged_events = groups.iter().map(|g| g.events - 1).sum();
    ClipPlan {
        clips,
        outside_events: outside,
        merged_events,
    }
}

fn clamp_core(core_start: f64, core_end: f64, start: f64, end: f64) -> (f64, f64) {
    let cs = core_start.max(start).min(end);
    (cs, core_end.max(cs).min(end))
}

fn overlap_boundary(a: &ClipUnit, b: &ClipUnit) -> Option<f64> {
    let a_start_c = to_cents(a.start);
    let b_end_c = to_cents(b.end);
    let overlap_start_c = to_cents(b.start);
    let overlap_end_c = to_cents(a.end.min(b.end));
    let mid_c = (overlap_start_c + overlap_end_c).div_euclid(2);
    let mut core_end_c = to_cents(a.core_end);
    if to_cents(a.core_start) == core_end_c {
        core_end_c += 1;
    }
    let valid_low = overlap_start_c.max(a_start_c + 1).max(core_end_c);
    let valid_high = overlap_end_c.min(b_end_c - 1).min(to_cents(b.core_start));
    (valid_low <= valid_high).then(|| mid_c.max(valid_low).min(valid_high) as f64 / 100.0)
}

fn union_cents(group: &[ClipUnit]) -> i64 {
    let mut cents: Vec<(i64, i64)> = group
        .iter()
        .map(|u| (to_cents(u.start), to_cents(u.end)))
        .collect();
    cents.sort_unstable();
    let mut total: i64 = 0;
    let mut current: Option<(i64, i64)> = None;
    for (a, b) in cents {
        match current {
            None => current = Some((a, b)),
            Some((ca, cb)) if a > cb => {
                total += cb - ca;
                current = Some((a, b));
            }
            Some((ca, cb)) if b > cb => current = Some((ca, b)),
            Some(_) => {}
        }
    }
    if let Some((ca, cb)) = current {
        total += cb - ca;
    }
    total
}

fn contained_unit_indexes(group: &[ClipUnit]) -> HashSet<usize> {
    let mut order: Vec<usize> = (0..group.len()).collect();
    order.sort_by(|&i, &j| {
        group[i]
            .start
            .total_cmp(&group[j].start)
            .then_with(|| group[j].end.total_cmp(&group[i].end))
    });
    let mut contained = HashSet::new();
    let mut best_start: Option<f64> = None;
    let mut best_end = f64::NEG_INFINITY;
    for idx in order {
        let u = &group[idx];
        if let Some(bs) = best_start {
            if best_end >= u.end && (bs < u.start || best_end > u.end) {
                contained.insert(idx);
            }
        }
        if best_start.is_none() || u.end > best_end {
            best_start = Some(u.start);
            best_end = u.end;
        }
    }
    contained
}

/// Split overlapping clip units at their overlap midpoint while preserving protected cores
/// and total video union (`ae-eval4 N1` / `ae-eval5 M3` / `ae-eval6 X1` / `ae-eval7 clip-plan7-01`).
pub fn split_overlaps(units: Vec<ClipUnit>) -> Vec<ClipUnit> {
    let mut groups: BTreeMap<i64, Vec<ClipUnit>> = BTreeMap::new();
    for unit in units {
        groups.entry(unit.match_index).or_default().push(unit);
    }

    let mut out = Vec::new();
    for (_, mut group) in groups {
        group.sort_by(|a, b| {
            a.core_start
                .total_cmp(&b.core_start)
                .then_with(|| a.core_end.total_cmp(&b.core_end))
                .then_with(|| a.start.total_cmp(&b.start))
                .then_with(|| a.end.total_cmp(&b.end))
        });

        let initial_union = union_cents(&group);
        let mut rejected_pairs: HashMap<(usize, usize), (f64, f64, f64, f64)> = HashMap::new();
        let mut changed = true;
        while changed {
            changed = false;
            let contained = contained_unit_indexes(&group);
            let active: Vec<usize> = (0..group.len()).filter(|i| !contained.contains(i)).collect();
            let mut pairs: Vec<(usize, usize)> =
                (0..group.len().saturating_sub(1)).map(|i| (i, i + 1)).collect();
            pairs.extend(active.windows(2).map(|w| (w[0], w[1])));
            let mut seen_pairs: HashSet<(usize, usize)> = HashSet::new();
            for (ia, ib) in pairs {
                if !seen_pairs.insert((ia, ib)) || group[ia].end <= group[ib].start {
                    continue;
                }
                let key_state = (
                    group[ia].start,
                    group[ia].end,
                    group[ib].start,
                    group[ib].end,
                );
                // Intervals shrink monotonically, so a rejected state stays rejected.
                if rejected_pairs.get(&(ia, ib)) == Some(&key_state) {
                    continue;
                }
                let Some(boundary) = overlap_boundary(&group[ia], &group[ib]) else {
                    continue;
                };
                if group[ia].end == boundary && group[ib].start == boundary {
                    continue;
                }
                let (old_a_end, old_b_start) = (group[ia].end, group[ib].start);
                group[ia].end = boundary;
                group[ib].start = boundary;
                let positive =
                    group[ia].end > group[ia].start && group[ib].end > group[ib].start;
                let preserves_union = if positive
                    && group[ia].start <= old_b_start
                    && old_a_end <= group[ib].end
                {
                    // [a.start, boundary] U [boundary, b.end] == [a.start, b.end] identically.
                    true
                } else {
                    positive && union_cents(&group) == initial_union
                };
                if !preserves_union {
                    group[ia].end = old_a_end;
                    group[ib].start = old_b_start;
                    rejected_pairs.insert((ia, ib), key_state);
                    continue;
                }
                changed = true;
            }
        }
        out.extend(group);
    }

    out.sort_by(|a, b| {
        a.match_index
            .cmp(&b.match_index)
            .then_with(|| a.start.total_cmp(&b.start))
            .then_with(|| a.end.total_cmp(&b.end))
    });
    out
}

struct UnitSpec {
    match_index: i64,
    start_s: f64,
    end_s: f64,
    signal_ids: Vec<String>,
    positions: Vec<usize>,
    explicit: bool,
}

fn build_unit(
    spans: &HashMap<i64, (f64, f64)>,
    mut spec: UnitSpec,
    pre: f64,
    post: f64,
) -> Option<ClipUnit> {
    let (span_start, span_end) = spans[&spec.match_index];
    let core_start = round2(0.0_f64.max(span_start).max(spec.start_s));
    let core_end = round2(span_end.min(spec.end_s));
    let (start, end) = if spec.explicit {
        (core_start, core_end)
    } else {
        (
            round2(0.0_f64.max(span_start).max(spec.start_s - pre)),
            round2(span_end.min(spec.end_s + post)),
        )
    };
    if end <= start {
        return None;
    }
    let (clamped_core_start, clamped_core_end) = clamp_core(core_start, core_end, start, end);
    let uniq_signals = spec
        .signal_ids
        .into_iter()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    spec.positions.sort_unstable();
    Some(ClipUnit {
        match_index: spec.match_index,
        start,
        end,
        signal_ids: uniq_signals,
        positions: spec.positions,
        core_start: clamped_core_start,
        core_end: clamped_core_end,
        excluded_events: Vec::new(),
    })
}

/// Plan `--rank` clips: 1 highlight = 1 clip, manual-range envelope + excluded tracking,
/// optional `top` pre-selection, and overlap splitting (`#1229 R3` / `ae-eval4..7`).
pub fn plan_highlight_clips(
    events: &[Value],
    matches: &[Value],
    highlights: Option<&[HighlightRef]>,
    pre: f64,
    post: f64,
    top: Option<usize>,
) -> Result<ClipPlan> {
    if top == Some(0) {
        return Err(AllaganEyeError::config_validation("top must be >= 1"));
    }
    let spans = match_spans(matches);
    let (records, outside) = parse_event_records(events, &spans);
    let hl_slice = highlights.unwrap_or(&[]);
    let mut units: Vec<ClipUnit> = Vec::new();
    let mut covered: HashSet<usize> = HashSet::new();

    for hl in hl_slice {
        let mut seen: HashSet<usize> = HashSet::new();
        let raw_positions: Vec<usize> = hl
            .event_positions
            .iter()
            .copied()
            .filter(|p| records.contains_key(p) && !covered.contains(p) && seen.insert(*p))
            .collect();
        if raw_positions.is_empty() {
            continue;
        }
        let mut by_match_order: Vec<i64> = Vec::new();
        let mut by_match: HashMap<i64, Vec<usize>> = HashMap::new();
        for p in raw_positions {
            let mi = records[&p].match_index;
            if !by_match.contains_key(&mi) {
                by_match_order.push(mi);
            }
            by_match.entry(mi).or_default().push(p);
        }
        for match_index in by_match_order {
            let positions = by_match.remove(&match_index).unwrap_or_default();
            let exp_pos: Vec<usize> = positions
                .iter()
                .copied()
                .filter(|p| records[p].explicit)
                .collect();
            let signals: Vec<String> = positions.iter().map(|p| records[p].signal_id.clone()).collect();
            let (is_explicit, src_pos) = if exp_pos.is_empty() {
                (false, &positions)
            } else {
                (true, &exp_pos)
            };
            let start_s = src_pos.iter().map(|p| records[p].start_s).fold(f64::INFINITY, f64::min);
            let end_s = src_pos.iter().map(|p| records[p].end_s).fold(f64::NEG_INFINITY, f64::max);
            let spec = UnitSpec {
                match_index,
                start_s,
                end_s,
                signal_ids: signals,
                positions: positions.clone(),
                explicit: is_explicit,
            };
            if let Some(mut u) = build_unit(&spans, spec, pre, post) {
                if is_explicit {
                    let mut excluded: Vec<(usize, f64)> = positions
                        .iter()
                        .filter_map(|&p| {
                            let r = &records[&p];
                            (r.event_start < u.start || r.event_end > u.end)
                                .then_some((p, r.event_start))
                        })
                        .collect();
                    excluded.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
                    let excl_set: HashSet<usize> = excluded.iter().map(|(p, _)| *p).collect();
                    u.signal_ids = positions
                        .iter()
                        .filter(|p| !excl_set.contains(p))
                        .map(|p| records[p].signal_id.clone())
                        .collect::<BTreeSet<_>>()
                        .into_iter()
                        .collect();
                    u.excluded_events = excluded;
                }
                units.push(u);
                covered.extend(positions);
            }
        }
    }

    for (&position, rec) in &records {
        if covered.contains(&position) {
            continue;
        }
        let spec = UnitSpec {
            match_index: rec.match_index,
            start_s: rec.start_s,
            end_s: rec.end_s,
            signal_ids: vec![rec.signal_id.clone()],
            positions: vec![position],
            explicit: rec.explicit,
        };
        if let Some(u) = build_unit(&spans, spec, pre, post) {
            units.push(u);
        }
    }

    units.sort_by(|a, b| {
        a.match_index
            .cmp(&b.match_index)
            .then_with(|| a.start.total_cmp(&b.start))
            .then_with(|| a.end.total_cmp(&b.end))
    });

    if let Some(limit) = top {
        let mut best_by_pos: HashMap<usize, f64> = HashMap::new();
        for hl in hl_slice {
            for &p in &hl.event_positions {
                best_by_pos
                    .entry(p)
                    .and_modify(|prev| {
                        if hl.score > *prev {
                            *prev = hl.score;
                        }
                    })
                    .or_insert(hl.score);
            }
        }
        let unit_scores: Vec<f64> = units
            .iter()
            .map(|u| {
                u.positions
                    .iter()
                    .map(|p| best_by_pos.get(p).copied().unwrap_or(0.0))
                    .fold(0.0_f64, f64::max)
            })
            .collect();
        let mut order: Vec<usize> = (0..units.len()).collect();
        order.sort_by(|&i, &j| {
            (-unit_scores[i])
                .total_cmp(&(-unit_scores[j]))
                .then_with(|| units[i].match_index.cmp(&units[j].match_index))
                .then_with(|| units[i].start.total_cmp(&units[j].start))
                .then_with(|| units[i].end.total_cmp(&units[j].end))
                .then_with(|| i.cmp(&j))
        });
        let chosen_set: HashSet<usize> = order.into_iter().take(limit).collect();
        units = units
            .into_iter()
            .enumerate()
            .filter_map(|(i, u)| chosen_set.contains(&i).then_some(u))
            .collect();
    }

    let units = split_overlaps(units);
    let clips: Vec<Clip> = units
        .into_iter()
        .enumerate()
        .map(|(i, u)| Clip {
            index: i + 1,
            match_index: u.match_index,
            start: u.start,
            end: u.end,
            signal_ids: u.signal_ids,
            event_indexes: u.positions,
            score: None,
            rank: None,
            excluded_events: u.excluded_events,
        })
        .collect();
    let merged_events = clips
        .iter()
        .map(|c| c.event_indexes.len().saturating_sub(c.excluded_events.len() + 1))
        .sum();
    Ok(ClipPlan {
        clips,
        outside_events: outside,
        merged_events,
    })
}
