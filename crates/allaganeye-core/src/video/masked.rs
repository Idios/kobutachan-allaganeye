//! Stage 0 band-region resolution, masked-OBS fallback detection, and Layer 2
//! at-anchor segment validation (port of `_resolve_detect_region`,
//! `_resolve_masked_region`, `_resolve_scorebar_anchor`, `_validate_match_segments`,
//! and `_detect_masked_fallback` from `allaganeye/video/detector.py`).

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use crate::error::{ErrorKind, Result};
use crate::video::capture_region::{
    consensus_scorebar_localization, default_scorebar_localizer, detect_mask_free_region,
    detect_scorebar_band_region, localize_from_rgb_bytes, localize_from_rgb_bytes_at_anchor,
    CaptureRegion, LocalizationSample, ScorebarLocalization, BAND_CONSENSUS_MIN_HITS,
    MIN_REGION_AREA_FRAC, OVERLAP_BRIGHT, OVERLAP_DARK,
};
use crate::video::detector::{
    refine_blackout_regions, scan_cpu_with_cancel, CpuScanOptions, CpuScannerHook, DetectOptions,
    GpuScannerHook,
};
use crate::video::detector_alg::{
    borderline_pseudo_regions, expand_regions_with_transitions, filter_and_extract_segments,
    group_blackout_regions, merge_regions, DetectionStats, MatchBoundary,
    BLACKOUT_THRESHOLD_UPPER_MARGIN, ENABLE_BORDERLINE_REFINEMENT, REFINED_MIN_BLACKOUT,
    TRANSITION_THRESHOLD,
};
use crate::video::frame_source::{FfmpegFrameSource, FrameSource};
use crate::video::gpu_detector::{scan_gpu_with_cancel, GpuScanCallbacks, GpuScanOptions};
use crate::video::presence::scan_presence_with;
use crate::video::probe_state::{PresenceSample, PresenceState};
use crate::video::scorebar::{
    filter_blackouts_with_scorebar, resolve_workers, ScorebarFilterOptions, ScorebarLocalizer,
};
use crate::video::scorebar_eval::{
    scaled_height, SAMPLE_HEIGHT, SAMPLE_WIDTH, SCOREBAR_V2_PROBE_HEIGHT, SCOREBAR_V2_PROBE_WIDTH,
};

pub const STAGE0_NUM_SAMPLES: usize = 8;
pub const MASKED_REGION_SAMPLES: usize = 48;
pub const MASKED_REGION_DARK: usize = 32;
pub const MASKED_REGION_EVEN: usize = 32;
pub const ANCHOR_NUM_SAMPLES: usize = 24;
pub const ANCHOR_MIN_HITS: usize = 5;
pub const ANCHOR_MIN_CONF: f64 = 0.7;
pub const EDGE_EPS: f64 = 0.5;
pub const L2_PROBE_COUNT: usize = 15;
pub const L2_PRESENT_QUORUM: usize = 2;
pub const ZERO_GAP_EPS: f64 = 0.01;

/// Fail-safe disposition when Layer 2 validation drops every segment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnAllDrop {
    /// Conservative keep (masked path: no legacy fallback).
    Keep,
    /// Return empty so caller falls back (VTuber timeline path).
    Empty,
}

/// Stage 0: resolve a scorebar-band ROI via sparse consensus, degrading to `FULL_FRAME` with provenance (`#810`).
pub fn resolve_detect_region_with<F>(
    duration_hint: f64,
    mut probe_rgb: F,
) -> (CaptureRegion, Option<String>)
where
    F: FnMut(f64) -> Result<Option<Vec<u8>>>,
{
    let mut had_error = false;
    let region = detect_scorebar_band_region(
        duration_hint,
        SCOREBAR_V2_PROBE_WIDTH,
        SCOREBAR_V2_PROBE_HEIGHT,
        STAGE0_NUM_SAMPLES,
        BAND_CONSENSUS_MIN_HITS,
        |t| {
            if had_error {
                return LocalizationSample::Unknown;
            }
            match probe_rgb(t) {
                Err(_) => {
                    had_error = true;
                    LocalizationSample::Unknown
                }
                Ok(None) => LocalizationSample::Unknown,
                Ok(Some(raw)) => match localize_from_rgb_bytes(
                    Some(&raw),
                    SCOREBAR_V2_PROBE_HEIGHT,
                    SCOREBAR_V2_PROBE_WIDTH,
                ) {
                    Some(loc) => LocalizationSample::Hit(loc),
                    None => LocalizationSample::Miss,
                },
            }
        },
    );
    if had_error {
        return (CaptureRegion::full_frame(), Some("anchor_error".to_string()));
    }
    if region.is_full_frame() {
        return (region, Some("consensus_miss".to_string()));
    }
    (region, None)
}

/// Stage 0 production entry backed by a [`FrameSource`].
pub fn resolve_detect_region(
    source: &dyn FrameSource,
    duration_hint: f64,
) -> (CaptureRegion, Option<String>) {
    resolve_detect_region_with(duration_hint, |t| source.probe_rgb_hires(t))
}

/// Plan sorted deduplicated timestamps for mask-free region detection (`#753`).
pub fn plan_masked_region_timestamps(
    duration_hint: f64,
    brightness_hint: Option<&[(f64, f64)]>,
) -> Vec<f64> {
    if !duration_hint.is_finite() || duration_hint <= 0.0 {
        return Vec::new();
    }
    let mut times: Vec<f64> = match brightness_hint {
        Some(hint) if !hint.is_empty() => {
            let mut sorted_hint: Vec<(f64, f64)> = hint.to_vec();
            sorted_hint.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.total_cmp(&b.0)));
            let mut ts: Vec<f64> = sorted_hint
                .into_iter()
                .take(MASKED_REGION_DARK)
                .map(|(t, _)| t)
                .collect();
            for i in 0..MASKED_REGION_EVEN {
                ts.push(duration_hint * (i + 1) as f64 / (MASKED_REGION_EVEN + 1) as f64);
            }
            ts
        }
        _ => (0..MASKED_REGION_SAMPLES)
            .map(|i| duration_hint * (i + 1) as f64 / (MASKED_REGION_SAMPLES + 1) as f64)
            .collect(),
    };
    times.sort_by(|a, b| a.total_cmp(b));
    times.dedup_by(|a, b| a.to_bits() == b.to_bits());
    times
}

/// Detect the mask-free game rectangle for masked-OBS recordings (`#753`).
///
/// Degrades safely to [`CaptureRegion::full_frame`] on `< 2` valid frames or probe errors.
pub fn resolve_masked_region_with<F>(
    duration_hint: f64,
    workers: Option<usize>,
    brightness_hint: Option<&[(f64, f64)]>,
    probe_gray2d: F,
) -> CaptureRegion
where
    F: Fn(f64) -> Result<Option<Vec<u8>>> + Sync,
{
    let times = plan_masked_region_timestamps(duration_hint, brightness_hint);
    if times.len() < 2 {
        return CaptureRegion::full_frame();
    }
    let expected = SAMPLE_HEIGHT * SAMPLE_WIDTH;
    let worker_count = resolve_workers(workers).max(1).min(times.len());
    let next_idx = Arc::new(Mutex::new(0usize));
    let slots: Arc<Mutex<Vec<Option<Vec<u8>>>>> =
        Arc::new(Mutex::new((0..times.len()).map(|_| None).collect()));

    thread::scope(|scope| {
        for _ in 0..worker_count {
            let next_c = Arc::clone(&next_idx);
            let slots_c = Arc::clone(&slots);
            let ts_ref = &times;
            let fn_ref = &probe_gray2d;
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
                if let Ok(Some(buf)) = fn_ref(ts_ref[idx]) {
                    if buf.len() >= expected {
                        slots_c.lock().unwrap_or_else(PoisonError::into_inner)[idx] =
                            Some(buf[..expected].to_vec());
                    }
                }
            });
        }
    });

    let drained = Arc::try_unwrap(slots)
        .expect("unique masked slots")
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner);
    let frames: Vec<Vec<u8>> = drained.into_iter().flatten().collect();
    if frames.len() < 2 {
        return CaptureRegion::full_frame();
    }
    let refs: Vec<&[u8]> = frames.iter().map(Vec::as_slice).collect();
    detect_mask_free_region(
        &refs,
        SAMPLE_HEIGHT,
        SAMPLE_WIDTH,
        OVERLAP_BRIGHT,
        OVERLAP_DARK,
        MIN_REGION_AREA_FRAC,
    )
}

/// Production mask-free region resolver backed by a [`FrameSource`].
pub fn resolve_masked_region(
    source: &dyn FrameSource,
    duration_hint: f64,
    workers: Option<usize>,
    brightness_hint: Option<&[(f64, f64)]>,
) -> CaptureRegion {
    resolve_masked_region_with(duration_hint, workers, brightness_hint, |t| {
        source.probe_gray_320x180(t)
    })
}

/// Production [`ScorebarLocalizer`] adapter mapping pure-Rust localization to [`PresenceState`].
pub fn default_presence_localizer(
    raw: &[u8],
    anchor: Option<&ScorebarLocalization>,
) -> PresenceState {
    if default_scorebar_localizer(raw, anchor).is_some() {
        PresenceState::Present
    } else {
        PresenceState::Absent
    }
}

/// Resolve a per-video scorebar anchor via multi-frame consensus (`#822`: 24 samples, conf >= 0.7, min_hits 5).
pub fn resolve_scorebar_anchor_with<F>(
    duration_hint: f64,
    mut probe_rgb: F,
) -> Option<ScorebarLocalization>
where
    F: FnMut(f64) -> Result<Option<Vec<u8>>>,
{
    let mut had_error = false;
    let res = consensus_scorebar_localization(
        duration_hint,
        ANCHOR_NUM_SAMPLES,
        ANCHOR_MIN_HITS,
        |t| {
            if had_error {
                return LocalizationSample::Unknown;
            }
            match probe_rgb(t) {
                Err(_) => {
                    had_error = true;
                    LocalizationSample::Unknown
                }
                Ok(None) => LocalizationSample::Unknown,
                Ok(Some(raw)) => match localize_from_rgb_bytes(
                    Some(&raw),
                    SCOREBAR_V2_PROBE_HEIGHT,
                    SCOREBAR_V2_PROBE_WIDTH,
                ) {
                    Some(loc) if loc.confidence >= ANCHOR_MIN_CONF => LocalizationSample::Hit(loc),
                    _ => LocalizationSample::Miss,
                },
            }
        },
    );
    if had_error {
        None
    } else {
        res
    }
}

/// Production scorebar anchor resolver backed by a [`FrameSource`].
pub fn resolve_scorebar_anchor(
    source: &dyn FrameSource,
    duration_hint: f64,
) -> Option<ScorebarLocalization> {
    resolve_scorebar_anchor_with(duration_hint, |t| source.probe_rgb_hires(t))
}

/// Layer 2 segment validation (`#822`): at-anchor presence quorum (`2/15`) + post-L2 zero-gap merge.
pub fn validate_match_segments_with<F>(
    segments: &[MatchBoundary],
    workers: Option<usize>,
    mut stats: Option<&mut DetectionStats>,
    duration_hint: f64,
    on_all_drop: OnAllDrop,
    sample_fn: F,
) -> Vec<MatchBoundary>
where
    F: Fn(f64) -> Result<PresenceSample> + Sync,
{
    let mut kept: Vec<MatchBoundary> = Vec::new();
    let mut kept_quorum_validated: Vec<bool> = Vec::new();
    let mut dropped_count = 0usize;
    let scan_workers = workers.unwrap_or(1);

    for seg in segments {
        let seg_len = seg.end - seg.start;
        let probe_ts: Vec<f64> = (1..=L2_PROBE_COUNT)
            .map(|k| seg.start + seg_len * (k as f64) / ((L2_PROBE_COUNT + 1) as f64))
            .collect();
        let is_edge = duration_hint > 0.0
            && (seg.start <= EDGE_EPS || seg.end >= duration_hint - EDGE_EPS);

        let scan_res = scan_presence_with(
            seg.end,
            1.0,
            scan_workers,
            Some(&probe_ts),
            &sample_fn,
        );
        let (all_unknown, samples) = match scan_res {
            Ok(out) => {
                let all_u = out
                    .samples
                    .iter()
                    .all(|s| s.state == PresenceState::Unknown);
                (all_u, out.samples)
            }
            Err(_) => (true, Vec::new()),
        };

        if all_unknown {
            kept.push(seg.clone());
            kept_quorum_validated.push(false);
            continue;
        }

        let valid_count = samples
            .iter()
            .filter(|s| s.state != PresenceState::Unknown)
            .count();
        let present_count = samples
            .iter()
            .filter(|s| s.state == PresenceState::Present)
            .count();

        if valid_count > 0 && present_count >= L2_PRESENT_QUORUM {
            let mut kept_seg = seg.clone();
            if !is_edge {
                kept_seg.match_type = "fl_match".to_string();
            }
            kept.push(kept_seg);
            kept_quorum_validated.push(true);
        } else {
            dropped_count += 1;
        }
    }

    if kept.is_empty() && !segments.is_empty() {
        return match on_all_drop {
            OnAllDrop::Empty => Vec::new(),
            OnAllDrop::Keep => segments.to_vec(),
        };
    }

    if dropped_count > 0 {
        if let Some(st) = stats.as_deref_mut() {
            *st.masked_segments_dropped.get_or_insert(0) += dropped_count;
        }
    }

    // Post-L2 zero-gap merge for adjacent quorum-validated segments.
    let mut merged: Vec<MatchBoundary> = Vec::new();
    let mut merged_tail_qv: Vec<bool> = Vec::new();
    let mut merge_count = 0usize;

    for (seg, is_qv) in kept.into_iter().zip(kept_quorum_validated) {
        if let (Some(prev), Some(&prev_qv)) = (merged.last_mut(), merged_tail_qv.last()) {
            if is_qv && prev_qv && (seg.start - prev.end).abs() < ZERO_GAP_EPS {
                let merged_start = prev.start;
                let merged_end = seg.end;
                let is_merged_edge = duration_hint > 0.0
                    && (merged_start <= EDGE_EPS || merged_end >= duration_hint - EDGE_EPS);
                prev.end = merged_end;
                prev.match_type = if is_merged_edge {
                    "unknown".to_string()
                } else {
                    "fl_match".to_string()
                };
                merge_count += 1;
                continue;
            }
        }
        merged.push(seg);
        merged_tail_qv.push(is_qv);
    }

    if merge_count > 0 {
        if let Some(st) = stats {
            *st.masked_l2_zero_gap_merges.get_or_insert(0) += merge_count;
        }
    }

    merged
}

/// Production Layer 2 validator backed by a [`FrameSource`] and at-anchor localization.
pub fn validate_match_segments(
    source: &dyn FrameSource,
    segments: &[MatchBoundary],
    anchor: &ScorebarLocalization,
    workers: Option<usize>,
    stats: Option<&mut DetectionStats>,
    duration_hint: f64,
    on_all_drop: OnAllDrop,
) -> Vec<MatchBoundary> {
    validate_match_segments_with(segments, workers, stats, duration_hint, on_all_drop, |t| {
        let raw = source.probe_rgb_hires(t)?;
        let Some(bytes) = raw else {
            return Ok(PresenceSample {
                time: t,
                state: PresenceState::Unknown,
                confidence: 0.0,
            });
        };
        match localize_from_rgb_bytes_at_anchor(
            Some(&bytes),
            anchor,
            SCOREBAR_V2_PROBE_HEIGHT,
            SCOREBAR_V2_PROBE_WIDTH,
        ) {
            None => Ok(PresenceSample {
                time: t,
                state: PresenceState::Absent,
                confidence: 0.0,
            }),
            Some(loc) => Ok(PresenceSample {
                time: t,
                state: PresenceState::Present,
                confidence: loc.confidence,
            }),
        }
    })
}

/// Region resolver hook signature for [`MaskedFallbackDeps`].
pub type MaskedRegionResolver<'a> =
    dyn Fn(f64, Option<usize>, Option<&[(f64, f64)]>) -> CaptureRegion + 'a;

/// Injectable dependencies for [`detect_masked_fallback_with`].
#[derive(Default)]
pub struct MaskedFallbackDeps<'a> {
    pub frame_source: Option<&'a dyn FrameSource>,
    pub region_resolver: Option<&'a MaskedRegionResolver<'a>>,
    pub anchor_resolver: Option<&'a dyn Fn(f64) -> Option<ScorebarLocalization>>,
    pub gpu_scanner: Option<&'a GpuScannerHook<'a>>,
    pub cpu_scanner: Option<&'a CpuScannerHook<'a>>,
    pub scorebar_localizer: Option<&'a ScorebarLocalizer>,
    pub cancel: Option<&'a AtomicBool>,
}

/// Masked-OBS fallback detection (`#753`, `#822`) with injectable dependencies.
///
/// Returns `None` when no mask-free region is found (caller falls through to standard result).
pub fn detect_masked_fallback_with(
    options: &DetectOptions,
    brightness_results: &[(f64, f64)],
    mut stats: Option<&mut DetectionStats>,
    deps: &MaskedFallbackDeps<'_>,
) -> Option<(Vec<MatchBoundary>, CaptureRegion)> {
    let duration_hint = options.duration_hint.filter(|d| d.is_finite() && *d > 0.0)?;
    let owned_source;
    let source: &dyn FrameSource = match deps.frame_source {
        Some(s) => s,
        None => {
            owned_source = FfmpegFrameSource::new(&options.video_path);
            &owned_source
        }
    };

    let hint = (!brightness_results.is_empty()).then_some(brightness_results);
    let region = match deps.region_resolver {
        Some(f) => f(duration_hint, options.workers, hint),
        None => resolve_masked_region(source, duration_hint, options.workers, hint),
    };
    if region.is_full_frame() {
        return None;
    }

    let cpu_opts = CpuScanOptions {
        video_path: options.video_path.clone(),
        duration: duration_hint,
        sample_interval: options.sample_interval,
        blackout_threshold: options.blackout_threshold,
        workers: options.workers,
        source_fps_num: options.source_fps_num,
        source_fps_den: options.source_fps_den,
        source_fps: options.source_fps,
        region: region.clone(),
        cpu_count_override: None,
    };
    let run_cpu = || match deps.cpu_scanner {
        Some(f) => f(&cpu_opts, None),
        None => scan_cpu_with_cancel(&cpu_opts, None::<&mut fn(usize, usize, usize)>, deps.cancel),
    };

    let results = if options.use_gpu {
        let gpu_opts = GpuScanOptions {
            video_path: options.video_path.clone(),
            duration: duration_hint,
            sample_interval: options.sample_interval,
            blackout_threshold: options.blackout_threshold,
            codec: options.codec.clone(),
            vendor: options.gpu_vendor.clone(),
            source_fps_num: options.source_fps_num,
            source_fps_den: options.source_fps_den,
            source_fps: options.source_fps,
            region: region.clone(),
            cpu_count_override: None,
        };
        let mut gpu_cbs = GpuScanCallbacks::default();
        let gpu_res = match deps.gpu_scanner {
            Some(f) => f(&gpu_opts, &mut gpu_cbs),
            None => scan_gpu_with_cancel(&gpu_opts, &mut gpu_cbs, deps.cancel),
        };
        match gpu_res {
            Ok(r) => r,
            Err(e) if e.kind() == ErrorKind::VideoProcessing => run_cpu().ok()?,
            Err(_) => return None,
        }
    } else {
        run_cpu().ok()?
    };

    let pass1_threshold = options.blackout_threshold + BLACKOUT_THRESHOLD_UPPER_MARGIN;
    let mut blackout_times: Vec<f64> = results
        .iter()
        .filter(|&&(_, b)| b < pass1_threshold)
        .map(|&(t, _)| t)
        .collect();
    blackout_times.sort_by(|a, b| a.total_cmp(b));

    let mut blackout_regions = group_blackout_regions(&blackout_times, options.sample_interval);
    blackout_regions = expand_regions_with_transitions(
        &blackout_regions,
        &results,
        options.sample_interval,
        TRANSITION_THRESHOLD,
    );
    if ENABLE_BORDERLINE_REFINEMENT {
        let pseudo = borderline_pseudo_regions(&results, options.blackout_threshold, duration_hint);
        if !pseudo.is_empty() {
            blackout_regions.extend(pseudo);
            blackout_regions = merge_regions(&blackout_regions, options.sample_interval);
        }
    }

    let mut refined_regions = refine_blackout_regions(
        source,
        &blackout_regions,
        options.blackout_threshold,
        duration_hint,
        options.workers,
        &region,
        None::<&mut fn(usize, usize)>,
    );

    let mut classifications: Option<Vec<String>> = None;
    let mut anchor: Option<ScorebarLocalization> = None;
    if let Some((w, h)) = options.src_resolution {
        anchor = match deps.anchor_resolver {
            Some(f) => f(duration_hint),
            None => resolve_scorebar_anchor(source, duration_hint),
        };
        let sb_opts = ScorebarFilterOptions {
            duration: duration_hint,
            height: scaled_height(w, h),
            workers: options.workers,
            method: Default::default(),
            band_region: CaptureRegion::full_frame(),
            localize: true,
            anchor: anchor.as_ref(),
            localizer: deps.scorebar_localizer.or(Some(&default_presence_localizer)),
        };
        let (filtered, cls) = filter_blackouts_with_scorebar(
            source,
            &refined_regions,
            &sb_opts,
            stats.as_deref_mut(),
            None::<&mut fn(usize, usize)>,
        );
        refined_regions = filtered;
        classifications = Some(cls);
    }

    let effective_min = options.min_blackout_duration.min(REFINED_MIN_BLACKOUT);
    let mut segments = filter_and_extract_segments(
        &refined_regions,
        duration_hint,
        options.min_match_duration,
        effective_min,
        classifications.as_deref(),
        stats.as_deref_mut(),
    );

    if let Some(ref anch) = anchor {
        if !segments.is_empty() {
            segments = validate_match_segments(
                source,
                &segments,
                anch,
                options.workers,
                stats.as_deref_mut(),
                duration_hint,
                OnAllDrop::Keep,
            );
            if let Some(st) = stats {
                st.filter_unknown =
                    Some(segments.iter().filter(|s| s.match_type == "unknown").count());
            }
        }
    }

    Some((segments, region))
}

/// Production masked-OBS fallback entry.
pub fn detect_masked_fallback(
    options: &DetectOptions,
    brightness_results: &[(f64, f64)],
    stats: Option<&mut DetectionStats>,
) -> Option<(Vec<MatchBoundary>, CaptureRegion)> {
    detect_masked_fallback_with(
        options,
        brightness_results,
        stats,
        &MaskedFallbackDeps::default(),
    )
}
