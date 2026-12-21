//! GPU-accelerated chunked parallel match detection (port of `allaganeye/video/gpu_detector.py`).

use std::collections::{BTreeMap, VecDeque};
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use crate::error::{truncate_stderr_tail, AllaganEyeError, Result};
use crate::export::paths::os_path;
use crate::ffmpeg_path::find_ffmpeg;
use crate::video::capture_region::CaptureRegion;
use crate::video::detector_alg::{
    generate_timestamps, resolve_fps_rational, sample_chunk_frames, SEEK_LEAD_SECONDS,
};
use crate::video::probe::read_all_bytes;
use crate::video::scorebar_eval::{SAMPLE_HEIGHT, SAMPLE_WIDTH};

pub const TARGET_CHUNK_WALL_SECS: f64 = 90.0;
pub const MAX_CHUNKS: usize = 32;
pub const MAX_PARALLEL_CAP: usize = 16;
pub const VENDOR_PREFERENCE: &[&str] = &["nvidia", "amd", "intel"];

/// Map `(vendor, codec)` to the FFmpeg hardware decoder name.
///
/// NVIDIA intentionally excludes `vp9` (`#538`/`#549`: `vp9_cuvid` outputs `csp:gbr`
/// and fails swscaler gray conversion on ffmpeg 8.1).
pub fn gpu_decoder_for(vendor: &str, codec: &str) -> Option<&'static str> {
    match vendor {
        "nvidia" => match codec {
            "h264" => Some("h264_cuvid"),
            "hevc" => Some("hevc_cuvid"),
            "av1" => Some("av1_cuvid"),
            "vp8" => Some("vp8_cuvid"),
            "mpeg1video" => Some("mpeg1_cuvid"),
            "mpeg2video" => Some("mpeg2_cuvid"),
            "mpeg4" => Some("mpeg4_cuvid"),
            _ => None,
        },
        "amd" => match codec {
            "h264" => Some("h264"),
            "hevc" => Some("hevc"),
            "av1" => Some("av1"),
            _ => None,
        },
        "intel" => match codec {
            "h264" => Some("h264_qsv"),
            "hevc" => Some("hevc_qsv"),
            "vp9" => Some("vp9_qsv"),
            "av1" => Some("av1_qsv"),
            _ => None,
        },
        _ => None,
    }
}

/// Map GPU vendor to its FFmpeg `-hwaccel` name.
pub fn vendor_hwaccel(vendor: &str) -> Option<&'static str> {
    match vendor {
        "nvidia" => Some("cuda"),
        "amd" => Some("d3d11va"),
        "intel" => Some("qsv"),
        _ => None,
    }
}

/// Return the `-hwaccel_output_format` surface format for hwaccels requiring `hwdownload`.
pub fn hwaccel_output_format(hwaccel: &str) -> Option<&'static str> {
    match hwaccel {
        "d3d11va" => Some("d3d11"),
        "qsv" => Some("qsv"),
        _ => None,
    }
}

/// Resolve the GPU vendor from an optional request and probed available vendors (`#546`).
pub fn select_gpu_vendor<S: AsRef<str>>(requested: Option<&str>, available: &[S]) -> Option<String> {
    match requested {
        None | Some("") | Some("auto") => VENDOR_PREFERENCE
            .iter()
            .find(|pref| {
                vendor_hwaccel(pref).is_some() && available.iter().any(|a| a.as_ref() == **pref)
            })
            .map(|pref| (*pref).to_string()),
        Some(req) => available
            .iter()
            .any(|a| a.as_ref() == req)
            .then(|| req.to_string()),
    }
}

/// Honest GPU decode verification status derived from FFmpeg stderr (`#842 P3`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GpuUsageStatus {
    Active { decoder: String },
    RequestedUnconfirmed { hwaccel: &'static str },
    NotActive,
}

impl GpuUsageStatus {
    /// Format the log message matching `allaganeye/video/gpu_detector.py:_check_gpu_usage`.
    pub fn format_log_message(&self, codec: Option<&str>) -> String {
        let codec_label = codec.filter(|c| !c.is_empty()).unwrap_or("unknown");
        match self {
            Self::Active { decoder } => format!("GPU decode active: {decoder}"),
            Self::RequestedUnconfirmed { hwaccel } => format!(
                "GPU hwaccel '{hwaccel}' requested for codec '{codec_label}' \
                 (decode path unconfirmed from stderr; CPU fallback not distinguishable here)"
            ),
            Self::NotActive => format!(
                "GPU acceleration not active for codec '{codec_label}', falling back to CPU decode"
            ),
        }
    }
}

/// Classify GPU acceleration status from FFmpeg stderr without over-claiming (`#842 P3`).
pub fn classify_gpu_usage(stderr_text: &str, expected_decoder: Option<&str>) -> GpuUsageStatus {
    if let Some(dec) = expected_decoder.filter(|d| !d.is_empty()) {
        if stderr_text.contains(dec) {
            return GpuUsageStatus::Active {
                decoder: dec.to_string(),
            };
        }
    }
    let lowered = stderr_text.to_lowercase();
    if lowered.contains("d3d11va") {
        GpuUsageStatus::RequestedUnconfirmed { hwaccel: "d3d11va" }
    } else if lowered.contains("qsv") {
        GpuUsageStatus::RequestedUnconfirmed { hwaccel: "qsv" }
    } else if lowered.contains("cuda") {
        GpuUsageStatus::RequestedUnconfirmed { hwaccel: "cuda" }
    } else if lowered.contains("hwaccel") {
        GpuUsageStatus::RequestedUnconfirmed {
            hwaccel: "hwaccel auto",
        }
    } else {
        GpuUsageStatus::NotActive
    }
}

/// Planned metadata for a single GPU decode chunk aligned to the global grid (`#392`).
#[derive(Debug, Clone, PartialEq)]
pub struct GpuChunkSpec {
    pub chunk_start: f64,
    pub chunk_end: f64,
    pub chunk_timestamps: Vec<f64>,
    pub is_tail: bool,
}

/// Dynamic chunk plan produced by [`plan_gpu_chunks`].
#[derive(Debug, Clone, PartialEq)]
pub struct GpuChunkPlan {
    pub max_parallel: usize,
    pub chunks: Vec<GpuChunkSpec>,
    pub reported_num_chunks: usize,
    pub total_expected: usize,
}

/// Partition `[0, duration)` into dynamically scaled chunks aligned with `generate_timestamps`.
pub fn plan_gpu_chunks(
    duration: f64,
    sample_interval: f64,
    cpu_count: usize,
) -> Result<GpuChunkPlan> {
    let max_parallel = (if cpu_count == 0 { 4 } else { cpu_count }).min(MAX_PARALLEL_CAP);
    let target_from_duration = if duration > 0.0 && duration.is_finite() {
        (duration / TARGET_CHUNK_WALL_SECS).ceil() as usize
    } else {
        1
    };
    let raw_chunks = max_parallel.max(target_from_duration).min(MAX_CHUNKS);
    let chunk_duration = duration / raw_chunks as f64;
    let global_grid = generate_timestamps(duration, sample_interval)?;

    let mut chunks = Vec::new();
    for i in 0..raw_chunks {
        let chunk_start = i as f64 * chunk_duration;
        let chunk_end = ((i + 1) as f64 * chunk_duration).min(duration);
        let chunk_timestamps: Vec<f64> = global_grid
            .iter()
            .copied()
            .filter(|&t| t >= chunk_start && t < chunk_end)
            .collect();
        let is_tail = chunk_end >= duration - 1.0;
        if !chunk_timestamps.is_empty() {
            chunks.push(GpuChunkSpec {
                chunk_start,
                chunk_end,
                chunk_timestamps,
                is_tail,
            });
        }
    }

    let reported_num_chunks = chunks.len().max(1);
    let total_expected = global_grid.len().max(1);
    Ok(GpuChunkPlan {
        max_parallel,
        chunks,
        reported_num_chunks,
        total_expected,
    })
}

/// Compute chunk decode watchdog/wait deadline: `max(300, int(max(0, chunk_duration) * 2))`s.
pub fn chunk_decode_deadline_secs(chunk_duration: f64) -> u64 {
    ((chunk_duration.max(0.0) * 2.0) as u64).max(300)
}

/// Parameters for decoding a single chunk via FFmpeg dual-seek + `select` filter (`#576`).
#[derive(Debug, Clone)]
pub struct GpuChunkDecodeParams<'a> {
    pub video_path: &'a Path,
    pub chunk_start: f64,
    pub chunk_end: f64,
    pub sample_interval: f64,
    pub codec: Option<&'a str>,
    pub chunk_timestamps: &'a [f64],
    pub vendor: Option<&'a str>,
    pub source_fps_num: Option<u64>,
    pub source_fps_den: Option<u64>,
    pub source_fps: Option<f64>,
    pub is_tail_chunk: bool,
    pub region: CaptureRegion,
}

/// Build FFmpeg argv for dual-seek GPU chunk decoding (matching `_decode_chunk_v2`).
pub fn build_gpu_chunk_args(
    params: &GpuChunkDecodeParams<'_>,
    fps_num: u64,
    fps_den: u64,
) -> Vec<OsString> {
    let chunk_duration = params.chunk_end - params.chunk_start;
    let n_step = ((params.sample_interval * fps_num as f64 / fps_den.max(1) as f64)
        .round_ties_even() as i64)
        .max(1) as u64;
    let input_seek = (params.chunk_start - SEEK_LEAD_SECONDS).max(0.0);
    let output_seek = params.chunk_start - input_seek;

    let mut decoder: Option<&'static str> = None;
    let mut hwaccel_name: Option<&'static str> = None;
    if let (Some(v), Some(c)) = (
        params.vendor.filter(|s| !s.is_empty()),
        params.codec.filter(|s| !s.is_empty()),
    ) {
        decoder = gpu_decoder_for(v, c);
        hwaccel_name = vendor_hwaccel(v);
    }
    if decoder.is_none() && params.vendor.is_none() {
        if let Some(dec) = params.codec.and_then(|c| gpu_decoder_for("nvidia", c)) {
            decoder = Some(dec);
            hwaccel_name = Some("cuda");
        }
    }

    let surface_fmt = hwaccel_name.and_then(hwaccel_output_format);
    let vf_prefix = if surface_fmt.is_some() {
        "hwdownload,format=nv12,"
    } else {
        ""
    };

    let mut args = Vec::with_capacity(24);
    if let (Some(dec), Some(hw)) = (decoder, hwaccel_name) {
        args.push(OsString::from("-hwaccel"));
        args.push(OsString::from(hw));
        if let Some(fmt) = surface_fmt {
            args.push(OsString::from("-hwaccel_output_format"));
            args.push(OsString::from(fmt));
        }
        args.push(OsString::from("-c:v"));
        args.push(OsString::from(dec));
    } else {
        args.push(OsString::from("-hwaccel"));
        args.push(OsString::from("auto"));
    }

    args.extend([
        OsString::from("-ss"),
        OsString::from(format!("{input_seek}")),
        OsString::from("-i"),
        os_path(params.video_path).into_os_string(),
        OsString::from("-ss"),
        OsString::from(format!("{output_seek}")),
        OsString::from("-t"),
        OsString::from(format!("{chunk_duration}")),
        OsString::from("-fps_mode"),
        OsString::from("passthrough"),
        OsString::from("-vf"),
        OsString::from(format!(
            "{vf_prefix}select='not(mod(n\\,{n_step}))',scale={SAMPLE_WIDTH}:{SAMPLE_HEIGHT},format=gray"
        )),
        OsString::from("-f"),
        OsString::from("rawvideo"),
        OsString::from("-pix_fmt"),
        OsString::from("gray"),
        OsString::from("pipe:1"),
    ]);
    args
}

/// Decode one GPU chunk using an explicit `ffmpeg` binary and optional deadline override.
pub fn decode_chunk_with_bin_and_deadline(
    params: &GpuChunkDecodeParams<'_>,
    ffmpeg_bin: &Path,
    deadline_override: Option<Duration>,
) -> Result<(Vec<(f64, f64)>, String)> {
    let (fps_num, fps_den) =
        resolve_fps_rational(params.source_fps_num, params.source_fps_den, params.source_fps)?;
    let args = build_gpu_chunk_args(params, fps_num, fps_den);
    let arg_refs: Vec<&OsStr> = args.iter().map(OsString::as_os_str).collect();
    let deadline = deadline_override.unwrap_or_else(|| {
        Duration::from_secs(chunk_decode_deadline_secs(params.chunk_end - params.chunk_start))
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
                "GPU decode v2 failed to spawn: {e}"
            )));
        }
    };

    let Some(mut stdout) = raw_child.stdout.take() else {
        let _ = raw_child.kill();
        let _ = raw_child.wait();
        return Err(AllaganEyeError::video_processing("ffmpeg stdout not available"));
    };
    let stderr_handle = read_all_bytes(raw_child.stderr.take());

    let child: Arc<Mutex<Child>> = Arc::new(Mutex::new(raw_child));
    let done = Arc::new((Mutex::new(false), Condvar::new()));
    let watchdog_fired = Arc::new(AtomicBool::new(false));
    let child_wd = Arc::clone(&child);
    let done_wd = Arc::clone(&done);
    let fired_wd = Arc::clone(&watchdog_fired);
    let watchdog_handle = thread::spawn(move || {
        let (lock, cvar) = &*done_wd;
        let guard = lock.lock().unwrap_or_else(PoisonError::into_inner);
        let (guard, _) = cvar
            .wait_timeout_while(guard, deadline, |finished| !*finished)
            .unwrap_or_else(PoisonError::into_inner);
        if !*guard {
            fired_wd.store(true, Ordering::SeqCst);
            let mut c = child_wd.lock().unwrap_or_else(PoisonError::into_inner);
            let _ = c.kill();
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
        let mut guard = lock.lock().unwrap_or_else(PoisonError::into_inner);
        *guard = true;
        cvar.notify_all();
    }
    let _ = watchdog_handle.join();
    let stderr_text = String::from_utf8_lossy(&stderr_handle.join().unwrap_or_default()).into_owned();

    if watchdog_fired.load(Ordering::SeqCst) {
        return Err(AllaganEyeError::video_processing(format!(
            "GPU decode v2 watchdog timed out for chunk {}",
            params.chunk_start
        )));
    }
    if wait_timed_out {
        return Err(AllaganEyeError::video_processing(format!(
            "GPU decode v2 timed out for chunk {}",
            params.chunk_start
        )));
    }
    let results = sample_res?;
    match exit_status {
        Some(st) if st.success() => Ok((results, stderr_text)),
        status => {
            let mut cmd_display = vec![ffmpeg_bin.to_string_lossy().into_owned()];
            cmd_display.extend(args.iter().map(|a| a.to_string_lossy().into_owned()));
            let return_code = status
                .and_then(|s| s.code())
                .map_or_else(|| "unknown".to_string(), |c| c.to_string());
            Err(AllaganEyeError::video_processing("GPU decode v2 failed")
                .with_context("command", cmd_display.join(" "))
                .with_context("return_code", return_code)
                .with_context("chunk", format!("{:.1}-{:.1}", params.chunk_start, params.chunk_end))
                .with_context("stderr_tail", truncate_stderr_tail(&stderr_text)))
        }
    }
}

pub(crate) fn wait_with_deadline(
    child: &Arc<Mutex<Child>>,
    deadline: Duration,
    kill_immediately: bool,
) -> (Option<ExitStatus>, bool) {
    if kill_immediately {
        let mut c = child.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = c.kill();
        return (c.wait().ok(), false);
    }
    let start = Instant::now();
    loop {
        let polled = child.lock().unwrap_or_else(PoisonError::into_inner).try_wait();
        match polled {
            Ok(Some(st)) => return (Some(st), false),
            Ok(None) if start.elapsed() >= deadline => {
                let mut c = child.lock().unwrap_or_else(PoisonError::into_inner);
                let _ = c.kill();
                return (c.wait().ok(), true);
            }
            Ok(None) => thread::sleep(Duration::from_millis(10)),
            Err(_) => return (None, false),
        }
    }
}

/// Decode one GPU chunk using an explicit `ffmpeg` binary and default scaled deadline.
pub fn decode_chunk_with_bin(
    params: &GpuChunkDecodeParams<'_>,
    ffmpeg_bin: &Path,
) -> Result<(Vec<(f64, f64)>, String)> {
    decode_chunk_with_bin_and_deadline(params, ffmpeg_bin, None)
}

/// Decode one GPU chunk using auto-discovered `ffmpeg`.
pub fn decode_chunk(params: &GpuChunkDecodeParams<'_>) -> Result<(Vec<(f64, f64)>, String)> {
    let bin: OsString = find_ffmpeg()?.into_os_string();
    decode_chunk_with_bin(params, Path::new(&bin))
}

/// Configuration for [`scan_gpu`], [`scan_gpu_with_bin`], and [`scan_gpu_with_runner`].
#[derive(Debug, Clone)]
pub struct GpuScanOptions {
    pub video_path: PathBuf,
    pub duration: f64,
    pub sample_interval: f64,
    pub blackout_threshold: f64,
    pub codec: Option<String>,
    pub vendor: Option<String>,
    pub source_fps_num: Option<u64>,
    pub source_fps_den: Option<u64>,
    pub source_fps: Option<f64>,
    pub region: CaptureRegion,
    pub cpu_count_override: Option<usize>,
}

impl GpuScanOptions {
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
            codec: None,
            vendor: None,
            source_fps_num: None,
            source_fps_den: None,
            source_fps: None,
            region: CaptureRegion::full_frame(),
            cpu_count_override: None,
        }
    }
}

/// Optional callbacks invoked during GPU chunked scanning (`#333`, `#437`, `#439`, `#842`).
#[derive(Default)]
pub struct GpuScanCallbacks<'a> {
    pub progress: Option<&'a mut dyn FnMut(usize, usize, usize)>,
    pub chunk_progress: Option<&'a mut dyn FnMut(usize, usize, f64)>,
    pub chunk_dispatch: Option<&'a mut dyn FnMut(usize)>,
    pub gpu_usage: Option<&'a mut dyn FnMut(&GpuUsageStatus)>,
    pub boundary_drop: Option<&'a mut dyn FnMut(usize, usize, usize)>,
}

/// Execute chunked parallel GPU scanning using an injected per-chunk runner.
pub fn scan_gpu_with_runner<F>(
    options: &GpuScanOptions,
    callbacks: &mut GpuScanCallbacks<'_>,
    chunk_runner: F,
) -> Result<Vec<(f64, f64)>>
where
    F: Fn(&GpuChunkSpec) -> Result<(Vec<(f64, f64)>, String)> + Send + Sync,
{
    let cpu_count = options
        .cpu_count_override
        .unwrap_or_else(|| thread::available_parallelism().map(usize::from).unwrap_or(4));
    let plan = plan_gpu_chunks(options.duration, options.sample_interval, cpu_count)?;
    let lookup_vendor = options
        .vendor
        .as_deref()
        .filter(|v| !v.is_empty() && vendor_hwaccel(v).is_some())
        .unwrap_or("nvidia");
    let expected_decoder = options
        .codec
        .as_deref()
        .filter(|c| !c.is_empty())
        .and_then(|c| gpu_decoder_for(lookup_vendor, c));

    let scan_start = Instant::now();
    if let Some(cb) = callbacks.chunk_dispatch.as_deref_mut() {
        cb(plan.reported_num_chunks);
    }

    let queue = Mutex::new(VecDeque::from(plan.chunks.clone()));
    let cancelled = AtomicBool::new(false);
    let (tx, rx) = mpsc::channel();
    let worker_count = plan.max_parallel.min(plan.chunks.len());
    let mut merged: BTreeMap<u64, (f64, f64)> = BTreeMap::new();
    let mut completed = 0usize;
    let mut blackout_count = 0usize;
    let mut chunks_done = 0usize;
    let mut fallback_checked = false;
    let mut gpu_failed = false;

    thread::scope(|scope| {
        for _ in 0..worker_count {
            let tx_w = tx.clone();
            let queue_ref = &queue;
            let cancel_ref = &cancelled;
            let runner_ref = &chunk_runner;
            scope.spawn(move || loop {
                if cancel_ref.load(Ordering::Acquire) {
                    break;
                }
                let next = queue_ref
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .pop_front();
                let Some(spec) = next else { break };
                let result = runner_ref(&spec);
                let failed = result.is_err();
                if failed {
                    cancel_ref.store(true, Ordering::Release);
                }
                if tx_w.send(result).is_err() || failed {
                    break;
                }
            });
        }
        drop(tx);

        for outcome in rx {
            let (chunk_results, stderr_text) = match outcome {
                Ok(pair) => pair,
                Err(_) => {
                    cancelled.store(true, Ordering::Release);
                    gpu_failed = true;
                    break;
                }
            };
            if !fallback_checked {
                fallback_checked = true;
                let status = classify_gpu_usage(&stderr_text, expected_decoder);
                if let Some(cb) = callbacks.gpu_usage.as_deref_mut() {
                    cb(&status);
                }
            }
            chunks_done += 1;
            if let Some(cb) = callbacks.chunk_progress.as_deref_mut() {
                let elapsed = scan_start.elapsed().as_secs_f64();
                let remaining = plan.reported_num_chunks.saturating_sub(chunks_done);
                let eta = if remaining > 0 {
                    elapsed * remaining as f64 / chunks_done as f64
                } else {
                    0.0
                };
                cb(chunks_done, plan.reported_num_chunks, eta);
            }
            for (t, brightness) in chunk_results {
                let key = if t == 0.0 { 0.0_f64.to_bits() } else { t.to_bits() };
                merged.insert(key, (t, brightness));
                completed += 1;
                if brightness < options.blackout_threshold {
                    blackout_count += 1;
                }
                if let Some(cb) = callbacks.progress.as_deref_mut() {
                    cb(completed, plan.total_expected, blackout_count);
                }
            }
        }
    });

    if gpu_failed {
        return Err(AllaganEyeError::video_processing(
            "GPU decode failed, falling back to CPU",
        ));
    }
    if completed < plan.total_expected {
        let dropped = plan.total_expected - completed;
        if let Some(cb) = callbacks.boundary_drop.as_deref_mut() {
            cb(completed, plan.total_expected, dropped);
        }
        if let Some(cb) = callbacks.progress.as_deref_mut() {
            cb(plan.total_expected, plan.total_expected, blackout_count);
        }
    }

    let mut out: Vec<(f64, f64)> = merged.into_values().collect();
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    Ok(out)
}

/// Execute chunked parallel GPU scanning using an explicit `ffmpeg` binary.
pub fn scan_gpu_with_bin(
    options: &GpuScanOptions,
    ffmpeg_bin: &Path,
    callbacks: &mut GpuScanCallbacks<'_>,
) -> Result<Vec<(f64, f64)>> {
    scan_gpu_with_runner(options, callbacks, |spec| {
        let params = GpuChunkDecodeParams {
            video_path: &options.video_path,
            chunk_start: spec.chunk_start,
            chunk_end: spec.chunk_end,
            sample_interval: options.sample_interval,
            codec: options.codec.as_deref(),
            chunk_timestamps: &spec.chunk_timestamps,
            vendor: options.vendor.as_deref(),
            source_fps_num: options.source_fps_num,
            source_fps_den: options.source_fps_den,
            source_fps: options.source_fps,
            is_tail_chunk: spec.is_tail,
            region: options.region.clone(),
        };
        decode_chunk_with_bin(&params, ffmpeg_bin)
    })
}

/// Execute chunked parallel GPU scanning using auto-discovered `ffmpeg`.
pub fn scan_gpu(
    options: &GpuScanOptions,
    callbacks: &mut GpuScanCallbacks<'_>,
) -> Result<Vec<(f64, f64)>> {
    let bin: OsString = find_ffmpeg()?.into_os_string();
    scan_gpu_with_bin(options, Path::new(&bin), callbacks)
}
