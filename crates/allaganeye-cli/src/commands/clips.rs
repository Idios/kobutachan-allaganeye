//! `allaganeye clips` CLI command (#135 / #1050 Phase A).
//!
//! Port of `allaganeye/commands/clips.py`.

use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Mutex;

use allaganeye_core::detection::format::format_hms;
use allaganeye_core::detection::metadata_writer::{
    file_mtime_ms, read_metadata, resolve_source_path,
};
use allaganeye_core::error::{AllaganEyeError, Result};
use allaganeye_core::export::clips::{
    filter_clips, plan_clips, plan_highlight_clips, Clip, ClipPlan, HighlightRef,
    DEFAULT_GAP_SECONDS, DEFAULT_POST_SECONDS, DEFAULT_PRE_SECONDS,
};
use allaganeye_core::export::digest::{
    export_digest, order_clips_for_digest, resolve_digest_path, DigestConfig, DigestOrder,
    DEFAULT_DIGEST_NAME,
};
use allaganeye_core::export::encoder::{enumerate_h264_encoders, EncoderSlot};
use allaganeye_core::export::paths::{display_io_error, os_path, path_error_note};
use allaganeye_core::export::pool::{
    export_matches, resolve_output_paths, ExportMatch, ExportPoolConfig,
};
use allaganeye_core::export::schema::{ExportSummary, ProgressEvent};
use allaganeye_core::export::video_options::{ClipVideoOptions, VideoFpsCap, VideoResolution};
use allaganeye_core::highlights::scoring::{Highlight, DEFAULT_WINDOW_SECONDS};
use allaganeye_core::highlights::selection::{
    highlights_from_events, load_highlights, rank_clips,
};
use serde_json::{json, Map, Value};

use crate::commands::export::string_list;
use crate::error_report::{install_cancel_flag, writeln_tolerant};

/// Default output filename pattern (`{idx}` is the 1-based clip index).
pub const DEFAULT_NAME_PATTERN: &str = "clip_{idx:03}_{type}_{start}.mp4";

/// Options for `allaganeye clips`.
#[derive(Debug, Clone)]
pub struct ClipsOptions {
    pub metadata_path: PathBuf,
    pub output_dir: Option<PathBuf>,
    pub pre: f64,
    pub post: f64,
    pub gap: f64,
    pub codec: String,
    pub resolution: String,
    pub fps: String,
    pub digest: bool,
    pub digest_name: Option<String>,
    pub digest_order: Option<String>,
    pub keep_clips: bool,
    pub name_pattern: String,
    pub concurrency: Option<i32>,
    pub event_indexes: Vec<i64>,
    pub rank: bool,
    pub top: Option<i64>,
    pub window: Option<f64>,
    pub expected_mtime: Option<i64>,
    pub overwrite: bool,
    pub json_mode: bool,
    pub quiet: bool,
}

impl Default for ClipsOptions {
    fn default() -> Self {
        Self {
            metadata_path: PathBuf::new(),
            output_dir: None,
            pre: DEFAULT_PRE_SECONDS,
            post: DEFAULT_POST_SECONDS,
            gap: DEFAULT_GAP_SECONDS,
            codec: "copy".into(),
            resolution: "original".into(),
            fps: "original".into(),
            digest: false,
            digest_name: None,
            digest_order: None,
            keep_clips: false,
            name_pattern: DEFAULT_NAME_PATTERN.into(),
            concurrency: None,
            event_indexes: Vec::new(),
            rank: false,
            top: None,
            window: None,
            expected_mtime: None,
            overwrite: false,
            json_mode: false,
            quiet: false,
        }
    }
}

fn require_non_negative(name: &str, value: f64) -> Result<f64> {
    if !value.is_finite() || value < 0.0 {
        return Err(AllaganEyeError::config_validation(format!(
            "{name} must be a finite number >= 0, got {value}"
        )));
    }
    Ok(value)
}

/// Guard read-side mtime equality before and after reading `metadata.json`.
pub fn guard_read_mtime_i64(
    expected_mtime: Option<i64>,
    before: Option<u64>,
    after: Option<u64>,
) -> Result<()> {
    let Some(expected) = expected_mtime else {
        return Ok(());
    };
    let before_i = before.map(|v| v as i64);
    let after_i = after.map(|v| v as i64);
    if before_i != Some(expected) || after_i != Some(expected) {
        return Err(AllaganEyeError::metadata_conflict(format!(
            "metadata.json changed on disk (expected mtime {expected}, got {before_i:?} -> {after_i:?}); reload the metadata before cutting clips"
        )));
    }
    Ok(())
}

fn resolve_highlights(
    payload_val: &Value,
    events: &[Value],
    window: Option<f64>,
) -> Result<Vec<Highlight>> {
    if let Some(w) = window {
        return highlights_from_events(events, w);
    }
    if let Some(loaded) = load_highlights(payload_val, Some(events)) {
        return Ok(loaded);
    }
    highlights_from_events(events, DEFAULT_WINDOW_SECONDS)
}

fn to_highlight_refs(highlights: &[Highlight]) -> Vec<HighlightRef> {
    highlights
        .iter()
        .map(|h| HighlightRef {
            event_positions: h.event_positions.clone(),
            score: h.score,
        })
        .collect()
}

/// Load `metadata.json`, validate planning options, and build the [`ClipPlan`].
pub fn load_clip_plan(opts: &ClipsOptions) -> Result<(Map<String, Value>, ClipPlan)> {
    require_non_negative("--pre", opts.pre)?;
    require_non_negative("--post", opts.post)?;
    require_non_negative("--gap", opts.gap)?;

    let top_usize = match opts.top {
        Some(t) if t < 1 => {
            return Err(AllaganEyeError::config_validation(format!(
                "--top must be >= 1, got {t}"
            )));
        }
        Some(t) => Some(t as usize),
        None => None,
    };
    if let Some(w) = opts.window {
        require_non_negative("--window", w)?;
    }
    if !opts.event_indexes.is_empty() && opts.window.is_some() {
        return Err(AllaganEyeError::config_validation(
            "--event-index cannot be combined with --window",
        ));
    }
    let mut validated_event_indexes = Vec::with_capacity(opts.event_indexes.len());
    for &idx in &opts.event_indexes {
        if idx < 1 {
            return Err(AllaganEyeError::config_validation(format!(
                "--event-index must be >= 1 (1-based position in events[]), got {idx}"
            )));
        }
        validated_event_indexes.push(idx as usize);
    }

    let before = file_mtime_ms(&opts.metadata_path);
    let payload = read_metadata(&opts.metadata_path)?;
    let after = file_mtime_ms(&opts.metadata_path);
    guard_read_mtime_i64(opts.expected_mtime, before, after)?;

    let events = match payload.get("events") {
        Some(Value::Array(arr)) if !arr.is_empty() => arr.as_slice(),
        _ => {
            return Err(AllaganEyeError::input_file(format!(
                "{} has no events; run `allaganeye indicators {}` first (L4 events are required to plan clips)",
                opts.metadata_path.display(),
                opts.metadata_path.display(),
            )));
        }
    };
    let matches_slice: &[Value] = match payload.get("matches") {
        None | Some(Value::Null) => &[],
        Some(Value::Array(arr)) => arr.as_slice(),
        Some(other) => {
            return Err(AllaganEyeError::input_file(format!(
                "{}: 'matches' must be a list, got {}",
                opts.metadata_path.display(),
                json_type_name(other),
            )));
        }
    };

    let effective_rank = opts.rank || top_usize.is_some() || opts.window.is_some();
    let plan = if effective_rank {
        let payload_val = Value::Object(payload.clone());
        let highlights = resolve_highlights(&payload_val, events, opts.window)?;
        let refs = to_highlight_refs(&highlights);
        let planned = plan_highlight_clips(
            events,
            matches_slice,
            Some(&refs),
            opts.pre,
            opts.post,
            top_usize,
        )?;
        let ranked = rank_clips(&planned, &highlights, None)?;
        if validated_event_indexes.is_empty() {
            ranked
        } else {
            filter_clips(&ranked, &validated_event_indexes)
        }
    } else {
        let planned = plan_clips(events, matches_slice, opts.pre, opts.post, opts.gap);
        if validated_event_indexes.is_empty() {
            planned
        } else {
            filter_clips(&planned, &validated_event_indexes)
        }
    };

    Ok((payload, plan))
}

fn json_type_name(v: &Value) -> &'static str {
    match v {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Number(_) => "int",
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
    }
}

fn finite_seconds(v: Option<&Value>) -> Option<f64> {
    let val = v?;
    let f = val.as_f64()?;
    if f.is_finite() {
        Some(f)
    } else {
        None
    }
}

fn exact_match_index(v: Option<&Value>) -> Option<i64> {
    let val = v?;
    if val.is_boolean() {
        return None;
    }
    if let Some(i) = val.as_i64() {
        return Some(i);
    }
    val.as_u64().and_then(|u| i64::try_from(u).ok())
}

/// Explain why a requested 1-based `--event-index` yielded no clip (`ae-eval5..7`).
pub fn event_missing_reason(
    payload: &Map<String, Value>,
    index: usize,
    opts: &ClipsOptions,
) -> String {
    let events = payload.get("events").and_then(Value::as_array);
    let count = events.map_or(0, Vec::len);
    let Some(events) = events else {
        return format!("--event-index ({index}) is out of range (events[] has {count} entries)");
    };
    if index < 1 || index > count {
        return format!("--event-index ({index}) is out of range (events[] has {count} entries)");
    }
    let Some(event) = events[index - 1].as_object() else {
        return format!("--event-index ({index}) does not point to a valid event");
    };
    let signal_id = event.get("signal_id").and_then(Value::as_str);
    let timestamp = finite_seconds(event.get("timestamp"));
    let raw_end = event.get("end").filter(|v| !v.is_null());
    let event_end = match raw_end {
        Some(v) => finite_seconds(Some(v)),
        None => timestamp,
    };
    if signal_id.is_none_or(str::is_empty) || timestamp.is_none() || event_end.is_none() {
        return format!("--event-index ({index}) does not point to a valid event");
    }

    let match_idx = exact_match_index(event.get("match_index"));
    let matches_arr = payload
        .get("matches")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let has_span = match_idx.is_some_and(|midx| {
        matches_arr.iter().any(|m| {
            let Some(obj) = m.as_object() else {
                return false;
            };
            if exact_match_index(obj.get("index")) != Some(midx) {
                return false;
            }
            let Some(s) = finite_seconds(obj.get("start_time")) else {
                return false;
            };
            let Some(e) = finite_seconds(obj.get("end_time")) else {
                return false;
            };
            e > s
        })
    });
    if !has_span {
        return format!("--event-index ({index}) is outside any match interval");
    }

    let effective_rank = opts.rank || opts.top.is_some() || opts.window.is_some();
    let full_plan = if effective_rank {
        let payload_val = Value::Object(payload.clone());
        match resolve_highlights(&payload_val, events, opts.window) {
            Ok(highlights) => {
                let refs = to_highlight_refs(&highlights);
                plan_highlight_clips(events, matches_arr, Some(&refs), opts.pre, opts.post, None)
                    .unwrap_or(ClipPlan {
                        clips: Vec::new(),
                        outside_events: 0,
                        merged_events: 0,
                    })
            }
            Err(_) => ClipPlan {
                clips: Vec::new(),
                outside_events: 0,
                merged_events: 0,
            },
        }
    } else {
        plan_clips(events, matches_arr, opts.pre, opts.post, opts.gap)
    };

    if !full_plan
        .clips
        .iter()
        .any(|clip| clip.event_indexes.contains(&index))
    {
        return format!(
            "--event-index ({index}) has no positive-width clip inside its match interval"
        );
    }
    if effective_rank {
        if let Some(top) = opts.top {
            return format!(
                "--event-index ({index}) is not among the top {top} clips (increase --top or remove it)"
            );
        }
    }
    format!("--event-index ({index}) did not match any planned clip")
}

/// Run `allaganeye clips` using live `export_matches` / `export_digest` and process SIGINT handling.
pub fn run_clips(opts: &ClipsOptions, out: &mut (impl Write + Send), err: &mut (impl Write + Send)) -> u8 {
    let cancel = install_cancel_flag();
    run_clips_with_runners(
        opts, out, err, cancel.as_ref(),
        |m, s, c, cb, f| export_matches(m, s, c, cb, f),
        |m, s, c, cb, f| export_digest(m, s, c, cb, f),
    )
}

/// Core `clips` execution with injectable export runner for deterministic testing.
pub fn run_clips_with_runner<F>(opts: &ClipsOptions, out: &mut (impl Write + Send), err: &mut (impl Write + Send), cancel_flag: &AtomicBool, runner: F) -> u8
where
    F: FnOnce(&[ExportMatch], &[EncoderSlot], &ExportPoolConfig<'_>, &(dyn Fn(ProgressEvent) + Sync), &AtomicBool) -> Result<ExportSummary>,
{
    run_clips_with_runners(opts, out, err, cancel_flag, runner, |m, s, c, cb, f| export_digest(m, s, c, cb, f))
}

/// Core `clips` execution with injectable clip and digest runners for deterministic testing.
pub fn run_clips_with_runners<F, D>(
    opts: &ClipsOptions, out: &mut (impl Write + Send), err: &mut (impl Write + Send),
    cancel_flag: &AtomicBool, runner: F, digest_runner: D,
) -> u8
where
    F: FnOnce(&[ExportMatch], &[EncoderSlot], &ExportPoolConfig<'_>, &(dyn Fn(ProgressEvent) + Sync), &AtomicBool) -> Result<ExportSummary>,
    D: FnOnce(&[ExportMatch], &[EncoderSlot], &DigestConfig<'_>, &(dyn Fn(ProgressEvent) + Sync), &AtomicBool) -> Result<ExportSummary>,
{
    if opts.json_mode && opts.quiet {
        let _ = writeln!(err, "error: --json and --quiet are mutually exclusive");
        return 2;
    }

    let run_result: Result<ExportSummary> = (|| {
        let (payload, plan) = load_clip_plan(opts)?;
        if let Some(top) = opts.top {
            if opts.event_indexes.is_empty() && (plan.clips.len() as i64) < top {
                write_progress(
                    err,
                    opts,
                    &format!(
                        "note: --top {top} requested, but only {} clip(s) are available (highlights without usable events are skipped)",
                        plan.clips.len()
                    ),
                );
            }
        }

        if !matches!(opts.codec.as_str(), "copy" | "h264") {
            return Err(AllaganEyeError::config_validation(format!("--codec must be one of copy, h264, got '{}'", opts.codec)));
        }
        let video_opts = ClipVideoOptions {
            resolution: VideoResolution::parse(&opts.resolution)?,
            fps: VideoFpsCap::parse(&opts.fps)?,
        };
        video_opts.validate_for_codec(&opts.codec)?;
        if !opts.digest {
            if opts.digest_name.is_some() { return Err(AllaganEyeError::config_validation("--digest-name requires --digest")); }
            if opts.digest_order.is_some() { return Err(AllaganEyeError::config_validation("--digest-order requires --digest")); }
            if opts.keep_clips { return Err(AllaganEyeError::config_validation("--keep-clips requires --digest")); }
        }
        let digest_order = if opts.digest {
            DigestOrder::parse(opts.digest_order.as_deref().unwrap_or("chronological"))?
        } else { DigestOrder::Chronological };
        if let Some(c) = opts.concurrency {
            if c < 1 {
                return Err(AllaganEyeError::config_validation(format!(
                    "--concurrency must be >= 1, got {c}"
                )));
            }
        }

        let source = resolve_source_path(&payload, Some(&opts.metadata_path))?;

        if plan.outside_events > 0 {
            write_progress(
                err,
                opts,
                &format!(
                    "warning: {} event(s) fall outside every match and were skipped (a clip range cannot be clamped to a match)",
                    plan.outside_events
                ),
            );
        }
        if plan.merged_events > 0 {
            write_progress(
                err,
                opts,
                &format!("{} event(s) share a clip with other events", plan.merged_events),
            );
        }
        for clip in &plan.clips {
            if clip.excluded_events.is_empty() {
                continue;
            }
            let times: Vec<String> = clip
                .excluded_events
                .iter()
                .map(|(_, ts)| format_hms(*ts))
                .collect();
            let note = if clip.signal_ids.is_empty() {
                format!(
                    "note: all {} event(s) in the same highlight fall outside the manual range of clip {:03} (no events included; using type 'clip': {})",
                    clip.excluded_events.len(),
                    clip.index,
                    times.join(", "),
                )
            } else {
                format!(
                    "note: {} event(s) in the same highlight fall outside the manual range of clip {:03} and are not written ({})",
                    clip.excluded_events.len(),
                    clip.index,
                    times.join(", "),
                )
            };
            write_progress(err, opts, &note);
        }

        let target_dir = opts.output_dir.clone().unwrap_or_else(|| {
            opts.metadata_path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .map(|p| p.join("clips"))
                .unwrap_or_else(|| PathBuf::from("clips"))
        });
        if opts.digest {
            let raw = opts.digest_name.as_deref().unwrap_or(DEFAULT_DIGEST_NAME);
            resolve_digest_path(raw, &opts.codec, video_opts.resolution.as_str(), &target_dir, &source, &[])?;
        }

        if plan.clips.is_empty() {
            if !opts.event_indexes.is_empty() {
                for &idx in &opts.event_indexes {
                    let reason = event_missing_reason(&payload, idx as usize, opts);
                    write_progress(err, opts, &format!("no clips to write: {reason}"));
                }
            } else {
                write_progress(err, opts, "no clips to write (no events inside match intervals)");
            }
            let summary = ExportSummary::default();
            if opts.json_mode {
                let line = ProgressEvent::summary(&summary).to_json_line();
                let _ = writeln_tolerant(out, line.trim_end_matches('\n'));
                let _ = out.flush();
            }
            return Ok(summary);
        }

        for &idx in &opts.event_indexes {
            let idx_u = idx as usize;
            for clip in &plan.clips {
                if clip.event_indexes.contains(&idx_u)
                    && clip.excluded_events.iter().any(|(pos, _)| *pos == idx_u)
                {
                    write_progress(
                        err,
                        opts,
                        &format!(
                            "note: --event-index ({idx}) is outside the manual range of clip {:03} and that event is not included in the clip",
                            clip.index
                        ),
                    );
                }
            }
        }

        let sys_info = payload
            .get("system_info")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let vendors = string_list(&sys_info, "gpu_vendors_available");
        let pref_raw = string_list(&sys_info, "vendor_preference");
        let preference = if pref_raw.is_empty() {
            vec!["nvidia".into(), "amd".into(), "intel".into()]
        } else {
            pref_raw
        };
        let gpu_models = string_list(&sys_info, "gpu");
        let mut slots = enumerate_h264_encoders(&vendors, &preference, &gpu_models);
        if opts.codec == "copy" {
            slots.truncate(1);
        } else if let Some(cap) = opts.concurrency {
            slots.truncate(cap as usize);
        }

        let source_fps = payload.get("source_fps").and_then(Value::as_f64);
        let video_filter = if opts.codec == "h264" { video_opts.build_video_filter(source_fps) } else { None };
        let effective_rank = opts.rank || opts.top.is_some() || opts.window.is_some();
        let ordered_clips = if opts.digest {
            let hl = if digest_order == DigestOrder::Score && !effective_rank {
                let evs = payload.get("events").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
                Some(resolve_highlights(&Value::Object(payload.clone()), evs, opts.window)?)
            } else { None };
            order_clips_for_digest(&plan.clips, digest_order, effective_rank, hl.as_deref())
        } else { plan.clips.clone() };
        let matches: Vec<ExportMatch> = ordered_clips.iter().map(|clip| ExportMatch {
            index: clip.index, start: clip.start, end: clip.end,
            type_label: clip.type_label(), video_filter: video_filter.clone(),
        }).collect();

        // Preflight sandbox & identity collision check BEFORE checking/creating files.
        let keep_paths = if !opts.digest || opts.keep_clips {
            let paths = resolve_output_paths(&matches, &opts.name_pattern, &target_dir, &source)?;
            if opts.digest {
                let mut rels = Vec::with_capacity(paths.len());
                for p in &paths {
                    let rel = p.strip_prefix(&target_dir).map_err(|_| {
                        AllaganEyeError::config_validation(format!("clip output path {} is outside output directory {}", p.display(), target_dir.display()))
                    })?;
                    let s = rel.to_str().ok_or_else(|| {
                        AllaganEyeError::config_validation(format!("clip output path contains non-UTF-8 bytes: {}", p.display()))
                    })?;
                    rels.push(s.to_string());
                }
                allaganeye_core::export::digest::format_concat_list(&rels)?;
            }
            paths
        } else { Vec::new() };
        let digest_path_opt = if opts.digest {
            let raw = opts.digest_name.as_deref().unwrap_or(DEFAULT_DIGEST_NAME);
            Some(resolve_digest_path(raw, &opts.codec, video_opts.resolution.as_str(), &target_dir, &source, &keep_paths)?)
        } else { None };
        let existing: Vec<&PathBuf> = keep_paths.iter().chain(digest_path_opt.iter()).filter(|p| os_path(p).exists()).collect();
        if !existing.is_empty() && !opts.overwrite {
            return Err(AllaganEyeError::config_validation(format!(
                "{} clip output(s) already exist (e.g. {}); pass --overwrite to replace them, or choose another --output-dir.",
                existing.len(), existing[0].display(),
            )));
        }

        if let Err(io_err) = fs::create_dir_all(os_path(&target_dir)) {
            let detail = format!(
                "cannot create output directory {}: {}{}",
                target_dir.display(),
                display_io_error(&io_err, Some(&target_dir), None),
                path_error_note(&target_dir, io_err.raw_os_error(), cfg!(windows), None),
            );
            return Err(AllaganEyeError::config_validation(detail));
        }

        let by_index: HashMap<usize, &Clip> = ordered_clips.iter().map(|c| (c.index, c)).collect();
        let total_media_s: f64 = ordered_clips.iter().map(Clip::duration).sum();
        let digest_label = video_opts.format_summary_label(&opts.codec, source_fps);
        let digest_display = digest_path_opt.as_ref().map(|p| p.display().to_string());
        let pool_cfg = ExportPoolConfig {
            source_video: &source, output_dir: &target_dir,
            codec: &opts.codec, name_pattern: &opts.name_pattern,
        };

        let summary = {
            let out_mu = Mutex::new(&mut *out);
            let err_mu = Mutex::new(&mut *err);
            let json_mode = opts.json_mode;
            let quiet = opts.quiet;
            let codec = opts.codec.as_str();

            let progress_cb = |ev: ProgressEvent| {
                if json_mode {
                    let mut guard = out_mu.lock().unwrap_or_else(|e| e.into_inner());
                    let line = ev.to_json_line();
                    let _ = writeln_tolerant(&mut **guard, line.trim_end_matches('\n'));
                    let _ = guard.flush();
                } else if !quiet {
                    let p = ev.payload();
                    match p.get("type").and_then(Value::as_str) {
                        Some("result") => {
                            let idx = p.get("match_index").and_then(Value::as_u64).unwrap_or(0) as usize;
                            let shown = PathBuf::from(
                                p.get("output_path").and_then(Value::as_str).unwrap_or(""),
                            );
                            if idx == 0 {
                                let mut guard = out_mu.lock().unwrap_or_else(|e| e.into_inner());
                                let _ = writeln_tolerant(&mut **guard, &format!("[OK] digest {total_media_s:.1}s -> {} ({digest_label})", shown.display()));
                                return;
                            }
                            let enc = if codec == "copy" {
                                "copy"
                            } else {
                                p.get("encoder_used").and_then(Value::as_str).unwrap_or("")
                            };
                            let (where_part, suffix) = match by_index.get(&idx) {
                                Some(clip) => {
                                    let w = format!(
                                        "{}-{} {} {:.1}s ",
                                        format_hms(clip.start),
                                        format_hms(clip.end),
                                        clip.type_label(),
                                        clip.duration(),
                                    );
                                    let s = match (clip.score, clip.rank) {
                                        (Some(sc), Some(rk)) => {
                                            format!(" score={sc:.3} rank={rk}")
                                        }
                                        _ => String::new(),
                                    };
                                    (w, s)
                                }
                                None => (String::new(), String::new()),
                            };
                            let mut guard = out_mu.lock().unwrap_or_else(|e| e.into_inner());
                            let _ = writeln_tolerant(
                                &mut **guard,
                                &format!(
                                    "[OK] clip {idx:03} {where_part}-> {} ({enc}){suffix}",
                                    shown.display()
                                ),
                            );
                        }
                        Some("error") => {
                            let idx = p.get("match_index").and_then(Value::as_u64).unwrap_or(0);
                            let msg = p.get("error_message").and_then(Value::as_str).unwrap_or("");
                            let mut guard = err_mu.lock().unwrap_or_else(|e| e.into_inner());
                            if idx == 0 {
                                let _ = writeln!(&mut **guard, "[FAIL] digest -> {}: {msg}", digest_display.as_deref().unwrap_or("digest.mp4"));
                            } else { let _ = writeln!(&mut **guard, "[FAIL] clip {idx:03}: {msg}"); }
                        }
                        Some("fallback") => {
                            let idx = p.get("match_index").and_then(Value::as_u64).unwrap_or(0);
                            let from = p.get("fallback_from").and_then(Value::as_str).unwrap_or("");
                            let to = p.get("fallback_to").and_then(Value::as_str).unwrap_or("");
                            let mut guard = err_mu.lock().unwrap_or_else(|e| e.into_inner());
                            if idx == 0 {
                                let _ = writeln!(&mut **guard, "[fallback] digest: {from} -> {to}");
                            } else { let _ = writeln!(&mut **guard, "[fallback] clip {idx:03}: {from} -> {to}"); }
                        }
                        _ => {}
                    }
                }
            };

            if let Some(digest_path) = digest_path_opt.as_deref() {
                let dcfg = DigestConfig { source_video: &source, output_dir: &target_dir, digest_path, codec: &opts.codec, keep_clips: opts.keep_clips, keep_clip_paths: &keep_paths };
                digest_runner(&matches, &slots, &dcfg, &progress_cb, cancel_flag)?
            } else { runner(&matches, &slots, &pool_cfg, &progress_cb, cancel_flag)? }
        };

        if opts.json_mode {
            let line = ProgressEvent::summary(&summary).to_json_line();
            let _ = writeln_tolerant(out, line.trim_end_matches('\n'));
            let _ = out.flush();
        }
        Ok(summary)
    })();

    let summary = match run_result {
        Ok(s) => s,
        Err(e) => {
            if opts.json_mode {
                let line = json!({"type": "error", "message": e.message()}).to_string();
                let _ = writeln_tolerant(out, &line);
                let _ = out.flush();
            }
            write_progress(err, opts, &format!("Error: {}", e.message()));
            return e.exit_code();
        }
    };

    if summary.cancelled {
        return 130;
    }
    if summary.failure > 0 {
        return 1;
    }
    0
}

fn write_progress(err: &mut impl Write, opts: &ClipsOptions, msg: &str) {
    if !opts.json_mode && !opts.quiet {
        let _ = writeln!(err, "{msg}");
    }
}
