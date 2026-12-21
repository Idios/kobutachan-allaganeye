//! Scorebar-based blackout classification and boundary-pair merging
//! (port of `allaganeye/video/scorebar.py`; pure evaluation lives in `scorebar_eval`).

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Mutex, PoisonError};
use std::thread;

use crate::video::capture_region::{CaptureRegion, ScorebarLocalization};
use crate::video::detector_alg::DetectionStats;
use crate::video::frame_source::FrameSource;
use crate::video::probe_state::PresenceState;
use crate::video::scorebar_eval::{
    has_scorebar_v1, has_scorebar_v2, is_static_from_frames, majority_presence, majority_scorebar,
    IN_MATCH_MAX_DURATION,
};

pub const DEFAULT_WORKER_CAP: usize = 32;

/// Pure helper resolving worker count (`Some(w) => w.max(1)`, `None => clamp(cpu_count, 1..=32)`).
pub fn resolve_workers_with_cpu(workers: Option<usize>, cpu_count: usize) -> usize {
    match workers {
        Some(w) => w.max(1),
        None => (if cpu_count == 0 { 4 } else { cpu_count }).min(DEFAULT_WORKER_CAP),
    }
}

/// Resolve scorebar probe worker count using host parallelism (`min(cpu_count || 4, 32)`).
pub fn resolve_workers(workers: Option<usize>) -> usize {
    let cpu = thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(4);
    resolve_workers_with_cpu(workers, cpu)
}

/// Scorebar detection method (`V2` GC-emblem 3-point AND at 1080p, or `V1` low-res fallback).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScorebarMethod {
    V1,
    #[default]
    V2,
}

/// Optional position-independent or anchored hi-res RGB localizer hook (`PR 3-3` supplies impl).
pub type ScorebarLocalizer =
    dyn Fn(&[u8], Option<&ScorebarLocalization>) -> PresenceState + Send + Sync;

/// Evaluate presence from raw hi-res RGB bytes (`None` -> `Unknown` without calling `localizer`).
pub fn presence_from_raw_with(
    raw: Option<&[u8]>,
    anchor: Option<&ScorebarLocalization>,
    localizer: &ScorebarLocalizer,
) -> PresenceState {
    match raw {
        Some(bytes) => localizer(bytes, anchor),
        None => PresenceState::Unknown,
    }
}

/// Options for [`probe_scorebar_context`].
#[derive(Clone)]
pub struct ScorebarProbeOptions<'a> {
    pub height: usize,
    pub workers: Option<usize>,
    pub method: ScorebarMethod,
    pub with_localize: bool,
    pub with_lowres: bool,
    pub anchor: Option<&'a ScorebarLocalization>,
    pub localizer: Option<&'a ScorebarLocalizer>,
}

impl ScorebarProbeOptions<'_> {
    pub fn new(height: usize) -> Self {
        Self {
            height,
            workers: None,
            method: ScorebarMethod::V2,
            with_localize: false,
            with_lowres: true,
            anchor: None,
            localizer: None,
        }
    }
}

/// Aligned 3-tuple returned by [`probe_scorebar_context`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScorebarContext {
    pub scorebar_results: Vec<Option<bool>>,
    pub raw_frames: Vec<Option<Vec<u8>>>,
    pub localize_results: Vec<Option<PresenceState>>,
}

/// Options for [`classify_blackout`], [`merge_boundary_pairs`], and [`filter_blackouts_with_scorebar`].
#[derive(Clone)]
pub struct ScorebarFilterOptions<'a> {
    pub duration: f64,
    pub height: usize,
    pub workers: Option<usize>,
    pub method: ScorebarMethod,
    pub band_region: CaptureRegion,
    pub localize: bool,
    pub anchor: Option<&'a ScorebarLocalization>,
    pub localizer: Option<&'a ScorebarLocalizer>,
}

impl ScorebarFilterOptions<'_> {
    pub fn new(duration: f64, height: usize) -> Self {
        Self {
            duration,
            height,
            workers: None,
            method: ScorebarMethod::V2,
            band_region: CaptureRegion::full_frame(),
            localize: false,
            anchor: None,
            localizer: None,
        }
    }
}

fn ts_key(t: f64) -> u64 {
    if t == 0.0 {
        0.0_f64.to_bits()
    } else {
        t.to_bits()
    }
}

fn dedup_sorted_ts(mut ts: Vec<f64>) -> Vec<f64> {
    ts.sort_by(|a, b| a.total_cmp(b));
    let mut seen = BTreeSet::new();
    ts.into_iter().filter(|&t| seen.insert(ts_key(t))).collect()
}

/// Compute initial clamped 3-frame pre/post flank timestamps (`±1s, ±2s, ±3s`).
pub fn classify_flank_timestamps(region: (f64, f64), duration: f64) -> (Vec<f64>, Vec<f64>) {
    let pre = dedup_sorted_ts(vec![
        (region.0 - 3.0).max(0.0),
        (region.0 - 2.0).max(0.0),
        (region.0 - 1.0).max(0.0),
    ]);
    let post = dedup_sorted_ts(vec![
        (region.1 + 1.0).min(duration),
        (region.1 + 2.0).min(duration),
        (region.1 + 3.0).min(duration),
    ]);
    (pre, post)
}

/// Compute wider re-probe flank timestamps (`±(region_width + 1/2/3s)`), excluding prior probes (`#524`).
pub fn reprobe_flank_timestamps(
    region: (f64, f64),
    duration: f64,
    existing_pre: &[f64],
    existing_post: &[f64],
) -> (Vec<f64>, Vec<f64>) {
    let width = region.1 - region.0;
    let pre_seen: BTreeSet<u64> = existing_pre.iter().copied().map(ts_key).collect();
    let post_seen: BTreeSet<u64> = existing_post.iter().copied().map(ts_key).collect();
    let pre_re = dedup_sorted_ts(vec![
        (region.0 - (width + 3.0)).max(0.0),
        (region.0 - (width + 2.0)).max(0.0),
        (region.0 - (width + 1.0)).max(0.0),
    ])
    .into_iter()
    .filter(|&t| !pre_seen.contains(&ts_key(t)))
    .collect();
    let post_re = dedup_sorted_ts(vec![
        (region.1 + (width + 1.0)).min(duration),
        (region.1 + (width + 2.0)).min(duration),
        (region.1 + (width + 3.0)).min(duration),
    ])
    .into_iter()
    .filter(|&t| !post_seen.contains(&ts_key(t)))
    .collect();
    (pre_re, post_re)
}

/// Return 9 evenly spaced interior timestamps between `gap_start` and `gap_end`.
pub fn merge_gap_probe_points(gap_start: f64, gap_end: f64) -> Vec<f64> {
    (1..10)
        .map(|k| gap_start + (gap_end - gap_start) * k as f64 / 10.0)
        .collect()
}

/// Probe unique timestamps in parallel and return results aligned with input order (`#307`, `#313`).
///
/// In `V2` mode, `Some(false)` is preserved without falling back to `V1` (prevents lobby FP);
/// only `None` triggers a lazy low-res `V1` fallback.
pub fn probe_scorebar_context(
    source: &dyn FrameSource,
    timestamps: &[f64],
    options: &ScorebarProbeOptions<'_>,
) -> ScorebarContext {
    if timestamps.is_empty() {
        return ScorebarContext {
            scorebar_results: Vec::new(),
            raw_frames: Vec::new(),
            localize_results: Vec::new(),
        };
    }

    let unique_ts = dedup_sorted_ts(timestamps.to_vec());
    let use_v2 = options.method == ScorebarMethod::V2;
    let probe_lowres_upfront = options.with_lowres || !use_v2;
    let worker_count = resolve_workers(options.workers).min(unique_ts.len());

    let queue = Mutex::new(VecDeque::from(unique_ts));
    type ProbeEntry = (Option<bool>, Option<Vec<u8>>, Option<PresenceState>);
    let probed: Mutex<BTreeMap<u64, ProbeEntry>> = Mutex::new(BTreeMap::new());

    thread::scope(|scope| {
        for _ in 0..worker_count {
            let queue_ref = &queue;
            let probed_ref = &probed;
            scope.spawn(move || loop {
                let next = queue_ref
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .pop_front();
                let Some(t) = next else { break };

                let mut lo = if probe_lowres_upfront {
                    source.probe_rgb_lowres(t, options.height).ok().flatten()
                } else {
                    None
                };
                let hi = if use_v2 {
                    source.probe_rgb_hires(t).ok().flatten()
                } else {
                    None
                };

                let sb = if use_v2 {
                    match has_scorebar_v2(hi.as_deref()) {
                        Some(v) => Some(v),
                        None => {
                            if !probe_lowres_upfront && lo.is_none() {
                                lo = source.probe_rgb_lowres(t, options.height).ok().flatten();
                            }
                            has_scorebar_v1(lo.as_deref(), options.height)
                        }
                    }
                } else {
                    has_scorebar_v1(lo.as_deref(), options.height)
                };

                let loc = if options.with_localize && use_v2 {
                    Some(match options.localizer {
                        Some(hook) => presence_from_raw_with(hi.as_deref(), options.anchor, hook),
                        None => PresenceState::Unknown,
                    })
                } else {
                    None
                };

                probed_ref
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert(ts_key(t), (sb, lo, loc));
            });
        }
    });

    let map = probed.into_inner().unwrap_or_else(PoisonError::into_inner);
    let mut scorebar_results = Vec::with_capacity(timestamps.len());
    let mut raw_frames = Vec::with_capacity(timestamps.len());
    let mut localize_results = Vec::with_capacity(timestamps.len());
    for &t in timestamps {
        let (sb, lo, loc) = map.get(&ts_key(t)).expect("unique timestamp probed");
        scorebar_results.push(*sb);
        raw_frames.push(lo.clone());
        localize_results.push(*loc);
    }
    ScorebarContext {
        scorebar_results,
        raw_frames,
        localize_results,
    }
}

fn classify_from_sides(pre_has: Option<bool>, post_has: Option<bool>) -> &'static str {
    match (pre_has, post_has) {
        (None, _) | (_, None) => "unknown",
        (Some(true), Some(true)) => "in_match",
        (Some(true), _) | (_, Some(true)) => "match_boundary",
        (Some(false), Some(false)) => "non_fl",
    }
}

fn probe_opts_from<'a>(
    options: &'a ScorebarFilterOptions<'a>,
    with_localize: bool,
    with_lowres: bool,
) -> ScorebarProbeOptions<'a> {
    ScorebarProbeOptions {
        height: options.height,
        workers: options.workers,
        method: options.method,
        with_localize,
        with_lowres,
        anchor: options.anchor,
        localizer: options.localizer,
    }
}

/// Classify a blackout region using scorebar context, re-probe fallback (`#524`),
/// and static-screen override on short OBS `in_match` regions (`#201`).
pub fn classify_blackout(
    source: &dyn FrameSource,
    region: (f64, f64),
    options: &ScorebarFilterOptions<'_>,
) -> &'static str {
    let (pre_ts, post_ts) = classify_flank_timestamps(region, options.duration);
    let initial_opts = probe_opts_from(options, options.localize, true);
    let pre_ctx = probe_scorebar_context(source, &pre_ts, &initial_opts);
    let post_ctx = probe_scorebar_context(source, &post_ts, &initial_opts);

    let (mut pre_has, mut post_has) = if options.localize {
        (
            majority_presence(&pre_ctx.localize_results),
            majority_presence(&post_ctx.localize_results),
        )
    } else {
        (
            majority_scorebar(&pre_ctx.scorebar_results),
            majority_scorebar(&post_ctx.scorebar_results),
        )
    };

    if pre_has != Some(true) && post_has != Some(true) {
        let (pre_re_ts, post_re_ts) =
            reprobe_flank_timestamps(region, options.duration, &pre_ts, &post_ts);
        let reprobe_opts = probe_opts_from(options, options.localize, false);
        if !pre_re_ts.is_empty() {
            let re_ctx = probe_scorebar_context(source, &pre_re_ts, &reprobe_opts);
            let re_val = if options.localize {
                majority_presence(&re_ctx.localize_results)
            } else {
                majority_scorebar(&re_ctx.scorebar_results)
            };
            if re_val.is_some() {
                pre_has = re_val;
            }
        }
        if !post_re_ts.is_empty() {
            let re_ctx = probe_scorebar_context(source, &post_re_ts, &reprobe_opts);
            let re_val = if options.localize {
                majority_presence(&re_ctx.localize_results)
            } else {
                majority_scorebar(&re_ctx.scorebar_results)
            };
            if re_val.is_some() {
                post_has = re_val;
            }
        }
    }

    if !options.localize
        && pre_has == Some(true)
        && post_has == Some(true)
        && (region.1 - region.0) < IN_MATCH_MAX_DURATION
    {
        let post_refs: Vec<Option<&[u8]>> =
            post_ctx.raw_frames.iter().map(Option::as_deref).collect();
        if is_static_from_frames(&post_refs, options.height, None) {
            post_has = Some(false);
        }
        if pre_has == Some(true) && post_has == Some(true) {
            let pre_refs: Vec<Option<&[u8]>> =
                pre_ctx.raw_frames.iter().map(Option::as_deref).collect();
            if is_static_from_frames(&pre_refs, options.height, None) {
                pre_has = Some(false);
            }
        }
    }

    classify_from_sides(pre_has, post_has)
}

/// Merge consecutive `match_boundary` pairs when all 9 interior gap probes show no scorebar (`#313`).
pub fn merge_boundary_pairs(
    source: &dyn FrameSource,
    regions: Vec<(f64, f64)>,
    classifications: Vec<String>,
    options: &ScorebarFilterOptions<'_>,
) -> (Vec<(f64, f64)>, Vec<String>) {
    if regions.len() < 2 {
        return (regions, classifications);
    }
    let probe_opts = probe_opts_from(options, options.localize, false);
    let mut merged = Vec::with_capacity(regions.len());
    let mut merged_cls = Vec::with_capacity(classifications.len());
    let mut i = 0usize;
    while i < regions.len() {
        if i + 1 < regions.len()
            && classifications[i] == "match_boundary"
            && classifications[i + 1] == "match_boundary"
        {
            let probe_points = merge_gap_probe_points(regions[i].1, regions[i + 1].0);
            let ctx = probe_scorebar_context(source, &probe_points, &probe_opts);
            let (all_valid, any_scorebar) = if options.localize {
                (
                    ctx.localize_results
                        .iter()
                        .all(|r| matches!(r, Some(PresenceState::Present | PresenceState::Absent))),
                    ctx.localize_results
                        .contains(&Some(PresenceState::Present)),
                )
            } else {
                (
                    ctx.scorebar_results.iter().all(Option::is_some),
                    ctx.scorebar_results.contains(&Some(true)),
                )
            };
            if all_valid && !any_scorebar {
                merged.push((regions[i].0, regions[i + 1].1));
                merged_cls.push("match_boundary".to_string());
                i += 2;
                continue;
            }
        }
        merged.push(regions[i]);
        merged_cls.push(classifications[i].clone());
        i += 1;
    }
    (merged, merged_cls)
}

/// Filter blackout regions using scorebar context and merge non-FL boundary pairs (`#822`, `#865`).
pub fn filter_blackouts_with_scorebar<F>(
    source: &dyn FrameSource,
    blackout_regions: &[(f64, f64)],
    options: &ScorebarFilterOptions<'_>,
    stats: Option<&mut DetectionStats>,
    mut progress_callback: Option<&mut F>,
) -> (Vec<(f64, f64)>, Vec<String>)
where
    F: FnMut(usize, usize),
{
    let anchored = options.localize && options.anchor.is_some();
    let total = blackout_regions.len();
    let mut kept = Vec::new();
    let mut classifications = Vec::new();
    let (mut c_mb, mut c_im, mut c_nf, mut c_unk) = (0usize, 0usize, 0usize, 0usize);

    for (idx, &region) in blackout_regions.iter().enumerate() {
        let cls = classify_blackout(source, region, options);
        if let Some(cb) = progress_callback.as_deref_mut() {
            cb(idx + 1, total);
        }
        match cls {
            "match_boundary" => c_mb += 1,
            "in_match" => c_im += 1,
            "non_fl" => c_nf += 1,
            _ => c_unk += 1,
        }
        let dur = region.1 - region.0;
        if cls == "in_match" && (anchored || dur < IN_MATCH_MAX_DURATION) {
            continue;
        }
        if cls == "non_fl" && !anchored {
            continue;
        }
        kept.push(region);
        classifications.push(cls.to_string());
    }

    if let Some(st) = stats {
        st.scorebar_match_boundary = Some(c_mb);
        st.scorebar_in_match = Some(c_im);
        st.scorebar_non_fl = Some(c_nf);
        st.scorebar_unknown = Some(c_unk);
        st.audio_promotions = Some(0);
    }

    merge_boundary_pairs(source, kept, classifications, options)
}
