//! VTuber presence x motion timeline detection (V0-V4, port of `allaganeye/video/vtuber_timeline.py`).
//!
//! `PR 3-3c1` implemented the pure V2-V3 algorithms; `PR 3-3c2` adds V0 anchor consensus,
//! V1/V3 parallel probe I/O, two-pass V3 segment refinement + outer-edge snapping, and
//! V0-V4 orchestration (`detect_matches_timeline*`).

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::video::capture_region::{
    band_region_from_localization, consensus_scorebar_localization, localize_from_rgb_bytes,
    localize_from_rgb_bytes_at_anchor, LocalizationSample, RegionTimeline, ScorebarLocalization,
};
use crate::video::detector_alg::{DetectionStats, MatchBoundary};
use crate::video::frame_source::{FfmpegFrameSource, FrameSource};
use crate::video::scorebar::resolve_workers;
use crate::video::scorebar_eval::{SCOREBAR_V2_PROBE_HEIGHT, SCOREBAR_V2_PROBE_WIDTH};

pub const TIMELINE_STRIDE: f64 = 10.0;
pub const TIMELINE_PAIR_DT: f64 = 0.5;
pub const TIMELINE_MAD_MIN: f64 = 1.5;
pub const TIMELINE_WINDOW: usize = 9;
pub const TIMELINE_QUORUM: usize = 2;

pub const VT_ANCHOR_NUM_SAMPLES: usize = 48;
pub const VT_ANCHOR_MIN_CONF: f64 = 0.5;
pub const VT_ANCHOR_MIN_HITS: usize = 5;

pub const UNKNOWN_ABORT_RATIO: f64 = 0.5;
pub const BAND_PAD_PX: usize = 10;
pub const LOW_CONFIDENCE_SEGMENT_S: f64 = 1800.0;

pub const MERGE_GAP_MAX: f64 = 300.0;
pub const MERGE_RATE: f64 = 0.15;
pub const FROZEN_MAX: f64 = 1.0;
pub const FROZEN_RUN_MIN_PROBES: usize = 10;
pub const BLACKOUT_B_MAX: f64 = 30.0;
pub const GAP_STRIDE: f64 = 1.0;
pub const EDGE_EXT_S: f64 = 45.0;
pub const EDGE_EXT_END_S: f64 = 120.0;
pub const SNAP_FLICKER_TOL: usize = 10;
pub const EDGE_PROBE_LIMIT: usize = 15;
pub const INTRA_EVIDENCE_BEFORE_S: f64 = 5.0;
pub const INTRA_EVIDENCE_AFTER_S: f64 = 10.0;
pub const END_FAR_RESCUE_S: f64 = 60.0;
pub const END_FAR_RESCUE_MIN_EVIDENCE: usize = 3;
pub const BOUNDARY_BLACKOUT_MIN_PROBES: usize = 1;
pub const INTRA_MATCH_FLICKER_MAX_PROBES: usize = 4;
pub const PEEK_BLACKOUT_MIN_PROBES: usize = 2;
pub const SNAP_WINDOW_EXTEND_MAX_S: f64 = 15.0;
pub const LONG_GAP_EDGE_WINDOW_S: f64 = 60.0;
pub const LONG_GAP_START_BACK_S: f64 = 120.0;

/// Single V1 coarse timeline probe (`band_mad: None` = decode failure / UNKNOWN).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct TimelineProbe {
    pub t: f64,
    pub present: bool,
    pub band_mad: Option<f64>,
}

/// Single V3 dense gap probe (`band_mad`/`band_b: None` = decode failure / UNKNOWN).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GapProbe {
    pub t: f64,
    pub present: bool,
    pub band_mad: Option<f64>,
    pub band_b: Option<f64>,
}

/// Adjudication result for a gap between adjacent V2 segments.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GapDecision {
    Merge,
    Boundary,
}

impl GapDecision {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Merge => "merge",
            Self::Boundary => "boundary",
        }
    }
}

/// Return `(y0, y1, x0, x1)` probe pixel slice around `anchor` for band MAD/brightness.
pub fn band_slice(anchor: &ScorebarLocalization) -> (usize, usize, usize, usize) {
    let y0 = anchor.y_top.saturating_sub(BAND_PAD_PX);
    let y1 = SCOREBAR_V2_PROBE_HEIGHT.min(anchor.y_bottom.saturating_add(BAND_PAD_PX + 1));
    let x0 = anchor.x_left;
    let x1 = SCOREBAR_V2_PROBE_WIDTH.min(anchor.x_right.saturating_add(1));
    (y0, y1, x0, x1)
}

/// Compute `(band_mad, band_b)` over the anchor band slice of two RGB frames (`h * w * 3`).
pub fn band_frame_stats(
    f1: &[u8],
    f2: &[u8],
    h: usize,
    w: usize,
    anchor: &ScorebarLocalization,
) -> (f64, f64) {
    let expected = h.saturating_mul(w).saturating_mul(3);
    if f1.len() < expected || f2.len() < expected {
        return (0.0, 0.0);
    }
    let (y0, y1, x0, x1) = band_slice(anchor);
    let y1 = y1.min(h);
    let x1 = x1.min(w);
    if y0 >= y1 || x0 >= x1 {
        return (0.0, 0.0);
    }
    let mut sum_mad = 0u64;
    let mut sum_b = 0u64;
    let mut count = 0u64;
    for y in y0..y1 {
        let row_start = (y * w + x0) * 3;
        let row_end = (y * w + x1) * 3;
        let r1 = &f1[row_start..row_end];
        let r2 = &f2[row_start..row_end];
        for (&a, &b) in r1.iter().zip(r2.iter()) {
            sum_mad += (i16::from(a) - i16::from(b)).unsigned_abs() as u64;
            sum_b += u64::from(a);
            count += 1;
        }
    }
    if count == 0 {
        (0.0, 0.0)
    } else {
        (sum_mad as f64 / count as f64, sum_b as f64 / count as f64)
    }
}

/// V2: extract coarse match segments from a V1 timeline via rolling-window quorum smoothing.
pub fn segment_timeline(
    probes: &[TimelineProbe],
    min_match_duration: f64,
    mad_min: f64,
    window: usize,
    quorum: usize,
) -> Vec<MatchBoundary> {
    let n = probes.len();
    if n == 0 {
        return Vec::new();
    }
    let evid: Vec<bool> = probes
        .iter()
        .map(|p| p.present && p.band_mad.is_some_and(|m| m >= mad_min))
        .collect();
    let half = window / 2;

    let mut in_match_flags = vec![false; n];
    for (i, slot) in in_match_flags.iter_mut().enumerate() {
        let lo = i.saturating_sub(half);
        let hi = n.min(i + half + 1);
        let hits = evid[lo..hi].iter().filter(|&&e| e).count();
        *slot = hits >= quorum;
    }

    let mut in_match_runs: Vec<(usize, usize)> = Vec::new();
    let mut run_start: Option<usize> = None;
    for (i, &flag) in in_match_flags.iter().enumerate() {
        if flag {
            if run_start.is_none() {
                run_start = Some(i);
            }
        } else if let Some(rs) = run_start.take() {
            in_match_runs.push((rs, i - 1));
        }
    }
    if let Some(rs) = run_start {
        in_match_runs.push((rs, n - 1));
    }

    in_match_runs
        .into_iter()
        .filter(|&(rs, re)| probes[re].t - probes[rs].t >= min_match_duration)
        .map(|(rs, re)| MatchBoundary {
            start: probes[rs].t,
            end: probes[re].t,
            match_type: "fl_match".to_string(),
            post_match: None,
        })
        .collect()
}

/// Return inclusive `(start_idx, end_idx)` runs where `band_b <= blackout_b_max`.
///
/// UNKNOWN probes (`band_b: None`) are not blackout and split adjacent runs.
pub fn blackout_runs(probes: &[GapProbe], blackout_b_max: f64) -> Vec<(usize, usize)> {
    let mut runs = Vec::new();
    let mut start: Option<usize> = None;
    for (i, p) in probes.iter().enumerate() {
        let is_black = p.band_b.is_some_and(|b| b <= blackout_b_max);
        if is_black && start.is_none() {
            start = Some(i);
        } else if !is_black {
            if let Some(s) = start.take() {
                runs.push((s, i - 1));
            }
        }
    }
    if let Some(s) = start {
        runs.push((s, probes.len() - 1));
    }
    runs
}

/// Match evidence flags: `present && band_mad >= frozen_max` (`None` -> `false`).
pub fn evidence_flags(probes: &[GapProbe], frozen_max: f64) -> Vec<bool> {
    probes
        .iter()
        .map(|p| p.present && p.band_mad.is_some_and(|m| m >= frozen_max))
        .collect()
}

/// Return blackout runs that pass `min_run` and the in-match flicker guard.
///
/// Runs longer than `max_flicker_probes` skip the in-match guard and are always accepted.
pub fn boundary_blackout_runs(
    probes: &[GapProbe],
    blackout_b_max: f64,
    frozen_max: f64,
    min_run: usize,
    max_flicker_probes: usize,
) -> Vec<(usize, usize)> {
    if probes.is_empty() {
        return Vec::new();
    }
    let flags = evidence_flags(probes, frozen_max);
    let mut out = Vec::new();
    for (start, end) in blackout_runs(probes, blackout_b_max) {
        let t_start = probes[start].t;
        let t_end = probes[end].t;
        let run_len = end - start + 1;
        if run_len < min_run {
            continue;
        }
        if run_len > max_flicker_probes {
            out.push((start, end));
            continue;
        }
        let has_evidence_before = (0..start)
            .any(|j| flags[j] && (t_start - probes[j].t <= INTRA_EVIDENCE_BEFORE_S));
        let has_evidence_after = ((end + 1)..probes.len())
            .any(|j| flags[j] && (probes[j].t - t_end <= INTRA_EVIDENCE_AFTER_S));
        if has_evidence_before && has_evidence_after {
            continue;
        }
        out.push((start, end));
    }
    out
}

/// Return required `(before_ext, after_ext)` seconds when a blackout run's guard window is truncated.
pub fn snap_window_needs_extension(probes: &[GapProbe], blackout_b_max: f64) -> (f64, f64) {
    if probes.is_empty() {
        return (0.0, 0.0);
    }
    let t_window_lo = probes[0].t;
    let t_window_hi = probes[probes.len() - 1].t;
    let mut before_ext = 0.0f64;
    let mut after_ext = 0.0f64;
    for (start, end) in blackout_runs(probes, blackout_b_max) {
        let gap_before = probes[start].t - t_window_lo;
        if gap_before < INTRA_EVIDENCE_BEFORE_S {
            before_ext = before_ext.max(INTRA_EVIDENCE_BEFORE_S - gap_before);
        }
        let gap_after = t_window_hi - probes[end].t;
        if gap_after < INTRA_EVIDENCE_AFTER_S {
            after_ext = after_ext.max(INTRA_EVIDENCE_AFTER_S - gap_after);
        }
    }
    (before_ext, after_ext)
}

/// Merge `true` runs across gaps of up to `tol` consecutive `false` elements (inclusive indices).
pub fn tolerant_runs(flags: &[bool], tol: usize) -> Vec<(usize, usize)> {
    let mut runs = Vec::new();
    let mut start: Option<usize> = None;
    let mut gap = 0usize;
    let mut last_true: Option<usize> = None;
    for (i, &f) in flags.iter().enumerate() {
        if f {
            if start.is_none() {
                start = Some(i);
            }
            last_true = Some(i);
            gap = 0;
        } else if start.is_some() {
            gap += 1;
            if gap > tol {
                if let (Some(s), Some(lt)) = (start.take(), last_true) {
                    runs.push((s, lt));
                }
            }
        }
    }
    if let (Some(s), Some(lt)) = (start, last_true) {
        runs.push((s, lt));
    }
    runs
}

/// End snap: leading evidence run with midpoint constraint and Bug C hybrid dropout rescue.
pub fn snap_end(probes: &[GapProbe], lo: f64, hi: f64, tol: usize) -> Option<f64> {
    if probes.is_empty() {
        return None;
    }
    let mid = (lo + hi) / 2.0;
    let flags = evidence_flags(probes, FROZEN_MAX);
    let ev_runs = tolerant_runs(&flags, tol);
    if ev_runs.is_empty() || ev_runs[0].0 >= EDGE_PROBE_LIMIT {
        return None;
    }

    let mut candidate = probes[ev_runs[0].1].t;
    let rescue_threshold = lo - END_FAR_RESCUE_S;
    if candidate < rescue_threshold {
        let mut eligible: Option<f64> = None;
        for &(rs, re) in &ev_runs[1..] {
            let run_evidence = flags[rs..=re].iter().filter(|&&f| f).count();
            let run_end_t = probes[re].t;
            if run_evidence >= END_FAR_RESCUE_MIN_EVIDENCE
                && run_end_t < mid
                && run_end_t >= rescue_threshold
            {
                eligible = Some(run_end_t);
            }
        }
        if let Some(el) = eligible {
            candidate = el;
        }
    }

    if candidate < mid {
        Some(candidate)
    } else {
        None
    }
}

/// Start snap: P1 last boundary blackout in `(lo, hi]`, P2 first in `(hi, ext_hi]`, P3 trailing evidence.
pub fn snap_start(
    probes: &[GapProbe],
    lo: f64,
    hi: f64,
    ext_hi: Option<f64>,
    blackout_b_max: f64,
    frozen_max: f64,
    tol: usize,
) -> Option<f64> {
    if probes.is_empty() {
        return None;
    }
    let flags = evidence_flags(probes, frozen_max);
    let b_runs = boundary_blackout_runs(
        probes,
        blackout_b_max,
        frozen_max,
        BOUNDARY_BLACKOUT_MIN_PROBES,
        INTRA_MATCH_FLICKER_MAX_PROBES,
    );

    // Priority 1: last boundary blackout run end in `(lo, hi]`
    let mut last_in_range: Option<(usize, usize)> = None;
    for &brun in &b_runs {
        let t_end = probes[brun.1].t;
        if lo < t_end && t_end <= hi {
            last_in_range = Some(brun);
        }
    }
    if let Some(brun) = last_in_range {
        return Some(probes[brun.1].t);
    }

    // Priority 2: first boundary blackout run end in `(hi, ext_hi]`
    if let Some(eh) = ext_hi {
        for &brun in &b_runs {
            let t_end = probes[brun.1].t;
            if hi < t_end && t_end <= eh {
                return Some(t_end);
            }
        }
    }

    // Priority 3: trailing evidence run start with midpoint constraint
    let mid = (lo + hi) / 2.0;
    let ev_runs = tolerant_runs(&flags, tol);
    if let Some(&(rs, re)) = ev_runs.last() {
        if probes.len() - 1 - re < EDGE_PROBE_LIMIT {
            let candidate = probes[rs].t;
            if candidate > mid {
                return Some(candidate);
            }
        }
    }

    None
}

/// V3-b: refine `(prev_end, next_start)` using physical boundary snapping; revert on crossing.
pub fn snap_segment_edges(
    prev_end: f64,
    next_start: f64,
    gap_probes: &[GapProbe],
    blackout_b_max: f64,
    ext_hi: Option<f64>,
) -> (f64, f64) {
    if gap_probes.is_empty() {
        return (prev_end, next_start);
    }
    let new_end = snap_end(gap_probes, prev_end, next_start, SNAP_FLICKER_TOL).unwrap_or(prev_end);
    let new_start = snap_start(
        gap_probes,
        prev_end,
        next_start,
        ext_hi,
        blackout_b_max,
        FROZEN_MAX,
        SNAP_FLICKER_TOL,
    )
    .unwrap_or(next_start);

    if new_end >= new_start {
        return (prev_end, next_start);
    }
    (new_end, new_start)
}

/// Check whether a peek window contains a boundary blackout run (`>= PEEK_BLACKOUT_MIN_PROBES`).
pub fn has_peek_boundary_blackout(
    probes: &[GapProbe],
    blackout_b_max: f64,
    frozen_max: f64,
) -> bool {
    !boundary_blackout_runs(
        probes,
        blackout_b_max,
        frozen_max,
        PEEK_BLACKOUT_MIN_PROBES,
        INTRA_MATCH_FLICKER_MAX_PROBES,
    )
    .is_empty()
}

/// V3-a: adjudicate whether a gap between adjacent V2 segments is a false split (`Merge`) or `Boundary`.
pub fn adjudicate_gap(
    probes: &[GapProbe],
    merge_rate: f64,
    frozen_max: f64,
    frozen_run_min: usize,
    blackout_b_max: f64,
) -> GapDecision {
    let valid: Vec<&GapProbe> = probes
        .iter()
        .filter(|p| p.band_b.is_some() && p.band_mad.is_some())
        .collect();
    if valid.is_empty() {
        return GapDecision::Boundary;
    }

    // Priority 1: boundary blackout run on RAW probes (UNKNOWN splits runs).
    if !boundary_blackout_runs(
        probes,
        blackout_b_max,
        frozen_max,
        BOUNDARY_BLACKOUT_MIN_PROBES,
        INTRA_MATCH_FLICKER_MAX_PROBES,
    )
    .is_empty()
    {
        return GapDecision::Boundary;
    }

    // Priority 2: frozen run (`band_mad < frozen_max` for `frozen_run_min` consecutive valid probes).
    let mut run = 0usize;
    for p in &valid {
        if p.band_mad.is_some_and(|m| m < frozen_max) {
            run += 1;
            if run >= frozen_run_min {
                return GapDecision::Boundary;
            }
        } else {
            run = 0;
        }
    }

    // Priority 3: valid present rate >= merge_rate -> Merge.
    let present = valid.iter().filter(|p| p.present).count();
    if (present as f64) / (valid.len() as f64) >= merge_rate {
        GapDecision::Merge
    } else {
        GapDecision::Boundary
    }
}

// ---------------------------------------------------------------------------
// V0 / V1 / V3 / V4 probe I/O and pipeline orchestration (PR 3-3c2)
// ---------------------------------------------------------------------------

fn round2(value: f64) -> f64 {
    (value * 100.0).round_ties_even() / 100.0 + 0.0
}

/// V0: resolve a per-video scorebar anchor via sparse consensus (`VT_ANCHOR_*` constants).
///
/// Maps probe failures/errors to [`LocalizationSample::Unknown`] and filters hits below
/// [`VT_ANCHOR_MIN_CONF`] to [`LocalizationSample::Miss`].
pub fn resolve_vtuber_anchor_with<F>(
    duration_hint: f64,
    mut probe_rgb: F,
) -> Option<ScorebarLocalization>
where
    F: FnMut(f64) -> Result<Option<Vec<u8>>>,
{
    consensus_scorebar_localization(
        duration_hint,
        VT_ANCHOR_NUM_SAMPLES,
        VT_ANCHOR_MIN_HITS,
        |t| {
            let Ok(Some(raw)) = probe_rgb(t) else {
                return LocalizationSample::Unknown;
            };
            match localize_from_rgb_bytes(
                Some(&raw),
                SCOREBAR_V2_PROBE_HEIGHT,
                SCOREBAR_V2_PROBE_WIDTH,
            ) {
                Some(loc) if loc.confidence >= VT_ANCHOR_MIN_CONF => LocalizationSample::Hit(loc),
                _ => LocalizationSample::Miss,
            }
        },
    )
}

/// V0 production entry backed by a [`FrameSource`].
pub fn resolve_vtuber_anchor(
    source: &dyn FrameSource,
    duration_hint: f64,
) -> Option<ScorebarLocalization> {
    resolve_vtuber_anchor_with(duration_hint, |t| source.probe_rgb_hires(t))
}

/// Single V1 probe: decode frame pair at `t` and `t + TIMELINE_PAIR_DT`, compute band MAD + presence.
pub fn probe_pair_with(
    source: &dyn FrameSource,
    t: f64,
    anchor: &ScorebarLocalization,
) -> TimelineProbe {
    let Ok(Some(raw1)) = source.probe_rgb_hires(t) else {
        return TimelineProbe {
            t,
            present: false,
            band_mad: None,
        };
    };
    let Ok(Some(raw2)) = source.probe_rgb_hires(t + TIMELINE_PAIR_DT) else {
        return TimelineProbe {
            t,
            present: false,
            band_mad: None,
        };
    };
    let expected = SCOREBAR_V2_PROBE_HEIGHT * SCOREBAR_V2_PROBE_WIDTH * 3;
    if raw1.len() < expected || raw2.len() < expected {
        return TimelineProbe {
            t,
            present: false,
            band_mad: None,
        };
    }
    let (band_mad, _) = band_frame_stats(
        &raw1,
        &raw2,
        SCOREBAR_V2_PROBE_HEIGHT,
        SCOREBAR_V2_PROBE_WIDTH,
        anchor,
    );
    let present = localize_from_rgb_bytes_at_anchor(
        Some(&raw1),
        anchor,
        SCOREBAR_V2_PROBE_HEIGHT,
        SCOREBAR_V2_PROBE_WIDTH,
    )
    .is_some();
    TimelineProbe {
        t,
        present,
        band_mad: Some(band_mad),
    }
}

/// Build the V1 timeline timestamp schedule `[0, 10, 20, ...]` (always at least 1 probe at `0.0`).
pub fn timeline_timestamps(duration_hint: f64) -> Vec<f64> {
    let count = if duration_hint.is_finite() && duration_hint > 0.0 {
        ((duration_hint / TIMELINE_STRIDE) as usize).max(1)
    } else {
        1
    };
    (0..count)
        .map(|i| round2(i as f64 * TIMELINE_STRIDE))
        .collect()
}

/// V1: parallel timeline scan with per-probe error isolation and ordered progress callbacks.
pub fn scan_timeline_with<F>(
    duration_hint: f64,
    workers: Option<usize>,
    mut progress_callback: Option<&mut dyn FnMut(usize, usize, usize)>,
    probe_fn: F,
) -> Vec<TimelineProbe>
where
    F: Fn(f64) -> Result<TimelineProbe> + Sync,
{
    let ts = timeline_timestamps(duration_hint);
    let total = ts.len();
    let worker_count = resolve_workers(workers).max(1).min(total);
    let next_idx = Arc::new(Mutex::new(0usize));
    let slots: Arc<Mutex<Vec<Option<TimelineProbe>>>> =
        Arc::new(Mutex::new((0..total).map(|_| None).collect()));

    thread::scope(|scope| {
        for _ in 0..worker_count {
            let next_c = Arc::clone(&next_idx);
            let slots_c = Arc::clone(&slots);
            let ts_ref = &ts;
            let fn_ref = &probe_fn;
            scope.spawn(move || loop {
                let idx = {
                    let mut guard = next_c.lock().unwrap_or_else(PoisonError::into_inner);
                    if *guard >= ts_ref.len() {
                        break;
                    }
                    let cur = *guard;
                    *guard += 1;
                    cur
                };
                let t = ts_ref[idx];
                let probe = match fn_ref(t) {
                    Ok(p) => p,
                    Err(_) => TimelineProbe {
                        t,
                        present: false,
                        band_mad: None,
                    },
                };
                slots_c.lock().unwrap_or_else(PoisonError::into_inner)[idx] = Some(probe);
            });
        }
    });

    let drained = Arc::try_unwrap(slots)
        .expect("unique slots")
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner);
    let mut results = Vec::with_capacity(total);
    for (i, slot) in drained.into_iter().enumerate() {
        results.push(slot.expect("completed timeline slot"));
        if let Some(cb) = progress_callback.as_deref_mut() {
            cb(i + 1, total, 0);
        }
    }
    results
}

/// V1 production entry backed by a [`FrameSource`].
pub fn scan_timeline(
    source: &dyn FrameSource,
    duration_hint: f64,
    anchor: &ScorebarLocalization,
    workers: Option<usize>,
    progress_callback: Option<&mut dyn FnMut(usize, usize, usize)>,
) -> Vec<TimelineProbe> {
    scan_timeline_with(duration_hint, workers, progress_callback, |t| {
        Ok(probe_pair_with(source, t, anchor))
    })
}

/// Single V3 dense gap probe: decode pair at `t` and `t + TIMELINE_PAIR_DT`, compute MAD/brightness/presence.
pub fn probe_gap_one_with(
    source: &dyn FrameSource,
    t: f64,
    anchor: &ScorebarLocalization,
) -> GapProbe {
    let Ok(Some(raw1)) = source.probe_rgb_hires(t) else {
        return GapProbe {
            t,
            present: false,
            band_mad: None,
            band_b: None,
        };
    };
    let Ok(Some(raw2)) = source.probe_rgb_hires(t + TIMELINE_PAIR_DT) else {
        return GapProbe {
            t,
            present: false,
            band_mad: None,
            band_b: None,
        };
    };
    let expected = SCOREBAR_V2_PROBE_HEIGHT * SCOREBAR_V2_PROBE_WIDTH * 3;
    if raw1.len() < expected || raw2.len() < expected {
        return GapProbe {
            t,
            present: false,
            band_mad: None,
            band_b: None,
        };
    }
    let (band_mad, band_b) = band_frame_stats(
        &raw1,
        &raw2,
        SCOREBAR_V2_PROBE_HEIGHT,
        SCOREBAR_V2_PROBE_WIDTH,
        anchor,
    );
    let present = localize_from_rgb_bytes_at_anchor(
        Some(&raw1),
        anchor,
        SCOREBAR_V2_PROBE_HEIGHT,
        SCOREBAR_V2_PROBE_WIDTH,
    )
    .is_some();
    GapProbe {
        t,
        present,
        band_mad: Some(band_mad),
        band_b: Some(band_b),
    }
}

/// Dense V3 probe over `[t0, t1)` at `stride` spacing with per-probe error isolation.
pub fn probe_gap_with<F>(
    t0: f64,
    t1: f64,
    stride: f64,
    workers: Option<usize>,
    probe_fn: F,
) -> Vec<GapProbe>
where
    F: Fn(f64) -> Result<GapProbe> + Sync,
{
    if !t0.is_finite() || !t1.is_finite() || !stride.is_finite() || stride <= 0.0 || t1 <= t0 {
        return Vec::new();
    }
    let count = ((t1 - t0) / stride) as usize;
    if count == 0 {
        return Vec::new();
    }
    let ts: Vec<f64> = (0..count)
        .map(|i| round2(t0 + i as f64 * stride))
        .collect();
    let worker_count = resolve_workers(workers).max(1).min(ts.len());
    let next_idx = Arc::new(Mutex::new(0usize));
    let slots: Arc<Mutex<Vec<Option<GapProbe>>>> =
        Arc::new(Mutex::new((0..ts.len()).map(|_| None).collect()));

    thread::scope(|scope| {
        for _ in 0..worker_count {
            let next_c = Arc::clone(&next_idx);
            let slots_c = Arc::clone(&slots);
            let ts_ref = &ts;
            let fn_ref = &probe_fn;
            scope.spawn(move || loop {
                let idx = {
                    let mut guard = next_c.lock().unwrap_or_else(PoisonError::into_inner);
                    if *guard >= ts_ref.len() {
                        break;
                    }
                    let cur = *guard;
                    *guard += 1;
                    cur
                };
                let t = ts_ref[idx];
                let probe = match fn_ref(t) {
                    Ok(p) => p,
                    Err(_) => GapProbe {
                        t,
                        present: false,
                        band_mad: None,
                        band_b: None,
                    },
                };
                slots_c.lock().unwrap_or_else(PoisonError::into_inner)[idx] = Some(probe);
            });
        }
    });

    Arc::try_unwrap(slots)
        .expect("unique gap slots")
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner)
        .into_iter()
        .map(|s| s.expect("completed gap slot"))
        .collect()
}

/// V3 production gap probe backed by a [`FrameSource`].
pub fn probe_gap(
    source: &dyn FrameSource,
    anchor: &ScorebarLocalization,
    t0: f64,
    t1: f64,
    stride: f64,
    workers: Option<usize>,
) -> Vec<GapProbe> {
    probe_gap_with(t0, t1, stride, workers, |t| {
        Ok(probe_gap_one_with(source, t, anchor))
    })
}

fn maybe_extend_snap_window<F>(
    mut probes: Vec<GapProbe>,
    fallback_t0: f64,
    fallback_t1: f64,
    probe_gap_fn: &mut F,
) -> Vec<GapProbe>
where
    F: FnMut(f64, f64) -> Result<Vec<GapProbe>>,
{
    let (before_ext, after_ext) = snap_window_needs_extension(&probes, BLACKOUT_B_MAX);
    if before_ext <= 0.0 && after_ext <= 0.0 {
        return probes;
    }
    let snap_t0 = probes.first().map_or(fallback_t0, |p| p.t);
    let snap_t1 = probes.last().map_or(fallback_t1, |p| p.t + GAP_STRIDE);
    let new_t0 = (snap_t0 - before_ext.min(SNAP_WINDOW_EXTEND_MAX_S)).max(0.0);
    let new_t1 = snap_t1 + after_ext.min(SNAP_WINDOW_EXTEND_MAX_S);
    if new_t0 < snap_t0 || new_t1 > snap_t1 {
        if let Ok(extended) = probe_gap_fn(new_t0, new_t1) {
            probes = extended;
        }
    }
    probes
}

/// Snap the first segment's start and the last segment's end with crossing guards and error isolation.
pub fn snap_outer_edges_with<F>(
    segments: &[MatchBoundary],
    probe_gap_fn: &mut F,
) -> Vec<MatchBoundary>
where
    F: FnMut(f64, f64) -> Result<Vec<GapProbe>>,
{
    if segments.is_empty() {
        return Vec::new();
    }
    let mut result = segments.to_vec();

    // First segment start snap
    let first_start = result[0].start;
    let first_end = result[0].end;
    let t0 = (first_start - EDGE_EXT_S).max(0.0);
    let t1 = first_start + LONG_GAP_EDGE_WINDOW_S;
    if let Ok(probes) = probe_gap_fn(t0, t1) {
        if !probes.is_empty() {
            let probes = maybe_extend_snap_window(probes, t0, t1, probe_gap_fn);
            if let Some(new_start) = snap_start(
                &probes,
                t0,
                first_start,
                Some(t1),
                BLACKOUT_B_MAX,
                FROZEN_MAX,
                SNAP_FLICKER_TOL,
            ) {
                if new_start < first_end {
                    result[0].start = new_start;
                }
            }
        }
    }

    // Last segment end snap
    let last_idx = result.len() - 1;
    let last_start = result[last_idx].start;
    let last_end = result[last_idx].end;
    let t0 = (last_end - EDGE_EXT_END_S).max(0.0);
    let t1 = last_end + EDGE_EXT_S;
    if let Ok(probes) = probe_gap_fn(t0, t1) {
        if !probes.is_empty() {
            if let Some(new_end) = snap_end(&probes, last_end, t1, SNAP_FLICKER_TOL) {
                if new_end > last_start {
                    result[last_idx].end = new_end;
                }
            }
        }
    }

    result
}

/// V3 two-pass refinement: Pass 1 coarse merge adjudication (+ peek override), Pass 2 boundary snapping.
pub fn refine_segments_with<F>(
    segments: &[MatchBoundary],
    mut stats: Option<&mut DetectionStats>,
    probe_gap_fn: &mut F,
) -> Vec<MatchBoundary>
where
    F: FnMut(f64, f64) -> Result<Vec<GapProbe>>,
{
    if segments.is_empty() {
        return Vec::new();
    }

    // Pass 1: merge adjudication on coarse edges
    let mut merged: Vec<MatchBoundary> = vec![segments[0].clone()];
    let mut gap_probes_cache: BTreeMap<usize, Vec<GapProbe>> = BTreeMap::new();

    for nxt in &segments[1..] {
        let orig_prev_end = merged.last().expect("non-empty").end;
        let orig_next_start = nxt.start;
        let gap = orig_next_start - orig_prev_end;
        if gap <= MERGE_GAP_MAX {
            let adj_outcome = (|| -> Result<bool> {
                let adj_probes = probe_gap_fn(orig_prev_end, orig_next_start)?;
                if let Some(st) = stats.as_deref_mut() {
                    *st.vtuber_gaps_tested.get_or_insert(0) += 1;
                }
                if adjudicate_gap(
                    &adj_probes,
                    MERGE_RATE,
                    FROZEN_MAX,
                    FROZEN_RUN_MIN_PROBES,
                    BLACKOUT_B_MAX,
                ) == GapDecision::Merge
                {
                    let peek_probes =
                        probe_gap_fn(orig_next_start, orig_next_start + EDGE_EXT_S)?;
                    if has_peek_boundary_blackout(&peek_probes, BLACKOUT_B_MAX, FROZEN_MAX) {
                        if let Some(st) = stats.as_deref_mut() {
                            *st.vtuber_merge_overridden.get_or_insert(0) += 1;
                        }
                    } else {
                        if let Some(st) = stats.as_deref_mut() {
                            *st.vtuber_gaps_merged.get_or_insert(0) += 1;
                        }
                        merged.last_mut().expect("non-empty").end = nxt.end;
                        return Ok(true);
                    }
                }
                let t0_ext = (orig_prev_end - EDGE_EXT_END_S).max(0.0);
                let t1_ext = orig_next_start + EDGE_EXT_S;
                let snap_probes = probe_gap_fn(t0_ext, t1_ext)?;
                gap_probes_cache.insert(merged.len() - 1, snap_probes);
                Ok(false)
            })();
            if matches!(adj_outcome, Ok(true)) {
                continue;
            }
        }
        merged.push(nxt.clone());
    }

    if merged.len() < 2 {
        return snap_outer_edges_with(&merged, probe_gap_fn);
    }

    // Pass 2: boundary snapping on confirmed boundaries
    let mut result: Vec<MatchBoundary> = vec![merged[0].clone()];
    for (i, nxt) in merged[1..].iter().enumerate() {
        let prev_start = result.last().expect("non-empty").start;
        let prev_end_orig = result.last().expect("non-empty").end;
        let next_start_orig = nxt.start;
        let gap = next_start_orig - prev_end_orig;

        let snapped = if gap <= MERGE_GAP_MAX {
            let t0_ext = (prev_end_orig - EDGE_EXT_END_S).max(0.0);
            let t1_ext = next_start_orig + EDGE_EXT_S;
            let probes_res = match gap_probes_cache.remove(&i) {
                Some(cached) => Ok(cached),
                None => probe_gap_fn(t0_ext, t1_ext),
            };
            probes_res.map(|probes| {
                let probes = maybe_extend_snap_window(probes, t0_ext, t1_ext, probe_gap_fn);
                snap_segment_edges(
                    prev_end_orig,
                    next_start_orig,
                    &probes,
                    BLACKOUT_B_MAX,
                    Some(next_start_orig + EDGE_EXT_S),
                )
            })
        } else {
            let head_t0 = (prev_end_orig - EDGE_EXT_END_S).max(0.0);
            let head_t1 = prev_end_orig + LONG_GAP_EDGE_WINDOW_S;
            let tail_t0 = next_start_orig - LONG_GAP_START_BACK_S;
            let tail_t1 = next_start_orig + EDGE_EXT_S;
            (|| -> Result<(f64, f64)> {
                let head = probe_gap_fn(head_t0, head_t1)?;
                let tail = probe_gap_fn(tail_t0, tail_t1)?;
                let new_end =
                    snap_end(&head, prev_end_orig, head_t1, SNAP_FLICKER_TOL).unwrap_or(prev_end_orig);
                let tail = maybe_extend_snap_window(tail, tail_t0, tail_t1, probe_gap_fn);
                let new_start = snap_start(
                    &tail,
                    tail_t0,
                    next_start_orig,
                    Some(tail_t1),
                    BLACKOUT_B_MAX,
                    FROZEN_MAX,
                    SNAP_FLICKER_TOL,
                )
                .unwrap_or(next_start_orig);
                Ok((new_end, new_start))
            })()
        };

        let Ok((mut new_end, mut new_start)) = snapped else {
            result.push(nxt.clone());
            continue;
        };

        if new_end <= prev_start {
            new_end = prev_end_orig;
        }
        if new_start >= nxt.end {
            new_start = next_start_orig;
        }
        result.last_mut().expect("non-empty").end = new_end;
        let mut follower = nxt.clone();
        follower.start = new_start;
        result.push(follower);
    }

    snap_outer_edges_with(&result, probe_gap_fn)
}

/// V3 production entry backed by a [`FrameSource`].
pub fn refine_segments(
    source: &dyn FrameSource,
    anchor: &ScorebarLocalization,
    segments: &[MatchBoundary],
    workers: Option<usize>,
    stats: Option<&mut DetectionStats>,
) -> Vec<MatchBoundary> {
    let mut probe_fn =
        |t0: f64, t1: f64| -> Result<Vec<GapProbe>> { Ok(probe_gap(source, anchor, t0, t1, GAP_STRIDE, workers)) };
    refine_segments_with(segments, stats, &mut probe_fn)
}

/// Clear all 5 pre-V4 `vtuber_*` stats fields when V4 drops all segments and falls back to `None`.
pub fn clear_pre_v4_stats(stats: &mut DetectionStats) {
    stats.vtuber_timeline_probes = None;
    stats.vtuber_anchor_confidence = None;
    stats.vtuber_gaps_tested = None;
    stats.vtuber_gaps_merged = None;
    stats.vtuber_merge_overridden = None;
}

/// V4 segment validator hook signature (matches `detector._validate_match_segments(..., on_all_drop="empty")`).
pub type VtuberSegmentValidator<'a> = dyn Fn(
        &[MatchBoundary],
        &ScorebarLocalization,
        Option<usize>,
        &mut DetectionStats,
        f64,
    ) -> Vec<MatchBoundary>
    + 'a;

/// V1 timeline scan hook signature.
pub type TimelineScanFn<'a> = dyn Fn(
        f64,
        &ScorebarLocalization,
        Option<usize>,
        Option<&mut dyn FnMut(usize, usize, usize)>,
    ) -> Vec<TimelineProbe>
    + 'a;

/// V3 gap probe hook signature.
pub type GapProbeFn<'a> =
    dyn Fn(&ScorebarLocalization, f64, f64, Option<usize>) -> Result<Vec<GapProbe>> + 'a;

/// Injectable dependencies for [`detect_matches_timeline_with`].
pub struct VtuberTimelineDeps<'a> {
    pub resolve_anchor: &'a dyn Fn(f64) -> Option<ScorebarLocalization>,
    pub scan_timeline: &'a TimelineScanFn<'a>,
    pub probe_gap: &'a GapProbeFn<'a>,
    pub validate_segments: &'a VtuberSegmentValidator<'a>,
}

/// Parameters for [`detect_matches_timeline_with`] / [`detect_matches_timeline`].
#[derive(Debug, Clone, Copy)]
pub struct DetectTimelineOptions {
    pub duration_hint: f64,
    pub min_match_duration: f64,
    pub workers: Option<usize>,
}

/// V0 -> V1 -> V2 -> V3 -> V4 orchestration with injectable stages; returns `None` to trigger legacy fallback.
pub fn detect_matches_timeline_with(
    options: &DetectTimelineOptions,
    progress_callback: Option<&mut dyn FnMut(usize, usize, usize)>,
    mut stats: Option<&mut DetectionStats>,
    deps: &VtuberTimelineDeps<'_>,
) -> Option<(Vec<MatchBoundary>, RegionTimeline)> {
    let anchor = (deps.resolve_anchor)(options.duration_hint)?;
    let probes = (deps.scan_timeline)(
        options.duration_hint,
        &anchor,
        options.workers,
        progress_callback,
    );
    let unknown = probes.iter().filter(|p| p.band_mad.is_none()).count();
    if !probes.is_empty() && (unknown as f64) / (probes.len() as f64) > UNKNOWN_ABORT_RATIO {
        return None;
    }

    let boundaries = segment_timeline(
        &probes,
        options.min_match_duration,
        TIMELINE_MAD_MIN,
        TIMELINE_WINDOW,
        TIMELINE_QUORUM,
    );
    if boundaries.is_empty() {
        return None;
    }

    if let Some(st) = stats.as_deref_mut() {
        st.vtuber_timeline_probes = Some(probes.len());
        st.vtuber_anchor_confidence = Some(anchor.confidence);
    }

    let mut gap_fn = |t0: f64, t1: f64| (deps.probe_gap)(&anchor, t0, t1, options.workers);
    let refined = refine_segments_with(&boundaries, stats.as_deref_mut(), &mut gap_fn);

    let mut local_stats = DetectionStats::default();
    let validated = (deps.validate_segments)(
        &refined,
        &anchor,
        options.workers,
        &mut local_stats,
        options.duration_hint,
    );
    if validated.is_empty() {
        if let Some(st) = stats.as_deref_mut() {
            clear_pre_v4_stats(st);
        }
        return None;
    }

    let low_conf_count = validated
        .iter()
        .filter(|b| b.end - b.start > LOW_CONFIDENCE_SEGMENT_S)
        .count();
    if let Some(st) = stats {
        st.vtuber_v4_dropped = Some(local_stats.masked_segments_dropped.unwrap_or(0));
        st.vtuber_low_confidence_segments = Some(low_conf_count);
    }

    let region = RegionTimeline {
        coarse: band_region_from_localization(
            &anchor,
            SCOREBAR_V2_PROBE_WIDTH,
            SCOREBAR_V2_PROBE_HEIGHT,
        ),
        segments: Vec::new(),
        fallback_reason: None,
    };
    Some((validated, region))
}

/// V0-V4 entry backed by an explicit [`FrameSource`] and an injected V4 validator.
pub fn detect_matches_timeline_with_source(
    source: &dyn FrameSource,
    options: &DetectTimelineOptions,
    progress_callback: Option<&mut dyn FnMut(usize, usize, usize)>,
    stats: Option<&mut DetectionStats>,
    validate_segments: &VtuberSegmentValidator<'_>,
) -> Option<(Vec<MatchBoundary>, RegionTimeline)> {
    let resolve_anchor = |dur: f64| resolve_vtuber_anchor(source, dur);
    let scan = |dur: f64,
                anchor: &ScorebarLocalization,
                workers: Option<usize>,
                cb: Option<&mut dyn FnMut(usize, usize, usize)>| {
        scan_timeline(source, dur, anchor, workers, cb)
    };
    let gap = |anchor: &ScorebarLocalization, t0: f64, t1: f64, workers: Option<usize>| {
        Ok(probe_gap(source, anchor, t0, t1, GAP_STRIDE, workers))
    };
    let deps = VtuberTimelineDeps {
        resolve_anchor: &resolve_anchor,
        scan_timeline: &scan,
        probe_gap: &gap,
        validate_segments,
    };
    detect_matches_timeline_with(options, progress_callback, stats, &deps)
}

/// Production V0-V4 entry backed by [`FfmpegFrameSource`] and an injected V4 validator.
pub fn detect_matches_timeline(
    video_path: &Path,
    options: &DetectTimelineOptions,
    progress_callback: Option<&mut dyn FnMut(usize, usize, usize)>,
    stats: Option<&mut DetectionStats>,
    validate_segments: &VtuberSegmentValidator<'_>,
) -> Option<(Vec<MatchBoundary>, RegionTimeline)> {
    let source = FfmpegFrameSource::new(video_path.to_path_buf());
    detect_matches_timeline_with_source(&source, options, progress_callback, stats, validate_segments)
}
