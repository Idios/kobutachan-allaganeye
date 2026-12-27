//! Bundled binary/asset integrity check (#668).
//!
//! Promoted from `gui/src-tauri/src/integrity.rs` (PR 3-1a) so both the native
//! CLI (`--version`) and Tauri release startup share one implementation.

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::error::{AllaganEyeError, Result};

/// Environment variable that skips integrity verification when set to literal `"1"`.
pub const INTEGRITY_SKIP_ENV: &str = "ALLAGANEYE_INTEGRITY_SKIP";

/// Schema version accepted by [`load_manifest`].
const SUPPORTED_MANIFEST_VERSION: u32 = 1;

/// Schema for `integrity-manifest.json`.
#[derive(Debug, Deserialize)]
pub struct Manifest {
    pub version: u32,
    pub files: Vec<ManifestEntry>,
}

#[derive(Debug, Deserialize)]
pub struct ManifestEntry {
    pub path: String,
    pub size: u64,
    #[serde(default)]
    pub tolerance_bytes: u64,
}

/// Payload emitted to the frontend via `integrity-error` Tauri event.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IntegrityErrorPayload {
    pub missing: Vec<String>,
    pub size_mismatch: Vec<SizeMismatch>,
    pub log_path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub manifest_error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SizeMismatch {
    pub path: String,
    pub expected: u64,
    pub actual: u64,
}

/// Load and validate `integrity-manifest.json` (rejects missing file, malformed JSON,
/// UTF-8 BOM, missing `files` key, and unsupported `version`).
pub fn load_manifest(path: &Path) -> std::result::Result<Manifest, String> {
    let text = fs::read_to_string(path)
        .map_err(|e| format!("integrity manifest read failed ({}): {}", path.display(), e))?;
    let manifest: Manifest = serde_json::from_str(&text)
        .map_err(|e| format!("integrity manifest invalid JSON ({}): {}", path.display(), e))?;
    if manifest.version != SUPPORTED_MANIFEST_VERSION {
        return Err(format!(
            "integrity manifest version {} unsupported (expected {}): {}",
            manifest.version,
            SUPPORTED_MANIFEST_VERSION,
            path.display()
        ));
    }
    Ok(manifest)
}

fn epoch_to_components(secs: u64) -> (u32, u32, u32, u32, u32, u32) {
    let sec = (secs % 60) as u32;
    let total_min = secs / 60;
    let min = (total_min % 60) as u32;
    let total_hour = total_min / 60;
    let hour = (total_hour % 24) as u32;
    let total_days = total_hour / 24;

    let mut year = 1970u32;
    let mut day_of_year = total_days as u32;
    loop {
        let dim = if is_leap(year) { 366 } else { 365 };
        if day_of_year < dim {
            break;
        }
        day_of_year -= dim;
        year += 1;
    }
    let mut month = 1u32;
    let mut day = day_of_year + 1;
    let months_days: [u32; 12] = if is_leap(year) {
        [31, 29, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
    } else {
        [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
    };
    for &md in &months_days {
        if day <= md {
            break;
        }
        day -= md;
        month += 1;
    }
    (year, month, day, hour, min, sec)
}

fn is_leap(year: u32) -> bool {
    year.is_multiple_of(400) || (year.is_multiple_of(4) && !year.is_multiple_of(100))
}

fn now_components() -> (u32, u32, u32, u32, u32, u32) {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    epoch_to_components(secs)
}

fn log_filename() -> String {
    let (y, mo, d, _, _, _) = now_components();
    format!("error-{y:04}{mo:02}{d:02}.log")
}

pub(crate) fn iso8601_now() -> String {
    let (y, mo, d, h, mi, s) = now_components();
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z")
}

fn log_path(install_dir: &Path) -> PathBuf {
    install_dir.join("logs").join(log_filename())
}

/// Append an integrity-failure record to `<install dir>/logs/error-YYYYMMDD.log`.
pub fn write_log(
    install_dir: &Path,
    missing: &[String],
    size_mismatch: &[SizeMismatch],
) -> std::io::Result<()> {
    let logs_dir = install_dir.join("logs");
    fs::create_dir_all(&logs_dir)?;
    let path = logs_dir.join(log_filename());
    let mut f = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)?;
    let now = iso8601_now();
    let missing_json = serde_json::to_string(missing).unwrap_or_else(|_| "[]".into());
    let size_json = serde_json::to_string(size_mismatch).unwrap_or_else(|_| "[]".into());
    writeln!(
        f,
        "{now} [error] integrity check failed: missing={missing_json}; size_mismatch={size_json}"
    )?;
    Ok(())
}

/// Resolve the install dir from `current_exe`, run [`check`], and log failures.
pub fn check_install_dir() -> Option<IntegrityErrorPayload> {
    let exe = std::env::current_exe().ok()?;
    let install_dir = exe.parent()?.to_path_buf();
    let manifest_path = install_dir.join("integrity-manifest.json");
    check_install_dir_with_paths(&manifest_path, &install_dir)
}

/// Explicit-path variant of [`check_install_dir`] for tests and CLI wrappers.
pub fn check_install_dir_with_paths(
    manifest_path: &Path,
    install_dir: &Path,
) -> Option<IntegrityErrorPayload> {
    check_install_dir_with_log_root(manifest_path, install_dir, install_dir)
}

/// Explicit-path variant that writes failure logs under `log_root` (e.g. read-only `%ProgramData%` plugins).
pub fn check_install_dir_with_log_root(
    manifest_path: &Path,
    install_dir: &Path,
    log_root: &Path,
) -> Option<IntegrityErrorPayload> {
    match check(manifest_path, install_dir) {
        Ok(()) => None,
        Err(mut payload) => {
            let _ = write_log(log_root, &payload.missing, &payload.size_mismatch);
            payload.log_path = log_path(log_root).to_string_lossy().into_owned();
            Some(payload)
        }
    }
}

/// Run integrity verification against `manifest_path` rooted at `install_dir`.
pub fn check(
    manifest_path: &Path,
    install_dir: &Path,
) -> std::result::Result<(), IntegrityErrorPayload> {
    let manifest = match load_manifest(manifest_path) {
        Ok(m) => m,
        Err(msg) => {
            return Err(IntegrityErrorPayload {
                missing: vec![manifest_path.to_string_lossy().into_owned()],
                size_mismatch: vec![],
                log_path: String::new(),
                manifest_error: Some(msg),
            });
        }
    };

    let mut missing = Vec::new();
    let mut size_mismatch = Vec::new();
    for entry in &manifest.files {
        let target = install_dir.join(&entry.path);
        match fs::metadata(&target) {
            Err(_) => missing.push(entry.path.clone()),
            Ok(meta) => {
                let actual = meta.len();
                if actual.abs_diff(entry.size) > entry.tolerance_bytes {
                    size_mismatch.push(SizeMismatch {
                        path: entry.path.clone(),
                        expected: entry.size,
                        actual,
                    });
                }
            }
        }
    }

    if missing.is_empty() && size_mismatch.is_empty() {
        return Ok(());
    }
    Err(IntegrityErrorPayload {
        missing,
        size_mismatch,
        log_path: String::new(),
        manifest_error: None,
    })
}

/// CLI entrypoint matching `allaganeye/integrity.py::check`.
///
/// Skips verification ONLY when `skip_env == Some("1")`. Returns exit code 7
/// (`ErrorKind::Integrity`) on failure and writes a best-effort failure log.
pub fn check_cli(manifest_path: &Path, install_dir: &Path, skip_env: Option<&str>) -> Result<()> {
    if skip_env == Some("1") {
        return Ok(());
    }
    match check(manifest_path, install_dir) {
        Ok(()) => Ok(()),
        Err(payload) => {
            let _ = write_log(install_dir, &payload.missing, &payload.size_mismatch);
            if let Some(msg) = payload.manifest_error {
                return Err(AllaganEyeError::integrity(msg)
                    .with_context("manifest_path", manifest_path.to_string_lossy()));
            }
            let missing_json =
                serde_json::to_string(&payload.missing).unwrap_or_else(|_| "[]".into());
            let mismatch_json =
                serde_json::to_string(&payload.size_mismatch).unwrap_or_else(|_| "[]".into());
            Err(AllaganEyeError::integrity(format!(
                "integrity check failed: {} missing, {} size mismatch",
                payload.missing.len(),
                payload.size_mismatch.len()
            ))
            .with_context("missing", missing_json)
            .with_context("size_mismatch", mismatch_json))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn epoch_to_components_handles_known_epoch_seconds() {
        let (y, mo, d, h, mi, s) = epoch_to_components(1778243696);
        assert_eq!((y, mo, d, h, mi, s), (2026, 5, 8, 12, 34, 56));
    }

    #[test]
    fn epoch_to_components_handles_leap_year_feb_29() {
        let (y, mo, d, _h, _mi, _s) = epoch_to_components(1709164800);
        assert_eq!((y, mo, d), (2024, 2, 29));
    }

    #[test]
    fn epoch_to_components_handles_year_boundaries() {
        assert_eq!(epoch_to_components(365 * 86400), (1971, 1, 1, 0, 0, 0));
        assert_eq!(epoch_to_components((365 * 2 + 366) * 86400), (1973, 1, 1, 0, 0, 0));
    }
}
