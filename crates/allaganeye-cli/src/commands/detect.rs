//! `allaganeye detect` CLI command (#463, #569, #1141).
//!
//! Port of `allaganeye/commands/detect.py`.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use allaganeye_core::config::SplitConfig;
use allaganeye_core::detection::format::{
    format_duration, format_indicator_summary, format_timestamp, iso_utc_now,
};
use allaganeye_core::detection::metadata_writer::write_metadata_atomic;
use allaganeye_core::detection::progress::ProgressEmitter;
use allaganeye_core::detection::warnings::build_warnings;
use allaganeye_core::error::{AllaganEyeError, Result};
use allaganeye_core::export::paths::os_path;
use allaganeye_core::pipeline::cache::{load_cache_hit, save_cache, CacheHit, SaveCacheInput};
use allaganeye_core::pipeline::display::{
    format_cache_hit_params_lines, format_detection_stats_lines, format_environment_header_lines,
    format_gaps_lines, format_results_lines, EnvHeaderInput,
};
use allaganeye_core::pipeline::helpers::{
    auto_sample_interval, find_gaps, format_region_token, partition_post_match,
    probe_ffmpeg_version, resolve_gpu_mode_with_available, workers_summary_str,
};
use allaganeye_core::pipeline::metadata::{
    build_brightness_samples, build_metadata_payload, build_system_info_with, lexical_abspath,
    lexical_abspath_with_cwd, MetadataBuildInput, BRIGHTNESS_TIMELINE_TARGET_SAMPLES,
};
use allaganeye_core::pipeline::split_matches::{
    format_py_float, run_detection_with_emitter, run_detection_with_hooks, DetectOverrideHook,
    EnvHeaderHook, GpuInfoLinesHook, GpuVendorsHook, IsoNowHook, ProbeHook, RunDetectionInput,
    SplitOutput, DEFAULT_MIN_GAP_SECS,
};
use allaganeye_core::system_info::{
    get_cpu_info, get_disk_info, get_gpu_info_lines, get_memory_info, gpu_vendor_probe_warning,
    probe_gpu_vendors,
};
use allaganeye_core::video::detector::DetectHooks;
use allaganeye_core::video::detector_alg::{DetectionStats, MatchBoundary};
use allaganeye_core::video::live_samples::{load_live_samples_file, validate_live_samples};
use allaganeye_core::video::probe::probe_video;
use serde_json::{json, Map, Value};

use crate::commands::indicator_stage::{
    attach_indicators_with, detect_indicator_events, reuse_indicators, DetectStageOptions,
    IndicatorRun, StageNotice, INDICATOR_STATUS_SKIPPED,
};
use crate::error_report::{install_cancel_flag, writeln_tolerant};

/// Options for `allaganeye detect`.
#[derive(Debug, Clone)]
pub struct DetectRunOptions {
    pub verbose: bool,
    pub quiet: bool,
    pub progress_format: String,
    pub indicators: bool,
    pub cwd_override: Option<PathBuf>,
    pub live_samples: Option<PathBuf>,
}

impl Default for DetectRunOptions {
    fn default() -> Self {
        Self {
            verbose: false,
            quiet: false,
            progress_format: "text".into(),
            indicators: false,
            cwd_override: None,
            live_samples: None,
        }
    }
}

/// Result returned by [`run_detect_with_hooks`].
#[derive(Debug, Clone, PartialEq)]
pub struct DetectRunResult {
    pub cached: bool,
    pub boundaries: Vec<MatchBoundary>,
    pub metadata_path: PathBuf,
}

pub type IndicatorStageHook<'a> = dyn Fn(
        &Path,
        &Map<String, Value>,
        &DetectStageOptions,
        &mut (dyn FnMut(StageNotice) + Send),
        &mut dyn FnMut(&str),
        Option<&AtomicBool>,
    ) -> Result<IndicatorRun>
    + 'a;

pub type WriteMetadataHook<'a> = dyn FnMut(&Path, &Value) -> Result<()> + 'a;
pub type CacheHitHook<'a> = dyn Fn(&Path) -> Option<CacheHit> + 'a;

/// Injectable dependencies for deterministic testing of [`run_detect_with_hooks`].
#[derive(Default)]
pub struct DetectCliHooks<'a> {
    pub probe: Option<&'a ProbeHook<'a>>,
    pub detect_override: Option<&'a DetectOverrideHook<'a>>,
    pub detect_hooks: DetectHooks<'a>,
    pub gpu_vendors: Option<&'a GpuVendorsHook<'a>>,
    pub gpu_info_lines: Option<&'a GpuInfoLinesHook<'a>>,
    pub env_header: Option<&'a EnvHeaderHook<'a>>,
    pub iso_now: Option<&'a IsoNowHook<'a>>,
    pub cache_hit_override: Option<&'a CacheHitHook<'a>>,
    pub indicator_stage_override: Option<&'a IndicatorStageHook<'a>>,
    pub write_metadata: Option<&'a mut WriteMetadataHook<'a>>,
    pub cpu_count_override: Option<usize>,
}

struct SilentScanOutput;

impl SplitOutput for SilentScanOutput {
    fn stdout_line(&mut self, _line: &str) {}
    fn stderr_line(&mut self, _line: &str) {}
}

fn default_env_header_lines(output_dir: &Path) -> Vec<String> {
    let gpus = get_gpu_info_lines();
    format_environment_header_lines(&EnvHeaderInput {
        version: env!("CARGO_PKG_VERSION"),
        ffmpeg_version: &probe_ffmpeg_version(),
        runtime_label: "Rust",
        os_label: std::env::consts::OS,
        cpu_info: &get_cpu_info(),
        gpus: &gpus,
        gpu_warning: gpu_vendor_probe_warning(),
        memory_info: &get_memory_info(),
        disk_info: &get_disk_info(output_dir),
    })
}

enum DetectSink<'a, W: Write> {
    Json(ProgressEmitter<&'a mut W>),
    Text(&'a mut W),
}

impl<W: Write> DetectSink<'_, W> {
    fn emit_json(&mut self, phase: &str, extras: &[(&str, Value)]) {
        if let Self::Json(em) = self {
            em.emit(phase, extras);
        }
    }

    fn write_text(&mut self, line: &str) {
        if let Self::Text(w) = self {
            let _ = writeln_tolerant(*w, line);
        }
    }
}

fn detection_empty_error(stats: Option<&DetectionStats>) -> AllaganEyeError {
    let mut err = AllaganEyeError::detection(
        "No match boundaries detected. Try adjusting --blackout-threshold or --min-match-duration.",
    )
    .with_context("audio_hits", "disabled");
    if let Some(Ok(Value::Object(map))) = stats.map(serde_json::to_value) {
        for (k, v) in map {
            if !v.is_null() {
                let s = match v {
                    Value::String(s) => s,
                    other => other.to_string(),
                };
                err = err.with_context(format!("stats.{k}"), s);
            }
        }
    }
    err
}

/// Run `allaganeye detect` with production OS/FFmpeg dependencies.
pub fn run_detect(
    video_path: &Path,
    config: &SplitConfig,
    options: &DetectRunOptions,
    out: &mut (impl Write + Send),
    err: &mut (impl Write + Send),
) -> Result<DetectRunResult> {
    let cancel = install_cancel_flag();
    let mut hooks = DetectCliHooks::default();
    run_detect_with_hooks(video_path, config, options, &mut hooks, out, err, Some(cancel.as_ref()))
}

/// Core `detect` pipeline (`probe -> detect/cache -> indicators -> single atomic write`).
pub fn run_detect_with_hooks<W1: Write + Send, W2: Write + Send>(
    video_path: &Path,
    config: &SplitConfig,
    options: &DetectRunOptions,
    hooks: &mut DetectCliHooks<'_>,
    out: &mut W1,
    _err: &mut W2,
    stop: Option<&AtomicBool>,
) -> Result<DetectRunResult> {
    config.validate()?;
    let json_mode = options.progress_format == "json";
    let show = !options.quiet && !json_mode;

    let mut sink = if json_mode {
        let clock_origin = Instant::now();
        let mut em = ProgressEmitter::with_writer_and_clock(true, out, move || {
            clock_origin.elapsed().as_secs_f64()
        });
        em.emit("start", &[("source", json!(video_path.to_string_lossy()))]);
        DetectSink::Json(em)
    } else {
        DetectSink::Text(out)
    };

    let total_start = Instant::now();
    let detected_at = hooks.iso_now.map_or_else(iso_utc_now, |f| f());

    if options.verbose && show {
        let lines = hooks
            .env_header
            .map_or_else(|| default_env_header_lines(&config.output_dir), |f| f(&config.output_dir));
        for line in lines {
            sink.write_text(&line);
        }
    }

    let video_name = video_path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| video_path.to_string_lossy().into_owned());

    if show {
        sink.write_text(&format!("Probing: {video_name}"));
    }
    let probe = match hooks.probe {
        Some(f) => f(video_path)?,
        None => probe_video(video_path)?,
    };
    {
        let codec_val = if probe.codec.is_empty() {
            Value::Null
        } else {
            json!(probe.codec)
        };
        sink.emit_json(
            "probing",
            &[
                ("duration_s", json!(probe.duration)),
                ("width", json!(probe.width)),
                ("height", json!(probe.height)),
                ("fps", json!(probe.fps)),
                ("codec", codec_val),
            ],
        );
    }
    let codec_label = if probe.codec.is_empty() {
        "unknown"
    } else {
        probe.codec.as_str()
    };
    if options.verbose && show {
        sink.write_text(&format!(
            "  Duration: {:.1}s, Resolution: {}x{}, FPS: {:.2}, Codec: {codec_label}",
            probe.duration, probe.width, probe.height, probe.fps
        ));
    }

    let effective_interval = auto_sample_interval(probe.duration, config.sample_interval);
    let cache_path = config.output_dir.join(".detection_cache.json");

    let mut boundaries: Option<Vec<MatchBoundary>> = None;
    let mut cache_hit_boundaries = false;
    let mut masked_fallback_used = false;
    let mut captured_region: Option<Value> = None;
    let mut captured_brightness: Vec<(f64, f64)> = Vec::new();
    let mut use_gpu = false;
    let mut gpu_vendor: Option<String> = None;
    let mut available_vendors: Vec<String> = Vec::new();

    if !config.no_cache {
        let hit = match hooks.cache_hit_override {
            Some(f) => f(&cache_path),
            None => load_cache_hit(&cache_path, video_path, effective_interval, config),
        };
        if let Some(h) = hit {
            boundaries = Some(h.boundaries);
            cache_hit_boundaries = true;
            masked_fallback_used = h.masked_fallback_used;
            captured_region = h.capture_regions;
            if show && options.verbose {
                for line in format_cache_hit_params_lines(&cache_path) {
                    sink.write_text(&line);
                }
            }
            if show {
                for line in format_results_lines(
                    boundaries.as_deref().unwrap_or(&[]),
                    probe.duration,
                    &video_name,
                    true,
                ) {
                    sink.write_text(&line);
                }
            }
            sink.emit_json(
                "cache_hit",
                &[("boundaries", json!(boundaries.as_ref().map_or(0, Vec::len)))],
            );
        }
    }

    if boundaries.is_none() {
        let vendors = hooks.gpu_vendors.map_or_else(probe_gpu_vendors, |f| f());
        let codec_opt = (!probe.codec.is_empty()).then_some(probe.codec.as_str());
        let gpu = resolve_gpu_mode_with_available(
            config.use_gpu,
            config.gpu_vendor.as_deref(),
            codec_opt,
            vendors,
        )?;
        use_gpu = gpu.use_gpu;
        gpu_vendor = gpu.vendor;
        available_vendors = gpu.available_vendors;

        if options.verbose && show {
            if gpu.auto_selected {
                sink.write_text(&format!(
                    "  Auto-selected {} mode (codec: {codec_label})",
                    if use_gpu { "GPU" } else { "CPU" }
                ));
            }
            if use_gpu {
                if let Some(v) = gpu_vendor.as_deref().filter(|v| !v.is_empty()) {
                    sink.write_text(&format!("  GPU vendor: {v}"));
                }
            }
            if effective_interval != config.sample_interval {
                sink.write_text(&format!(
                    "  Auto-adjusted sample interval: {}s -> {}s (video is {})",
                    format_py_float(config.sample_interval),
                    format_py_float(effective_interval),
                    format_duration(probe.duration),
                ));
            }
            let cpus = hooks.cpu_count_override.unwrap_or_else(|| {
                std::thread::available_parallelism()
                    .map(|n| n.get())
                    .unwrap_or(1)
            });
            let workers = config.workers.and_then(|w| usize::try_from(w).ok());
            sink.write_text(&format!(
                "Detecting match boundaries (interval={}s, threshold={}, workers={}, min_match={}s, min_blackout={}s, audio=frozen, vtuber={}, masked={})",
                format_py_float(effective_interval),
                format_py_float(config.blackout_threshold),
                workers_summary_str(workers, cpus),
                format_py_float(config.min_match_duration),
                format_py_float(config.min_blackout_duration),
                if config.vtuber { "on" } else { "off" },
                if config.masked { "on" } else { "off" },
            ));
        }

        let validated_live: Option<Vec<(f64, f64)>> =
            if let Some(live_path) = options.live_samples.as_deref() {
                if config.vtuber || config.masked {
                    if options.verbose && show {
                        sink.write_text(
                            "  Live samples ignored for --vtuber/--masked route; running full Pass 1 scan",
                        );
                    }
                    None
                } else {
                    match load_live_samples_file(live_path).and_then(|raw| {
                        validate_live_samples(&raw, probe.duration, effective_interval)
                    }) {
                        Ok(valid) => Some(valid),
                        Err(reason) => {
                            if options.verbose && show {
                                sink.write_text(&format!(
                                    "  Live samples skipped ({reason}); falling back to Pass 1 scan"
                                ));
                            }
                            None
                        }
                    }
                }
            } else {
                None
            };

        let mut stats = options.verbose.then(DetectionStats::default);
        let run_input = RunDetectionInput {
            video_path,
            probe: &probe,
            effective_interval,
            config,
            quiet: options.quiet,
            use_gpu,
            gpu_vendor: gpu_vendor.as_deref(),
            live_samples: validated_live.as_deref(),
        };
        let effective_detect_hooks = DetectHooks {
            cancel: hooks.detect_hooks.cancel.or(stop),
            ..hooks.detect_hooks
        };
        let det = match &mut sink {
            DetectSink::Json(em) => run_detection_with_emitter(
                &run_input,
                stats.as_mut(),
                hooks.detect_override,
                &effective_detect_hooks,
                em,
            )?,
            DetectSink::Text(_) => {
                let mut split_out = SilentScanOutput;
                run_detection_with_hooks(
                    &run_input,
                    stats.as_mut(),
                    hooks.detect_override,
                    &effective_detect_hooks,
                    &mut split_out,
                )?
            }
        };

        if det.boundaries.is_empty() {
            return Err(detection_empty_error(stats.as_ref()));
        }
        masked_fallback_used = det.masked_fallback_used;
        captured_region = det.capture_regions;
        captured_brightness = det.brightness;

        if options.verbose && show {
            if let Some(st) = stats.as_ref() {
                for line in format_detection_stats_lines(st) {
                    sink.write_text(&line);
                }
            }
            if captured_region.is_some() {
                sink.write_text(&format!(
                    "  Region: {}",
                    format_region_token(captured_region.as_ref())
                ));
            }
        }
        if show {
            for line in format_results_lines(&det.boundaries, probe.duration, &video_name, false) {
                sink.write_text(&line);
            }
        }

        save_cache(&SaveCacheInput {
            cache_path: &cache_path,
            video_path,
            probe: &probe,
            effective_interval,
            config,
            boundaries: &det.boundaries,
            masked_fallback_used,
            capture_regions: captured_region.as_ref(),
        });
        boundaries = Some(det.boundaries);
    }

    let boundaries = boundaries.expect("boundaries resolved");
    let gaps = find_gaps(&boundaries, DEFAULT_MIN_GAP_SECS);
    if show && options.verbose && !gaps.is_empty() {
        for line in format_gaps_lines(&gaps) {
            sink.write_text(&line);
        }
    }

    fs::create_dir_all(os_path(&config.output_dir)).map_err(|e| {
        AllaganEyeError::general(format!(
            "Cannot create output directory {}: {e}",
            config.output_dir.display()
        ))
    })?;

    let (active_boundaries, post_match_boundaries) = partition_post_match(&boundaries);
    let placeholder_paths: Vec<PathBuf> = (0..active_boundaries.len())
        .map(|i| PathBuf::from(format!("match_{:03}.mp4", i + 1)))
        .collect();

    if available_vendors.is_empty() {
        available_vendors = hooks.gpu_vendors.map_or_else(probe_gpu_vendors, |f| f());
    }
    let gpu_lines = hooks.gpu_info_lines.map_or_else(get_gpu_info_lines, |f| f());
    let vendor_used = use_gpu.then_some(gpu_vendor).flatten();
    let system_info = build_system_info_with(available_vendors, vendor_used, gpu_lines);
    let brightness_samples =
        build_brightness_samples(&captured_brightness, BRIGHTNESS_TIMELINE_TARGET_SAMPLES);

    let detection_completed_at = hooks.iso_now.map_or_else(iso_utc_now, |f| f());
    let warnings = build_warnings();
    let mut payload = build_metadata_payload(&MetadataBuildInput {
        video_path,
        source_duration: probe.duration,
        source_fps: probe.fps,
        detected_at: &detected_at,
        detection_started_at: &detected_at,
        detection_completed_at: &detection_completed_at,
        effective_interval,
        config,
        boundaries: &active_boundaries,
        post_match_boundaries: &post_match_boundaries,
        output_files: &placeholder_paths,
        gaps: &gaps,
        system_info: &system_info,
        brightness_samples: brightness_samples.as_ref(),
        masked_fallback_used,
        warnings: Some(&warnings),
        capture_regions: captured_region.as_ref(),
        cwd_override: options.cwd_override.as_deref(),
    })?;
    let metadata_path = config.output_dir.join("metadata.json");

    // #1141: KO / ASSIST integrated stage lands in the SAME single atomic write.
    if options.indicators {
        if show {
            sink.write_text("\nDetecting KO / ASSIST indicators ...");
        }
        let reused = if cache_hit_boundaries {
            reuse_indicators(&mut payload, video_path, &metadata_path)
        } else {
            None
        };
        let mut indicator_warning: Option<Value> = None;
        if let Some(count) = reused {
            if show {
                sink.write_text(&format!(
                    "  KO / ASSIST: 既存の検出結果を再利用しました ({count} 件)"
                ));
            }
            sink.emit_json(
                "indicators",
                &[
                    ("completed", json!(probe.duration as i64)),
                    ("total", json!(probe.duration as i64)),
                    ("reused", json!(count)),
                ],
            );
        } else {
            let mut stage_opts = DetectStageOptions::new(
                (probe.width as usize, probe.height as usize),
                probe.duration,
            );
            stage_opts.codec = (!probe.codec.is_empty()).then_some(probe.codec.clone());
            stage_opts.gpu = config.use_gpu == Some(true);

            let verbose = options.verbose;
            let duration_int = probe.duration as i64;
            {
                let sink_mu = std::sync::Mutex::new(&mut sink);
                let mut on_notice = |notice: StageNotice| match notice {
                    StageNotice::Calibrating => {
                        if show && verbose {
                            let mut g = sink_mu.lock().unwrap_or_else(|e| e.into_inner());
                            g.write_text("  resolving indicator layout ...");
                        }
                        if json_mode {
                            let mut g = sink_mu.lock().unwrap_or_else(|e| e.into_inner());
                            g.emit_json(
                                "indicators",
                                &[("completed", json!(0)), ("total", json!(duration_int))],
                            );
                        }
                    }
                    StageNotice::Layout { .. } => {}
                    StageNotice::Progress {
                        processed_s,
                        total_s,
                        eta_s,
                    } => {
                        if json_mode {
                            let mut extras = vec![
                                ("completed", json!(processed_s as i64)),
                                ("total", json!(total_s as i64)),
                            ];
                            if let Some(eta) = eta_s {
                                extras.push(("eta_s", json!(eta)));
                            }
                            let mut g = sink_mu.lock().unwrap_or_else(|e| e.into_inner());
                            g.emit_json("indicators", &extras);
                        } else if show && verbose {
                            let suffix = eta_s
                                .map(|e| format!(" [ETA {}]", format_timestamp(e)))
                                .unwrap_or_default();
                            let mut g = sink_mu.lock().unwrap_or_else(|e| e.into_inner());
                            g.write_text(&format!(
                                "  KO / ASSIST: {processed_s:.0}s / {total_s:.0}s{suffix}"
                            ));
                        }
                    }
                };
                let mut on_diag = |msg: &str| {
                    if show && verbose {
                        let mut g = sink_mu.lock().unwrap_or_else(|e| e.into_inner());
                        g.write_text(&format!("  {msg}"));
                    }
                };

                indicator_warning = attach_indicators_with(&mut payload, |p| {
                    match hooks.indicator_stage_override {
                        Some(f) => f(video_path, p, &stage_opts, &mut on_notice, &mut on_diag, stop),
                        None => detect_indicator_events(
                            video_path,
                            p,
                            &stage_opts,
                            &mut on_notice,
                            &mut on_diag,
                            stop,
                        ),
                    }
                });
            }
            // #1141 / codex P2 #3: include indicator scan duration in detection_completed_at.
            let updated_completed = hooks.iso_now.map_or_else(iso_utc_now, |f| f());
            payload.insert("detection_completed_at".into(), json!(updated_completed));
        }

        if show {
            if let Some(ref w) = indicator_warning {
                sink.write_text(&format!(
                    "  KO / ASSIST detection failed (recorded in warnings[]): {}",
                    w.get("context").cloned().unwrap_or(Value::Null)
                ));
            } else if let Some(events) = payload.get("events").and_then(Value::as_array) {
                sink.write_text(&format!("  {}", format_indicator_summary(events)));
            }
        }
    } else {
        payload.insert("indicator_status".into(), json!(INDICATOR_STATUS_SKIPPED));
    }

    // #1141 / codex P2 #1: writing_metadata MUST emit AFTER the indicator stage.
    sink.emit_json("writing_metadata", &[]);

    let payload_val = Value::Object(payload);
    match hooks.write_metadata.as_deref_mut() {
        Some(f) => f(&metadata_path, &payload_val)?,
        None => write_metadata_atomic(&metadata_path, &payload_val)?,
    }

    let shown_metadata_path = match options.cwd_override.as_deref() {
        Some(cwd) => lexical_abspath_with_cwd(&metadata_path, cwd),
        None => lexical_abspath(&metadata_path),
    };

    if show {
        sink.write_text(&format!("\nMetadata: {}", shown_metadata_path.display()));
        if options.verbose {
            sink.write_text(&format!(
                "Total: {}",
                format_duration(total_start.elapsed().as_secs_f64())
            ));
        }
    }

    sink.emit_json(
        "done",
        &[
            ("metadata_path", json!(shown_metadata_path.to_string_lossy())),
            ("matches", json!(boundaries.len())),
        ],
    );

    Ok(DetectRunResult {
        cached: cache_hit_boundaries,
        boundaries,
        metadata_path: shown_metadata_path,
    })
}
