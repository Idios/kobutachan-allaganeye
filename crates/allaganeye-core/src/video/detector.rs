//! CPU Pass 1 chunk scan, Pass 2 fine refinement, and post-match trailing flag
//! (port of stage helpers in `allaganeye/video/detector.py`).
//!
//! Pure algorithms live in `detector_alg`; GPU scan in `gpu_detector`; scorebar filtering in `scorebar`.
//! `PR 3-2d2` adds `detect_match_boundaries*` orchestration with `PR 3-3` extension hooks.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use crate::error::{AllaganEyeError, Result};
use crate::export::paths::os_path;
use crate::ffmpeg_path::find_ffmpeg;
use crate::video::capture_region::CaptureRegion;
use crate::video::detector_alg::{
    frame_brightness, generate_timestamps, group_blackout_regions, resolve_fps_rational,
    sample_chunk_frames, DetectionStats, MatchBoundary, REFINE_INTERVAL, REFINE_WINDOW,
    SEEK_LEAD_SECONDS, TRAILING_PROBE_STRIDE,
};
use crate::video::frame_source::FrameSource;
use crate::video::gpu_detector::{chunk_decode_deadline_secs, wait_with_deadline};
use crate::video::probe::read_all_bytes;
use crate::video::scorebar::resolve_workers;
use crate::video::scorebar_eval::{has_scorebar_v2, SAMPLE_HEIGHT, SAMPLE_WIDTH};

pub const CPU_CHUNK_CAP: usize = 32;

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

/// Decode one CPU chunk using an explicit `ffmpeg` binary and optional deadline override.
///
/// Watchdog kill, wait timeout, and non-zero exit degrade gracefully to `255.0` per frame (`#842`);
/// dynamic VFR frame-count mismatch and missing `ffmpeg` propagate as errors.
pub fn decode_chunk_cpu_with_bin_and_deadline(
    params: &CpuChunkDecodeParams<'_>,
    ffmpeg_bin: &Path,
    deadline_override: Option<Duration>,
) -> Result<Vec<(f64, f64)>> {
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
    let done = Arc::new((Mutex::new(false), Condvar::new()));
    let watchdog_fired = Arc::new(AtomicBool::new(false));
    let (child_wd, done_wd, fired_wd) = (
        Arc::clone(&child),
        Arc::clone(&done),
        Arc::clone(&watchdog_fired),
    );
    let watchdog_handle = thread::spawn(move || {
        let (lock, cvar) = &*done_wd;
        let guard = lock.lock().unwrap_or_else(PoisonError::into_inner);
        let (guard, _) = cvar
            .wait_timeout_while(guard, deadline, |finished| !*finished)
            .unwrap_or_else(PoisonError::into_inner);
        if !*guard {
            fired_wd.store(true, Ordering::SeqCst);
            let _ = child_wd.lock().unwrap_or_else(PoisonError::into_inner).kill();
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

    let (exit_status, wait_timed_out) = wait_with_deadline(&child, deadline, sample_res.is_err());
    {
        let (lock, cvar) = &*done;
        *lock.lock().unwrap_or_else(PoisonError::into_inner) = true;
        cvar.notify_all();
    }
    let _ = watchdog_handle.join();
    let _ = stderr_handle.join();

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

/// Execute chunked parallel CPU Pass 1 scan using an injected chunk runner (first-writer-wins).
pub fn scan_cpu_with_runner<F, P>(
    options: &CpuScanOptions,
    mut progress_callback: Option<&mut P>,
    chunk_runner: F,
) -> Result<Vec<(f64, f64)>>
where
    F: Fn(&CpuChunkSpec) -> Result<Vec<(f64, f64)>> + Send + Sync,
    P: FnMut(usize, usize, usize) + ?Sized,
{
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
    let cancelled = AtomicBool::new(false);
    let (tx, rx) = mpsc::channel();
    let mut merged: BTreeMap<u64, (f64, f64)> = BTreeMap::new();
    let (mut completed, mut blackout_count) = (0usize, 0usize);
    let mut first_err: Option<AllaganEyeError> = None;

    thread::scope(|scope| {
        for _ in 0..worker_count {
            let tx_w = tx.clone();
            let (q_ref, c_ref, r_ref) = (&queue, &cancelled, &chunk_runner);
            scope.spawn(move || loop {
                if c_ref.load(Ordering::Acquire) {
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
                    c_ref.store(true, Ordering::Release);
                }
                if tx_w.send(res).is_err() || failed {
                    break;
                }
            });
        }
        drop(tx);
        for outcome in rx {
            let chunk_results = match outcome {
                Ok(v) => v,
                Err(e) => {
                    cancelled.store(true, Ordering::Release);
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

    if let Some(err) = first_err {
        return Err(err);
    }
    for t in plan.timestamps {
        merged.entry(ts_key(t)).or_insert((t, 255.0));
    }
    let mut out: Vec<(f64, f64)> = merged.into_values().collect();
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    Ok(out)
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
    scan_cpu_with_runner(options, progress_callback, |spec| {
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
        decode_chunk_cpu_with_bin(&params, ffmpeg_bin)
    })
}

/// Execute chunked parallel CPU Pass 1 scan using auto-discovered `ffmpeg`.
pub fn scan_cpu<P>(
    options: &CpuScanOptions,
    progress_callback: Option<&mut P>,
) -> Result<Vec<(f64, f64)>>
where
    P: FnMut(usize, usize, usize) + ?Sized,
{
    let bin: OsString = find_ffmpeg()?.into_os_string();
    scan_cpu_with_bin(options, Path::new(&bin), progress_callback)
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
