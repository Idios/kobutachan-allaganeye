//! `allaganeye split` CLI command wiring (`allaganeye_core::pipeline::split_matches` + `indicator_stage`).
//!
//! Connects `run_split_with_hooks` and `run_split_from_metadata_with_hooks` with the shared
//! KO / ASSIST indicator stage (`#1141`) and closed-pipe-tolerant CLI writers (`#652`).

use std::io::Write;
use std::path::Path;
use std::sync::atomic::AtomicBool;

use allaganeye_core::config::SplitConfig;
use allaganeye_core::detection::format::{format_indicator_summary, format_timestamp};
use allaganeye_core::error::Result;
use allaganeye_core::highlights::scoring::DEFAULT_WINDOW_SECONDS;
use allaganeye_core::highlights::selection::{highlight_payloads, sanitize_highlights};
use allaganeye_core::pipeline::split_matches::{
    run_split_from_metadata_with_hooks, run_split_with_hooks, SplitHooks, SplitOutput,
    SplitRunOptions, SplitRunResult,
};
use allaganeye_core::video::probe::ProbeResult;
use serde_json::{Map, Value};

use crate::commands::detect::IndicatorStageHook;
use crate::commands::indicator_stage::{
    attach_indicators_with, detect_indicator_events, reuse_indicators, sanitize_highlight_events,
    sanitize_indicator_layout, DetectStageOptions, StageNotice,
};
use crate::error_report::{install_cancel_flag, writeln_tolerant};

struct CliSplitOutput<'a, W1: Write, W2: Write> {
    out: &'a mut W1,
    err: &'a mut W2,
}

impl<W1: Write + Send, W2: Write + Send> SplitOutput for CliSplitOutput<'_, W1, W2> {
    fn stdout_line(&mut self, line: &str) {
        let _ = writeln_tolerant(self.out, line);
    }
    fn stderr_line(&mut self, line: &str) {
        let _ = writeln!(self.err, "{line}");
    }
}

/// Preserve valid `indicator_layout`, `events`, and `highlights` across `split --from-metadata` (`#1141`).
pub fn preserve_indicators_from_metadata(
    source_payload: &Map<String, Value>,
    target: &mut Map<String, Value>,
    output: &mut dyn SplitOutput,
) {
    if let Some(raw_layout) = source_payload.get("indicator_layout").filter(|v| !v.is_null()) {
        if let Some(clean_layout) = sanitize_indicator_layout(Some(raw_layout)) {
            target.insert("indicator_layout".into(), clean_layout);
        } else {
            output.warning_log("Dropping malformed indicator_layout from metadata");
        }
    }
    if let Some(raw_events) = source_payload.get("events").filter(|v| !v.is_null()) {
        if let Some(clean_events) = sanitize_highlight_events(Some(raw_events)) {
            let raw_len = raw_events.as_array().map(Vec::len);
            let mut highlights = if raw_len != Some(clean_events.len()) {
                Vec::new()
            } else {
                source_payload
                    .get("highlights")
                    .map(|h| sanitize_highlights(h, Some(&clean_events)))
                    .unwrap_or_default()
            };
            if highlights.is_empty() {
                highlights =
                    highlight_payloads(&clean_events, DEFAULT_WINDOW_SECONDS).unwrap_or_default();
            }
            target.insert("events".into(), Value::Array(clean_events));
            if !highlights.is_empty() {
                target.insert("highlights".into(), Value::Array(highlights));
            }
        } else {
            output.warning_log("Dropping malformed events from metadata");
        }
    }
}

/// Run `allaganeye split <video>` with integrated KO / ASSIST stage wired via `before_write` hook.
#[allow(clippy::too_many_arguments)]
pub fn run_split_cli_with_hooks<W1: Write + Send, W2: Write + Send>(
    video_path: &Path,
    config: &SplitConfig,
    options: &SplitRunOptions,
    mut hooks: SplitHooks<'_>,
    indicator_stage_override: Option<&IndicatorStageHook<'_>>,
    out: &mut W1,
    err: &mut W2,
    stop: Option<&AtomicBool>,
) -> Result<SplitRunResult> {
    let show = !options.quiet;
    let verbose = options.verbose;
    let metadata_path = config.output_dir.join("metadata.json");
    let use_gpu = config.use_gpu == Some(true);

    // Probe info needed by indicator stage when running fresh inside before_write.
    let mut before_write_cb = |payload: &mut Map<String, Value>,
                               cache_hit: bool,
                               probe: &ProbeResult,
                               output: &mut dyn SplitOutput|
     -> Result<()> {
        if cache_hit {
            if let Some(reused) = reuse_indicators(payload, video_path, &metadata_path) {
                if show {
                    output.stdout_line(&format!(
                        "KO / ASSIST: 既存の検出結果を再利用しました ({reused} 件)"
                    ));
                }
                return Ok(());
            }
        }
        if show {
            output.stdout_line("\nDetecting KO / ASSIST indicators ...");
        }
        let mut stage_opts = DetectStageOptions::new(
            (probe.width as usize, probe.height as usize),
            probe.duration,
        );
        stage_opts.codec = (!probe.codec.is_empty()).then_some(probe.codec.clone());
        stage_opts.gpu = use_gpu;

        let out_mu = std::sync::Mutex::new(output);
        let mut on_notice = |notice: StageNotice| match notice {
            StageNotice::Calibrating => {
                if show && verbose {
                    let mut g = out_mu.lock().unwrap_or_else(|e| e.into_inner());
                    g.stdout_line("  resolving indicator layout ...");
                }
            }
            StageNotice::Layout { .. } => {}
            StageNotice::Progress {
                processed_s,
                total_s,
                eta_s,
            } => {
                if show && verbose {
                    let suffix = eta_s
                        .map(|e| format!(" [ETA {}]", format_timestamp(e)))
                        .unwrap_or_default();
                    let mut g = out_mu.lock().unwrap_or_else(|e| e.into_inner());
                    g.stdout_line(&format!(
                        "  KO / ASSIST: {processed_s:.0}s / {total_s:.0}s{suffix}"
                    ));
                }
            }
        };
        let mut on_diag = |msg: &str| {
            if show && verbose {
                let mut g = out_mu.lock().unwrap_or_else(|e| e.into_inner());
                g.stdout_line(&format!("  {msg}"));
            }
        };

        let warn = attach_indicators_with(payload, |p| match indicator_stage_override {
            Some(f) => f(video_path, p, &stage_opts, &mut on_notice, &mut on_diag, stop),
            None => detect_indicator_events(
                video_path,
                p,
                &stage_opts,
                &mut on_notice,
                &mut on_diag,
                stop,
            ),
        });
        let output = out_mu.into_inner().unwrap_or_else(|e| e.into_inner());

        if show {
            if let Some(w) = warn {
                output.stdout_line(&format!(
                    "  KO / ASSIST detection failed (recorded in warnings[]): {}",
                    w.get("context").cloned().unwrap_or(Value::Null)
                ));
            } else if let Some(events) = payload.get("events").and_then(Value::as_array) {
                output.stdout_line(&format!("  {}", format_indicator_summary(events)));
            }
        }
        Ok(())
    };

    let mut split_out = CliSplitOutput { out, err };
    if options.indicators && hooks.before_write.is_none() {
        let mut local_hooks = SplitHooks {
            probe: hooks.probe,
            split_video: hooks.split_video,
            detect_override: hooks.detect_override,
            detect_hooks: hooks.detect_hooks,
            gpu_vendors: hooks.gpu_vendors,
            gpu_info_lines: hooks.gpu_info_lines,
            disk_free: hooks.disk_free,
            env_header: hooks.env_header,
            iso_now: hooks.iso_now,
            before_write: Some(&mut before_write_cb),
            preserve_indicators: hooks.preserve_indicators,
            cpu_count_override: hooks.cpu_count_override,
        };
        run_split_with_hooks(video_path, config, options, &mut local_hooks, &mut split_out)
    } else {
        run_split_with_hooks(video_path, config, options, &mut hooks, &mut split_out)
    }
}

/// Run `allaganeye split --from-metadata <metadata.json>` preserving sanitized indicator fields.
pub fn run_split_from_metadata_cli_with_hooks<W1: Write + Send, W2: Write + Send>(
    metadata_path: &Path,
    config: &SplitConfig,
    options: &SplitRunOptions,
    hooks: &mut SplitHooks<'_>,
    out: &mut W1,
    err: &mut W2,
) -> Result<SplitRunResult> {
    let mut split_out = CliSplitOutput { out, err };
    if hooks.preserve_indicators.is_none() {
        hooks.preserve_indicators = Some(&preserve_indicators_from_metadata);
        let r =
            run_split_from_metadata_with_hooks(metadata_path, config, options, hooks, &mut split_out);
        hooks.preserve_indicators = None;
        r
    } else {
        run_split_from_metadata_with_hooks(metadata_path, config, options, hooks, &mut split_out)
    }
}

/// Production entry point for `allaganeye split <video>`.
pub fn run_split_cli(
    video_path: &Path,
    config: &SplitConfig,
    options: &SplitRunOptions,
    out: &mut (impl Write + Send),
    err: &mut (impl Write + Send),
) -> Result<SplitRunResult> {
    let cancel = install_cancel_flag();
    run_split_cli_with_hooks(
        video_path,
        config,
        options,
        SplitHooks::default(),
        None,
        out,
        err,
        Some(cancel.as_ref()),
    )
}

/// Production entry point for `allaganeye split --from-metadata <metadata.json>`.
pub fn run_split_from_metadata_cli(
    metadata_path: &Path,
    config: &SplitConfig,
    options: &SplitRunOptions,
    out: &mut (impl Write + Send),
    err: &mut (impl Write + Send),
) -> Result<SplitRunResult> {
    let mut hooks = SplitHooks::default();
    run_split_from_metadata_cli_with_hooks(metadata_path, config, options, &mut hooks, out, err)
}
