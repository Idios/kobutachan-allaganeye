//! `allaganeye minimap` CLI command (#481).
//!
//! Port of `allaganeye/commands/minimap.py`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Mutex;

use allaganeye_core::detection::metadata_writer::{
    file_mtime_ms, read_metadata, resolve_source_path, write_metadata_atomic,
};
use allaganeye_core::error::{AllaganEyeError, Result};
use allaganeye_core::export::encoder::{enumerate_h264_encoders, EncoderSlot};
use allaganeye_core::export::paths::{display_io_error, os_path, path_error_note};
use allaganeye_core::export::pool::{
    export_matches, resolve_output_paths, ExportMatch, ExportPoolConfig,
};
use allaganeye_core::export::schema::{ExportSummary, ProgressEvent, ProposalRegion};
use allaganeye_core::export::wire::WireWriter;
use allaganeye_core::video::areamap::{
    resolve_match_regions, MatchRegionResult, ResolveMatchRegionsOptions,
};
use allaganeye_core::video::capture_region::CaptureRegion;
use allaganeye_core::video::probe::{probe_video, ProbeResult};
use serde_json::{json, Map, Value};

use crate::commands::export::{json_float, json_int, parse_indexes_csv, string_list};
use crate::error_report::{install_cancel_flag, report_app_error, writeln_tolerant};

/// Options for `allaganeye minimap`.
#[derive(Debug, Clone)]
pub struct MinimapOptions {
    pub metadata_path: PathBuf,
    pub output_dir: Option<PathBuf>,
    pub region: Option<String>,
    pub include: Option<String>,
    pub exclude: Option<String>,
    pub name_pattern: String,
    pub quiet: bool,
    pub json_mode: bool,
    pub expected_mtime: Option<i64>,
}

/// Proposal item for one match (allows `region: None` for GUI/plaintext null-region parity).
#[derive(Debug, Clone, PartialEq)]
pub struct MinimapProposal {
    pub match_index: usize,
    pub region: Option<CaptureRegion>,
    pub scattered: bool,
}

impl From<MatchRegionResult> for MinimapProposal {
    fn from(r: MatchRegionResult) -> Self {
        Self {
            match_index: r.match_index,
            region: Some(r.region),
            scattered: r.scattered,
        }
    }
}

/// Parse and validate `--region X,Y,W,H` against frame dimensions `(fw, fh)`.
pub fn parse_region(region_str: &str, fw: i64, fh: i64) -> Result<(i64, i64, i64, i64)> {
    let parts: Vec<&str> = region_str.split(',').collect();
    if parts.len() != 4 {
        return Err(AllaganEyeError::config_validation(format!(
            "--region must be X,Y,W,H (4 integers), got '{region_str}'"
        )));
    }
    let mut vals = [0i64; 4];
    for (i, part) in parts.iter().enumerate() {
        vals[i] = part.trim().parse::<i64>().map_err(|e| {
            AllaganEyeError::config_validation(format!("--region values must be integers: {e}"))
        })?;
    }
    let [rx, ry, rw, rh] = vals;
    if rx < 0 || ry < 0 || rw < 0 || rh < 0 {
        return Err(AllaganEyeError::config_validation(format!(
            "--region values must be non-negative, got '{region_str}'"
        )));
    }
    if rw < 16 {
        return Err(AllaganEyeError::config_validation(format!(
            "--region width must be >= 16, got {rw}"
        )));
    }
    if rh < 16 {
        return Err(AllaganEyeError::config_validation(format!(
            "--region height must be >= 16, got {rh}"
        )));
    }
    let x_end = rx.checked_add(rw).unwrap_or(i64::MAX);
    if x_end > fw {
        return Err(AllaganEyeError::config_validation(format!(
            "--region x+w ({rx}+{rw}={x_end}) exceeds frame width ({fw})"
        )));
    }
    let y_end = ry.checked_add(rh).unwrap_or(i64::MAX);
    if y_end > fh {
        return Err(AllaganEyeError::config_validation(format!(
            "--region y+h ({ry}+{rh}={y_end}) exceeds frame height ({fh})"
        )));
    }
    Ok((rx, ry, rw, rh))
}

/// Compute mod-2 width/height, clamped `(crop_x, crop_y)`, and FFmpeg `crop=W:H:X:Y` filter.
pub fn build_crop_filter(rx: i64, ry: i64, rw: i64, rh: i64, fw: i64, fh: i64) -> (i64, i64, String) {
    let crop_w = rw - (rw % 2);
    let crop_h = rh - (rh % 2);
    let crop_x = rx.min(fw - crop_w);
    let crop_y = ry.min(fh - crop_h);
    (crop_w, crop_h, format!("crop={crop_w}:{crop_h}:{crop_x}:{crop_y}"))
}

fn entry_match_index(entry: &Value) -> Option<i64> {
    let obj = entry.as_object()?;
    json_int(obj.get("match_index"), "match_index").ok()
}

/// Merge new per-match minimap regions into existing `minimap_regions`, preserving untouched
/// entries and malformed entries (round-trip invariant) and sorting valid entries ascending.
pub fn merge_minimap_regions(
    existing: Option<&Value>,
    filtered_indexes: &[usize],
    norm_region: &CaptureRegion,
) -> Vec<Value> {
    let region_val = serde_json::to_value(norm_region).expect("CaptureRegion serializes");
    let mut new_by_idx: BTreeMap<i64, Value> = BTreeMap::new();
    for &idx in filtered_indexes {
        new_by_idx.insert(
            idx as i64,
            json!({
                "match_index": idx,
                "region": region_val,
            }),
        );
    }

    let mut preserved: Vec<Value> = Vec::new();
    if let Some(arr) = existing.and_then(Value::as_array) {
        for entry in arr {
            match entry_match_index(entry) {
                Some(midx) => {
                    if !new_by_idx.contains_key(&midx) {
                        preserved.push(entry.clone());
                    }
                }
                None => preserved.push(entry.clone()),
            }
        }
    }

    preserved.extend(new_by_idx.into_values());
    preserved.sort_by_key(|entry| match entry_match_index(entry) {
        Some(midx) => (1u8, midx),
        None => (0u8, 0i64),
    });
    preserved
}

/// Run `allaganeye minimap` using live `probe_video`, `resolve_match_regions`, and `export_matches`.
pub fn run_minimap(
    opts: &MinimapOptions,
    out: &mut (impl Write + Send),
    err: &mut (impl Write + Send),
) -> u8 {
    let cancel = install_cancel_flag();
    run_minimap_with_deps(
        opts,
        out,
        err,
        cancel.as_ref(),
        probe_video,
        |src, tuples| {
            let (results, warns) =
                resolve_match_regions(src, tuples, &ResolveMatchRegionsOptions::default());
            Ok((results.into_iter().map(MinimapProposal::from).collect(), warns))
        },
        |matches, slots, cfg, cb, flag| export_matches(matches, slots, cfg, cb, flag),
    )
}

/// Core `minimap` execution with injectable probe, region resolver, and export pool runner.
pub fn run_minimap_with_deps<P, R, E>(
    opts: &MinimapOptions,
    out: &mut (impl Write + Send),
    err: &mut (impl Write + Send),
    cancel_flag: &AtomicBool,
    probe_fn: P,
    resolve_fn: R,
    export_fn: E,
) -> u8
where
    P: FnOnce(&Path) -> Result<ProbeResult>,
    R: FnOnce(&Path, &[(usize, f64, f64)]) -> Result<(Vec<MinimapProposal>, Vec<String>)>,
    E: FnOnce(
        &[ExportMatch],
        &[EncoderSlot],
        &ExportPoolConfig<'_>,
        &(dyn Fn(ProgressEvent) + Sync),
        &AtomicBool,
    ) -> Result<ExportSummary>,
{
    if opts.json_mode && opts.quiet {
        let _ = writeln!(err, "error: --json and --quiet are mutually exclusive");
        return 2;
    }

    // 1. read_metadata
    let metadata = match read_metadata(&opts.metadata_path) {
        Ok(m) => m,
        Err(e) => {
            report_app_error(err, &e, false, opts.quiet, false);
            return e.exit_code();
        }
    };

    // 2. source + probe
    let source_video = match resolve_source_path(&metadata, Some(&opts.metadata_path)) {
        Ok(p) => p,
        Err(e) => {
            report_app_error(err, &e, false, opts.quiet, false);
            return e.exit_code();
        }
    };

    let probe = match probe_fn(&source_video) {
        Ok(p) => p,
        Err(e) => {
            report_app_error(err, &e, false, opts.quiet, false);
            return e.exit_code();
        }
    };
    let frame_w = i64::from(probe.width);
    let frame_h = i64::from(probe.height);
    if frame_w <= 0 || frame_h <= 0 {
        let _ = writeln!(
            err,
            "error: invalid metadata content: non-positive frame dimensions {frame_w}x{frame_h}"
        );
        return 2;
    }

    // 3. match filter (export と同順)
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

    let filtered_tuples = match filter_matches(&metadata, include_set.as_ref(), &exclude_set, err) {
        Ok(v) => v,
        Err(msg) => {
            let _ = writeln!(err, "error: invalid metadata content: {msg}");
            return 2;
        }
    };

    // 4a. Proposal mode (--region omitted): always exit 4 (or app error code on failure)
    let Some(region_str) = opts.region.as_deref() else {
        let match_tuples: Vec<(usize, f64, f64)> = filtered_tuples
            .iter()
            .map(|(idx, s, e, _)| (*idx, *s, *e))
            .collect();
        let (results, warns) = match resolve_fn(&source_video, &match_tuples) {
            Ok(v) => v,
            Err(e) => {
                report_app_error(err, &e, false, opts.quiet, false);
                return e.exit_code();
            }
        };
        for w in warns {
            let _ = writeln!(err, "{w}");
        }
        emit_proposals(&results, frame_w, frame_h, opts.json_mode, out);
        return 4;
    };

    // 4b. Crop mode (--region "X,Y,W,H")
    let (rx, ry, rw, rh) = match parse_region(region_str, frame_w, frame_h) {
        Ok(v) => v,
        Err(e) => {
            report_app_error(err, &e, false, opts.quiet, false);
            return e.exit_code();
        }
    };

    // 5. mod-2 + clamp
    let (crop_w, crop_h, crop_filter) = build_crop_filter(rx, ry, rw, rh, frame_w, frame_h);

    // 6. encoder slots & output dir & preflight sandbox/collision guard BEFORE write-back / mkdir
    let sys_info = metadata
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
    let slots = enumerate_h264_encoders(&vendors, &preference, &gpu_models);

    let eff_output_dir = opts.output_dir.clone().unwrap_or_else(|| {
        opts.metadata_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(|p| p.join("minimap"))
            .unwrap_or_else(|| PathBuf::from("minimap"))
    });

    let export_matches_list: Vec<ExportMatch> = filtered_tuples
        .iter()
        .map(|(idx, start, end, type_label)| ExportMatch {
            index: *idx,
            start: *start,
            end: *end,
            type_label: type_label.clone(),
            video_filter: Some(crop_filter.clone()),
        })
        .collect();

    if let Err(e) = resolve_output_paths(
        &export_matches_list,
        &opts.name_pattern,
        &eff_output_dir,
        &source_video,
    ) {
        report_app_error(err, &e, false, opts.quiet, false);
        return e.exit_code();
    }

    // 7. write-back (CAS check BEFORE atomic write and BEFORE mkdir)
    let norm_region = CaptureRegion {
        x: rx as f64 / frame_w as f64,
        y: ry as f64 / frame_h as f64,
        w: crop_w as f64 / frame_w as f64,
        h: crop_h as f64 / frame_h as f64,
        confidence: 1.0,
        source: "manual".into(),
    };
    let filtered_indexes: Vec<usize> = filtered_tuples.iter().map(|(idx, _, _, _)| *idx).collect();
    let minimap_entries = merge_minimap_regions(
        metadata.get("minimap_regions"),
        &filtered_indexes,
        &norm_region,
    );
    let mut payload = metadata.clone();
    payload.insert("minimap_regions".into(), Value::Array(minimap_entries));

    if let Some(expected) = opts.expected_mtime {
        let current = file_mtime_ms(&opts.metadata_path)
            .map(|v| v as i64)
            .unwrap_or(-1);
        if current != expected {
            let _ = writeln!(
                err,
                "conflict: metadata.json was modified externally (expected mtime {expected}, got {current}); not writing"
            );
            return 6;
        }
    }

    if let Err(e) = write_metadata_atomic(&opts.metadata_path, &Value::Object(payload)) {
        report_app_error(err, &e, false, opts.quiet, false);
        return e.exit_code();
    }

    // 8. encode-prep: mkdir AFTER write-back (R2-2: coordinates persist even if mkdir fails)
    if let Err(io_err) = fs::create_dir_all(os_path(&eff_output_dir)) {
        let detail = format!(
            "cannot create output directory {}: {}{}",
            eff_output_dir.display(),
            display_io_error(&io_err, Some(&eff_output_dir), None),
            path_error_note(&eff_output_dir, io_err.raw_os_error(), cfg!(windows), None),
        );
        if opts.json_mode {
            let line = json!({"type": "error", "message": detail}).to_string();
            let _ = writeln_tolerant(out, &line);
            let _ = out.flush();
        }
        let _ = writeln!(err, "Error: {detail}");
        return 5;
    }

    let pool_cfg = ExportPoolConfig {
        source_video: &source_video,
        output_dir: &eff_output_dir,
        codec: "h264",
        name_pattern: &opts.name_pattern,
    };

    let summary = {
        let out_mu = Mutex::new(&mut *out);
        let err_mu = Mutex::new(&mut *err);
        let json_mode = opts.json_mode;
        let quiet = opts.quiet;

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
                        let idx = payload.get("match_index").and_then(Value::as_u64).unwrap_or(0);
                        let shown = PathBuf::from(
                            payload.get("output_path").and_then(Value::as_str).unwrap_or(""),
                        );
                        let enc = payload.get("encoder_used").and_then(Value::as_str).unwrap_or("");
                        let mut guard = out_mu.lock().unwrap_or_else(|e| e.into_inner());
                        let _ = writeln_tolerant(
                            &mut **guard,
                            &format!("[OK] match {idx:03} -> {} ({enc})", shown.display()),
                        );
                    }
                    Some("error") => {
                        let idx = payload.get("match_index").and_then(Value::as_u64).unwrap_or(0);
                        let msg = payload.get("error_message").and_then(Value::as_str).unwrap_or("");
                        let mut guard = err_mu.lock().unwrap_or_else(|e| e.into_inner());
                        let _ = writeln!(&mut **guard, "[FAIL] match {idx:03}: {msg}");
                    }
                    Some("fallback") => {
                        let idx = payload.get("match_index").and_then(Value::as_u64).unwrap_or(0);
                        let from = payload.get("fallback_from").and_then(Value::as_str).unwrap_or("");
                        let to = payload.get("fallback_to").and_then(Value::as_str).unwrap_or("");
                        let mut guard = err_mu.lock().unwrap_or_else(|e| e.into_inner());
                        let _ = writeln!(&mut **guard, "[fallback] match {idx:03}: {from} -> {to}");
                    }
                    _ => {}
                }
            }
        };

        export_fn(&export_matches_list, &slots, &pool_cfg, &progress_cb, cancel_flag)
    };

    let summary = match summary {
        Ok(s) => s,
        Err(e) => {
            report_app_error(err, &e, false, opts.quiet, false);
            return e.exit_code();
        }
    };

    if opts.json_mode {
        let writer = WireWriter::new(&mut *out);
        let _ = writer.emit(&ProgressEvent::summary(&summary));
    }

    // 9. summary exit code
    if summary.cancelled {
        return 130;
    }
    if summary.failure > 0 {
        return 1;
    }
    0
}

fn filter_matches(
    metadata: &Map<String, Value>,
    include_set: Option<&BTreeSet<i64>>,
    exclude_set: &BTreeSet<i64>,
    err: &mut impl Write,
) -> std::result::Result<Vec<(usize, f64, f64, String)>, String> {
    let all_matches = match metadata.get("matches") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(arr)) => arr.clone(),
        Some(_) => return Err("matches must be an array".to_string()),
    };

    let mut filtered = Vec::new();
    for raw_val in &all_matches {
        let Some(raw) = raw_val.as_object() else {
            return Err("match entry must be an object".to_string());
        };
        let idx = json_int(raw.get("index"), "index")?;
        if raw.get("post_match").and_then(Value::as_bool).unwrap_or(false) {
            if include_set.is_some_and(|s| s.contains(&idx)) {
                let _ = writeln!(
                    err,
                    "warning: --include index {idx} is a post-match trailing segment (excluded from minimap output, #805)"
                );
            }
            continue;
        }
        if include_set.is_some_and(|s| !s.contains(&idx)) {
            continue;
        }
        if exclude_set.contains(&idx) {
            continue;
        }
        if raw.get("type_override").and_then(Value::as_str) == Some("skip") {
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
        filtered.push((idx_usize, start, end, type_label));
    }
    Ok(filtered)
}

fn emit_proposals(
    results: &[MinimapProposal],
    frame_w: i64,
    frame_h: i64,
    json_mode: bool,
    out: &mut impl Write,
) {
    let fw = frame_w as f64;
    let fh = frame_h as f64;
    if json_mode {
        let writer = WireWriter::new(out);
        for mr in results {
            let (region_px, confidence) = match &mr.region {
                None => (None, 0.0),
                Some(r) => (
                    Some(ProposalRegion {
                        x: (r.x * fw).round_ties_even() as i64,
                        y: (r.y * fh).round_ties_even() as i64,
                        w: (r.w * fw).round_ties_even() as i64,
                        h: (r.h * fh).round_ties_even() as i64,
                    }),
                    r.confidence,
                ),
            };
            let _ = writer.emit(&ProgressEvent::proposal(
                mr.match_index,
                region_px,
                confidence,
                mr.scattered,
            ));
        }
        return;
    }

    if results.is_empty() {
        let _ = writeln_tolerant(out, "提案なし: ミニマップ領域を自動検出できませんでした。");
        let _ = writeln_tolerant(
            out,
            "hint: --region X,Y,W,H を指定して手動でクロップ領域を指定してください。",
        );
        return;
    }

    for mr in results {
        let Some(r) = &mr.region else {
            let _ = writeln_tolerant(
                out,
                &format!(
                    "match {}: 領域を自動検出できませんでした (--region X,Y,W,H で手動指定してください)",
                    mr.match_index
                ),
            );
            continue;
        };
        let px = (r.x * fw).round_ties_even() as i64;
        let py = (r.y * fh).round_ties_even() as i64;
        let pw = (r.w * fw).round_ties_even() as i64;
        let ph = (r.h * fh).round_ties_even() as i64;
        let mut line = format!(
            "match {}: --region {px},{py},{pw},{ph} (confidence {:.2})",
            mr.match_index, r.confidence
        );
        if mr.scattered {
            line.push_str(" [警告: 試合中に領域が揺れています]");
        }
        let _ = writeln_tolerant(out, &line);
    }
    let _ = writeln_tolerant(
        out,
        "\nhint: crop の実行には --region X,Y,W,H を指定してください。",
    );
}
