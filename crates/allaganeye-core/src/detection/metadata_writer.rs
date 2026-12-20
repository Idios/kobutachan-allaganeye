//! Atomic `metadata.json` reader, writer, source resolver, and CAS guards (#463, #514, #930).

use std::ffi::OsString;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde_json::{Map, Value};

use crate::detection::migrations::check_schema_version;
use crate::error::{AllaganEyeError, Result};
use crate::export::paths::{display_io_error, os_path};

/// Return floor milliseconds since `UNIX_EPOCH` for `path`, or `None` if unavailable.
pub fn file_mtime_ms(path: &Path) -> Option<u64> {
    fs::metadata(os_path(path))
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
}

/// Fail with exit code 6 if `metadata_path`'s current mtime differs from `expected_mtime_ms`.
pub fn guard_expected_mtime(metadata_path: &Path, expected_mtime_ms: Option<u64>) -> Result<()> {
    let Some(expected) = expected_mtime_ms else {
        return Ok(());
    };
    let current = file_mtime_ms(metadata_path);
    if current != Some(expected) {
        return Err(AllaganEyeError::metadata_conflict(format!(
            "metadata.json changed on disk (expected mtime {expected}, got {current:?}); reload before writing"
        )));
    }
    Ok(())
}

/// Fail with exit code 6 if mtime changed before or after reading `metadata_path`.
pub fn guard_read_mtime(
    metadata_path: &Path,
    expected_mtime_ms: Option<u64>,
    before: Option<u64>,
    after: Option<u64>,
) -> Result<()> {
    let Some(expected) = expected_mtime_ms else {
        return Ok(());
    };
    if before != Some(expected) || after != Some(expected) {
        return Err(AllaganEyeError::metadata_conflict(format!(
            "metadata.json changed on disk (expected mtime {expected}, got {before:?} -> {after:?}); reload metadata before continuing ({})",
            metadata_path.display()
        )));
    }
    Ok(())
}

fn normalize_lexical(base: &Path, rel: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in base.components().chain(rel.components()) {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Resolve `payload["source"]` without resolving symlinks (#930).
///
/// Relative paths anchor to `metadata_path.parent()` (or `current_dir()` when
/// `metadata_path` is `None`). Fails with exit code 2 if missing or non-existent.
pub fn resolve_source_path(
    payload: &Map<String, Value>,
    metadata_path: Option<&Path>,
) -> Result<PathBuf> {
    let where_ctx = metadata_path
        .map(|p| format!(" file {}", p.display()))
        .unwrap_or_else(|| " payload".to_string());
    let Some(raw) = payload.get("source").and_then(Value::as_str) else {
        return Err(AllaganEyeError::input_file(format!(
            "metadata{where_ctx} missing required field 'source'"
        )));
    };
    if raw.is_empty() {
        return Err(AllaganEyeError::input_file(format!(
            "metadata{where_ctx} missing required field 'source'"
        )));
    }
    let source = Path::new(raw);
    let resolved = if source.is_absolute() {
        source.to_path_buf()
    } else {
        let base = metadata_path
            .and_then(Path::parent)
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_default();
        normalize_lexical(&base, source)
    };
    if fs::metadata(os_path(&resolved)).is_err() {
        let ref_ctx = metadata_path
            .map(|p| format!(" referenced by {}", p.display()))
            .unwrap_or_default();
        return Err(AllaganEyeError::input_file(format!(
            "source video{ref_ctx} not found: {}",
            resolved.display()
        )));
    }
    Ok(resolved)
}

fn tmp_sibling_path(path: &Path) -> PathBuf {
    let mut name = OsString::from(path.as_os_str());
    name.push(".tmp");
    PathBuf::from(name)
}

/// Write `payload` atomically via a sibling `.tmp` file (UTF-8 pretty JSON).
///
/// Cleans up the `.tmp` file best-effort on write/rename error and returns exit code 1.
pub fn write_metadata_atomic(path: &Path, payload: &Value) -> Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(os_path(parent)).map_err(|e| {
            AllaganEyeError::general(format!(
                "Cannot create output directory {}: {}",
                parent.display(),
                display_io_error(&e, Some(parent), None)
            ))
        })?;
    }
    let json = serde_json::to_string_pretty(payload)
        .map_err(|e| AllaganEyeError::general(format!("Cannot serialize metadata: {e}")))?;
    let tmp = tmp_sibling_path(path);
    let tmp_os = os_path(&tmp);
    let dst_os = os_path(path);
    let write_res = fs::write(&tmp_os, json.as_bytes()).and_then(|()| fs::rename(&tmp_os, &dst_os));
    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp_os);
        return Err(AllaganEyeError::general(format!(
            "Cannot write metadata to {}: {}",
            path.display(),
            display_io_error(&e, Some(&tmp), Some(path))
        )));
    }
    Ok(())
}

/// Guard `expected_mtime_ms` (exit 6 on mismatch) before writing `payload` atomically.
pub fn write_metadata_cas(
    path: &Path,
    payload: &Value,
    expected_mtime_ms: Option<u64>,
) -> Result<()> {
    guard_expected_mtime(path, expected_mtime_ms)?;
    write_metadata_atomic(path, payload)
}

/// Read and validate `metadata.json`, preserving unknown top-level fields (exit 2 on error).
pub fn read_metadata(path: &Path) -> Result<Map<String, Value>> {
    let target = os_path(path);
    if fs::metadata(&target).is_err() {
        return Err(AllaganEyeError::input_file(format!(
            "metadata file not found: {}",
            path.display()
        )));
    }
    let raw = fs::read_to_string(&target).map_err(|e| {
        AllaganEyeError::input_file(format!(
            "cannot read metadata file {}: {}",
            path.display(),
            display_io_error(&e, Some(path), None)
        ))
    })?;
    let value: Value = serde_json::from_str(&raw).map_err(|e| {
        AllaganEyeError::input_file(format!(
            "metadata file {} is not valid JSON: {e}",
            path.display()
        ))
    })?;
    let Value::Object(map) = value else {
        return Err(AllaganEyeError::input_file(format!(
            "metadata file {} root must be a JSON object",
            path.display()
        )));
    };
    check_schema_version(&map, path)?;
    Ok(map)
}
