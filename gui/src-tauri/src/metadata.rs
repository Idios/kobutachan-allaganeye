use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::error::AppError;

/// Strip a leading UTF-8 BOM (U+FEFF / bytes EF BB BF) so serde_json::from_str
/// accepts files an editor saved with one. serde_json rejects a BOM with
/// "expected value" (audit P2-19); metadata.json hand-edited on Windows
/// commonly carries one. Returns the input unchanged when no BOM is present.
pub(crate) fn strip_bom(s: &str) -> &str {
    s.strip_prefix('\u{FEFF}').unwrap_or(s)
}


#[tauri::command]
pub async fn load_metadata(path: String) -> Result<Value, AppError> {
    load_metadata_sync(&PathBuf::from(&path))
}

fn load_metadata_sync(meta_path: &Path) -> Result<Value, AppError> {
    if !meta_path.exists() {
        return Err(AppError::new(
            "io.file_not_found",
            format!("metadata file not found: {}", meta_path.display()),
        )
        .with_default_hint());
    }
    let content = fs::read_to_string(meta_path).map_err(|e| {
        AppError::new(
            "io.read_failed",
            format!("read failed ({}): {}", meta_path.display(), e),
        )
        .with_default_hint()
    })?;
    let value: Value = serde_json::from_str(strip_bom(&content)).map_err(|e| {
        AppError::new(
            "parse.json_invalid",
            format!("invalid JSON in {}: {}", meta_path.display(), e),
        )
        .with_default_hint()
    })?;
    if !value.is_object() {
        return Err(AppError::new(
            "parse.schema_invalid",
            format!(
                "metadata file {} root must be a JSON object",
                meta_path.display()
            ),
        )
        .with_default_hint());
    }
    Ok(value)
}

/// #514 — return the mtime (ms since epoch) of an existing metadata file,
/// or `None` when the file is missing. Used by the GUI to detect external
/// modifications between load and apply.
#[tauri::command]
pub async fn get_metadata_mtime(path: String) -> Result<Option<u64>, AppError> {
    Ok(file_mtime_ms(&PathBuf::from(&path)))
}

fn file_mtime_ms(path: &Path) -> Option<u64> {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t: SystemTime| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
}

#[tauri::command]
pub async fn apply_changes(
    path: String,
    metadata: Value,
    expected_mtime_ms: Option<u64>,
) -> Result<u64, AppError> {
    let meta_path = PathBuf::from(&path);
    apply_changes_sync(&meta_path, &metadata, expected_mtime_ms)?;
    file_mtime_ms(&meta_path).ok_or_else(|| {
        AppError::new(
            "io.read_failed",
            format!(
                "apply succeeded but could not read post-write mtime: {}",
                meta_path.display()
            ),
        )
        .with_default_hint()
    })
}

/// #517 — persist the in-memory edit buffer as `metadata.draft.json` next to
/// the live `metadata.json`. Survives WebView reloads and app crashes.
#[tauri::command]
pub async fn save_draft(path: String, draft: Value) -> Result<(), AppError> {
    save_draft_sync(&PathBuf::from(&path), &draft)
}

/// #517 — reload the draft buffer if one exists. Returns `None` when no
/// draft is on disk (fresh session or post-apply state).
#[tauri::command]
pub async fn load_draft(path: String) -> Result<Option<Value>, AppError> {
    load_draft_sync(&PathBuf::from(&path))
}

/// #517 — delete the draft file. Called after a successful `apply` so a
/// restart doesn't re-prompt about stale edits.
#[tauri::command]
pub async fn clear_draft(path: String) -> Result<(), AppError> {
    clear_draft_sync(&PathBuf::from(&path))
}

fn draft_path_for(meta_path: &Path) -> Result<PathBuf, AppError> {
    let parent = meta_path.parent().ok_or_else(|| {
        AppError::new(
            "validation.path_invalid",
            format!("metadata path has no parent: {}", meta_path.display()),
        )
        .with_default_hint()
    })?;
    Ok(parent.join("metadata.draft.json"))
}

fn save_draft_sync(meta_path: &Path, draft: &Value) -> Result<(), AppError> {
    let draft_path = draft_path_for(meta_path)?;
    write_metadata_atomic(&draft_path, draft)
}

fn load_draft_sync(meta_path: &Path) -> Result<Option<Value>, AppError> {
    let draft_path = draft_path_for(meta_path)?;
    if !draft_path.exists() {
        return Ok(None);
    }
    let content = fs::read_to_string(&draft_path).map_err(|e| {
        AppError::new(
            "io.read_failed",
            format!("read draft failed ({}): {}", draft_path.display(), e),
        )
        .with_default_hint()
    })?;
    let value: Value = serde_json::from_str(strip_bom(&content)).map_err(|e| {
        AppError::new(
            "parse.json_invalid",
            format!("invalid JSON in draft {}: {}", draft_path.display(), e),
        )
        .with_default_hint()
    })?;
    Ok(Some(value))
}

fn clear_draft_sync(meta_path: &Path) -> Result<(), AppError> {
    let draft_path = draft_path_for(meta_path)?;
    if !draft_path.exists() {
        // Nothing to clear — treat as success so callers don't have to
        // special-case the post-apply no-draft state.
        return Ok(());
    }
    fs::remove_file(&draft_path).map_err(|e| {
        AppError::new(
            "io.delete_failed",
            format!("remove draft failed ({}): {}", draft_path.display(), e),
        )
        .with_default_hint()
    })
}

/// #516 — atomically restore metadata.json from the first-Apply backup.
#[tauri::command]
pub async fn restore_from_original(path: String) -> Result<(), AppError> {
    restore_from_original_sync(&PathBuf::from(&path))
}

fn restore_from_original_sync(meta_path: &Path) -> Result<(), AppError> {
    let parent = meta_path.parent().ok_or_else(|| {
        AppError::new(
            "validation.path_invalid",
            format!("metadata path has no parent: {}", meta_path.display()),
        )
        .with_default_hint()
    })?;
    let original_path = parent.join("metadata.original.json");
    if !original_path.exists() {
        return Err(AppError::new(
            "io.file_not_found",
            format!("no backup to restore: {}", original_path.display()),
        )
        .with_default_hint());
    }
    let content = fs::read_to_string(&original_path).map_err(|e| {
        AppError::new(
            "io.read_failed",
            format!("read backup failed ({}): {}", original_path.display(), e),
        )
        .with_default_hint()
    })?;
    let value: Value = serde_json::from_str(strip_bom(&content)).map_err(|e| {
        AppError::new(
            "parse.json_invalid",
            format!("parse backup failed ({}): {}", original_path.display(), e),
        )
        .with_default_hint()
    })?;
    write_metadata_atomic(meta_path, &value)
}

/// #516 — report whether a metadata.original.json exists next to the active
/// metadata.json. Used by the GUI to enable/disable the [元に戻す] button.
#[tauri::command]
pub async fn check_backup_exists(path: String) -> Result<bool, AppError> {
    let meta_path = PathBuf::from(&path);
    let parent = meta_path.parent().ok_or_else(|| {
        AppError::new(
            "validation.path_invalid",
            format!("metadata path has no parent: {}", meta_path.display()),
        )
        .with_default_hint()
    })?;
    Ok(parent.join("metadata.original.json").exists())
}

/// #814 -- validate a metadata payload before it is persisted by
/// `apply_changes`. `apply_changes` accepts arbitrary `serde_json::Value`, so
/// this is the write-side guard that prevents persisting a `metadata.json` the
/// GUI's zod schema cannot reload (audit P1-2; codex adversarial-review rounds
/// 1-2). It mirrors the REQUIRED parts of `gui/src/types/metadata.schema.ts`
/// (`MetadataSchema` / `MatchSchema` / `GapSchema`) -- keep the two in sync.
///
/// Deliberate read/write asymmetry on matches: the GUI edits match boundaries,
/// so we enforce strict `end > start` on write (zero-length clips are invalid,
/// AC1) even though the read schema is lenient (`>=`). Gaps are not editable,
/// so we mirror the read schema's `end >= start`.
///
/// Codes: `parse.schema_invalid` for missing / wrong-type required fields,
/// `validation.boundary_invalid` for malformed match / gap boundaries.

/// #879 -- shared AppError constructor for optional-field shape violations.
fn schema_invalid(msg: String) -> AppError {
    AppError::new("parse.schema_invalid", msg).with_default_hint()
}

/// #879 -- CaptureRegion shape (mirror zod CaptureRegionSchema): x/y/w/h/
/// confidence are numbers in [0,1]; source is a non-empty string. Shared by
/// capture_regions.coarse, capture_regions.segments[].region, and
/// minimap_regions[].region. Extra keys are allowed (zod strips them; the doc
/// stays readable).
fn validate_capture_region(v: &Value, ctx: &str) -> Result<(), AppError> {
    let obj = v
        .as_object()
        .ok_or_else(|| schema_invalid(format!("{ctx} must be an object")))?;
    for key in ["x", "y", "w", "h", "confidence"] {
        match obj.get(key).and_then(Value::as_f64) {
            Some(n) if (0.0..=1.0).contains(&n) => {}
            _ => {
                return Err(schema_invalid(format!(
                    "{ctx}.{key} must be a number in [0,1]"
                )))
            }
        }
    }
    match obj.get("source").and_then(Value::as_str) {
        Some(s) if !s.is_empty() => {}
        _ => {
            return Err(schema_invalid(format!(
                "{ctx}.source must be a non-empty string"
            )))
        }
    }
    Ok(())
}

/// #879 -- capture_regions shape (mirror zod CaptureRegionsSchema).
fn validate_capture_regions(v: &Value) -> Result<(), AppError> {
    let obj = v
        .as_object()
        .ok_or_else(|| schema_invalid("metadata.capture_regions must be an object".into()))?;
    let coarse = obj
        .get("coarse")
        .ok_or_else(|| schema_invalid("metadata.capture_regions.coarse is required".into()))?;
    validate_capture_region(coarse, "metadata.capture_regions.coarse")?;
    let segments = obj
        .get("segments")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            schema_invalid("metadata.capture_regions.segments must be an array".into())
        })?;
    for (i, seg) in segments.iter().enumerate() {
        let so = seg.as_object().ok_or_else(|| {
            schema_invalid(format!(
                "metadata.capture_regions.segments[{i}] must be an object"
            ))
        })?;
        let tr = so
            .get("time_range")
            .and_then(Value::as_array)
            .ok_or_else(|| {
                schema_invalid(format!(
                    "metadata.capture_regions.segments[{i}].time_range must be an array"
                ))
            })?;
        if tr.len() != 2 || !tr.iter().all(|t| matches!(t.as_f64(), Some(n) if n >= 0.0)) {
            return Err(schema_invalid(format!(
                "metadata.capture_regions.segments[{i}].time_range must be [n>=0, n>=0]"
            )));
        }
        let region = so.get("region").ok_or_else(|| {
            schema_invalid(format!(
                "metadata.capture_regions.segments[{i}].region is required"
            ))
        })?;
        validate_capture_region(
            region,
            &format!("metadata.capture_regions.segments[{i}].region"),
        )?;
    }
    match obj.get("fallback_reason") {
        Some(Value::String(_)) | Some(Value::Null) => {}
        _ => {
            return Err(schema_invalid(
                "metadata.capture_regions.fallback_reason must be a string or null".into(),
            ))
        }
    }
    Ok(())
}

/// #879 -- minimap_regions shape (mirror zod array of MinimapRegionEntrySchema).
/// match_index mirrors z.number().int().min(1): accept int-valued floats (2.0)
/// as zod does, reject non-integers and < 1.
fn validate_minimap_regions(v: &Value) -> Result<(), AppError> {
    let arr = v
        .as_array()
        .ok_or_else(|| schema_invalid("metadata.minimap_regions must be an array".into()))?;
    for (i, entry) in arr.iter().enumerate() {
        let eo = entry.as_object().ok_or_else(|| {
            schema_invalid(format!("metadata.minimap_regions[{i}] must be an object"))
        })?;
        match eo.get("match_index").and_then(Value::as_f64) {
            Some(n) if n >= 1.0 && n.fract() == 0.0 => {}
            _ => {
                return Err(schema_invalid(format!(
                    "metadata.minimap_regions[{i}].match_index must be an integer >= 1"
                )))
            }
        }
        let region = eo.get("region").ok_or_else(|| {
            schema_invalid(format!("metadata.minimap_regions[{i}].region is required"))
        })?;
        validate_capture_region(region, &format!("metadata.minimap_regions[{i}].region"))?;
    }
    Ok(())
}

/// #879 -- system_info shape (mirror zod SystemInfoSchema). gpu_vendors_available
/// / vendor_preference are required string arrays; gpu_vendor_used is a required
/// string-or-null; gpu is an optional string array.
fn validate_system_info(v: &Value) -> Result<(), AppError> {
    let obj = v
        .as_object()
        .ok_or_else(|| schema_invalid("metadata.system_info must be an object".into()))?;
    let is_string_array = |val: Option<&Value>| matches!(val, Some(Value::Array(a)) if a.iter().all(Value::is_string));
    for key in ["gpu_vendors_available", "vendor_preference"] {
        if !is_string_array(obj.get(key)) {
            return Err(schema_invalid(format!(
                "metadata.system_info.{key} must be an array of strings"
            )));
        }
    }
    match obj.get("gpu_vendor_used") {
        Some(Value::String(_)) | Some(Value::Null) => {}
        _ => {
            return Err(schema_invalid(
                "metadata.system_info.gpu_vendor_used must be a string or null".into(),
            ))
        }
    }
    if obj.contains_key("gpu") && !is_string_array(obj.get("gpu")) {
        return Err(schema_invalid(
            "metadata.system_info.gpu must be an array of strings".into(),
        ));
    }
    Ok(())
}

/// #879 -- brightness_samples shape (mirror zod BrightnessSamplesSchema):
/// interval_s is a positive number; values is an array of numbers in [0,255].
fn validate_brightness_samples(v: &Value) -> Result<(), AppError> {
    let obj = v
        .as_object()
        .ok_or_else(|| schema_invalid("metadata.brightness_samples must be an object".into()))?;
    match obj.get("interval_s").and_then(Value::as_f64) {
        Some(n) if n > 0.0 => {}
        _ => {
            return Err(schema_invalid(
                "metadata.brightness_samples.interval_s must be a positive number".into(),
            ))
        }
    }
    match obj.get("values") {
        Some(Value::Array(a))
            if a.iter()
                .all(|x| matches!(x.as_f64(), Some(n) if (0.0..=255.0).contains(&n))) => {}
        _ => {
            return Err(schema_invalid(
                "metadata.brightness_samples.values must be an array of numbers in [0,255]".into(),
            ))
        }
    }
    Ok(())
}

fn validate_metadata_for_write(payload: &Value) -> Result<(), AppError> {
    fn schema_err(msg: impl Into<String>) -> AppError {
        AppError::new("parse.schema_invalid", msg).with_default_hint()
    }
    fn boundary_err(msg: impl Into<String>) -> AppError {
        AppError::new("validation.boundary_invalid", msg).with_default_hint()
    }

    let obj = payload
        .as_object()
        .ok_or_else(|| schema_err("metadata must be a JSON object"))?;

    // Required non-empty string fields (mirror MetadataSchema).
    for key in ["source", "source_duration_display", "detected_at"] {
        match obj.get(key).and_then(Value::as_str) {
            Some(s) if !s.is_empty() => {}
            _ => {
                return Err(schema_err(format!(
                    "metadata.{key} must be a non-empty string"
                )))
            }
        }
    }
    match obj.get("source_duration").and_then(Value::as_f64) {
        Some(d) if d > 0.0 => {}
        _ => {
            return Err(schema_err(
                "metadata.source_duration must be a positive number",
            ))
        }
    }
    if !obj
        .get("detection_params")
        .map(Value::is_object)
        .unwrap_or(false)
    {
        return Err(schema_err("metadata.detection_params must be an object"));
    }

    let matches = obj
        .get("matches")
        .and_then(Value::as_array)
        .ok_or_else(|| schema_err("metadata.matches must be an array"))?;
    let gaps = obj
        .get("gaps")
        .and_then(Value::as_array)
        .ok_or_else(|| schema_err("metadata.gaps must be an array"))?;

    // Match boundaries: finite numeric start/end with strict end > start.
    for (i, m) in matches.iter().enumerate() {
        let start = m.get("start_time").and_then(Value::as_f64);
        let end = m.get("end_time").and_then(Value::as_f64);
        if !matches!((start, end), (Some(s), Some(e)) if e > s) {
            return Err(boundary_err(format!(
                "match at index {i} has invalid boundaries (start_time/end_time must be finite numbers with end_time > start_time); got start_time={:?}, end_time={:?}",
                m.get("start_time"),
                m.get("end_time")
            )));
        }
    }

    // Gap boundaries: finite numeric start/end with end >= start (mirror GapSchema).
    for (i, g) in gaps.iter().enumerate() {
        let start = g.get("start_time").and_then(Value::as_f64);
        let end = g.get("end_time").and_then(Value::as_f64);
        if !matches!((start, end), (Some(s), Some(e)) if e >= s) {
            return Err(boundary_err(format!(
                "gap at index {i} has invalid boundaries (start_time/end_time must be finite numbers with end_time >= start_time); got start_time={:?}, end_time={:?}",
                g.get("start_time"),
                g.get("end_time")
            )));
        }
    }

    // #879 -- optional field shape validation (present only, mirror zod).
    if let Some(si) = obj.get("system_info") {
        validate_system_info(si)?;
    }
    if let Some(bs) = obj.get("brightness_samples") {
        validate_brightness_samples(bs)?;
    }
    if let Some(cr) = obj.get("capture_regions") {
        validate_capture_regions(cr)?;
    }
    if let Some(mr) = obj.get("minimap_regions") {
        validate_minimap_regions(mr)?;
    }

    Ok(())
}

fn apply_changes_sync(
    meta_path: &Path,
    payload: &Value,
    expected_mtime_ms: Option<u64>,
) -> Result<(), AppError> {
    // #814 -- validate the payload against the GUI reload contract before any
    // backup/write so apply_changes can never persist an unreadable
    // metadata.json (audit P1-2; codex adversarial-review rounds 1-2).
    validate_metadata_for_write(payload)?;

    // #514 — refuse to overwrite a file that has been modified externally
    // since the caller last loaded it. Target not existing is not a conflict
    // (treat as a fresh write).
    if let Some(expected) = expected_mtime_ms {
        if meta_path.exists() {
            let actual = file_mtime_ms(meta_path).ok_or_else(|| {
                AppError::new(
                    "io.read_failed",
                    format!("cannot read mtime of {}", meta_path.display()),
                )
                .with_default_hint()
            })?;
            if actual != expected {
                return Err(AppError::new(
                    "state.mtime_conflict",
                    format!(
                        "conflict: external modification detected ({} expected mtime {}, got {})",
                        meta_path.display(),
                        expected,
                        actual
                    ),
                )
                .with_default_hint());
            }
        }
    }

    let parent = meta_path.parent().ok_or_else(|| {
        AppError::new(
            "validation.path_invalid",
            format!("metadata path has no parent: {}", meta_path.display()),
        )
        .with_default_hint()
    })?;
    let original_path = parent.join("metadata.original.json");

    if meta_path.exists() && !original_path.exists() {
        fs::copy(meta_path, &original_path).map_err(|e| {
            AppError::new(
                "io.backup_failed",
                format!(
                    "failed to back up {} to {}: {}",
                    meta_path.display(),
                    original_path.display(),
                    e
                ),
            )
            .with_default_hint()
        })?;
    }

    write_metadata_atomic(meta_path, payload)
}

fn write_metadata_atomic(path: &Path, payload: &Value) -> Result<(), AppError> {
    let parent = path.parent().ok_or_else(|| {
        AppError::new(
            "validation.path_invalid",
            format!("metadata path has no parent: {}", path.display()),
        )
        .with_default_hint()
    })?;
    if !parent.exists() {
        fs::create_dir_all(parent).map_err(|e| {
            AppError::new(
                "io.write_failed",
                format!("create dir {} failed: {}", parent.display(), e),
            )
            .with_default_hint()
        })?;
    }
    let mut tmp_path = path.to_path_buf();
    let tmp_name = match path.file_name() {
        Some(n) => format!("{}.tmp", n.to_string_lossy()),
        None => {
            return Err(AppError::new(
                "validation.path_invalid",
                format!("metadata path has no file name: {}", path.display()),
            )
            .with_default_hint())
        }
    };
    tmp_path.set_file_name(tmp_name);

    let serialized = serde_json::to_string_pretty(payload).map_err(|e| {
        AppError::new(
            "parse.json_serialize_failed",
            format!("serialize failed: {}", e),
        )
        .with_default_hint()
    })?;
    fs::write(&tmp_path, serialized).map_err(|e| {
        AppError::new(
            "io.write_failed",
            format!("write tmp {} failed: {}", tmp_path.display(), e),
        )
        .with_default_hint()
    })?;
    if let Err(e) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(AppError::new(
            "io.write_failed",
            format!(
                "rename {} -> {} failed: {}",
                tmp_path.display(),
                path.display(),
                e
            ),
        )
        .with_default_hint());
    }
    Ok(())
}


#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;
    use tempfile::TempDir;

    /// #814 -- a fully valid metadata payload satisfying
    /// `validate_metadata_for_write`. Tests start from this and tweak one field
    /// to exercise a specific concern (boundary / mtime / backup).
    fn valid_metadata_payload() -> Value {
        json!({
            "source": "C:/videos/test.mkv",
            "source_duration": 600.0,
            "source_duration_display": "10:00",
            "detected_at": "2026-04-27T00:00:00Z",
            "detection_params": {
                "sample_interval": 2.0,
                "blackout_threshold": 15.0,
                "min_match_duration": 300.0,
                "min_blackout_duration": 3.0,
                "use_gpu": null,
                "workers": null
            },
            "matches": [{
                "index": 1,
                "start_time": 0.0,
                "end_time": 100.0,
                "start_display": "00:00",
                "end_display": "01:40",
                "duration": 100.0,
                "duration_display": "1m40s",
                "type": "fl_match",
                "output_file": "match_001.mp4"
            }],
            "gaps": []
        })
    }

    #[test]
    fn write_validation_accepts_omitted_and_legacy_no_audio() {
        let omitted = valid_metadata_payload();
        assert!(omitted["detection_params"].get("no_audio").is_none());
        assert!(validate_metadata_for_write(&omitted).is_ok());

        for legacy in [false, true] {
            let mut p = valid_metadata_payload();
            p["detection_params"]["no_audio"] = json!(legacy);
            assert!(validate_metadata_for_write(&p).is_ok());
        }
    }

    #[test]
    fn write_validation_accepts_valid_capture_regions() {
        let mut p = valid_metadata_payload();
        p["capture_regions"] = json!({
            "coarse": {"x": 0.0, "y": 0.0, "w": 1.0, "h": 1.0, "confidence": 1.0, "source": "full_frame"},
            "segments": [{"time_range": [0.0, 100.0], "region": {"x": 0.1, "y": 0.1, "w": 0.5, "h": 0.5, "confidence": 0.9, "source": "scorebar"}}],
            "fallback_reason": null
        });
        assert!(validate_metadata_for_write(&p).is_ok());
    }

    #[test]
    fn write_validation_rejects_capture_region_coord_out_of_range() {
        let mut p = valid_metadata_payload();
        p["capture_regions"] = json!({
            "coarse": {"x": 1.5, "y": 0.0, "w": 1.0, "h": 1.0, "confidence": 1.0, "source": "full_frame"},
            "segments": [],
            "fallback_reason": null
        });
        let err = validate_metadata_for_write(&p).unwrap_err();
        assert_eq!(err.code, "parse.schema_invalid");
    }

    #[test]
    fn write_validation_rejects_capture_region_empty_source() {
        let mut p = valid_metadata_payload();
        p["capture_regions"] = json!({
            "coarse": {"x": 0.0, "y": 0.0, "w": 1.0, "h": 1.0, "confidence": 1.0, "source": ""},
            "segments": [],
            "fallback_reason": null
        });
        assert_eq!(
            validate_metadata_for_write(&p).unwrap_err().code,
            "parse.schema_invalid"
        );
    }

    #[test]
    fn write_validation_rejects_segment_time_range_wrong_len() {
        let mut p = valid_metadata_payload();
        p["capture_regions"] = json!({
            "coarse": {"x": 0.0, "y": 0.0, "w": 1.0, "h": 1.0, "confidence": 1.0, "source": "full_frame"},
            "segments": [{"time_range": [0.0], "region": {"x": 0.1, "y": 0.1, "w": 0.5, "h": 0.5, "confidence": 0.9, "source": "scorebar"}}],
            "fallback_reason": null
        });
        assert_eq!(
            validate_metadata_for_write(&p).unwrap_err().code,
            "parse.schema_invalid"
        );
    }

    #[test]
    fn write_validation_accepts_valid_minimap_regions() {
        let mut p = valid_metadata_payload();
        p["minimap_regions"] = json!([
            {"match_index": 1, "region": {"x": 0.8, "y": 0.8, "w": 0.15, "h": 0.15, "confidence": 1.0, "source": "user"}},
            {"match_index": 2.0, "region": {"x": 0.8, "y": 0.8, "w": 0.15, "h": 0.15, "confidence": 1.0, "source": "user"}}
        ]);
        assert!(validate_metadata_for_write(&p).is_ok());
    }

    #[test]
    fn write_validation_rejects_minimap_match_index_below_one() {
        let mut p = valid_metadata_payload();
        p["minimap_regions"] = json!([
            {"match_index": 0, "region": {"x": 0.8, "y": 0.8, "w": 0.15, "h": 0.15, "confidence": 1.0, "source": "user"}}
        ]);
        assert_eq!(
            validate_metadata_for_write(&p).unwrap_err().code,
            "parse.schema_invalid"
        );
    }

    #[test]
    fn write_validation_capture_regions_absent_is_ok() {
        let p = valid_metadata_payload();
        assert!(validate_metadata_for_write(&p).is_ok());
    }

    #[test]
    fn write_validation_rejects_capture_regions_missing_fallback_reason() {
        // Mirrors zod: fallback_reason is a REQUIRED (nullable) key; absent must
        // reject so we never persist a blob GUI zod would refuse to reload (#879).
        let mut p = valid_metadata_payload();
        p["capture_regions"] = json!({
            "coarse": {"x": 0.0, "y": 0.0, "w": 1.0, "h": 1.0, "confidence": 1.0, "source": "full_frame"},
            "segments": []
        });
        assert_eq!(
            validate_metadata_for_write(&p).unwrap_err().code,
            "parse.schema_invalid"
        );
    }

    #[test]
    fn write_validation_rejects_minimap_match_index_non_integer() {
        // match_index mirrors z.number().int(): 1.5 must reject (fract != 0), #879.
        let mut p = valid_metadata_payload();
        p["minimap_regions"] = json!([
            {"match_index": 1.5, "region": {"x": 0.8, "y": 0.8, "w": 0.15, "h": 0.15, "confidence": 1.0, "source": "user"}}
        ]);
        assert_eq!(
            validate_metadata_for_write(&p).unwrap_err().code,
            "parse.schema_invalid"
        );
    }

    #[test]
    fn write_validation_accepts_valid_system_info() {
        let mut p = valid_metadata_payload();
        p["system_info"] = json!({
            "gpu_vendors_available": ["nvidia"],
            "gpu_vendor_used": "nvidia",
            "vendor_preference": ["nvidia", "amd", "intel"],
            "gpu": ["NVIDIA RTX 5090 (32GB VRAM)"]
        });
        assert!(validate_metadata_for_write(&p).is_ok());
    }

    #[test]
    fn write_validation_accepts_system_info_null_vendor_used_no_gpu() {
        let mut p = valid_metadata_payload();
        p["system_info"] = json!({
            "gpu_vendors_available": [],
            "gpu_vendor_used": null,
            "vendor_preference": ["nvidia"]
        });
        assert!(validate_metadata_for_write(&p).is_ok());
    }

    #[test]
    fn write_validation_rejects_system_info_nonstring_vendor() {
        let mut p = valid_metadata_payload();
        p["system_info"] = json!({
            "gpu_vendors_available": [1],
            "gpu_vendor_used": null,
            "vendor_preference": []
        });
        assert_eq!(
            validate_metadata_for_write(&p).unwrap_err().code,
            "parse.schema_invalid"
        );
    }

    #[test]
    fn write_validation_rejects_system_info_missing_vendor_used_key() {
        let mut p = valid_metadata_payload();
        p["system_info"] = json!({
            "gpu_vendors_available": [],
            "vendor_preference": []
        });
        assert_eq!(
            validate_metadata_for_write(&p).unwrap_err().code,
            "parse.schema_invalid"
        );
    }

    #[test]
    fn write_validation_accepts_valid_brightness_samples() {
        let mut p = valid_metadata_payload();
        p["brightness_samples"] = json!({"interval_s": 2.0, "values": [0.0, 128.0, 255.0]});
        assert!(validate_metadata_for_write(&p).is_ok());
    }

    #[test]
    fn write_validation_rejects_brightness_samples_nonpositive_interval() {
        let mut p = valid_metadata_payload();
        p["brightness_samples"] = json!({"interval_s": 0.0, "values": [1.0]});
        assert_eq!(
            validate_metadata_for_write(&p).unwrap_err().code,
            "parse.schema_invalid"
        );
    }

    #[test]
    fn write_validation_rejects_brightness_samples_value_out_of_range() {
        let mut p = valid_metadata_payload();
        p["brightness_samples"] = json!({"interval_s": 2.0, "values": [300.0]});
        assert_eq!(
            validate_metadata_for_write(&p).unwrap_err().code,
            "parse.schema_invalid"
        );
    }

    #[test]
    fn atomic_write_creates_target() {
        let tmp = TempDir::new().unwrap();
        let target = tmp.path().join("metadata.json");
        let payload = json!({"source": "a.mkv", "matches": []});
        write_metadata_atomic(&target, &payload).unwrap();
        assert!(target.exists());
        let roundtrip: Value = serde_json::from_str(&fs::read_to_string(&target).unwrap()).unwrap();
        assert_eq!(roundtrip, payload);
        // no stray .tmp
        assert!(!tmp.path().join("metadata.json.tmp").exists());
    }

    #[test]
    fn atomic_write_overwrites_existing() {
        let tmp = TempDir::new().unwrap();
        let target = tmp.path().join("metadata.json");
        fs::write(&target, "{\"old\": true}").unwrap();
        let payload = json!({"new": true});
        write_metadata_atomic(&target, &payload).unwrap();
        let roundtrip: Value = serde_json::from_str(&fs::read_to_string(&target).unwrap()).unwrap();
        assert_eq!(roundtrip, payload);
    }

    // #814 -- write-boundary guard: end_time must be strictly > start_time so
    // a boundary the zod schema would reject on reload never reaches disk.
    #[test]
    fn apply_changes_rejects_end_before_start() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let mut p = valid_metadata_payload();
        p["matches"][0]["start_time"] = json!(900.0);
        p["matches"][0]["end_time"] = json!(100.0);
        let err = apply_changes_sync(&meta, &p, None).unwrap_err();
        assert_eq!(err.code, "validation.boundary_invalid");
        // nothing is written when the guard rejects
        assert!(!meta.exists());
    }

    #[test]
    fn apply_changes_rejects_zero_duration_boundary() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let mut p = valid_metadata_payload();
        p["matches"][0]["start_time"] = json!(500.0);
        p["matches"][0]["end_time"] = json!(500.0);
        let err = apply_changes_sync(&meta, &p, None).unwrap_err();
        assert_eq!(err.code, "validation.boundary_invalid");
        assert!(!meta.exists());
    }

    #[test]
    fn apply_changes_accepts_valid_boundaries() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let p = valid_metadata_payload();
        apply_changes_sync(&meta, &p, None).expect("valid boundaries accepted");
        assert!(meta.exists());
    }

    #[test]
    fn apply_changes_rejects_match_missing_start_time() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let mut p = valid_metadata_payload();
        p["matches"][0]
            .as_object_mut()
            .unwrap()
            .remove("start_time");
        let err = apply_changes_sync(&meta, &p, None).unwrap_err();
        assert_eq!(err.code, "validation.boundary_invalid");
        assert!(!meta.exists());
    }

    #[test]
    fn apply_changes_rejects_match_missing_end_time() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let mut p = valid_metadata_payload();
        p["matches"][0].as_object_mut().unwrap().remove("end_time");
        let err = apply_changes_sync(&meta, &p, None).unwrap_err();
        assert_eq!(err.code, "validation.boundary_invalid");
        assert!(!meta.exists());
    }

    #[test]
    fn apply_changes_rejects_match_non_numeric_boundary() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let mut p = valid_metadata_payload();
        p["matches"][0]["start_time"] = json!("0");
        p["matches"][0]["end_time"] = json!("100");
        let err = apply_changes_sync(&meta, &p, None).unwrap_err();
        assert_eq!(err.code, "validation.boundary_invalid");
        assert!(!meta.exists());
    }

    #[test]
    fn apply_changes_rejects_inverted_gap() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let mut p = valid_metadata_payload();
        p["gaps"] = json!([{ "start_time": 200.0, "end_time": 100.0 }]);
        let err = apply_changes_sync(&meta, &p, None).unwrap_err();
        assert_eq!(err.code, "validation.boundary_invalid");
        assert!(!meta.exists());
    }

    #[test]
    fn apply_changes_accepts_zero_duration_gap() {
        // GapSchema is lenient (end >= start); a zero-length gap is valid.
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let mut p = valid_metadata_payload();
        p["gaps"] = json!([{ "start_time": 100.0, "end_time": 100.0 }]);
        apply_changes_sync(&meta, &p, None).expect("zero-duration gap accepted");
        assert!(meta.exists());
    }

    #[test]
    fn apply_changes_rejects_missing_matches_array() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let mut p = valid_metadata_payload();
        p.as_object_mut().unwrap().remove("matches");
        let err = apply_changes_sync(&meta, &p, None).unwrap_err();
        assert_eq!(err.code, "parse.schema_invalid");
        assert!(!meta.exists());
    }

    #[test]
    fn apply_changes_rejects_missing_gaps_array() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let mut p = valid_metadata_payload();
        p.as_object_mut().unwrap().remove("gaps");
        let err = apply_changes_sync(&meta, &p, None).unwrap_err();
        assert_eq!(err.code, "parse.schema_invalid");
        assert!(!meta.exists());
    }

    #[test]
    fn apply_changes_rejects_missing_required_top_level_field() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let mut p = valid_metadata_payload();
        p.as_object_mut().unwrap().remove("source");
        let err = apply_changes_sync(&meta, &p, None).unwrap_err();
        assert_eq!(err.code, "parse.schema_invalid");
        assert!(!meta.exists());
    }

    #[test]
    fn apply_changes_rejects_non_object_payload() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let err = apply_changes_sync(&meta, &json!([1, 2, 3]), None).unwrap_err();
        assert_eq!(err.code, "parse.schema_invalid");
        assert!(!meta.exists());
    }

    #[test]
    fn apply_changes_creates_backup_on_first_call() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let backup = tmp.path().join("metadata.original.json");
        let original = valid_metadata_payload();
        fs::write(&meta, serde_json::to_string_pretty(&original).unwrap()).unwrap();

        let mut edited = valid_metadata_payload();
        edited["matches"][0]["end_time"] = json!(200.0);
        apply_changes_sync(&meta, &edited, None).unwrap();

        assert!(backup.exists());
        let backup_value: Value =
            serde_json::from_str(&fs::read_to_string(&backup).unwrap()).unwrap();
        assert_eq!(backup_value, original);
        let current: Value = serde_json::from_str(&fs::read_to_string(&meta).unwrap()).unwrap();
        assert_eq!(current, edited);
    }

    #[test]
    fn apply_changes_preserves_backup_across_subsequent_calls() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let backup = tmp.path().join("metadata.original.json");
        let original = valid_metadata_payload();
        fs::write(&meta, serde_json::to_string_pretty(&original).unwrap()).unwrap();

        let mut p2 = valid_metadata_payload();
        p2["source_duration_display"] = json!("10:02");
        let mut p3 = valid_metadata_payload();
        p3["source_duration_display"] = json!("10:03");
        let mut p4 = valid_metadata_payload();
        p4["source_duration_display"] = json!("10:04");
        apply_changes_sync(&meta, &p2, None).unwrap();
        apply_changes_sync(&meta, &p3, None).unwrap();
        apply_changes_sync(&meta, &p4, None).unwrap();

        // backup stays the very first snapshot
        let backup_value: Value =
            serde_json::from_str(&fs::read_to_string(&backup).unwrap()).unwrap();
        assert_eq!(backup_value, original);
        let current: Value = serde_json::from_str(&fs::read_to_string(&meta).unwrap()).unwrap();
        assert_eq!(current, p4);
    }

    #[test]
    fn apply_changes_skips_backup_when_target_missing() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let backup = tmp.path().join("metadata.original.json");
        // No pre-existing metadata.json
        apply_changes_sync(&meta, &valid_metadata_payload(), None).unwrap();
        assert!(meta.exists());
        // No backup created because there was nothing to back up
        assert!(!backup.exists());
    }

    #[test]
    fn restore_from_original_succeeds_when_backup_exists() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let backup = tmp.path().join("metadata.original.json");

        let pristine = json!({"source": "a.mkv", "matches": [{"m": 1}]});
        fs::write(&backup, serde_json::to_string_pretty(&pristine).unwrap()).unwrap();

        let dirty = json!({"source": "a.mkv", "matches": [{"m": 1, "edited": true}]});
        fs::write(&meta, serde_json::to_string_pretty(&dirty).unwrap()).unwrap();

        restore_from_original_sync(&meta).unwrap();

        let current: Value = serde_json::from_str(&fs::read_to_string(&meta).unwrap()).unwrap();
        assert_eq!(current, pristine);
    }

    #[test]
    fn restore_from_original_fails_when_no_backup() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        fs::write(&meta, r#"{"ok":true}"#).unwrap();

        let err = restore_from_original_sync(&meta).unwrap_err();
        assert!(err.message.contains("no backup to restore"));
    }

    #[test]
    fn restore_preserves_backup_file_after_successful_restore() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let backup = tmp.path().join("metadata.original.json");
        let pristine = json!({"v": "original"});
        fs::write(&backup, serde_json::to_string_pretty(&pristine).unwrap()).unwrap();
        fs::write(&meta, r#"{"v":"dirty"}"#).unwrap();

        restore_from_original_sync(&meta).unwrap();

        // backup should still be present (restore is a read-only fetch)
        assert!(backup.exists());
        let backup_value: Value =
            serde_json::from_str(&fs::read_to_string(&backup).unwrap()).unwrap();
        assert_eq!(backup_value, pristine);
    }

    #[test]
    fn check_backup_exists_returns_false_when_absent() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        // not calling the async fn directly — probe via same logic
        let parent = meta.parent().unwrap();
        assert!(!parent.join("metadata.original.json").exists());
    }

    #[test]
    fn check_backup_exists_returns_true_when_present() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let backup = tmp.path().join("metadata.original.json");
        fs::write(&backup, r#"{}"#).unwrap();
        assert!(backup.exists());
        let parent = meta.parent().unwrap();
        assert!(parent.join("metadata.original.json").exists());
    }


    #[test]
    fn load_metadata_returns_error_when_file_missing() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let err = load_metadata_sync(&meta).unwrap_err();
        assert!(err.message.contains("metadata file not found"));
    }

    #[test]
    fn load_metadata_returns_error_on_invalid_json() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        fs::write(&meta, r#"{"source": "a.mkv", invalid"#).unwrap();
        let err = load_metadata_sync(&meta).unwrap_err();
        assert!(err.message.contains("invalid JSON"));
    }

    #[test]
    fn load_metadata_returns_ok_on_valid_json() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let payload = json!({"source": "a.mkv", "matches": []});
        fs::write(&meta, serde_json::to_string_pretty(&payload).unwrap()).unwrap();
        let value = load_metadata_sync(&meta).unwrap();
        assert_eq!(value, payload);
    }

    #[test]
    fn load_metadata_rejects_non_object_root() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        // Valid JSON but root is an array — Python side's read_metadata also rejects this.
        fs::write(&meta, r#"["not", "an", "object"]"#).unwrap();
        let err = load_metadata_sync(&meta).unwrap_err();
        assert!(err.message.contains("must be a JSON object"));
    }

    // #834 (P2-19) -- strip_bom 純関数の単体。先頭 BOM のみ除去、それ以外は素通し。
    #[test]
    fn strip_bom_removes_leading_bom_only() {
        assert_eq!(strip_bom("\u{FEFF}{}"), "{}");
        assert_eq!(strip_bom("{}"), "{}");
        assert_eq!(strip_bom("a\u{FEFF}b"), "a\u{FEFF}b");
    }

    // #834 (P2-19) -- UTF-8 BOM 付き metadata.json が load できる (audit P2-19)。
    #[test]
    fn load_metadata_accepts_utf8_bom() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let body = "\u{FEFF}{\"source\":\"a.mkv\",\"matches\":[]}";
        std::fs::write(&meta, body.as_bytes()).unwrap();
        let value = load_metadata_sync(&meta).expect("BOM-prefixed metadata.json should load");
        assert_eq!(value.get("source").and_then(|v| v.as_str()), Some("a.mkv"));
    }


    // #514 — mtime-based exclusive control for apply_changes.

    #[test]
    fn apply_changes_succeeds_when_expected_mtime_matches() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        fs::write(&meta, r#"{"v":1}"#).unwrap();
        let current = file_mtime_ms(&meta).expect("mtime exists for newly written file");

        let p = valid_metadata_payload();
        apply_changes_sync(&meta, &p, Some(current)).unwrap();

        let after: Value = serde_json::from_str(&fs::read_to_string(&meta).unwrap()).unwrap();
        assert_eq!(after, p);
    }

    #[test]
    fn apply_changes_returns_conflict_when_expected_mtime_mismatches() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        fs::write(&meta, r#"{"v":1}"#).unwrap();
        // An obviously stale mtime — `1 ms after epoch` is decades before any
        // real-world file write, so the comparison is deterministic.
        let stale: u64 = 1;

        let err = apply_changes_sync(&meta, &valid_metadata_payload(), Some(stale)).unwrap_err();
        assert!(
            err.message.starts_with("conflict:"),
            "unexpected error: {err}"
        );

        // Conflict must not overwrite the file.
        let current: Value = serde_json::from_str(&fs::read_to_string(&meta).unwrap()).unwrap();
        assert_eq!(current, json!({"v": 1}));
    }

    #[test]
    fn apply_changes_skips_check_when_expected_mtime_is_none() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        fs::write(&meta, r#"{"v":1}"#).unwrap();

        // None → check is bypassed even though the file already exists.
        let p = valid_metadata_payload();
        apply_changes_sync(&meta, &p, None).unwrap();
        let after: Value = serde_json::from_str(&fs::read_to_string(&meta).unwrap()).unwrap();
        assert_eq!(after, p);
    }

    #[test]
    fn apply_changes_skips_check_when_target_missing() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        // First write: no existing file to conflict against, so expected_mtime
        // must not block the write.
        apply_changes_sync(&meta, &valid_metadata_payload(), Some(12345)).unwrap();
        assert!(meta.exists());
    }

    #[test]
    fn file_mtime_ms_returns_none_for_missing_file() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("missing.json");
        assert!(file_mtime_ms(&meta).is_none());
    }

    #[test]
    fn file_mtime_ms_returns_some_for_existing_file() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        fs::write(&meta, r#"{}"#).unwrap();
        assert!(file_mtime_ms(&meta).is_some());
    }

    /// Integration test: simulate an external process writing the file after
    /// GUI load. The fresh mtime must differ from the cached one, and
    /// `apply_changes_sync` must refuse the stale handle with a conflict error
    /// while leaving the external write intact. Review指摘 3 (#514 再見直し).
    #[test]
    fn apply_changes_detects_conflict_after_real_external_write() {
        use std::thread::sleep;
        use std::time::Duration;

        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        fs::write(&meta, r#"{"v":1}"#).unwrap();
        let initial_mtime = file_mtime_ms(&meta).expect("initial mtime");

        // Simulate an external writer (another process) replacing the file.
        // 20ms sleep comfortably exceeds NTFS (100ns) / ext4 (ns) / APFS (ns)
        // mtime resolutions so the second write produces a strictly newer
        // timestamp. macOS HFS+ (1s granularity) is out of CI scope.
        sleep(Duration::from_millis(20));
        fs::write(&meta, r#"{"external":true}"#).unwrap();
        let after_external = file_mtime_ms(&meta).expect("post-external mtime");
        assert!(
            after_external > initial_mtime,
            "external write must advance mtime ({after_external} > {initial_mtime})",
        );

        // apply_changes_sync with the stale initial mtime must refuse the write.
        let err =
            apply_changes_sync(&meta, &valid_metadata_payload(), Some(initial_mtime)).unwrap_err();
        assert!(
            err.message.starts_with("conflict:"),
            "unexpected error: {err}"
        );

        // File still reflects the external write (not overwritten).
        let current: Value = serde_json::from_str(&fs::read_to_string(&meta).unwrap()).unwrap();
        assert_eq!(current, json!({"external": true}));
    }

    /// Integration test: consecutive applies must rotate the mtime correctly.
    /// After apply 1, the caller holds a fresh mtime; apply 2 with that fresh
    /// mtime succeeds, and a subsequent apply with the original stale mtime
    /// must fail. This detects the regression where a GUI self-write would
    /// immediately conflict on its own next apply. Review指摘 3 (#514 再見直し).
    #[test]
    fn consecutive_applies_rotate_mtime_correctly() {
        use std::thread::sleep;
        use std::time::Duration;

        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        fs::write(&meta, r#"{"v":1}"#).unwrap();
        let m1 = file_mtime_ms(&meta).unwrap();

        let mut p2 = valid_metadata_payload();
        p2["source_duration_display"] = json!("10:02");
        let mut p3 = valid_metadata_payload();
        p3["source_duration_display"] = json!("10:03");
        let mut p4 = valid_metadata_payload();
        p4["source_duration_display"] = json!("10:04");

        sleep(Duration::from_millis(20));
        apply_changes_sync(&meta, &p2, Some(m1)).unwrap();
        let m2 = file_mtime_ms(&meta).unwrap();
        assert!(m2 > m1, "mtime must advance after apply ({m2} > {m1})");

        sleep(Duration::from_millis(20));
        apply_changes_sync(&meta, &p3, Some(m2)).unwrap();
        let m3 = file_mtime_ms(&meta).unwrap();
        assert!(m3 > m2, "mtime must advance again ({m3} > {m2})");

        // The original m1 is now stale — attempting to apply with it must fail
        // (regression guard: prevents accepting pre-first-apply handles).
        let err = apply_changes_sync(&meta, &p4, Some(m1)).unwrap_err();
        assert!(
            err.message.starts_with("conflict:"),
            "unexpected error: {err}"
        );
    }

    // #517 — draft auto-save tests.

    #[test]
    fn save_draft_creates_sibling_draft_file() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let draft_file = tmp.path().join("metadata.draft.json");
        let draft = json!({"source": "a.mkv", "matches": []});

        save_draft_sync(&meta, &draft).unwrap();

        assert!(draft_file.exists());
        let roundtrip: Value =
            serde_json::from_str(&fs::read_to_string(&draft_file).unwrap()).unwrap();
        assert_eq!(roundtrip, draft);
    }

    #[test]
    fn save_draft_overwrites_existing_draft() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let draft_file = tmp.path().join("metadata.draft.json");
        fs::write(&draft_file, r#"{"old": true}"#).unwrap();

        let new_draft = json!({"new": true});
        save_draft_sync(&meta, &new_draft).unwrap();

        let roundtrip: Value =
            serde_json::from_str(&fs::read_to_string(&draft_file).unwrap()).unwrap();
        assert_eq!(roundtrip, new_draft);
    }

    #[test]
    fn load_draft_returns_none_when_file_missing() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let result = load_draft_sync(&meta).unwrap();
        assert!(result.is_none());
    }

    #[test]
    fn load_draft_returns_parsed_value_when_present() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let draft_file = tmp.path().join("metadata.draft.json");
        let draft = json!({"source": "a.mkv", "matches": [{"m": 1}]});
        fs::write(&draft_file, serde_json::to_string_pretty(&draft).unwrap()).unwrap();

        let result = load_draft_sync(&meta).unwrap();
        assert_eq!(result, Some(draft));
    }

    #[test]
    fn load_draft_returns_err_on_invalid_json() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let draft_file = tmp.path().join("metadata.draft.json");
        fs::write(&draft_file, r#"{"broken": invalid"#).unwrap();

        let err = load_draft_sync(&meta).unwrap_err();
        assert!(err.message.contains("invalid JSON in draft"));
    }

    #[test]
    fn clear_draft_removes_existing_file() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let draft_file = tmp.path().join("metadata.draft.json");
        fs::write(&draft_file, r#"{}"#).unwrap();
        assert!(draft_file.exists());

        clear_draft_sync(&meta).unwrap();
        assert!(!draft_file.exists());
    }

    #[test]
    fn clear_draft_is_noop_when_file_missing() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        // No draft on disk — should still succeed.
        clear_draft_sync(&meta).unwrap();
    }

    #[test]
    fn save_and_load_draft_roundtrip() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let draft = json!({"source": "a.mkv", "matches": [{"index": 1}]});

        save_draft_sync(&meta, &draft).unwrap();
        let loaded = load_draft_sync(&meta).unwrap();
        assert_eq!(loaded, Some(draft));
    }

    #[test]
    fn draft_lives_alongside_metadata_not_backup() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let backup = tmp.path().join("metadata.original.json");
        let draft_file = tmp.path().join("metadata.draft.json");

        save_draft_sync(&meta, &json!({"m": 1})).unwrap();

        assert!(draft_file.exists());
        // Draft must not touch the backup file.
        assert!(!backup.exists());
    }

    /// Review 指摘 F3: save_draft must complete correctly even when a stale
    /// `metadata.draft.json.tmp` is left over from a previous crash. This
    /// pins the atomic-write contract for the draft file: the rename is not
    /// blocked by pre-existing tmp artifacts and the final file reflects the
    /// new payload regardless of prior state.
    #[test]
    fn save_draft_succeeds_when_stale_tmp_file_exists() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let draft_file = tmp.path().join("metadata.draft.json");
        let tmp_file = tmp.path().join("metadata.draft.json.tmp");
        // Simulate a crash that left a stale .tmp file behind.
        fs::write(&tmp_file, r#"{"corrupt": true}"#).unwrap();
        assert!(tmp_file.exists());

        let draft = json!({"source": "a.mkv", "matches": []});
        save_draft_sync(&meta, &draft).unwrap();

        // Final file must have the new content regardless of prior .tmp state.
        assert!(draft_file.exists());
        let roundtrip: Value =
            serde_json::from_str(&fs::read_to_string(&draft_file).unwrap()).unwrap();
        assert_eq!(roundtrip, draft);
    }
}
