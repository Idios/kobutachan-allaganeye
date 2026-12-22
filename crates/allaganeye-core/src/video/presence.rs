//! Presence-based match detection and offline validation harness
//! (port of `allaganeye/video/presence.py` and `tests/presence_harness.py`).

use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{AllaganEyeError, ErrorKind, Result};
use crate::export::paths::os_path;
use crate::video::capture_region::localize_from_rgb_bytes;
use crate::video::frame_source::{FfmpegFrameSource, FrameSource};
use crate::video::probe_state::{PresenceSample, PresenceState};
use crate::video::scorebar_eval::{SCOREBAR_V2_PROBE_HEIGHT, SCOREBAR_V2_PROBE_WIDTH};

/// A detected FL match segment in seconds (presence-based).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PresenceMatch {
    pub start: f64,
    pub end: f64,
}

/// Outcome of [`scan_presence_with`] including any partial-UNKNOWN warning message.
#[derive(Debug, Clone, PartialEq)]
pub struct ScanPresenceOutput {
    pub samples: Vec<PresenceSample>,
    pub warning: Option<String>,
}

/// Collapse sorted `samples` into debounced match segments (`#824`).
///
/// Absent gaps `< t_gap` are absorbed; runs `< t_min_match` are dropped;
/// `Unknown` breaks a present run identically to `Absent`.
pub fn segment_presence(
    samples: &[PresenceSample],
    t_gap: f64,
    t_min_match: f64,
) -> Vec<PresenceMatch> {
    let mut runs: Vec<(f64, f64)> = Vec::new();
    let mut current: Option<(f64, f64)> = None;
    for s in samples {
        if s.state == PresenceState::Present {
            current = match current {
                None => Some((s.time, s.time)),
                Some((start, _)) => Some((start, s.time)),
            };
        } else if let Some(run) = current.take() {
            runs.push(run);
        }
    }
    if let Some(run) = current {
        runs.push(run);
    }

    let mut merged: Vec<(f64, f64)> = Vec::new();
    for run in runs {
        if let Some(last) = merged.last_mut() {
            if run.0 - last.1 < t_gap {
                last.1 = run.1;
                continue;
            }
        }
        merged.push(run);
    }

    merged
        .into_iter()
        .filter(|&(start, end)| end - start >= t_min_match)
        .map(|(start, end)| PresenceMatch { start, end })
        .collect()
}

/// Binary-search the present <-> absent transition between `t_true` and `t_false` within `tol`.
pub fn refine_boundary<F>(t_true: f64, t_false: f64, tol: f64, mut present_at: F) -> f64
where
    F: FnMut(f64) -> bool,
{
    let mut lo_true = t_true;
    let mut hi_false = t_false;
    if !tol.is_finite() || tol <= 0.0 {
        return (lo_true + hi_false) / 2.0;
    }
    while (lo_true - hi_false).abs() > tol {
        let mid = (lo_true + hi_false) / 2.0;
        if present_at(mid) {
            lo_true = mid;
        } else {
            hi_false = mid;
        }
    }
    (lo_true + hi_false) / 2.0
}

fn round6(value: f64) -> f64 {
    format!("{value:.6}").parse::<f64>().unwrap_or(value) + 0.0
}

/// Half-open `[0, duration)` timestamp grid at `stride` spacing (excluding exact EOF).
pub fn grid_timestamps(duration: f64, stride: f64) -> Result<Vec<f64>> {
    if !stride.is_finite() || stride <= 0.0 {
        return Err(AllaganEyeError::config_validation("stride must be > 0"));
    }
    if !duration.is_finite() || duration <= 0.0 {
        return Ok(Vec::new());
    }
    let mut times = Vec::new();
    let mut i = 0usize;
    loop {
        let t = round6(i as f64 * stride);
        if i > 0 && t >= duration - 1e-6 {
            break;
        }
        times.push(t);
        i += 1;
    }
    Ok(times)
}

/// Raising per-probe sampler: returns `Err(VideoProcessing)` on probe error, `Unknown` on `None`.
pub fn probe_present_sample_raising(source: &dyn FrameSource, timestamp: f64) -> Result<PresenceSample> {
    let raw = source.probe_rgb_hires(timestamp)?;
    let Some(bytes) = raw else {
        return Ok(PresenceSample { time: timestamp, state: PresenceState::Unknown, confidence: 0.0 });
    };
    match localize_from_rgb_bytes(Some(&bytes), SCOREBAR_V2_PROBE_HEIGHT, SCOREBAR_V2_PROBE_WIDTH) {
        None => Ok(PresenceSample { time: timestamp, state: PresenceState::Absent, confidence: 0.0 }),
        Some(loc) => Ok(PresenceSample { time: timestamp, state: PresenceState::Present, confidence: loc.confidence }),
    }
}

/// No-leak tri-state presence probe (`#824`): maps decode failures and `VideoProcessing` errors to `Unknown`.
pub fn localize_present_at_with(source: &dyn FrameSource, timestamp: f64) -> PresenceSample {
    match probe_present_sample_raising(source, timestamp) {
        Ok(sample) => sample,
        Err(_) => PresenceSample { time: timestamp, state: PresenceState::Unknown, confidence: 0.0 },
    }
}

/// Production no-leak presence probe backed by [`FfmpegFrameSource`].
pub fn localize_present_at(video_path: &Path, timestamp: f64) -> PresenceSample {
    let source = FfmpegFrameSource::new(video_path.to_path_buf());
    localize_present_at_with(&source, timestamp)
}

/// Parallel presence grid scan with per-probe isolation and all-UNKNOWN fail-loud (`#824`).
pub fn scan_presence_with<F>(
    duration: f64,
    stride: f64,
    workers: usize,
    times_override: Option<&[f64]>,
    sample_fn: F,
) -> Result<ScanPresenceOutput>
where
    F: Fn(f64) -> Result<PresenceSample> + Sync,
{
    let times: Vec<f64> = match times_override {
        Some(ts) => ts.to_vec(),
        None => grid_timestamps(duration, stride)?,
    };
    if times.is_empty() {
        return Ok(ScanPresenceOutput {
            samples: Vec::new(),
            warning: None,
        });
    }
    let worker_count = workers.max(1).min(times.len());
    let next_idx = Arc::new(Mutex::new(0usize));
    let slots: Arc<Mutex<Vec<Option<Result<PresenceSample>>>>> =
        Arc::new(Mutex::new((0..times.len()).map(|_| None).collect()));

    thread::scope(|scope| {
        for _ in 0..worker_count {
            let next_c = Arc::clone(&next_idx);
            let slots_c = Arc::clone(&slots);
            let times_ref = &times;
            let fn_ref = &sample_fn;
            scope.spawn(move || loop {
                let idx = {
                    let mut guard = next_c.lock().expect("idx lock");
                    if *guard >= times_ref.len() {
                        break;
                    }
                    let cur = *guard;
                    *guard += 1;
                    cur
                };
                let res = fn_ref(times_ref[idx]);
                slots_c.lock().expect("slots lock")[idx] = Some(res);
            });
        }
    });

    let mut samples = Vec::with_capacity(times.len());
    let mut first_err: Option<AllaganEyeError> = None;
    let mut unknown_times = Vec::new();
    let drained = Arc::try_unwrap(slots).expect("unique").into_inner().expect("slots");
    for (idx, slot) in drained.into_iter().enumerate() {
        let t = times[idx];
        match slot.expect("completed slot") {
            Ok(s) => {
                if s.state == PresenceState::Unknown {
                    unknown_times.push(t);
                }
                samples.push(s);
            }
            Err(err) if err.kind() == ErrorKind::VideoProcessing => {
                if first_err.is_none() {
                    first_err = Some(err);
                }
                unknown_times.push(t);
                samples.push(PresenceSample { time: t, state: PresenceState::Unknown, confidence: 0.0 });
            }
            Err(err) => return Err(err),
        }
    }

    if !unknown_times.is_empty() {
        if unknown_times.len() == times.len() {
            let cause = first_err
                .as_ref()
                .map(|e| e.message().to_string())
                .unwrap_or_else(|| "decode returned no frame".to_string());
            return Err(AllaganEyeError::video_processing(format!(
                "all {} presence probes UNKNOWN (systemic probe failure): {cause}",
                times.len()
            )));
        }
        let min_u = unknown_times.iter().copied().fold(f64::INFINITY, f64::min);
        let max_u = unknown_times.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let warning = format!(
            "{}/{} presence probes UNKNOWN (probe failure); treated as non-present in segmentation (time range {min_u:.1}-{max_u:.1}s)",
            unknown_times.len(),
            times.len()
        );
        return Ok(ScanPresenceOutput {
            samples,
            warning: Some(warning),
        });
    }

    Ok(ScanPresenceOutput {
        samples,
        warning: None,
    })
}

/// Top-level presence detector: scan -> segment -> refine boundaries (`#824`).
#[allow(clippy::too_many_arguments)]
pub fn detect_matches_by_presence_with<S, R>(
    duration: f64,
    stride: f64,
    t_gap: f64,
    t_min_match: f64,
    tol: f64,
    workers: usize,
    scan_fn: S,
    mut refine_fn: R,
) -> Result<(Vec<PresenceMatch>, Vec<String>)>
where
    S: Fn(f64) -> Result<PresenceSample> + Sync,
    R: FnMut(f64) -> PresenceSample,
{
    let scan_out = scan_presence_with(duration, stride, workers, None, scan_fn)?;
    let mut warnings = Vec::new();
    if let Some(w) = scan_out.warning {
        warnings.push(w);
    }
    let coarse = segment_presence(&scan_out.samples, t_gap, t_min_match);
    let mut refined = Vec::with_capacity(coarse.len());
    for m in coarse {
        let mut present_at = |t: f64| {
            let s = refine_fn(t);
            if s.state == PresenceState::Unknown {
                warnings.push(format!(
                    "presence probe UNKNOWN during boundary refine at t={t:.3}s; treating as absent"
                ));
                false
            } else {
                s.state == PresenceState::Present
            }
        };
        let start = if m.start - stride < 0.0 {
            0.0
        } else {
            refine_boundary(m.start, m.start - stride, tol, &mut present_at)
        };
        let end = if m.end + stride >= duration {
            duration
        } else {
            refine_boundary(m.end, m.end + stride, tol, &mut present_at)
        };
        refined.push(PresenceMatch { start, end });
    }
    Ok((refined, warnings))
}

/// Production top-level presence detector backed by [`FfmpegFrameSource`].
pub fn detect_matches_by_presence(
    video_path: &Path,
    duration: f64,
    stride: f64,
    t_gap: f64,
    t_min_match: f64,
    tol: f64,
    workers: usize,
) -> Result<Vec<PresenceMatch>> {
    let source = FfmpegFrameSource::new(video_path.to_path_buf());
    let (matches, _) = detect_matches_by_presence_with(
        duration,
        stride,
        t_gap,
        t_min_match,
        tol,
        workers,
        |t| probe_present_sample_raising(&source, t),
        |t| localize_present_at_with(&source, t),
    )?;
    Ok(matches)
}

// ---------------------------------------------------------------------------
// Offline validation harness types (port of `tests/presence_harness.py`)
// ---------------------------------------------------------------------------

/// Default and overridable parameters for the presence validation harness.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PresenceHarnessOptions {
    pub stride: f64,
    pub t_gap: f64,
    pub t_min_match: f64,
    pub tol: f64,
    pub workers: usize,
}

impl Default for PresenceHarnessOptions {
    fn default() -> Self {
        Self {
            stride: 4.0,
            t_gap: 30.0,
            t_min_match: 120.0,
            tol: 1.0,
            workers: 8,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GroundTruthMatch {
    pub start: f64,
    pub end: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GroundTruth {
    pub source_file: String,
    pub tolerance_sec: f64,
    pub matches: Vec<GroundTruthMatch>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ComparisonResult {
    pub matched: usize,
    pub missed: usize,
    pub spurious: usize,
    pub boundary_errors: Vec<f64>,
}

impl ComparisonResult {
    pub fn max_boundary_error(&self) -> f64 {
        self.boundary_errors
            .iter()
            .copied()
            .fold(0.0f64, f64::max)
    }
}

/// Load a ground-truth JSON file (`source_file`, `tolerance_sec`, `matches[].{start_time,end_time}`).
pub fn load_ground_truth(path: &Path) -> Result<GroundTruth> {
    let raw = fs::read_to_string(os_path(path)).map_err(|e| {
        AllaganEyeError::input_file(format!("cannot read ground truth {}: {e}", path.display()))
    })?;
    let val: Value = serde_json::from_str(&raw).map_err(|e| {
        AllaganEyeError::input_file(format!("invalid ground truth JSON {}: {e}", path.display()))
    })?;
    let source_file = val
        .get("source_file")
        .and_then(Value::as_str)
        .ok_or_else(|| AllaganEyeError::input_file("ground truth missing source_file"))?
        .to_string();
    let tolerance_sec = val
        .get("tolerance_sec")
        .and_then(Value::as_f64)
        .ok_or_else(|| AllaganEyeError::input_file("ground truth missing tolerance_sec"))?;
    let arr = val
        .get("matches")
        .and_then(Value::as_array)
        .ok_or_else(|| AllaganEyeError::input_file("ground truth missing matches"))?;
    let mut matches = Vec::with_capacity(arr.len());
    for item in arr {
        let start = item
            .get("start_time")
            .and_then(Value::as_f64)
            .ok_or_else(|| AllaganEyeError::input_file("ground truth match missing start_time"))?;
        let end = item
            .get("end_time")
            .and_then(Value::as_f64)
            .ok_or_else(|| AllaganEyeError::input_file("ground truth match missing end_time"))?;
        matches.push(GroundTruthMatch { start, end });
    }
    Ok(GroundTruth {
        source_file,
        tolerance_sec,
        matches,
    })
}

/// Greedy-match detected segments to ground truth within `tolerance` seconds.
pub fn compare_segments(
    detected: &[PresenceMatch],
    gt: &[GroundTruthMatch],
    tolerance: f64,
) -> ComparisonResult {
    let mut used = HashSet::new();
    let mut matched = 0usize;
    let mut boundary_errors = Vec::new();
    for g in gt {
        let mut best: Option<(usize, f64)> = None;
        for (i, d) in detected.iter().enumerate() {
            if used.contains(&i) {
                continue;
            }
            let start_err = (d.start - g.start).abs();
            let end_err = (d.end - g.end).abs();
            if start_err <= tolerance && end_err <= tolerance {
                let worst = start_err.max(end_err);
                if best.is_none_or(|(_, b_err)| worst < b_err) {
                    best = Some((i, worst));
                }
            }
        }
        if let Some((idx, _)) = best {
            used.insert(idx);
            matched += 1;
            boundary_errors.push((detected[idx].start - g.start).abs());
            boundary_errors.push((detected[idx].end - g.end).abs());
        }
    }
    ComparisonResult {
        matched,
        missed: gt.len() - matched,
        spurious: detected.len() - used.len(),
        boundary_errors,
    }
}
