//! VTuber presence x motion timeline detection (V0-V4, port of `allaganeye/video/vtuber_timeline.py`).
//!
//! `PR 3-3c1` implements the pure V2-V3 algorithms (segmentation, blackout/evidence run analysis,
//! in-match flicker guard, window extension check, boundary snapping, and gap adjudication).
//! `PR 3-3c2` adds V0/V1/V3/V4 probe I/O and pipeline orchestration.

use serde::{Deserialize, Serialize};

use crate::video::capture_region::ScorebarLocalization;
use crate::video::detector_alg::MatchBoundary;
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
