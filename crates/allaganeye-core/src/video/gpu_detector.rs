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

use crate::error::{truncate_stderr_tail, AllaganEyeError, ErrorKind, Result};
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
pub const WSL2_MAX_PARALLEL_CAP: usize = 4;
pub const VENDOR_PREFERENCE: &[&str] = &["nvidia", "amd", "intel"];
const CANCEL_POLL_INTERVAL: Duration = Duration::from_millis(100);

/// Return `true` when a Linux `/proc/version` string identifies a WSL2 kernel.
pub fn is_wsl2_kernel_version(proc_version: &str) -> bool {
    let lower = proc_version.to_ascii_lowercase();
    lower.contains("microsoft") || lower.contains("wsl")
}

/// Return `true` when running inside WSL2 (always `false` on non-Linux hosts).
pub fn running_on_wsl2() -> bool {
    #[cfg(target_os = "linux")]
    {
        std::fs::read_to_string("/proc/version")
            .ok()
            .is_some_and(|v| is_wsl2_kernel_version(&v))
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

/// Kill child `ffmpeg` if the parent process (or spawning thread on Linux) exits.
///
/// Only attach this at same-thread spawn-and-wait sites; moving the `Child` to
/// another thread would fire `SIGKILL` when the spawning thread returns.
#[cfg(target_os = "linux")]
pub(crate) fn configure_parent_death_signal(cmd: &mut Command) {
    use std::os::unix::process::CommandExt;

    extern "C" {
        fn prctl(option: std::ffi::c_int, ...) -> std::ffi::c_int;
        fn getppid() -> std::ffi::c_int;
        fn _exit(status: std::ffi::c_int) -> !;
    }

    const PR_SET_PDEATHSIG: std::ffi::c_int = 1;
    const SIGKILL: std::ffi::c_ulong = 9;
    let parent_pid = std::process::id() as std::ffi::c_int;
    // SAFETY: `pre_exec` runs between fork and exec in the child process;
    // `prctl`, `getppid`, and `_exit` are async-signal-safe calls.
    unsafe {
        cmd.pre_exec(move || {
            if prctl(
                PR_SET_PDEATHSIG,
                SIGKILL,
                0 as std::ffi::c_ulong,
                0 as std::ffi::c_ulong,
                0 as std::ffi::c_ulong,
            ) != 0
            {
                return Err(io::Error::last_os_error());
            }
            if getppid() != parent_pid {
                _exit(128 + 9);
            }
            Ok(())
        });
    }
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn configure_parent_death_signal(cmd: &mut Command) {
    let _ = cmd;
}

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

/// Partition `[0, duration)` into dynamically scaled chunks with an explicit concurrency cap.
pub fn plan_gpu_chunks_with_cap(
    duration: f64,
    sample_interval: f64,
    cpu_count: usize,
    parallel_cap: usize,
) -> Result<GpuChunkPlan> {
    let eff_cap = parallel_cap.clamp(1, MAX_PARALLEL_CAP);
    let max_parallel = (if cpu_count == 0 { 4 } else { cpu_count }).min(eff_cap);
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

/// Partition `[0, duration)` into dynamically scaled chunks aligned with `generate_timestamps`.
pub fn plan_gpu_chunks(
    duration: f64,
    sample_interval: f64,
    cpu_count: usize,
) -> Result<GpuChunkPlan> {
    plan_gpu_chunks_with_cap(duration, sample_interval, cpu_count, MAX_PARALLEL_CAP)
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

/// Decode one GPU chunk using an explicit `ffmpeg` binary, optional deadline override,
/// and optional abort flag.
pub fn decode_chunk_with_bin_and_cancel(
    params: &GpuChunkDecodeParams<'_>,
    ffmpeg_bin: &Path,
    deadline_override: Option<Duration>,
    cancel_flag: Option<&AtomicBool>,
) -> Result<(Vec<(f64, f64)>, String)> {
    if cancel_flag.is_some_and(|f| f.load(Ordering::Acquire)) {
        return Err(AllaganEyeError::cancelled("GPU decode cancelled"));
    }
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
    let done = (Mutex::new(false), Condvar::new());
    let watchdog_fired = AtomicBool::new(false);
    let aborted_by_cancel = AtomicBool::new(false);

    let (sample_res, exit_status, wait_timed_out) = thread::scope(|scope| {
        let child_wd = Arc::clone(&child);
        let done_wd = &done;
        let fired_wd = &watchdog_fired;
        let cancel_wd = &aborted_by_cancel;
        let started_wd = Instant::now();
        let watchdog_handle = scope.spawn(move || {
            let (lock, cvar) = done_wd;
            let mut guard = lock.lock().unwrap_or_else(PoisonError::into_inner);
            while !*guard {
                if cancel_flag.is_some_and(|f| f.load(Ordering::Acquire)) {
                    cancel_wd.store(true, Ordering::SeqCst);
                    let mut c = child_wd.lock().unwrap_or_else(PoisonError::into_inner);
                    let _ = c.kill();
                    break;
                }
                let elapsed = started_wd.elapsed();
                if elapsed >= deadline {
                    fired_wd.store(true, Ordering::SeqCst);
                    let mut c = child_wd.lock().unwrap_or_else(PoisonError::into_inner);
                    let _ = c.kill();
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
            let mut guard = lock.lock().unwrap_or_else(PoisonError::into_inner);
            *guard = true;
            cvar.notify_all();
        }
        let _ = watchdog_handle.join();
        (sample_res, exit_status, wait_timed_out)
    });
    let stderr_text = String::from_utf8_lossy(&stderr_handle.join().unwrap_or_default()).into_owned();

    if aborted_by_cancel.load(Ordering::SeqCst)
        || cancel_flag.is_some_and(|f| f.load(Ordering::Acquire))
    {
        return Err(AllaganEyeError::cancelled(format!(
            "GPU decode v2 cancelled for chunk {}",
            params.chunk_start
        )));
    }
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

/// Decode one GPU chunk using an explicit `ffmpeg` binary and optional deadline override.
pub fn decode_chunk_with_bin_and_deadline(
    params: &GpuChunkDecodeParams<'_>,
    ffmpeg_bin: &Path,
    deadline_override: Option<Duration>,
) -> Result<(Vec<(f64, f64)>, String)> {
    decode_chunk_with_bin_and_cancel(params, ffmpeg_bin, deadline_override, None)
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

fn scan_gpu_core<F>(
    options: &GpuScanOptions,
    callbacks: &mut GpuScanCallbacks<'_>,
    external_cancel: Option<&AtomicBool>,
    chunk_abort: &AtomicBool,
    chunk_runner: F,
) -> Result<Vec<(f64, f64)>>
where
    F: Fn(&GpuChunkSpec) -> Result<(Vec<(f64, f64)>, String)> + Send + Sync,
{
    if external_cancel.is_some_and(|f| f.load(Ordering::Acquire)) {
        return Err(AllaganEyeError::cancelled("GPU scan cancelled by user"));
    }
    let cpu_count = options
        .cpu_count_override
        .unwrap_or_else(|| thread::available_parallelism().map(usize::from).unwrap_or(4));
    let cap = if options.cpu_count_override.is_none() && running_on_wsl2() {
        WSL2_MAX_PARALLEL_CAP
    } else {
        MAX_PARALLEL_CAP
    };
    let plan = plan_gpu_chunks_with_cap(options.duration, options.sample_interval, cpu_count, cap)?;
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
    let (tx, rx) = mpsc::channel();
    let worker_count = plan.max_parallel.min(plan.chunks.len());
    let mut merged: BTreeMap<u64, (f64, f64)> = BTreeMap::new();
    let mut completed = 0usize;
    let mut blackout_count = 0usize;
    let mut chunks_done = 0usize;
    let mut fallback_checked = false;
    let mut gpu_failed = false;
    let mut saw_cancelled_err = false;
    let mut cancelled_by_user = false;

    thread::scope(|scope| {
        for _ in 0..worker_count {
            let tx_w = tx.clone();
            let queue_ref = &queue;
            let abort_ref = chunk_abort;
            let runner_ref = &chunk_runner;
            scope.spawn(move || loop {
                if abort_ref.load(Ordering::Acquire)
                    || external_cancel.is_some_and(|f| f.load(Ordering::Acquire))
                {
                    abort_ref.store(true, Ordering::Release);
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
                    abort_ref.store(true, Ordering::Release);
                }
                if tx_w.send(result).is_err() || failed {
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
            let (chunk_results, stderr_text) = match outcome {
                Ok(pair) => pair,
                Err(e) => {
                    if external_cancel.is_some_and(|f| f.load(Ordering::Acquire)) {
                        chunk_abort.store(true, Ordering::Release);
                        cancelled_by_user = true;
                        break;
                    }
                    if e.kind() == ErrorKind::Cancelled {
                        saw_cancelled_err = true;
                        continue;
                    }
                    chunk_abort.store(true, Ordering::Release);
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

    if cancelled_by_user
        || external_cancel.is_some_and(|f| f.load(Ordering::Acquire))
        || (!gpu_failed && saw_cancelled_err)
    {
        return Err(AllaganEyeError::cancelled("GPU scan cancelled by user"));
    }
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

/// Execute chunked parallel GPU scanning using an injected per-chunk runner.
pub fn scan_gpu_with_runner<F>(
    options: &GpuScanOptions,
    callbacks: &mut GpuScanCallbacks<'_>,
    chunk_runner: F,
) -> Result<Vec<(f64, f64)>>
where
    F: Fn(&GpuChunkSpec) -> Result<(Vec<(f64, f64)>, String)> + Send + Sync,
{
    let chunk_abort = AtomicBool::new(false);
    scan_gpu_core(options, callbacks, None, &chunk_abort, chunk_runner)
}

/// Execute chunked parallel GPU scanning using an explicit `ffmpeg` binary and optional cancel flag.
pub fn scan_gpu_with_bin_and_cancel(
    options: &GpuScanOptions,
    ffmpeg_bin: &Path,
    callbacks: &mut GpuScanCallbacks<'_>,
    external_cancel: Option<&AtomicBool>,
) -> Result<Vec<(f64, f64)>> {
    let chunk_abort = AtomicBool::new(false);
    scan_gpu_core(options, callbacks, external_cancel, &chunk_abort, |spec| {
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
        decode_chunk_with_bin_and_cancel(&params, ffmpeg_bin, None, Some(&chunk_abort))
    })
}

/// Execute chunked parallel GPU scanning using an explicit `ffmpeg` binary.
pub fn scan_gpu_with_bin(
    options: &GpuScanOptions,
    ffmpeg_bin: &Path,
    callbacks: &mut GpuScanCallbacks<'_>,
) -> Result<Vec<(f64, f64)>> {
    scan_gpu_with_bin_and_cancel(options, ffmpeg_bin, callbacks, None)
}

/// Execute chunked parallel GPU scanning using auto-discovered `ffmpeg` and optional cancel flag.
pub fn scan_gpu_with_cancel(
    options: &GpuScanOptions,
    callbacks: &mut GpuScanCallbacks<'_>,
    external_cancel: Option<&AtomicBool>,
) -> Result<Vec<(f64, f64)>> {
    let bin: OsString = find_ffmpeg()?.into_os_string();
    scan_gpu_with_bin_and_cancel(options, Path::new(&bin), callbacks, external_cancel)
}

/// Execute chunked parallel GPU scanning using auto-discovered `ffmpeg`.
pub fn scan_gpu(
    options: &GpuScanOptions,
    callbacks: &mut GpuScanCallbacks<'_>,
) -> Result<Vec<(f64, f64)>> {
    scan_gpu_with_cancel(options, callbacks, None)
}
