//! Split/detect pipeline orchestration (port of `allaganeye/commands/split_matches.py`).

use std::cell::RefCell;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use serde_json::{Map, Value};

use crate::config::SplitConfig;
use crate::detection::format::{format_duration, iso_utc_now};
use crate::detection::metadata_writer::{read_metadata, resolve_source_path, write_metadata_atomic};
use crate::detection::progress::ProgressEmitter;
use crate::detection::warnings::{build_warnings, sanitize_warnings, MetadataWarning};
use crate::error::{AllaganEyeError, Result};
use crate::export::paths::os_path;
use crate::pipeline::cache::{json_truthy, load_cache_hit, save_cache, SaveCacheInput};
use crate::pipeline::display::{
    format_cache_hit_params_lines, format_detection_stats_lines, format_environment_header_lines,
    format_gaps_lines, format_results_lines, EnvHeaderInput,
};
use crate::pipeline::helpers::{
    auto_sample_interval, check_disk_space_with_free, find_gaps, format_region_token,
    partition_post_match, probe_ffmpeg_version, resolve_gpu_mode_with_available,
    workers_summary_str, DiskSpaceStatus, Gap,
};
use crate::pipeline::metadata::{
    build_brightness_samples, build_metadata_payload, build_system_info_with,
    lexical_abspath_with_cwd, sanitize_brightness_samples, sanitize_capture_regions,
    BrightnessSamples, MetadataBuildInput, SystemInfoPayload, BRIGHTNESS_TIMELINE_TARGET_SAMPLES,
};
use crate::system_info::{
    disk_free_bytes, get_cpu_info, get_disk_info, get_gpu_info_lines, get_memory_info,
    gpu_vendor_probe_warning, probe_gpu_vendors,
};
use crate::video::capture_region::RegionTimeline;
use crate::video::detector::{
    detect_match_boundaries_with_defaults, DetectCallbacks, DetectHooks, DetectOptions,
};
use crate::video::detector_alg::{DetectionStats, MatchBoundary};
use crate::video::probe::{probe_video, ProbeResult};
use crate::video::splitter::split_video;

/// Indicator status recorded when KO / ASSIST detection is skipped (`#1141`).
pub const INDICATOR_STATUS_SKIPPED: &str = "skipped";
/// Default minimum inter-match gap threshold (seconds) surfaced in verbose output and metadata.
pub const DEFAULT_MIN_GAP_SECS: f64 = 300.0;

#[derive(Debug, Clone, Default)]
pub struct SplitRunOptions {
    pub verbose: bool,
    pub quiet: bool,
    pub indicators: bool,
    pub cwd_override: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SplitRunResult {
    pub cached: bool,
    pub dry_run: bool,
    pub boundaries: Vec<MatchBoundary>,
    pub output_files: Vec<PathBuf>,
    pub metadata_path: Option<PathBuf>,
}

pub trait SplitOutput: Send {
    fn stdout_line(&mut self, line: &str);
    fn stderr_line(&mut self, line: &str);
    fn warning_log(&mut self, _msg: &str) {}
    fn on_scan_start(&mut self, _estimated_samples: usize, _use_gpu: bool) {}
    fn on_scan_progress(&mut self, _completed: usize, _total: usize, _blackouts: usize) {}
    fn on_chunk_dispatch(&mut self, _num_chunks: usize) {}
    fn on_chunk_progress(&mut self, _done: usize, _total: usize, _eta_s: f64) {}
    fn on_refine_progress(&mut self, _completed: usize, _total: usize) {}
    fn on_scorebar_progress(&mut self, _completed: usize, _total: usize) {}
    fn on_split_start(&mut self, _total_matches: usize) {}
    fn on_split_progress(&mut self, _completed: usize, _total: usize) {}
}

/// Production [`SplitOutput`] writing to stdio and tolerating closed pipes (`#652`).
pub struct StdioSplitOutput;
impl SplitOutput for StdioSplitOutput {
    fn stdout_line(&mut self, line: &str) {
        let mut out = io::stdout();
        let _ = writeln!(out, "{line}");
        let _ = out.flush();
    }
    fn stderr_line(&mut self, line: &str) {
        let mut err = io::stderr();
        let _ = writeln!(err, "{line}");
        let _ = err.flush();
    }
}

/// In-memory [`SplitOutput`] capturing lines, warnings, and progress events for tests.
#[derive(Debug, Clone, Default)]
pub struct BufferedSplitOutput {
    pub stdout: Vec<String>,
    pub stderr: Vec<String>,
    pub warnings: Vec<String>,
    pub progress_events: Vec<String>,
}
impl SplitOutput for BufferedSplitOutput {
    fn stdout_line(&mut self, line: &str) { self.stdout.push(line.to_string()); }
    fn stderr_line(&mut self, line: &str) { self.stderr.push(line.to_string()); }
    fn warning_log(&mut self, msg: &str) { self.warnings.push(msg.to_string()); }
    fn on_scan_start(&mut self, est: usize, gpu: bool) {
        self.progress_events.push(format!("scan_start:{est}:{gpu}"));
    }
    fn on_scan_progress(&mut self, c: usize, t: usize, b: usize) {
        self.progress_events.push(format!("scan:{c}/{t}:{b}"));
    }
    fn on_chunk_dispatch(&mut self, n: usize) {
        self.progress_events.push(format!("chunk_dispatch:{n}"));
    }
    fn on_chunk_progress(&mut self, d: usize, t: usize, eta: f64) {
        self.progress_events.push(format!("chunk:{d}/{t}:{eta:.1}"));
    }
    fn on_refine_progress(&mut self, c: usize, t: usize) {
        self.progress_events.push(format!("refine:{c}/{t}"));
    }
    fn on_scorebar_progress(&mut self, c: usize, t: usize) {
        self.progress_events.push(format!("scorebar:{c}/{t}"));
    }
    fn on_split_start(&mut self, total: usize) {
        self.progress_events.push(format!("split_start:{total}"));
    }
    fn on_split_progress(&mut self, c: usize, t: usize) {
        self.progress_events.push(format!("split:{c}/{t}"));
    }
}

pub type ProbeHook<'a> = dyn Fn(&Path) -> Result<ProbeResult> + 'a;
pub type SplitVideoHook<'a> = dyn Fn(&Path, &[MatchBoundary], &Path, Option<&mut dyn FnMut(usize, usize)>) -> Result<Vec<PathBuf>> + 'a;
pub type DetectOverrideHook<'a> = dyn Fn(&DetectOptions, Option<&mut DetectionStats>, &mut DetectCallbacks<'_>) -> Result<Vec<MatchBoundary>> + 'a;
pub type GpuVendorsHook<'a> = dyn Fn() -> Vec<String> + 'a;
pub type GpuInfoLinesHook<'a> = dyn Fn() -> Vec<String> + 'a;
pub type DiskFreeHook<'a> = dyn Fn(&Path) -> Option<u64> + 'a;
pub type EnvHeaderHook<'a> = dyn Fn(&Path) -> Vec<String> + 'a;
pub type IsoNowHook<'a> = dyn Fn() -> String + 'a;
pub type BeforeWriteHook<'a> =
    dyn FnMut(&mut Map<String, Value>, bool, &ProbeResult, &mut dyn SplitOutput) -> Result<()> + 'a;
pub type PreserveIndicatorsHook<'a> = dyn Fn(&Map<String, Value>, &mut Map<String, Value>, &mut dyn SplitOutput) + 'a;

#[derive(Default)]
pub struct SplitHooks<'a> {
    pub probe: Option<&'a ProbeHook<'a>>,
    pub split_video: Option<&'a SplitVideoHook<'a>>,
    pub detect_override: Option<&'a DetectOverrideHook<'a>>,
    pub detect_hooks: DetectHooks<'a>,
    pub gpu_vendors: Option<&'a GpuVendorsHook<'a>>,
    pub gpu_info_lines: Option<&'a GpuInfoLinesHook<'a>>,
    pub disk_free: Option<&'a DiskFreeHook<'a>>,
    pub env_header: Option<&'a EnvHeaderHook<'a>>,
    pub iso_now: Option<&'a IsoNowHook<'a>>,
    pub before_write: Option<&'a mut BeforeWriteHook<'a>>,
    pub preserve_indicators: Option<&'a PreserveIndicatorsHook<'a>>,
    pub cpu_count_override: Option<usize>,
}

pub struct RunDetectionInput<'a> {
    pub video_path: &'a Path,
    pub probe: &'a ProbeResult,
    pub effective_interval: f64,
    pub config: &'a SplitConfig,
    pub quiet: bool,
    pub use_gpu: bool,
    pub gpu_vendor: Option<&'a str>,
    pub live_samples: Option<&'a [(f64, f64)]>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DetectionRunOutput {
    pub boundaries: Vec<MatchBoundary>,
    pub brightness: Vec<(f64, f64)>,
    pub masked_fallback_used: bool,
    pub capture_regions: Option<Value>,
}

pub struct SplitWriteInput<'a> {
    pub video_path: &'a Path,
    pub boundaries: &'a [MatchBoundary],
    pub gaps: &'a [Gap],
    pub probe: &'a ProbeResult,
    pub config: &'a SplitConfig,
    pub effective_interval: f64,
    pub detected_at: &'a str,
    pub detection_started_at: Option<&'a str>,
    pub detection_completed_at: Option<&'a str>,
    pub system_info: &'a SystemInfoPayload,
    pub brightness_samples: Option<&'a BrightnessSamples>,
    pub masked_fallback_used: bool,
    pub warnings: Option<&'a [MetadataWarning]>,
    pub capture_regions: Option<&'a Value>,
    pub quiet: bool,
    pub indicator_status: Option<&'a str>,
    pub cache_hit_boundaries: bool,
    pub cwd_override: Option<&'a Path>,
}

/// Format a float matching Python `str()` for integer-valued floats (`1.0` -> `"1.0"`).
pub fn format_py_float(value: f64) -> String {
    if value.is_finite() && value.fract() == 0.0 {
        format!("{:.1}", value + 0.0)
    } else {
        format!("{value}")
    }
}

/// Estimate the Pass 1 sample count (`max(1, int(duration / interval))`).
pub fn estimated_sample_count(duration_s: f64, effective_interval: f64) -> usize {
    if !duration_s.is_finite() || duration_s <= 0.0 || !effective_interval.is_finite() || effective_interval <= 0.0 {
        return 1;
    }
    ((duration_s / effective_interval) as usize).max(1)
}

/// Validate `metadata.json["indicator_status"]` against the closed schema enum.
pub fn sanitize_indicator_status(val: Option<&Value>) -> Option<&'static str> {
    match val.and_then(Value::as_str) {
        Some("detected") => Some("detected"),
        Some("skipped") => Some("skipped"),
        Some("failed") => Some("failed"),
        _ => None,
    }
}

/// Parse and validate `metadata.json["matches"]` into [`MatchBoundary`] items (`exit 2`).
pub fn parse_metadata_matches(payload: &Map<String, Value>, metadata_path: &Path) -> Result<Vec<MatchBoundary>> {
    let matches = payload.get("matches").and_then(Value::as_array).filter(|m| !m.is_empty()).ok_or_else(|| {
        AllaganEyeError::input_file(format!("metadata file {} has no match entries to split", metadata_path.display()))
    })?;
    let mut out = Vec::with_capacity(matches.len());
    for entry in matches {
        let obj = entry.as_object().ok_or_else(|| {
            AllaganEyeError::input_file(format!("metadata file {} has a non-object match entry", metadata_path.display()))
        })?;
        let (Some(start), Some(end)) = (
            obj.get("start_time").and_then(Value::as_f64).filter(|v| v.is_finite()),
            obj.get("end_time").and_then(Value::as_f64).filter(|v| v.is_finite()),
        ) else {
            return Err(AllaganEyeError::input_file(format!(
                "metadata file {} has a match entry missing start_time/end_time",
                metadata_path.display()
            )));
        };
        out.push(MatchBoundary {
            start,
            end,
            match_type: obj.get("type").and_then(Value::as_str).unwrap_or("unknown").to_string(),
            post_match: json_truthy(obj.get("post_match")).then_some(true),
        });
    }
    Ok(out)
}

/// Forgiving parser for `metadata.json["gaps"]` (informational entries only).
pub fn parse_metadata_gaps(payload: &Map<String, Value>) -> Vec<Gap> {
    let Some(raw) = payload.get("gaps").and_then(Value::as_array) else { return Vec::new(); };
    raw.iter()
        .filter_map(Value::as_object)
        .filter_map(|obj| {
            Some(Gap {
                start: obj.get("start_time").and_then(Value::as_f64).filter(|v| v.is_finite())?,
                end: obj.get("end_time").and_then(Value::as_f64).filter(|v| v.is_finite())?,
                duration: obj.get("duration").and_then(Value::as_f64).filter(|v| v.is_finite())?,
            })
        })
        .collect()
}

fn build_detect_options(input: &RunDetectionInput<'_>) -> DetectOptions {
    let mut opts = DetectOptions::new(input.video_path);
    opts.duration_hint = Some(input.probe.duration);
    opts.sample_interval = input.effective_interval;
    opts.blackout_threshold = input.config.blackout_threshold;
    opts.min_match_duration = input.config.min_match_duration;
    opts.min_blackout_duration = input.config.min_blackout_duration;
    opts.gpu_vendor = input.gpu_vendor.map(ToOwned::to_owned);
    opts.use_gpu = input.use_gpu;
    opts.vtuber = input.config.vtuber;
    opts.masked = input.config.masked;
    opts.workers = input.config.workers.and_then(|w| usize::try_from(w).ok());
    opts.src_resolution = Some((input.probe.width, input.probe.height));
    opts.codec = (!input.probe.codec.is_empty()).then(|| input.probe.codec.clone());
    opts.keep_trailing = input.config.keep_trailing;
    opts.source_fps = Some(input.probe.fps);
    opts.source_fps_num = Some(input.probe.fps_num);
    opts.source_fps_den = Some(input.probe.fps_den);
    opts.live_samples = input.live_samples.map(|s| s.to_vec());
    opts
}

fn invoke_capturing(
    opts: &DetectOptions,
    stats: Option<&mut DetectionStats>,
    callbacks: &mut DetectCallbacks<'_>,
    detect_override: Option<&DetectOverrideHook<'_>>,
    detect_hooks: &DetectHooks<'_>,
) -> Result<DetectionRunOutput> {
    let mut brightness = Vec::new();
    let mut masked_fallback_used = false;
    let mut capture_regions = None;
    let boundaries = {
        let has_p = callbacks.progress.is_some();
        let has_r = callbacks.refine_progress.is_some();
        let has_s = callbacks.scorebar_progress.is_some();
        let has_cp = callbacks.chunk_progress.is_some();
        let has_cd = callbacks.chunk_dispatch.is_some();
        let mut p_w = |c: usize, t: usize, bc: usize| {
            if let Some(cb) = callbacks.progress.as_deref_mut() { cb(c, t, bc); }
        };
        let mut r_w = |c: usize, t: usize| {
            if let Some(cb) = callbacks.refine_progress.as_deref_mut() { cb(c, t); }
        };
        let mut s_w = |c: usize, t: usize| {
            if let Some(cb) = callbacks.scorebar_progress.as_deref_mut() { cb(c, t); }
        };
        let mut cp_w = |d: usize, t: usize, eta: f64| {
            if let Some(cb) = callbacks.chunk_progress.as_deref_mut() { cb(d, t, eta); }
        };
        let mut cd_w = |n: usize| {
            if let Some(cb) = callbacks.chunk_dispatch.as_deref_mut() { cb(n); }
        };
        let mut on_b = |s: &[(f64, f64)]| brightness.extend_from_slice(s);
        let mut on_m = || masked_fallback_used = true;
        let mut on_reg = |tl: &RegionTimeline| capture_regions = serde_json::to_value(tl).ok();
        let mut local = DetectCallbacks {
            progress: has_p.then_some(&mut p_w as &mut dyn FnMut(usize, usize, usize)),
            refine_progress: has_r.then_some(&mut r_w as &mut dyn FnMut(usize, usize)),
            scorebar_progress: has_s.then_some(&mut s_w as &mut dyn FnMut(usize, usize)),
            chunk_progress: has_cp.then_some(&mut cp_w as &mut dyn FnMut(usize, usize, f64)),
            chunk_dispatch: has_cd.then_some(&mut cd_w as &mut dyn FnMut(usize)),
            brightness: Some(&mut on_b),
            masked_fallback: Some(&mut on_m),
            region: Some(&mut on_reg),
            gpu_usage: None,
            boundary_drop: None,
        };
        match detect_override {
            Some(f) => f(opts, stats, &mut local)?,
            None => detect_match_boundaries_with_defaults(opts, stats, &mut local, detect_hooks)?,
        }
    };
    Ok(DetectionRunOutput { boundaries, brightness, masked_fallback_used, capture_regions })
}

/// Run match detection forwarding progress to a JSON-lines [`ProgressEmitter`] (`#569`).
/// Takes precedence over `input.quiet` so GUI subprocesses always stream events.
pub fn run_detection_with_emitter<W: Write>(
    input: &RunDetectionInput<'_>,
    stats: Option<&mut DetectionStats>,
    detect_override: Option<&DetectOverrideHook<'_>>,
    detect_hooks: &DetectHooks<'_>,
    emitter: &mut ProgressEmitter<W>,
) -> Result<DetectionRunOutput> {
    let opts = build_detect_options(input);
    let estimated = estimated_sample_count(input.probe.duration, input.effective_interval);
    emitter.emit_progress("scan", 0, estimated as u64, &[]);
    let cell = RefCell::new(emitter);
    let mut on_p = |c: usize, t: usize, bc: usize| {
        cell.borrow_mut().emit_progress("scan", c as u64, t as u64, &[("blackout_frames", Value::from(bc))]);
    };
    let mut on_d = |n: usize| cell.borrow_mut().emit("chunk_dispatch", &[("chunks", Value::from(n))]);
    let mut on_c = |d: usize, t: usize, eta: f64| {
        let eta_val = if eta.is_finite() && eta > 0.0 { Value::from(eta) } else { Value::Null };
        cell.borrow_mut().emit("chunk", &[("completed", Value::from(d)), ("total", Value::from(t)), ("eta_s", eta_val)]);
    };
    let mut on_r = |c: usize, t: usize| cell.borrow_mut().emit_progress("refine", c as u64, t as u64, &[]);
    let mut on_s = |c: usize, t: usize| cell.borrow_mut().emit_progress("scorebar", c as u64, t as u64, &[]);
    let mut cbs = DetectCallbacks {
        progress: Some(&mut on_p), refine_progress: Some(&mut on_r), scorebar_progress: Some(&mut on_s),
        chunk_progress: Some(&mut on_c), chunk_dispatch: Some(&mut on_d), ..DetectCallbacks::default()
    };
    invoke_capturing(&opts, stats, &mut cbs, detect_override, detect_hooks)
}

/// Run match detection in text mode, forwarding progress to `output` when `!input.quiet`.
pub fn run_detection_with_hooks(
    input: &RunDetectionInput<'_>,
    stats: Option<&mut DetectionStats>,
    detect_override: Option<&DetectOverrideHook<'_>>,
    detect_hooks: &DetectHooks<'_>,
    output: &mut dyn SplitOutput,
) -> Result<DetectionRunOutput> {
    let opts = build_detect_options(input);
    if input.quiet {
        let mut cbs = DetectCallbacks::default();
        return invoke_capturing(&opts, stats, &mut cbs, detect_override, detect_hooks);
    }
    output.on_scan_start(estimated_sample_count(input.probe.duration, input.effective_interval), input.use_gpu);
    let cell = RefCell::new(output);
    let mut on_p = |c: usize, t: usize, bc: usize| cell.borrow_mut().on_scan_progress(c, t, bc);
    let mut on_d = |n: usize| cell.borrow_mut().on_chunk_dispatch(n);
    let mut on_c = |d: usize, t: usize, eta: f64| cell.borrow_mut().on_chunk_progress(d, t, eta);
    let mut on_r = |c: usize, t: usize| cell.borrow_mut().on_refine_progress(c, t);
    let mut on_s = |c: usize, t: usize| cell.borrow_mut().on_scorebar_progress(c, t);
    let mut cbs = DetectCallbacks {
        progress: Some(&mut on_p), refine_progress: Some(&mut on_r), scorebar_progress: Some(&mut on_s),
        chunk_progress: Some(&mut on_c), chunk_dispatch: Some(&mut on_d), ..DetectCallbacks::default()
    };
    invoke_capturing(&opts, stats, &mut cbs, detect_override, detect_hooks)
}

fn default_env_header_lines(output_dir: &Path) -> Vec<String> {
    let gpus = get_gpu_info_lines();
    format_environment_header_lines(&EnvHeaderInput {
        version: env!("CARGO_PKG_VERSION"), ffmpeg_version: &probe_ffmpeg_version(),
        runtime_label: "Rust", os_label: std::env::consts::OS,
        cpu_info: &get_cpu_info(), gpus: &gpus, gpu_warning: gpu_vendor_probe_warning(),
        memory_info: &get_memory_info(), disk_info: &get_disk_info(output_dir),
    })
}

fn resolve_now(hook: Option<&IsoNowHook<'_>>) -> String {
    hook.map_or_else(iso_utc_now, |f| f())
}

fn file_name_display(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string())
}

fn emit_lines(output: &mut dyn SplitOutput, lines: Vec<String>) {
    for line in lines { output.stdout_line(&line); }
}

fn check_disk_budget(
    video_path: &Path,
    active: &[MatchBoundary],
    duration: f64,
    out_dir: &Path,
    hook: Option<&DiskFreeHook<'_>>,
    show: bool,
    output: &mut dyn SplitOutput,
) -> Result<()> {
    let free = match hook {
        Some(f) => f(out_dir),
        None => {
            if fs::create_dir_all(os_path(out_dir)).is_err() { return Ok(()); }
            disk_free_bytes(out_dir)
        }
    };
    if let DiskSpaceStatus::TightWarning { message, .. } =
        check_disk_space_with_free(video_path, active, duration, out_dir, free)?
    {
        if show { output.stderr_line(&message); }
    }
    Ok(())
}

/// Split active matches via FFmpeg (`-c copy`), write `metadata.json` atomically, and print output lines.
pub fn split_and_write_metadata_with_hooks(
    input: &SplitWriteInput<'_>,
    split_video_hook: Option<&SplitVideoHook<'_>>,
    iso_now_hook: Option<&IsoNowHook<'_>>,
    before_write: Option<&mut BeforeWriteHook<'_>>,
    output: &mut dyn SplitOutput,
) -> Result<(Vec<PathBuf>, PathBuf)> {
    if let Err(err) = fs::create_dir_all(os_path(&input.config.output_dir)) {
        return Err(AllaganEyeError::general(format!(
            "Cannot create output directory {}: {err}", input.config.output_dir.display()
        )));
    }
    let (active, post_match) = partition_post_match(input.boundaries);
    let output_files = if !input.quiet {
        output.on_split_start(active.len());
        let cell = RefCell::new(&mut *output);
        let mut on_split = |c: usize, t: usize| cell.borrow_mut().on_split_progress(c, t);
        match split_video_hook {
            Some(f) => f(input.video_path, &active, &input.config.output_dir, Some(&mut on_split))?,
            None => split_video(input.video_path, &active, &input.config.output_dir, Some(&mut on_split))?,
        }
    } else {
        match split_video_hook {
            Some(f) => f(input.video_path, &active, &input.config.output_dir, None)?,
            None => split_video(input.video_path, &active, &input.config.output_dir, None::<&mut fn(usize, usize)>)?,
        }
    };
    let caller_gave_completed = input.detection_completed_at.is_some();
    let completed = input.detection_completed_at.map_or_else(|| resolve_now(iso_now_hook), ToOwned::to_owned);
    let mut payload = build_metadata_payload(&MetadataBuildInput {
        video_path: input.video_path, source_duration: input.probe.duration, source_fps: input.probe.fps,
        detected_at: input.detected_at,
        detection_started_at: input.detection_started_at.unwrap_or(input.detected_at),
        detection_completed_at: &completed, effective_interval: input.effective_interval,
        config: input.config, boundaries: &active, post_match_boundaries: &post_match,
        output_files: &output_files, gaps: input.gaps, system_info: input.system_info,
        brightness_samples: input.brightness_samples, masked_fallback_used: input.masked_fallback_used,
        warnings: input.warnings, capture_regions: input.capture_regions, cwd_override: input.cwd_override,
    })?;
    if let Some(status) = input.indicator_status {
        payload.insert("indicator_status".into(), Value::String(status.to_string()));
    }
    if let Some(bw) = before_write {
        bw(&mut payload, input.cache_hit_boundaries, input.probe, output)?;
        if !caller_gave_completed {
            payload.insert("detection_completed_at".into(), Value::String(resolve_now(iso_now_hook)));
        }
    }
    let metadata_path = input.config.output_dir.join("metadata.json");
    write_metadata_atomic(&metadata_path, &Value::Object(payload))?;
    let cwd = input.cwd_override.map(Path::to_path_buf).or_else(|| std::env::current_dir().ok()).unwrap_or_default();
    let abs_out = lexical_abspath_with_cwd(&input.config.output_dir, &cwd);
    let abs_meta = lexical_abspath_with_cwd(&metadata_path, &cwd);
    output.stdout_line(&format!("\nOutput: {}", abs_out.display()));
    for file in &output_files { output.stdout_line(&format!("  {}", file_name_display(file))); }
    output.stdout_line(&format!("Metadata: {}", abs_meta.display()));
    Ok((output_files, metadata_path))
}

fn detection_empty_error(stats: Option<&DetectionStats>) -> AllaganEyeError {
    let mut err = AllaganEyeError::detection(
        "No match boundaries detected. Try adjusting --blackout-threshold or --min-match-duration.",
    ).with_context("audio_hits", "disabled");
    if let Some(Ok(Value::Object(map))) = stats.map(serde_json::to_value) {
        for (k, v) in map {
            if !v.is_null() {
                let s = match v { Value::String(s) => s, other => other.to_string() };
                err = err.with_context(format!("stats.{k}"), s);
            }
        }
    }
    err
}

fn emit_elapsed(split_start: Instant, total_start: Instant, match_count: usize, options: &SplitRunOptions, output: &mut dyn SplitOutput) {
    if options.verbose && !options.quiet {
        output.stdout_line(&format!("  Splitting: {match_count} matches, {}", format_duration(split_start.elapsed().as_secs_f64())));
        output.stdout_line(&format!("Total: {}", format_duration(total_start.elapsed().as_secs_f64())));
    }
}

fn finish_dry_run(total_start: Instant, cached: bool, boundaries: Vec<MatchBoundary>, options: &SplitRunOptions, output: &mut dyn SplitOutput) -> SplitRunResult {
    let show = !options.quiet;
    if show { output.stdout_line("\nDry run: skipping split"); }
    if options.verbose && show {
        output.stdout_line(&format!("Total: {}", format_duration(total_start.elapsed().as_secs_f64())));
    }
    SplitRunResult { cached, dry_run: true, boundaries, output_files: Vec::new(), metadata_path: None }
}

/// Run the split pipeline (`probe -> detect -> cache -> split -> metadata`) with injectable hooks.
pub fn run_split_with_hooks(
    video_path: &Path,
    config: &SplitConfig,
    options: &SplitRunOptions,
    hooks: &mut SplitHooks<'_>,
    output: &mut dyn SplitOutput,
) -> Result<SplitRunResult> {
    config.validate()?;
    let show = !options.quiet;
    let total_start = Instant::now();
    let detected_at = resolve_now(hooks.iso_now);
    if options.verbose && show {
        let header = hooks.env_header.map_or_else(|| default_env_header_lines(&config.output_dir), |f| f(&config.output_dir));
        emit_lines(output, header);
    }
    let video_name = file_name_display(video_path);
    if show { output.stdout_line(&format!("Probing: {video_name}")); }
    let probe = match hooks.probe { Some(f) => f(video_path)?, None => probe_video(video_path)? };
    let codec_label = if probe.codec.is_empty() { "unknown" } else { probe.codec.as_str() };
    if options.verbose && show {
        output.stdout_line(&format!("  Duration: {:.1}s, Resolution: {}x{}, FPS: {:.2}, Codec: {codec_label}", probe.duration, probe.width, probe.height, probe.fps));
    }
    if show && config.dry_run { output.stdout_line("[dry-run] Detect only. Video will not be split."); }
    let effective_interval = auto_sample_interval(probe.duration, config.sample_interval);
    let indicator_status = (!options.indicators).then_some(INDICATOR_STATUS_SKIPPED);
    let cache_path = config.output_dir.join(".detection_cache.json");

    let (cached, boundaries, masked_fallback_used, capture_regions, brightness_samples, sys_info, warnings) =
        if let Some(hit) = (!config.no_cache).then(|| load_cache_hit(&cache_path, video_path, effective_interval, config)).flatten() {
            if hit.capture_regions_malformed {
                output.warning_log(&format!("Dropping malformed capture_regions from cache {}", cache_path.display()));
            }
            if show && options.verbose { emit_lines(output, format_cache_hit_params_lines(&cache_path)); }
            if show { emit_lines(output, format_results_lines(&hit.boundaries, probe.duration, &video_name, true)); }
            let gaps = find_gaps(&hit.boundaries, DEFAULT_MIN_GAP_SECS);
            if show && options.verbose && !gaps.is_empty() { emit_lines(output, format_gaps_lines(&gaps)); }
            if config.dry_run { return Ok(finish_dry_run(total_start, true, hit.boundaries, options, output)); }
            let vendors = hooks.gpu_vendors.map_or_else(probe_gpu_vendors, |f| f());
            let gpu_lines = hooks.gpu_info_lines.map_or_else(get_gpu_info_lines, |f| f());
            (true, hit.boundaries, hit.masked_fallback_used, hit.capture_regions, None, build_system_info_with(vendors, None, gpu_lines), None)
        } else {
            let vendors = hooks.gpu_vendors.map_or_else(probe_gpu_vendors, |f| f());
            let codec_opt = (!probe.codec.is_empty()).then_some(probe.codec.as_str());
            let gpu = resolve_gpu_mode_with_available(config.use_gpu, config.gpu_vendor.as_deref(), codec_opt, vendors)?;
            if show && options.verbose {
                if gpu.auto_selected {
                    output.stdout_line(&format!("  Auto-selected {} mode (codec: {codec_label})", if gpu.use_gpu { "GPU" } else { "CPU" }));
                }
                if gpu.use_gpu {
                    if let Some(v) = gpu.vendor.as_deref().filter(|v| !v.is_empty()) {
                        output.stdout_line(&format!("  GPU vendor: {v}"));
                    }
                }
                if effective_interval != config.sample_interval {
                    output.stdout_line(&format!("  Auto-adjusted sample interval: {}s -> {}s (video is {})", format_py_float(config.sample_interval), format_py_float(effective_interval), format_duration(probe.duration)));
                }
                let cpus = hooks.cpu_count_override.unwrap_or_else(|| std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1));
                let workers = config.workers.and_then(|w| usize::try_from(w).ok());
                output.stdout_line(&format!(
                    "Detecting match boundaries (interval={}s, threshold={}, workers={}, min_match={}s, min_blackout={}s, audio=frozen, vtuber={}, masked={})",
                    format_py_float(effective_interval), format_py_float(config.blackout_threshold),
                    workers_summary_str(workers, cpus), format_py_float(config.min_match_duration),
                    format_py_float(config.min_blackout_duration),
                    if config.vtuber { "on" } else { "off" }, if config.masked { "on" } else { "off" },
                ));
            }
            let mut stats = options.verbose.then(DetectionStats::default);
            let det = run_detection_with_hooks(
                &RunDetectionInput {
                    video_path, probe: &probe, effective_interval, config,
                    quiet: options.quiet, use_gpu: gpu.use_gpu, gpu_vendor: gpu.vendor.as_deref(),
                    live_samples: None,
                },
                stats.as_mut(), hooks.detect_override, &hooks.detect_hooks, output,
            )?;
            if det.boundaries.is_empty() { return Err(detection_empty_error(stats.as_ref())); }
            if options.verbose && show {
                if let Some(st) = stats.as_ref() { emit_lines(output, format_detection_stats_lines(st)); }
                if det.capture_regions.is_some() {
                    output.stdout_line(&format!("  Region: {}", format_region_token(det.capture_regions.as_ref())));
                }
            }
            if show { emit_lines(output, format_results_lines(&det.boundaries, probe.duration, &video_name, false)); }
            let gaps = find_gaps(&det.boundaries, DEFAULT_MIN_GAP_SECS);
            if options.verbose && show && !gaps.is_empty() { emit_lines(output, format_gaps_lines(&gaps)); }
            save_cache(&SaveCacheInput {
                cache_path: &cache_path, video_path, probe: &probe, effective_interval, config,
                boundaries: &det.boundaries, masked_fallback_used: det.masked_fallback_used,
                capture_regions: det.capture_regions.as_ref(),
            });
            if config.dry_run { return Ok(finish_dry_run(total_start, false, det.boundaries, options, output)); }
            let gpu_lines = hooks.gpu_info_lines.map_or_else(get_gpu_info_lines, |f| f());
            let vendor_used = gpu.use_gpu.then_some(gpu.vendor).flatten();
            let bs = build_brightness_samples(&det.brightness, BRIGHTNESS_TIMELINE_TARGET_SAMPLES);
            (false, det.boundaries, det.masked_fallback_used, det.capture_regions, bs, build_system_info_with(gpu.available_vendors, vendor_used, gpu_lines), Some(build_warnings()))
        };

    let gaps = find_gaps(&boundaries, DEFAULT_MIN_GAP_SECS);
    let (active, _) = partition_post_match(&boundaries);
    check_disk_budget(video_path, &active, probe.duration, &config.output_dir, hooks.disk_free, show, output)?;
    let split_start = Instant::now();
    let bw = if options.indicators { hooks.before_write.as_deref_mut() } else { None };
    let (output_files, metadata_path) = split_and_write_metadata_with_hooks(
        &SplitWriteInput {
            video_path, boundaries: &boundaries, gaps: &gaps, probe: &probe, config,
            effective_interval, detected_at: &detected_at, detection_started_at: None,
            detection_completed_at: None, system_info: &sys_info,
            brightness_samples: brightness_samples.as_ref(), masked_fallback_used,
            warnings: warnings.as_deref(), capture_regions: capture_regions.as_ref(),
            quiet: options.quiet, indicator_status, cache_hit_boundaries: cached,
            cwd_override: options.cwd_override.as_deref(),
        },
        hooks.split_video, hooks.iso_now, bw, output,
    )?;
    emit_elapsed(split_start, total_start, active.len(), options, output);
    Ok(SplitRunResult { cached, dry_run: false, boundaries, output_files, metadata_path: Some(metadata_path) })
}

/// Run the split pipeline using production stdio and OS dependencies.
pub fn run_split(video_path: &Path, config: &SplitConfig, options: &SplitRunOptions) -> Result<SplitRunResult> {
    let mut hooks = SplitHooks::default();
    let mut out = StdioSplitOutput;
    run_split_with_hooks(video_path, config, options, &mut hooks, &mut out)
}

/// Split a video from an existing `metadata.json` without re-running detection (`#463`).
pub fn run_split_from_metadata_with_hooks(
    metadata_path: &Path,
    config: &SplitConfig,
    options: &SplitRunOptions,
    hooks: &mut SplitHooks<'_>,
    output: &mut dyn SplitOutput,
) -> Result<SplitRunResult> {
    config.validate()?;
    let show = !options.quiet;
    let total_start = Instant::now();
    let payload = read_metadata(metadata_path)?;
    let source_path = resolve_source_path(&payload, Some(metadata_path))?;
    let boundaries = parse_metadata_matches(&payload, metadata_path)?;
    let gaps = parse_metadata_gaps(&payload);
    let probe = match hooks.probe { Some(f) => f(&source_path)?, None => probe_video(&source_path)? };
    let detected_at = payload.get("detected_at").and_then(Value::as_str).map_or_else(|| resolve_now(hooks.iso_now), ToOwned::to_owned);
    let preserve_started_at = payload.get("detection_started_at").and_then(Value::as_str);
    let preserve_completed_at = payload.get("detection_completed_at").and_then(Value::as_str);

    let old_brightness = payload.get("brightness_samples").filter(|v| !v.is_null());
    let preserve_brightness = old_brightness.and_then(sanitize_brightness_samples);
    if old_brightness.is_some() && preserve_brightness.is_none() {
        output.warning_log("Dropping malformed brightness_samples from metadata (corrupted or hand-edited value)");
    }
    let preserve_warnings = payload.get("warnings").map(sanitize_warnings).unwrap_or_else(build_warnings);
    let old_regions = payload.get("capture_regions").filter(|v| !v.is_null());
    let preserve_regions = old_regions.and_then(sanitize_capture_regions);
    if old_regions.is_some() && preserve_regions.is_none() {
        output.warning_log(&format!("Dropping malformed capture_regions from {} (shape validation failed -- field omitted from rewritten metadata)", metadata_path.display()));
    }
    let params = payload.get("detection_params").and_then(Value::as_object);
    let effective_interval = params.and_then(|p| p.get("sample_interval")).and_then(Value::as_f64).filter(|v| v.is_finite()).unwrap_or(config.sample_interval);
    let masked_fallback_used = json_truthy(params.and_then(|p| p.get("masked_fallback_used")));
    let old_status = payload.get("indicator_status").filter(|v| !v.is_null());
    let preserve_status = sanitize_indicator_status(old_status);
    if old_status.is_some() && preserve_status.is_none() {
        output.warning_log(&format!("Dropping unknown indicator_status from {} (expected one of detected / skipped / failed -- field omitted)", metadata_path.display()));
    }
    if show { output.stdout_line(&format!("Splitting {} match(es) from {}", boundaries.len(), file_name_display(metadata_path))); }
    if options.verbose && show { output.stdout_line(&format!("  Source: {}", source_path.display())); }
    let (active, _) = partition_post_match(&boundaries);
    check_disk_budget(&source_path, &active, probe.duration, &config.output_dir, hooks.disk_free, show, output)?;
    let vendors = hooks.gpu_vendors.map_or_else(probe_gpu_vendors, |f| f());
    let gpu_lines = hooks.gpu_info_lines.map_or_else(get_gpu_info_lines, |f| f());
    let sys_info = build_system_info_with(vendors, None, gpu_lines);
    let split_start = Instant::now();
    let mut hook_warnings = Vec::new();
    let mut preserve_wrapper = |target: &mut Map<String, Value>, _cache_hit: bool, _probe: &ProbeResult, _output: &mut dyn SplitOutput| -> Result<()> {
        if let Some(preserver) = hooks.preserve_indicators {
            let mut sink = BufferedSplitOutput::default();
            preserver(&payload, target, &mut sink);
            hook_warnings.extend(sink.warnings);
        }
        Ok(())
    };
    let bw_opt: Option<&mut BeforeWriteHook<'_>> = hooks.preserve_indicators.is_some().then_some(&mut preserve_wrapper);
    let (output_files, out_meta) = split_and_write_metadata_with_hooks(
        &SplitWriteInput {
            video_path: &source_path, boundaries: &boundaries, gaps: &gaps, probe: &probe, config,
            effective_interval, detected_at: &detected_at, detection_started_at: preserve_started_at,
            detection_completed_at: preserve_completed_at, system_info: &sys_info,
            brightness_samples: preserve_brightness.as_ref(), masked_fallback_used,
            warnings: Some(&preserve_warnings), capture_regions: preserve_regions.as_ref(),
            quiet: options.quiet, indicator_status: preserve_status, cache_hit_boundaries: false,
            cwd_override: options.cwd_override.as_deref(),
        },
        hooks.split_video, hooks.iso_now, bw_opt, output,
    )?;
    for w in hook_warnings { output.warning_log(&w); }
    emit_elapsed(split_start, total_start, active.len(), options, output);
    Ok(SplitRunResult { cached: false, dry_run: false, boundaries, output_files, metadata_path: Some(out_meta) })
}

/// Split a video from an existing `metadata.json` using production stdio and OS dependencies.
pub fn run_split_from_metadata(metadata_path: &Path, config: &SplitConfig, options: &SplitRunOptions) -> Result<SplitRunResult> {
    let mut hooks = SplitHooks::default();
    let mut out = StdioSplitOutput;
    run_split_from_metadata_with_hooks(metadata_path, config, options, &mut hooks, &mut out)
}
