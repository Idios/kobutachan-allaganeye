//! `allaganeye export` CLI command (#761).
//!
//! Port of `allaganeye/commands/export.py`.

use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Mutex;

use allaganeye_core::detection::metadata_writer::resolve_source_path;
use allaganeye_core::error::{AllaganEyeError, Result};
use allaganeye_core::export::encoder::{enumerate_h264_encoders, EncoderSlot};
use allaganeye_core::export::paths::{display_io_error, os_path, path_error_note};
use allaganeye_core::export::pool::{
    export_matches, resolve_output_paths, ExportMatch, ExportPoolConfig,
};
use allaganeye_core::export::schema::{ExportSummary, ProgressEvent};
use allaganeye_core::export::wire::WireWriter;
use serde_json::{json, Map, Value};

use crate::error_report::{install_cancel_flag, report_app_error, writeln_tolerant};

/// Options for `allaganeye export`.
#[derive(Debug, Clone)]
pub struct ExportOptions {
    pub metadata_path: Option<PathBuf>,
    pub stdin: bool,
    pub output_dir: PathBuf,
    pub codec: String,
    pub concurrency: Option<i32>,
    pub name_pattern: String,
    pub quiet: bool,
    pub json_mode: bool,
    pub include: Option<String>,
    pub exclude: Option<String>,
}

/// Parse a comma-separated list of integer match indexes. Returns `Err(msg)` for invalid tokens.
pub fn parse_indexes_csv(value: Option<&str>) -> std::result::Result<Option<BTreeSet<i64>>, String> {
    let Some(raw) = value.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let mut out = BTreeSet::new();
    for tok in raw.split(',') {
        let trimmed = tok.trim();
        if trimmed.is_empty() {
            continue;
        }
        let parsed = trimmed
            .parse::<i64>()
            .map_err(|_| format!("invalid index token: '{trimmed}'"))?;
        out.insert(parsed);
    }
    Ok(Some(out))
}

/// Load metadata JSON object either from `stdin_reader` (UTF-8 bytes) or `metadata_path`.
pub fn load_metadata_json(
    metadata_path: Option<&Path>,
    use_stdin: bool,
    stdin_reader: &mut dyn Read,
) -> std::result::Result<Map<String, Value>, (u8, String)> {
    if use_stdin {
        if metadata_path.is_some() {
            return Err((
                2,
                "error: --stdin is mutually exclusive with metadata_path".to_string(),
            ));
        }
        let mut raw = Vec::new();
        stdin_reader
            .read_to_end(&mut raw)
            .map_err(|e| (2, format!("error: cannot read metadata: {e}")))?;
        let text = String::from_utf8(raw)
            .map_err(|e| (2, format!("error: cannot read metadata: {e}")))?;
        let parsed: Value = serde_json::from_str(&text)
            .map_err(|e| (2, format!("error: cannot read metadata: {e}")))?;
        return parsed
            .as_object()
            .cloned()
            .ok_or_else(|| (2, "error: invalid metadata content: expected JSON object".to_string()));
    }
    let Some(path) = metadata_path else {
        return Err((
            2,
            "error: metadata_path is required unless --stdin is set".to_string(),
        ));
    };
    let text = fs::read_to_string(path)
        .map_err(|e| (2, format!("error: cannot read metadata: {e}")))?;
    let parsed: Value = serde_json::from_str(&text)
        .map_err(|e| (2, format!("error: cannot read metadata: {e}")))?;
    parsed
        .as_object()
        .cloned()
        .ok_or_else(|| (2, "error: invalid metadata content: expected JSON object".to_string()))
}

pub(crate) fn json_int(val: Option<&Value>, key: &str) -> std::result::Result<i64, String> {
    let Some(v) = val else {
        return Err(format!("missing required key '{key}'"));
    };
    if let Some(i) = v.as_i64() {
        return Ok(i);
    }
    if let Some(u) = v.as_u64() {
        return i64::try_from(u).map_err(|_| format!("key '{key}' out of range"));
    }
    if let Some(s) = v.as_str() {
        return s
            .trim()
            .parse::<i64>()
            .map_err(|_| format!("invalid integer for '{key}': {s:?}"));
    }
    Err(format!("invalid integer for '{key}'"))
}

pub(crate) fn json_float(val: Option<&Value>, key: &str) -> std::result::Result<f64, String> {
    let Some(v) = val else {
        return Err(format!("missing required key '{key}'"));
    };
    let parsed = if let Some(f) = v.as_f64() {
        f
    } else if let Some(s) = v.as_str() {
        s.trim()
            .parse::<f64>()
            .map_err(|_| format!("invalid float for '{key}': {s:?}"))?
    } else {
        return Err(format!("invalid float for '{key}'"));
    };
    if !parsed.is_finite() {
        return Err(format!("non-finite float for '{key}'"));
    }
    Ok(parsed)
}

pub(crate) fn string_list(obj: &Map<String, Value>, key: &str) -> Vec<String> {
    obj.get(key)
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Resolve H.264 encoder slots from `metadata["system_info"]`, falling back to live GPU probes
/// only when `system_info` is absent or `null` (and never when `codec == "copy"`).
pub fn resolve_encoder_slots_from_metadata_with<Fv, Fg>(
    metadata: &Map<String, Value>,
    codec: &str,
    concurrency: Option<i32>,
    probe_vendors: Fv,
    probe_gpus: Fg,
) -> Vec<EncoderSlot>
where
    Fv: FnOnce() -> Vec<String>,
    Fg: FnOnce() -> Vec<String>,
{
    let default_pref = || vec!["nvidia".into(), "amd".into(), "intel".into()];
    let (vendors, preference, gpu_models) = if codec == "copy" {
        (Vec::new(), default_pref(), Vec::new())
    } else {
        match metadata.get("system_info") {
            None | Some(Value::Null) => {
                let vendors = probe_vendors();
                let gpu_models = if vendors.is_empty() {
                    Vec::new()
                } else {
                    probe_gpus()
                };
                (vendors, default_pref(), gpu_models)
            }
            Some(sys_val) => {
                let sys_info = sys_val.as_object().cloned().unwrap_or_default();
                let vendors = string_list(&sys_info, "gpu_vendors_available");
                let pref_raw = string_list(&sys_info, "vendor_preference");
                let preference = if pref_raw.is_empty() {
                    default_pref()
                } else {
                    pref_raw
                };
                let gpu_models = string_list(&sys_info, "gpu");
                (vendors, preference, gpu_models)
            }
        }
    };
    let mut slots = enumerate_h264_encoders(&vendors, &preference, &gpu_models);
    if codec == "copy" {
        slots.truncate(1);
    } else if let Some(cap) = concurrency {
        slots.truncate(cap as usize);
    }
    slots
}

pub(crate) fn resolve_encoder_slots_from_metadata(
    metadata: &Map<String, Value>,
    codec: &str,
    concurrency: Option<i32>,
) -> Vec<EncoderSlot> {
    resolve_encoder_slots_from_metadata_with(
        metadata,
        codec,
        concurrency,
        allaganeye_core::system_info::probe_gpu_vendors,
        allaganeye_core::system_info::get_gpu_info_lines,
    )
}

/// Run `allaganeye export` using live `export_matches` and process stdin/SIGINT.
pub fn run_export(
    opts: &ExportOptions,
    out: &mut (impl Write + Send),
    err: &mut (impl Write + Send),
) -> u8 {
    let cancel = install_cancel_flag();
    let mut stdin = io::stdin().lock();
    run_export_with_runner(
        opts,
        &mut stdin,
        out,
        err,
        cancel.as_ref(),
        |matches, slots, cfg, cb, flag| export_matches(matches, slots, cfg, cb, flag),
    )
}

/// Core `export` execution with injectable stdin, cancel flag, and pool runner for deterministic testing.
pub fn run_export_with_runner<R, F>(
    opts: &ExportOptions,
    stdin_reader: &mut R,
    out: &mut (impl Write + Send),
    err: &mut (impl Write + Send),
    cancel_flag: &AtomicBool,
    runner: F,
) -> u8
where
    R: Read,
    F: FnOnce(
        &[ExportMatch],
        &[EncoderSlot],
        &ExportPoolConfig<'_>,
        &(dyn Fn(ProgressEvent) + Sync),
        &AtomicBool,
    ) -> Result<ExportSummary>,
{
    if !matches!(opts.codec.as_str(), "copy" | "h264") {
        let _ = writeln!(
            err,
            "error: --codec must be 'copy' or 'h264', got '{}'",
            opts.codec
        );
        return 2;
    }
    if opts.json_mode && opts.quiet {
        let _ = writeln!(err, "error: --json and --quiet are mutually exclusive");
        return 2;
    }
    if let Some(c) = opts.concurrency {
        if c <= 0 {
            let _ = writeln!(err, "error: --concurrency must be >= 1, got {c}");
            return 2;
        }
    }

    let include_set = match parse_indexes_csv(opts.include.as_deref()) {
        Ok(s) => s,
        Err(msg) => {
            let _ = writeln!(err, "error: {msg}");
            return 2;
        }
    };
    let exclude_set = match parse_indexes_csv(opts.exclude.as_deref()) {
        Ok(s) => s.unwrap_or_default(),
        Err(msg) => {
            let _ = writeln!(err, "error: {msg}");
            return 2;
        }
    };

    let metadata = match load_metadata_json(opts.metadata_path.as_deref(), opts.stdin, stdin_reader)
    {
        Ok(m) => m,
        Err((code, msg)) => {
            let _ = writeln!(err, "{msg}");
            return code;
        }
    };

    let source_video = match resolve_source_path(
        &metadata,
        if opts.stdin {
            None
        } else {
            opts.metadata_path.as_deref()
        },
    ) {
        Ok(p) => p,
        Err(e) => {
            let _ = writeln!(err, "error: {}", e.message());
            return 2;
        }
    };

    let (filtered, skipped_count, slots) =
        match parse_export_plan(&metadata, include_set.as_ref(), &exclude_set, opts, err) {
            Ok(plan) => plan,
            Err(msg) => {
                let _ = writeln!(err, "error: invalid metadata content: {msg}");
                return 2;
            }
        };

    let pool_cfg = ExportPoolConfig {
        source_video: &source_video,
        output_dir: &opts.output_dir,
        codec: &opts.codec,
        name_pattern: &opts.name_pattern,
    };

    let run_result: Result<ExportSummary> = (|| {
        // Preflight sandbox & identity collision guard BEFORE mkdir / ffmpeg (#930 B1).
        resolve_output_paths(
            &filtered,
            &opts.name_pattern,
            &opts.output_dir,
            &source_video,
        )?;

        let dir_os = os_path(&opts.output_dir);
        if let Err(io_err) = fs::create_dir_all(&dir_os) {
            let detail = format!(
                "cannot create output directory {}: {}{}",
                opts.output_dir.display(),
                display_io_error(&io_err, Some(&opts.output_dir), None),
                path_error_note(&opts.output_dir, io_err.raw_os_error(), cfg!(windows), None),
            );
            return Err(AllaganEyeError::config_validation(detail));
        }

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
                let payload = ev.payload();
                match payload.get("type").and_then(Value::as_str) {
                    Some("result") => {
                        let idx = payload
                            .get("match_index")
                            .and_then(Value::as_u64)
                            .unwrap_or(0);
                        let shown = PathBuf::from(
                            payload
                                .get("output_path")
                                .and_then(Value::as_str)
                                .unwrap_or(""),
                        );
                        let enc = if codec == "copy" {
                            "copy"
                        } else {
                            payload
                                .get("encoder_used")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                        };
                        let mut guard = out_mu.lock().unwrap_or_else(|e| e.into_inner());
                        let _ = writeln_tolerant(
                            &mut **guard,
                            &format!("[OK] match {idx:03} -> {} ({enc})", shown.display()),
                        );
                    }
                    Some("error") => {
                        let idx = payload
                            .get("match_index")
                            .and_then(Value::as_u64)
                            .unwrap_or(0);
                        let msg = payload
                            .get("error_message")
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        let mut guard = err_mu.lock().unwrap_or_else(|e| e.into_inner());
                        let _ = writeln!(&mut **guard, "[FAIL] match {idx:03}: {msg}");
                    }
                    Some("fallback") => {
                        let idx = payload
                            .get("match_index")
                            .and_then(Value::as_u64)
                            .unwrap_or(0);
                        let from = payload
                            .get("fallback_from")
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        let to = payload
                            .get("fallback_to")
                            .and_then(Value::as_str)
                            .unwrap_or("");
                        let mut guard = err_mu.lock().unwrap_or_else(|e| e.into_inner());
                        let _ = writeln!(&mut **guard, "[fallback] match {idx:03}: {from} -> {to}");
                    }
                    _ => {}
                }
            }
        };

        let mut summary = runner(&filtered, &slots, &pool_cfg, &progress_cb, cancel_flag)?;
        summary.skipped = skipped_count;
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
            report_app_error(err, &e, false, opts.quiet, false);
            return e.exit_code();
        }
    };

    if opts.json_mode {
        let writer = WireWriter::new(&mut *out);
        let _ = writer.emit(&ProgressEvent::summary(&summary));
    }

    if summary.cancelled {
        return 130;
    }
    if summary.failure > 0 {
        return 1;
    }
    0
}

fn parse_export_plan(
    metadata: &Map<String, Value>,
    include_set: Option<&BTreeSet<i64>>,
    exclude_set: &BTreeSet<i64>,
    opts: &ExportOptions,
    err: &mut impl Write,
) -> std::result::Result<(Vec<ExportMatch>, usize, Vec<EncoderSlot>), String> {
    let all_matches = match metadata.get("matches") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(arr)) => arr.clone(),
        Some(_) => return Err("matches must be an array".to_string()),
    };

    let mut filtered = Vec::new();
    let mut skipped_count = 0usize;
    let mut valid_indexes = BTreeSet::new();

    for raw_val in &all_matches {
        let Some(raw) = raw_val.as_object() else {
            return Err("match entry must be an object".to_string());
        };
        let idx = json_int(raw.get("index"), "index")?;
        valid_indexes.insert(idx);

        // #805: post_match trailing segment is unconditionally excluded FIRST.
        if raw.get("post_match").and_then(Value::as_bool).unwrap_or(false) {
            skipped_count += 1;
            if include_set.is_some_and(|s| s.contains(&idx)) {
                let _ = writeln!(
                    err,
                    "warning: --include index {idx} is a post-match trailing segment (excluded from MP4 export, #805)"
                );
            }
            continue;
        }
        if include_set.is_some_and(|s| !s.contains(&idx)) {
            skipped_count += 1;
            continue;
        }
        if exclude_set.contains(&idx) {
            skipped_count += 1;
            continue;
        }
        if raw.get("type_override").and_then(Value::as_str) == Some("skip") {
            skipped_count += 1;
            continue;
        }

        let edited = raw.get("edited").and_then(Value::as_object);
        let edited_start = edited.and_then(|e| e.get("start_time")).filter(|v| !v.is_null());
        let edited_end = edited.and_then(|e| e.get("end_time")).filter(|v| !v.is_null());
        let start = json_float(edited_start.or_else(|| raw.get("start_time")), "start_time")?;
        let end = json_float(edited_end.or_else(|| raw.get("end_time")), "end_time")?;
        let type_label = raw
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("match")
            .to_string();
        let idx_usize =
            usize::try_from(idx).map_err(|_| format!("negative match index: {idx}"))?;
        filtered.push(ExportMatch {
            index: idx_usize,
            start,
            end,
            type_label,
            video_filter: None,
        });
    }

    for (label, given) in [("--include", include_set), ("--exclude", Some(exclude_set))] {
        if let Some(set) = given.filter(|s| !s.is_empty()) {
            let missing: Vec<String> = set
                .iter()
                .filter(|id| !valid_indexes.contains(id))
                .map(ToString::to_string)
                .collect();
            if !missing.is_empty() {
                let _ = writeln!(
                    err,
                    "warning: {label} index(es) not found in matches: {}",
                    missing.join(", ")
                );
            }
        }
    }

    let slots = resolve_encoder_slots_from_metadata(metadata, &opts.codec, opts.concurrency);

    Ok((filtered, skipped_count, slots))
}
