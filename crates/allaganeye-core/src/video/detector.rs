//! Match-boundary detection pipeline (`detect_match_boundaries*`), CPU Pass 1 chunk scan,
//! Pass 2 fine refinement, and post-match trailing flag
//! (port of `allaganeye/video/detector.py`).
//!
//! Pure algorithms live in `detector_alg`; GPU scan in `gpu_detector`; scorebar filtering in `scorebar`.
//! `PR 3-3` supplies the VTuber timeline, Stage 0 band-region, and masked fallback implementations via [`DetectHooks`].

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crate::error::{AllaganEyeError, ErrorKind, Result};
use crate::export::paths::os_path;
use crate::ffmpeg_path::find_ffmpeg;
use crate::video::capture_region::{CaptureRegion, RegionTimeline, ScorebarLocalization};
use crate::video::detector_alg::{
    borderline_pseudo_regions, expand_regions_with_transitions, filter_and_extract_segments,
    frame_brightness, generate_timestamps, group_blackout_regions, merge_regions,
    resolve_fps_rational, sample_chunk_frames, DetectionStats, MatchBoundary,
    BLACKOUT_THRESHOLD_UPPER_MARGIN, ENABLE_BORDERLINE_REFINEMENT, REFINED_MIN_BLACKOUT,
    REFINE_INTERVAL, REFINE_WINDOW, SEEK_LEAD_SECONDS, TRAILING_PROBE_STRIDE,
    TRANSITION_THRESHOLD,
};
use crate::video::frame_source::{FfmpegFrameSource, FrameSource};
use crate::video::gpu_detector::{
    chunk_decode_deadline_secs, configure_parent_death_signal, scan_gpu_with_cancel,
    wait_with_deadline, GpuScanCallbacks, GpuScanOptions, GpuUsageStatus,
};
use crate::video::live_samples::validate_live_samples;
use crate::video::masked::{
    default_presence_localizer, detect_masked_fallback_with, resolve_detect_region,
    validate_match_segments, MaskedFallbackDeps, OnAllDrop,
};
use crate::video::probe::read_all_bytes;
use crate::video::scorebar::{
    filter_blackouts_with_scorebar, resolve_workers, ScorebarFilterOptions, ScorebarLocalizer,
};
use crate::video::scorebar_eval::{has_scorebar_v2, scaled_height, SAMPLE_HEIGHT, SAMPLE_WIDTH};
use crate::video::vtuber_timeline::{detect_matches_timeline_with_source, DetectTimelineOptions};

pub const CPU_CHUNK_CAP: usize = 32;
const CANCEL_POLL_INTERVAL: Duration = Duration::from_millis(100);

/// Planned metadata for one overlapping CPU decode chunk (`#576`).
#[derive(Debug, Clone, PartialEq)]
pub struct CpuChunkSpec {
    pub chunk_start: f64,
    pub chunk_end: f64,
    pub chunk_timestamps: Vec<f64>,
    pub is_tail: bool,
}

/// CPU Pass 1 chunk plan produced by [`plan_cpu_chunks`].
#[derive(Debug, Clone, PartialEq)]
pub struct CpuChunkPlan {
    pub num_chunks: usize,
    pub timestamps: Vec<f64>,
    pub chunks: Vec<CpuChunkSpec>,
}

fn ts_key(t: f64) -> u64 {
    if t == 0.0 {
        0.0_f64.to_bits()
    } else {
        t.to_bits()
    }
}

/// Partition `[0, duration)` into overlapping CPU decode chunks aligned with `generate_timestamps`.
pub fn plan_cpu_chunks(
    duration: f64,
    sample_interval: f64,
    cpu_count: usize,
) -> Result<CpuChunkPlan> {
    let timestamps = generate_timestamps(duration, sample_interval)?;
    if timestamps.is_empty() {
        return Ok(CpuChunkPlan {
            num_chunks: 0,
            timestamps,
            chunks: Vec::new(),
        });
    }
    let num_chunks = (if cpu_count == 0 { 4 } else { cpu_count }).min(CPU_CHUNK_CAP);
    let chunk_duration = duration / num_chunks as f64;
    let mut chunks = Vec::new();
    for i in 0..num_chunks {
        let c_start = i as f64 * chunk_duration;
        let c_end = ((i + 1) as f64 * chunk_duration + sample_interval).min(duration);
        let chunk_timestamps: Vec<f64> = timestamps
            .iter()
            .copied()
            .filter(|&t| t >= c_start && t < c_end)
            .collect();
        let is_tail = c_end >= duration - 1.0;
        if !chunk_timestamps.is_empty() {
            chunks.push(CpuChunkSpec {
                chunk_start: c_start,
                chunk_end: c_end,
                chunk_timestamps,
                is_tail,
            });
        }
    }
    Ok(CpuChunkPlan {
        num_chunks,
        timestamps,
        chunks,
    })
}

/// Build FFmpeg argv for dual-seek CPU chunk decoding (matching `_decode_chunk_cpu_v2`).
pub fn build_cpu_chunk_args(
    video_path: &Path,
    chunk_start: f64,
    chunk_end: f64,
    sample_interval: f64,
    fps_num: u64,
    fps_den: u64,
) -> Vec<OsString> {
    let chunk_duration = chunk_end - chunk_start;
    let n_step = ((sample_interval * fps_num as f64 / fps_den.max(1) as f64).round_ties_even()
        as i64)
        .max(1) as u64;
    let input_seek = (chunk_start - SEEK_LEAD_SECONDS).max(0.0);
    let output_seek = chunk_start - input_seek;
    vec![
        OsString::from("-threads"),
        OsString::from("1"),
        OsString::from("-ss"),
        OsString::from(format!("{input_seek}")),
        OsString::from("-i"),
        os_path(video_path).into_os_string(),
        OsString::from("-ss"),
        OsString::from(format!("{output_seek}")),
        OsString::from("-t"),
        OsString::from(format!("{chunk_duration}")),
        OsString::from("-fps_mode"),
        OsString::from("passthrough"),
        OsString::from("-vf"),
        OsString::from(format!(
            "select='not(mod(n\\,{n_step}))',scale={SAMPLE_WIDTH}:{SAMPLE_HEIGHT},format=gray"
        )),
        OsString::from("-f"),
        OsString::from("rawvideo"),
        OsString::from("-pix_fmt"),
        OsString::from("gray"),
        OsString::from("pipe:1"),
    ]
}

/// Parameters for decoding a single CPU chunk (`#576`, `#842`).
#[derive(Debug, Clone)]
pub struct CpuChunkDecodeParams<'a> {
    pub video_path: &'a Path,
    pub chunk_start: f64,
    pub chunk_end: f64,
    pub sample_interval: f64,
    pub chunk_timestamps: &'a [f64],
    pub source_fps_num: Option<u64>,
    pub source_fps_den: Option<u64>,
    pub source_fps: Option<f64>,
    pub is_tail_chunk: bool,
    pub region: CaptureRegion,
}

/// Decode one CPU chunk using an explicit `ffmpeg` binary, optional deadline override,
/// and optional abort flag.
///
/// Watchdog kill, wait timeout, and non-zero exit degrade gracefully to `255.0` per frame (`#842`);
/// cancel abort, dynamic VFR frame-count mismatch, and missing `ffmpeg` propagate as errors.
pub fn decode_chunk_cpu_with_bin_and_cancel(
    params: &CpuChunkDecodeParams<'_>,
    ffmpeg_bin: &Path,
    deadline_override: Option<Duration>,
    cancel_flag: Option<&AtomicBool>,
) -> Result<Vec<(f64, f64)>> {
    if cancel_flag.is_some_and(|f| f.load(Ordering::Acquire)) {
        return Err(AllaganEyeError::cancelled("CPU decode cancelled"));
    }
    if params.chunk_timestamps.is_empty() {
        return Ok(Vec::new());
    }
    let (fps_num, fps_den) =
        resolve_fps_rational(params.source_fps_num, params.source_fps_den, params.source_fps)?;
    let args = build_cpu_chunk_args(
        params.video_path,
        params.chunk_start,
        params.chunk_end,
        params.sample_interval,
        fps_num,
        fps_den,
    );
    let arg_refs: Vec<&OsStr> = args.iter().map(OsString::as_os_str).collect();
    let deadline = deadline_override.unwrap_or_else(|| {
        Duration::from_secs(chunk_decode_deadline_secs(
            params.chunk_end - params.chunk_start,
        ))
    });

    let mut cmd = Command::new(ffmpeg_bin);
    cmd.args(&arg_refs).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    configure_parent_death_signal(&mut cmd);
    let mut raw_child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Err(AllaganEyeError::video_processing(
                "ffmpeg not found. Please install ffmpeg and ensure it is in PATH.",
            ));
        }
        Err(e) => {
            return Err(AllaganEyeError::video_processing(format!(
                "CPU decode v2 failed to spawn: {e}"
            )));
        }
    };
    let Some(mut stdout) = raw_child.stdout.take() else {
        let _ = raw_child.kill();
        let _ = raw_child.wait();
        return Err(AllaganEyeError::video_processing(
            "ffmpeg stdout not available",
        ));
    };
    let stderr_handle = read_all_bytes(raw_child.stderr.take());

    let child: Arc<Mutex<Child>> = Arc::new(Mutex::new(raw_child));
    let done = (Mutex::new(false), Condvar::new());
    let watchdog_fired = AtomicBool::new(false);
    let aborted_by_cancel = AtomicBool::new(false);

    let (sample_res, exit_status, wait_timed_out) = thread::scope(|scope| {
        let (child_wd, done_wd, fired_wd, cancel_wd) = (
            Arc::clone(&child),
            &done,
            &watchdog_fired,
            &aborted_by_cancel,
        );
        let started_wd = Instant::now();
        let watchdog_handle = scope.spawn(move || {
            let (lock, cvar) = done_wd;
            let mut guard = lock.lock().unwrap_or_else(PoisonError::into_inner);
            while !*guard {
                if cancel_flag.is_some_and(|f| f.load(Ordering::Acquire)) {
                    cancel_wd.store(true, Ordering::SeqCst);
                    let _ = child_wd.lock().unwrap_or_else(PoisonError::into_inner).kill();
                    break;
                }
                let elapsed = started_wd.elapsed();
                if elapsed >= deadline {
                    fired_wd.store(true, Ordering::SeqCst);
                    let _ = child_wd.lock().unwrap_or_else(PoisonError::into_inner).kill();
                    break;
                }
                let remaining = deadline.saturating_sub(elapsed);
                let wait_for = if cancel_flag.is_some() {
                    remaining.min(CANCEL_POLL_INTERVAL)
                } else {
                    remaining
                };
                let (next_guard, _) = cvar
                    .wait_timeout(guard, wait_for)
                    .unwrap_or_else(PoisonError::into_inner);
                guard = next_guard;
            }
        });

        let sample_res = sample_chunk_frames(
            &mut stdout,
            params.chunk_timestamps,
            fps_num,
            fps_den,
            params.chunk_timestamps.len(),
            params.is_tail_chunk,
            &params.region,
        );
        drop(stdout);

        let (exit_status, wait_timed_out) =
            wait_with_deadline(&child, deadline, sample_res.is_err());
        {
            let (lock, cvar) = &done;
            *lock.lock().unwrap_or_else(PoisonError::into_inner) = true;
            cvar.notify_all();
        }
        let _ = watchdog_handle.join();
        (sample_res, exit_status, wait_timed_out)
    });
    let _ = stderr_handle.join();

    if aborted_by_cancel.load(Ordering::SeqCst)
        || cancel_flag.is_some_and(|f| f.load(Ordering::Acquire))
    {
        return Err(AllaganEyeError::cancelled(format!(
            "CPU decode v2 cancelled for chunk {}",
            params.chunk_start
        )));
    }
    let fallback = || params.chunk_timestamps.iter().map(|&t| (t, 255.0)).collect();
    if watchdog_fired.load(Ordering::SeqCst) || wait_timed_out {
        return Ok(fallback());
    }
    let results = sample_res?;
    match exit_status {
        Some(st) if st.success() => Ok(results),
        _ => Ok(fallback()),
    }
}

/// Decode one CPU chunk using an explicit `ffmpeg` binary and optional deadline override.
///
/// Watchdog kill, wait timeout, and non-zero exit degrade gracefully to `255.0` per frame (`#842`);
/// dynamic VFR frame-count mismatch and missing `ffmpeg` propagate as errors.
pub fn decode_chunk_cpu_with_bin_and_deadline(
    params: &CpuChunkDecodeParams<'_>,
    ffmpeg_bin: &Path,
    deadline_override: Option<Duration>,
) -> Result<Vec<(f64, f64)>> {
    decode_chunk_cpu_with_bin_and_cancel(params, ffmpeg_bin, deadline_override, None)
}

/// Decode one CPU chunk using an explicit `ffmpeg` binary and default scaled deadline.
pub fn decode_chunk_cpu_with_bin(
    params: &CpuChunkDecodeParams<'_>,
    ffmpeg_bin: &Path,
) -> Result<Vec<(f64, f64)>> {
    decode_chunk_cpu_with_bin_and_deadline(params, ffmpeg_bin, None)
}

/// Decode one CPU chunk using auto-discovered `ffmpeg`.
pub fn decode_chunk_cpu(params: &CpuChunkDecodeParams<'_>) -> Result<Vec<(f64, f64)>> {
    let bin: OsString = find_ffmpeg()?.into_os_string();
    decode_chunk_cpu_with_bin(params, Path::new(&bin))
}

/// Configuration for [`scan_cpu`], [`scan_cpu_with_bin`], and [`scan_cpu_with_runner`].
#[derive(Debug, Clone)]
pub struct CpuScanOptions {
    pub video_path: PathBuf,
    pub duration: f64,
    pub sample_interval: f64,
    pub blackout_threshold: f64,
    pub workers: Option<usize>,
    pub source_fps_num: Option<u64>,
    pub source_fps_den: Option<u64>,
    pub source_fps: Option<f64>,
    pub region: CaptureRegion,
    pub cpu_count_override: Option<usize>,
}

impl CpuScanOptions {
    pub fn new(
        video_path: impl Into<PathBuf>,
        duration: f64,
        sample_interval: f64,
        blackout_threshold: f64,
    ) -> Self {
        Self {
            video_path: video_path.into(),
            duration,
            sample_interval,
            blackout_threshold,
            workers: None,
            source_fps_num: None,
            source_fps_den: None,
            source_fps: None,
            region: CaptureRegion::full_frame(),
            cpu_count_override: None,
        }
    }
}

fn scan_cpu_core<F, P>(
    options: &CpuScanOptions,
    mut progress_callback: Option<&mut P>,
    external_cancel: Option<&AtomicBool>,
    chunk_abort: &AtomicBool,
    chunk_runner: F,
) -> Result<Vec<(f64, f64)>>
where
    F: Fn(&CpuChunkSpec) -> Result<Vec<(f64, f64)>> + Send + Sync,
    P: FnMut(usize, usize, usize) + ?Sized,
{
    if external_cancel.is_some_and(|f| f.load(Ordering::Acquire)) {
        return Err(AllaganEyeError::cancelled("CPU scan cancelled by user"));
    }
    let cpu = options
        .cpu_count_override
        .unwrap_or_else(|| thread::available_parallelism().map(usize::from).unwrap_or(4));
    let plan = plan_cpu_chunks(options.duration, options.sample_interval, cpu)?;
    if plan.timestamps.is_empty() {
        return Ok(Vec::new());
    }
    let total_samples = plan.timestamps.len();
    let worker_count = plan
        .num_chunks
        .min(resolve_workers(options.workers))
        .min(plan.chunks.len());
    let queue = Mutex::new(VecDeque::from(plan.chunks));
    let (tx, rx) = mpsc::channel();
    let mut merged: BTreeMap<u64, (f64, f64)> = BTreeMap::new();
    let (mut completed, mut blackout_count) = (0usize, 0usize);
    let mut first_err: Option<AllaganEyeError> = None;
    let mut fallback_cancel_err: Option<AllaganEyeError> = None;
    let mut cancelled_by_user = false;

    thread::scope(|scope| {
        for _ in 0..worker_count {
            let tx_w = tx.clone();
            let (q_ref, abort_ref, r_ref) = (&queue, chunk_abort, &chunk_runner);
            scope.spawn(move || loop {
                if abort_ref.load(Ordering::Acquire)
                    || external_cancel.is_some_and(|f| f.load(Ordering::Acquire))
                {
                    abort_ref.store(true, Ordering::Release);
                    break;
                }
                let next = q_ref
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .pop_front();
                let Some(spec) = next else { break };
                let res = r_ref(&spec);
                let failed = res.is_err();
                if failed {
                    abort_ref.store(true, Ordering::Release);
                }
                if tx_w.send(res).is_err() || failed {
                    break;
                }
            });
        }
        drop(tx);
        loop {
            if external_cancel.is_some_and(|f| f.load(Ordering::Acquire)) {
                chunk_abort.store(true, Ordering::Release);
                cancelled_by_user = true;
                break;
            }
            let outcome = match rx.recv_timeout(CANCEL_POLL_INTERVAL) {
                Ok(msg) => msg,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            };
            let chunk_results = match outcome {
                Ok(v) => v,
                Err(e) => {
                    if external_cancel.is_some_and(|f| f.load(Ordering::Acquire)) {
                        chunk_abort.store(true, Ordering::Release);
                        cancelled_by_user = true;
                        break;
                    }
                    if e.kind() == ErrorKind::Cancelled {
                        if fallback_cancel_err.is_none() {
                            fallback_cancel_err = Some(e);
                        }
                        continue;
                    }
                    chunk_abort.store(true, Ordering::Release);
                    first_err = Some(e);
                    break;
                }
            };
            for (t, brightness) in chunk_results {
                let key = ts_key(t);
                if let std::collections::btree_map::Entry::Vacant(e) = merged.entry(key) {
                    e.insert((t, brightness));
                    completed += 1;
                    if brightness < options.blackout_threshold {
                        blackout_count += 1;
                    }
                    if let Some(cb) = progress_callback.as_deref_mut() {
                        cb(completed, total_samples, blackout_count);
                    }
                }
            }
        }
    });

    if cancelled_by_user || external_cancel.is_some_and(|f| f.load(Ordering::Acquire)) {
        return Err(AllaganEyeError::cancelled("CPU scan cancelled by user"));
    }
    if let Some(err) = first_err.or(fallback_cancel_err) {
        return Err(err);
    }
    for t in plan.timestamps {
        merged.entry(ts_key(t)).or_insert((t, 255.0));
    }
    let mut out: Vec<(f64, f64)> = merged.into_values().collect();
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    Ok(out)
}

/// Execute chunked parallel CPU Pass 1 scan using an injected chunk runner (first-writer-wins).
pub fn scan_cpu_with_runner<F, P>(
    options: &CpuScanOptions,
    progress_callback: Option<&mut P>,
    chunk_runner: F,
) -> Result<Vec<(f64, f64)>>
where
    F: Fn(&CpuChunkSpec) -> Result<Vec<(f64, f64)>> + Send + Sync,
    P: FnMut(usize, usize, usize) + ?Sized,
{
    let chunk_abort = AtomicBool::new(false);
    scan_cpu_core(options, progress_callback, None, &chunk_abort, chunk_runner)
}

/// Execute chunked parallel CPU Pass 1 scan using an explicit `ffmpeg` binary and optional cancel flag.
pub fn scan_cpu_with_bin_and_cancel<P>(
    options: &CpuScanOptions,
    ffmpeg_bin: &Path,
    progress_callback: Option<&mut P>,
    external_cancel: Option<&AtomicBool>,
) -> Result<Vec<(f64, f64)>>
where
    P: FnMut(usize, usize, usize) + ?Sized,
{
    let chunk_abort = AtomicBool::new(false);
    scan_cpu_core(options, progress_callback, external_cancel, &chunk_abort, |spec| {
        let params = CpuChunkDecodeParams {
            video_path: &options.video_path,
            chunk_start: spec.chunk_start,
            chunk_end: spec.chunk_end,
            sample_interval: options.sample_interval,
            chunk_timestamps: &spec.chunk_timestamps,
            source_fps_num: options.source_fps_num,
            source_fps_den: options.source_fps_den,
            source_fps: options.source_fps,
            is_tail_chunk: spec.is_tail,
            region: options.region.clone(),
        };
        decode_chunk_cpu_with_bin_and_cancel(&params, ffmpeg_bin, None, Some(&chunk_abort))
    })
}

/// Execute chunked parallel CPU Pass 1 scan using an explicit `ffmpeg` binary.
pub fn scan_cpu_with_bin<P>(
    options: &CpuScanOptions,
    ffmpeg_bin: &Path,
    progress_callback: Option<&mut P>,
) -> Result<Vec<(f64, f64)>>
where
    P: FnMut(usize, usize, usize) + ?Sized,
{
    scan_cpu_with_bin_and_cancel(options, ffmpeg_bin, progress_callback, None)
}

/// Execute chunked parallel CPU Pass 1 scan using auto-discovered `ffmpeg` and optional cancel flag.
pub fn scan_cpu_with_cancel<P>(
    options: &CpuScanOptions,
    progress_callback: Option<&mut P>,
    external_cancel: Option<&AtomicBool>,
) -> Result<Vec<(f64, f64)>>
where
    P: FnMut(usize, usize, usize) + ?Sized,
{
    let bin: OsString = find_ffmpeg()?.into_os_string();
    scan_cpu_with_bin_and_cancel(options, Path::new(&bin), progress_callback, external_cancel)
}

/// Execute chunked parallel CPU Pass 1 scan using auto-discovered `ffmpeg`.
pub fn scan_cpu<P>(
    options: &CpuScanOptions,
    progress_callback: Option<&mut P>,
) -> Result<Vec<(f64, f64)>>
where
    P: FnMut(usize, usize, usize) + ?Sized,
{
    scan_cpu_with_cancel(options, progress_callback, None)
}

/// Compute deduplicated, sorted Pass 2 fine-probe timestamps rounded to 4 decimals (`#77`).
pub fn plan_refine_timestamps(blackout_regions: &[(f64, f64)], total_duration: f64) -> Vec<f64> {
    if blackout_regions.is_empty() {
        return Vec::new();
    }
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for &(reg_start, reg_end) in blackout_regions {
        let w_start = (reg_start - REFINE_WINDOW).max(0.0);
        let w_end = (reg_end + REFINE_WINDOW).min(total_duration);
        let mut t = w_start;
        while t < w_end {
            let rounded = (t * 10_000.0).round_ties_even() / 10_000.0;
            if seen.insert(ts_key(rounded)) {
                out.push(rounded);
            }
            t += REFINE_INTERVAL;
        }
    }
    out.sort_by(|a, b| a.total_cmp(b));
    out
}

/// Probe a single frame's brightness, returning `255.0` on decode failure or error.
pub fn probe_single_frame_brightness(
    source: &dyn FrameSource,
    timestamp: f64,
    region: &CaptureRegion,
) -> f64 {
    match source.probe_gray_320x180(timestamp) {
        Ok(Some(raw)) => frame_brightness(&raw, region),
        _ => 255.0,
    }
}

/// Pass 2 fine refinement around candidate blackout regions (`#77`, `#366`).
pub fn refine_blackout_regions<P>(
    source: &dyn FrameSource,
    blackout_regions: &[(f64, f64)],
    blackout_threshold: f64,
    total_duration: f64,
    workers: Option<usize>,
    region: &CaptureRegion,
    mut progress_callback: Option<&mut P>,
) -> Vec<(f64, f64)>
where
    P: FnMut(usize, usize) + ?Sized,
{
    if blackout_regions.is_empty() {
        return Vec::new();
    }
    let sorted_probes = plan_refine_timestamps(blackout_regions, total_duration);
    let total_probes = sorted_probes.len();
    if let Some(cb) = progress_callback.as_deref_mut() {
        cb(0, total_probes);
    }
    let worker_count = resolve_workers(workers).min(total_probes.max(1));
    let queue = Mutex::new(VecDeque::from(sorted_probes));
    let (tx, rx) = mpsc::channel();
    let mut results = Vec::with_capacity(total_probes);

    thread::scope(|scope| {
        for _ in 0..worker_count {
            let tx_w = tx.clone();
            let q_ref = &queue;
            scope.spawn(move || loop {
                let next = q_ref
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .pop_front();
                let Some(t) = next else { break };
                let b = probe_single_frame_brightness(source, t, region);
                if tx_w.send((t, b)).is_err() {
                    break;
                }
            });
        }
        drop(tx);
        for (completed, pair) in rx.into_iter().enumerate() {
            results.push(pair);
            if let Some(cb) = progress_callback.as_deref_mut() {
                cb(completed + 1, total_probes);
            }
        }
    });

    let mut fine_blackout_times: Vec<f64> = results
        .into_iter()
        .filter(|&(_, b)| b < blackout_threshold)
        .map(|(t, _)| t)
        .collect();
    fine_blackout_times.sort_by(|a, b| a.total_cmp(b));
    group_blackout_regions(&fine_blackout_times, REFINE_INTERVAL)
}

/// Compute strided probe timestamps across the early window of a trailing segment (`#797`).
pub fn plan_trailing_probe_points(start: f64, end: f64, min_match_duration: f64) -> Vec<f64> {
    let window_end = (start + min_match_duration).min(end);
    let mut pts = Vec::new();
    let mut t = start + TRAILING_PROBE_STRIDE;
    while t < window_end {
        pts.push(t);
        t += TRAILING_PROBE_STRIDE;
    }
    pts.push(window_end.min(end - 1.0));
    pts.into_iter().filter(|&p| p > start).collect()
}

/// Compute evenly spaced probe timestamps across a leading `unknown` segment,
/// capping spacing to `<= min_match_duration * 0.5` (within `2.0..=150.0` seconds).
pub fn plan_leading_probe_points(start: f64, end: f64, min_match_duration: f64) -> Vec<f64> {
    if !start.is_finite()
        || !end.is_finite()
        || !min_match_duration.is_finite()
        || end <= start
        || min_match_duration <= 0.0
    {
        return Vec::new();
    }
    let span = end - start;
    if !span.is_finite() {
        return Vec::new();
    }
    if span <= 3.0 {
        let mid = start + span * 0.5;
        return if mid > start && mid < end {
            vec![mid]
        } else {
            Vec::new()
        };
    }
    let lo = start + 1.0;
    let hi = end - 1.0;
    let inner = hi - lo;
    let step = (min_match_duration * 0.5).clamp(2.0, 150.0);
    let mut pts = vec![lo];
    let intervals = (inner / step).floor();
    if intervals.is_finite() && intervals > 0.0 && intervals <= 10_000.0 {
        for i in 1..=(intervals as usize) {
            let t = lo + step * (i as f64);
            if t < hi - 1e-6 && pts.last().is_none_or(|&prev| t > prev) {
                pts.push(t);
            }
        }
    }
    if pts.last().is_none_or(|&prev| hi - prev > 1e-6) {
        pts.push(hi);
    }
    pts
}

/// Drop a leading `unknown` segment when a later `fl_match` confirms V2 works and every
/// leading probe returns `Some(false)` (preserves mid-match starts and `None` probes).
pub fn drop_pre_match_leading(
    mut segments: Vec<MatchBoundary>,
    source: &dyn FrameSource,
    min_match_duration: f64,
    stats: Option<&mut DetectionStats>,
) -> Vec<MatchBoundary> {
    if segments.len() < 2
        || segments[0].match_type != "unknown"
        || !(0.0..1.0).contains(&segments[0].start)
        || !segments[1..].iter().any(|m| m.match_type == "fl_match")
    {
        return segments;
    }
    let pts = plan_leading_probe_points(segments[0].start, segments[0].end, min_match_duration);
    if pts.is_empty() {
        return segments;
    }
    for probe_at in pts {
        let raw = source.probe_rgb_hires(probe_at).ok().flatten();
        if has_scorebar_v2(raw.as_deref()) != Some(false) {
            return segments;
        }
    }
    segments.remove(0);
    if let Some(st) = stats {
        let drops = st.filter_drops.get_or_insert_with(BTreeMap::new);
        *drops.entry("pre_match_leading".into()).or_insert(0) += 1;
        if let Some(u) = &mut st.filter_unknown {
            *u = u.saturating_sub(1);
        }
    }
    segments
}

/// Non-destructively flag a trailing `unknown` segment as `post_match = Some(true)` when all
/// early-window V2 scorebar probes return `Some(false)` (`#797`, `#805`).
pub fn flag_post_match_trailing(
    mut segments: Vec<MatchBoundary>,
    source: &dyn FrameSource,
    total_duration: f64,
    min_match_duration: f64,
    stats: Option<&mut DetectionStats>,
) -> Vec<MatchBoundary> {
    if segments.len() < 2 {
        return segments;
    }
    let last = &segments[segments.len() - 1];
    if last.match_type != "unknown" || (last.end - total_duration).abs() >= 1.0 {
        return segments;
    }
    let pts = plan_trailing_probe_points(last.start, last.end, min_match_duration);
    if pts.is_empty() {
        return segments;
    }
    for probe_at in pts {
        let raw = source.probe_rgb_hires(probe_at).ok().flatten();
        if has_scorebar_v2(raw.as_deref()) != Some(false) {
            return segments;
        }
    }
    if let Some(st) = stats {
        let drops = st.filter_drops.get_or_insert_with(BTreeMap::new);
        *drops.entry("post_match_trailing".into()).or_insert(0) += 1;
    }
    if let Some(last_mut) = segments.last_mut() {
        last_mut.post_match = Some(true);
    }
    segments
}

/// Options for [`detect_match_boundaries`] and [`detect_match_boundaries_with_hooks`].
#[derive(Debug, Clone)]
pub struct DetectOptions {
    pub video_path: PathBuf,
    pub duration_hint: Option<f64>,
    pub sample_interval: f64,
    pub blackout_threshold: f64,
    pub min_match_duration: f64,
    pub min_blackout_duration: f64,
    pub use_gpu: bool,
    pub vtuber: bool,
    pub masked: bool,
    pub workers: Option<usize>,
    pub src_resolution: Option<(u32, u32)>,
    pub codec: Option<String>,
    pub gpu_vendor: Option<String>,
    pub source_fps_num: Option<u64>,
    pub source_fps_den: Option<u64>,
    pub source_fps: Option<f64>,
    pub keep_trailing: bool,
    pub live_samples: Option<Vec<(f64, f64)>>,
}

impl DetectOptions {
    pub fn new(video_path: impl Into<PathBuf>) -> Self {
        Self {
            video_path: video_path.into(),
            duration_hint: None,
            sample_interval: 1.0,
            blackout_threshold: 15.0,
            min_match_duration: 300.0,
            min_blackout_duration: 3.0,
            use_gpu: false,
            vtuber: false,
            masked: false,
            workers: None,
            src_resolution: None,
            codec: None,
            gpu_vendor: None,
            source_fps_num: None,
            source_fps_den: None,
            source_fps: None,
            keep_trailing: false,
            live_samples: None,
        }
    }
}

/// Callback receiving the full Pass 1 `(timestamp_s, brightness)` series.
pub type BrightnessCallback<'a> = dyn FnMut(&[(f64, f64)]) + 'a;

/// Optional progress and provenance callbacks emitted by [`detect_match_boundaries`].
#[derive(Default)]
pub struct DetectCallbacks<'a> {
    pub progress: Option<&'a mut dyn FnMut(usize, usize, usize)>,
    pub refine_progress: Option<&'a mut dyn FnMut(usize, usize)>,
    pub scorebar_progress: Option<&'a mut dyn FnMut(usize, usize)>,
    pub chunk_progress: Option<&'a mut dyn FnMut(usize, usize, f64)>,
    pub chunk_dispatch: Option<&'a mut dyn FnMut(usize)>,
    pub brightness: Option<&'a mut BrightnessCallback<'a>>,
    pub masked_fallback: Option<&'a mut dyn FnMut()>,
    pub region: Option<&'a mut dyn FnMut(&RegionTimeline)>,
    pub gpu_usage: Option<&'a mut dyn FnMut(&GpuUsageStatus)>,
    pub boundary_drop: Option<&'a mut dyn FnMut(usize, usize, usize)>,
}

pub type GpuScannerHook<'a> =
    dyn Fn(&GpuScanOptions, &mut GpuScanCallbacks<'_>) -> Result<Vec<(f64, f64)>> + 'a;
pub type CpuScannerHook<'a> =
    dyn Fn(&CpuScanOptions, Option<&mut dyn FnMut(usize, usize, usize)>) -> Result<Vec<(f64, f64)>>
        + 'a;
pub type VtuberTimelineHook<'a> = dyn Fn(
        &DetectOptions,
        Option<&mut dyn FnMut(usize, usize, usize)>,
        Option<&mut DetectionStats>,
    ) -> Option<(Vec<MatchBoundary>, RegionTimeline)>
    + 'a;
pub type Stage0RegionHook<'a> = dyn Fn(&DetectOptions) -> (CaptureRegion, Option<String>) + 'a;
pub type MaskedFallbackHook<'a> = dyn Fn(&DetectOptions, &[(f64, f64)], Option<&mut DetectionStats>) -> Option<(Vec<MatchBoundary>, CaptureRegion)>
    + 'a;

/// Optional dependency-injection hooks (used by tests and `PR 3-3` VTuber/masked modules).
#[derive(Default, Clone, Copy)]
pub struct DetectHooks<'a> {
    pub frame_source: Option<&'a dyn FrameSource>,
    pub gpu_scanner: Option<&'a GpuScannerHook<'a>>,
    pub cpu_scanner: Option<&'a CpuScannerHook<'a>>,
    pub vtuber_timeline: Option<&'a VtuberTimelineHook<'a>>,
    pub stage0_region_resolver: Option<&'a Stage0RegionHook<'a>>,
    pub masked_fallback: Option<&'a MaskedFallbackHook<'a>>,
    pub scorebar_localizer: Option<&'a ScorebarLocalizer>,
    pub cancel: Option<&'a AtomicBool>,
}

/// Run the full match-boundary detection pipeline with optional extension hooks.
pub fn detect_match_boundaries_with_hooks(
    options: &DetectOptions,
    mut stats: Option<&mut DetectionStats>,
    callbacks: &mut DetectCallbacks<'_>,
    hooks: &DetectHooks<'_>,
) -> Result<Vec<MatchBoundary>> {
    let duration_hint = match options.duration_hint {
        Some(d) if d.is_finite() && d > 0.0 => d,
        _ => {
            return Err(AllaganEyeError::video_processing(
                "Cannot determine video duration. Provide duration_hint via probe.",
            ));
        }
    };

    if options.vtuber {
        if let Some(tl_hook) = hooks.vtuber_timeline {
            let has_p = callbacks.progress.is_some();
            let mut vt_p_wrap = |c: usize, t: usize, bc: usize| {
                if let Some(cb) = callbacks.progress.as_deref_mut() {
                    cb(c, t, bc);
                }
            };
            let vt_res = tl_hook(
                options,
                has_p.then_some(&mut vt_p_wrap as &mut dyn FnMut(usize, usize, usize)),
                stats.as_deref_mut(),
            );
            if let Some((bounds, tl_region)) = vt_res {
                if !bounds.is_empty() {
                    if let Some(cb) = callbacks.region.as_deref_mut() {
                        cb(&tl_region);
                    }
                    return Ok(bounds);
                }
            }
        }
    }

    let (detect_region, region_fallback_reason) = if options.vtuber {
        hooks
            .stage0_region_resolver
            .map_or_else(|| (CaptureRegion::full_frame(), None), |f| f(options))
    } else {
        (CaptureRegion::full_frame(), None)
    };

    let cpu_opts = CpuScanOptions {
        video_path: options.video_path.clone(),
        duration: duration_hint,
        sample_interval: options.sample_interval,
        blackout_threshold: options.blackout_threshold,
        workers: options.workers,
        source_fps_num: options.source_fps_num,
        source_fps_den: options.source_fps_den,
        source_fps: options.source_fps,
        region: detect_region.clone(),
        cpu_count_override: None,
    };
    let run_cpu = |callbacks: &mut DetectCallbacks<'_>| {
        let has_p = callbacks.progress.is_some();
        let mut p_wrap = |c: usize, t: usize, bc: usize| {
            if let Some(cb) = callbacks.progress.as_deref_mut() {
                cb(c, t, bc);
            }
        };
        let cb = has_p.then_some(&mut p_wrap as &mut dyn FnMut(usize, usize, usize));
        match hooks.cpu_scanner {
            Some(f) => f(&cpu_opts, cb),
            None => scan_cpu_with_cancel(&cpu_opts, cb, hooks.cancel),
        }
    };

    let pass1_start = Instant::now();
    let seeded_live = if !options.vtuber && !options.masked {
        options.live_samples.as_deref().and_then(|raw| {
            validate_live_samples(raw, duration_hint, options.sample_interval).ok()
        })
    } else {
        None
    };
    let (results, resolved_mode) = if let Some(live) = seeded_live {
        if let Some(cb) = callbacks.progress.as_deref_mut() {
            let bc = live
                .iter()
                .filter(|&&(_, b)| b < options.blackout_threshold)
                .count();
            cb(live.len(), live.len(), bc);
        }
        (live, "Live (OBS)")
    } else if options.use_gpu {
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
            region: detect_region.clone(),
            cpu_count_override: None,
        };
        let gpu_res = {
            let has_p = callbacks.progress.is_some();
            let has_cp = callbacks.chunk_progress.is_some();
            let has_cd = callbacks.chunk_dispatch.is_some();
            let has_gu = callbacks.gpu_usage.is_some();
            let has_bd = callbacks.boundary_drop.is_some();
            let mut p_wrap = |c: usize, t: usize, bc: usize| {
                if let Some(cb) = callbacks.progress.as_deref_mut() {
                    cb(c, t, bc);
                }
            };
            let mut cp_wrap = |d: usize, t: usize, eta: f64| {
                if let Some(cb) = callbacks.chunk_progress.as_deref_mut() {
                    cb(d, t, eta);
                }
            };
            let mut cd_wrap = |n: usize| {
                if let Some(cb) = callbacks.chunk_dispatch.as_deref_mut() {
                    cb(n);
                }
            };
            let mut gu_wrap = |s: &GpuUsageStatus| {
                if let Some(cb) = callbacks.gpu_usage.as_deref_mut() {
                    cb(s);
                }
            };
            let mut bd_wrap = |c: usize, t: usize, d: usize| {
                if let Some(cb) = callbacks.boundary_drop.as_deref_mut() {
                    cb(c, t, d);
                }
            };
            let mut gpu_cbs = GpuScanCallbacks {
                progress: has_p
                    .then_some(&mut p_wrap as &mut dyn FnMut(usize, usize, usize)),
                chunk_progress: has_cp
                    .then_some(&mut cp_wrap as &mut dyn FnMut(usize, usize, f64)),
                chunk_dispatch: has_cd.then_some(&mut cd_wrap as &mut dyn FnMut(usize)),
                gpu_usage: has_gu
                    .then_some(&mut gu_wrap as &mut dyn FnMut(&GpuUsageStatus)),
                boundary_drop: has_bd
                    .then_some(&mut bd_wrap as &mut dyn FnMut(usize, usize, usize)),
            };
            match hooks.gpu_scanner {
                Some(f) => f(&gpu_opts, &mut gpu_cbs),
                None => scan_gpu_with_cancel(&gpu_opts, &mut gpu_cbs, hooks.cancel),
            }
        };
        match gpu_res {
            Ok(r) => (r, "GPU"),
            Err(e) if e.kind() == ErrorKind::VideoProcessing => {
                (run_cpu(callbacks)?, "CPU (GPU fallback)")
            }
            Err(e) => return Err(e),
        }
    } else {
        (run_cpu(callbacks)?, "CPU")
    };
    let pass1_elapsed = pass1_start.elapsed().as_secs_f64();

    if let Some(cb) = callbacks.brightness.as_deref_mut() {
        cb(&results);
    }
    if let Some(st) = stats.as_deref_mut() {
        st.mode = Some(resolved_mode.to_string());
        st.pass1_samples = Some(results.len());
        st.pass1_blackout_frames = Some(
            results
                .iter()
                .filter(|&&(_, b)| b < options.blackout_threshold)
                .count(),
        );
        st.pass1_elapsed_s = Some(pass1_elapsed);
    }

    let pass1_threshold = options.blackout_threshold + BLACKOUT_THRESHOLD_UPPER_MARGIN;
    let mut blackout_times: Vec<f64> = results
        .iter()
        .filter(|&&(_, b)| b < pass1_threshold)
        .map(|&(t, _)| t)
        .collect();
    blackout_times.sort_by(|a, b| a.total_cmp(b));

    if !options.vtuber && (options.masked || blackout_times.is_empty()) {
        if let Some(mf_hook) = hooks.masked_fallback {
            if let Some((masked_segs, masked_reg)) =
                mf_hook(options, &results, stats.as_deref_mut())
            {
                if let Some(cb) = callbacks.masked_fallback.as_deref_mut() {
                    cb();
                }
                if let Some(cb) = callbacks.region.as_deref_mut() {
                    cb(&RegionTimeline {
                        coarse: masked_reg,
                        segments: Vec::new(),
                        fallback_reason: None,
                    });
                }
                return Ok(masked_segs);
            }
            if hooks.cancel.is_some_and(|f| f.load(Ordering::Acquire)) {
                return Err(AllaganEyeError::cancelled("detection cancelled by user"));
            }
        }
    }

    if let Some(cb) = callbacks.region.as_deref_mut() {
        cb(&RegionTimeline {
            coarse: detect_region.clone(),
            segments: Vec::new(),
            fallback_reason: region_fallback_reason,
        });
    }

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

    let owned_source;
    let source: &dyn FrameSource = match hooks.frame_source {
        Some(s) => s,
        None => {
            owned_source = FfmpegFrameSource::new(&options.video_path);
            &owned_source
        }
    };

    let pass2_start = Instant::now();
    let mut refined_regions = refine_blackout_regions(
        source,
        &blackout_regions,
        options.blackout_threshold,
        duration_hint,
        options.workers,
        &detect_region,
        callbacks.refine_progress.as_deref_mut(),
    );
    let pass2_elapsed = pass2_start.elapsed().as_secs_f64();
    if let Some(st) = stats.as_deref_mut() {
        st.pass2_regions = Some(refined_regions.len());
        st.pass2_elapsed_s = Some(pass2_elapsed);
    }

    let mut region_classifications: Option<Vec<String>> = None;
    if let Some((w, h)) = options.src_resolution {
        let sb_opts = ScorebarFilterOptions {
            duration: duration_hint,
            height: scaled_height(w, h),
            workers: options.workers,
            method: Default::default(),
            band_region: detect_region,
            localize: options.vtuber,
            anchor: None,
            localizer: hooks.scorebar_localizer,
        };
        let sb_start = Instant::now();
        let (filtered, cls) = if callbacks.scorebar_progress.is_some() {
            let mut sb_cb = |d: usize, t: usize| {
                if let Some(cb) = callbacks.scorebar_progress.as_deref_mut() {
                    cb(d, t);
                }
            };
            filter_blackouts_with_scorebar(
                source,
                &refined_regions,
                &sb_opts,
                stats.as_deref_mut(),
                Some(&mut sb_cb),
            )
        } else {
            filter_blackouts_with_scorebar(
                source,
                &refined_regions,
                &sb_opts,
                stats.as_deref_mut(),
                None::<&mut fn(usize, usize)>,
            )
        };
        let sb_elapsed = sb_start.elapsed().as_secs_f64();
        refined_regions = filtered;
        region_classifications = Some(cls);
        if let Some(st) = stats.as_deref_mut() {
            st.scorebar_elapsed_s = Some(sb_elapsed);
        }
    }

    let effective_min = options.min_blackout_duration.min(REFINED_MIN_BLACKOUT);
    let mut segments = filter_and_extract_segments(
        &refined_regions,
        duration_hint,
        options.min_match_duration,
        effective_min,
        region_classifications.as_deref(),
        stats.as_deref_mut(),
    );
    if options.src_resolution.is_some() && !options.vtuber {
        if !options.masked {
            segments = drop_pre_match_leading(
                segments,
                source,
                options.min_match_duration,
                stats.as_deref_mut(),
            );
        }
        if !options.keep_trailing {
            segments = flag_post_match_trailing(
                segments,
                source,
                duration_hint,
                options.min_match_duration,
                stats,
            );
        }
    }
    Ok(segments)
}

/// Run match-boundary detection filling any unset PR 3-3 production hooks
/// (VTuber timeline V0-V4, Stage 0 band-region resolver, masked-OBS fallback, and pure-Rust localizer).
///
/// Explicit hooks in `overrides` take precedence over the defaults; `overrides.frame_source`,
/// `gpu_scanner`, `cpu_scanner`, and `scorebar_localizer` are forwarded to the default hooks so
/// integration tests can run the production wiring against synthetic sources.
pub fn detect_match_boundaries_with_defaults(
    options: &DetectOptions,
    stats: Option<&mut DetectionStats>,
    callbacks: &mut DetectCallbacks<'_>,
    overrides: &DetectHooks<'_>,
) -> Result<Vec<MatchBoundary>> {
    let vtuber_hook = |opts: &DetectOptions,
                       cb: Option<&mut dyn FnMut(usize, usize, usize)>,
                       st: Option<&mut DetectionStats>| {
        let dur = opts.duration_hint?;
        let tl_opts = DetectTimelineOptions {
            duration_hint: dur,
            min_match_duration: opts.min_match_duration,
            workers: opts.workers,
        };
        let owned_src;
        let src: &dyn FrameSource = match overrides.frame_source {
            Some(s) => s,
            None => {
                owned_src = FfmpegFrameSource::new(&opts.video_path);
                &owned_src
            }
        };
        let v4_validator = |segs: &[MatchBoundary],
                            anchor: &ScorebarLocalization,
                            workers: Option<usize>,
                            local_st: &mut DetectionStats,
                            d: f64| {
            validate_match_segments(src, segs, anchor, workers, Some(local_st), d, OnAllDrop::Empty)
        };
        detect_matches_timeline_with_source(src, &tl_opts, cb, st, &v4_validator)
    };
    let stage0_hook = |opts: &DetectOptions| {
        let Some(dur) = opts.duration_hint else {
            return (CaptureRegion::full_frame(), Some("consensus_miss".to_string()));
        };
        let owned_src;
        let src: &dyn FrameSource = match overrides.frame_source {
            Some(s) => s,
            None => {
                owned_src = FfmpegFrameSource::new(&opts.video_path);
                &owned_src
            }
        };
        resolve_detect_region(src, dur)
    };
    let masked_hook = |opts: &DetectOptions,
                       brightness: &[(f64, f64)],
                       st: Option<&mut DetectionStats>| {
        let deps = MaskedFallbackDeps {
            frame_source: overrides.frame_source,
            gpu_scanner: overrides.gpu_scanner,
            cpu_scanner: overrides.cpu_scanner,
            scorebar_localizer: overrides.scorebar_localizer,
            cancel: overrides.cancel,
            ..MaskedFallbackDeps::default()
        };
        detect_masked_fallback_with(opts, brightness, st, &deps)
    };
    let merged = DetectHooks {
        frame_source: overrides.frame_source,
        gpu_scanner: overrides.gpu_scanner,
        cpu_scanner: overrides.cpu_scanner,
        vtuber_timeline: overrides.vtuber_timeline.or(Some(&vtuber_hook)),
        stage0_region_resolver: overrides.stage0_region_resolver.or(Some(&stage0_hook)),
        masked_fallback: overrides.masked_fallback.or(Some(&masked_hook)),
        scorebar_localizer: overrides
            .scorebar_localizer
            .or(Some(&default_presence_localizer)),
        cancel: overrides.cancel,
    };
    detect_match_boundaries_with_hooks(options, stats, callbacks, &merged)
}

/// Run the full match-boundary detection pipeline with default production hooks
/// (VTuber timeline V0-V4, Stage 0 band-region resolver, masked-OBS fallback, and pure-Rust localizer).
pub fn detect_match_boundaries(
    options: &DetectOptions,
    stats: Option<&mut DetectionStats>,
    callbacks: &mut DetectCallbacks<'_>,
) -> Result<Vec<MatchBoundary>> {
    detect_match_boundaries_with_defaults(options, stats, callbacks, &DetectHooks::default())
}
