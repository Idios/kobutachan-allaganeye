//! Plugin configuration, strict Vendor API input validation, and atomic persistence.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use allaganeye_core::config::is_supported_extension;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

const MAX_OUTPUT_DIR_BYTES: usize = 4096;
const RESERVED_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct PluginConfig {
    pub auto_process: bool,
    pub mode: String,
    pub detect_route: String,
    pub codec: String,
    pub auto_clips: bool,
    pub clips_top: u32,
    pub auto_minimap: bool,
    pub output_dir: String,
    pub add_chapters: bool,
    pub min_match_duration_s: f64,
    pub min_blackout_duration_s: f64,
}

impl Default for PluginConfig {
    fn default() -> Self {
        Self {
            auto_process: true,
            mode: "option3b".to_string(),
            detect_route: "standard".to_string(),
            codec: "copy".to_string(),
            auto_clips: false,
            clips_top: 3,
            auto_minimap: false,
            output_dir: String::new(),
            add_chapters: false,
            min_match_duration_s: 300.0,
            min_blackout_duration_s: 3.0,
        }
    }
}

impl PluginConfig {
    /// Normalize persisted values loaded from disk so corrupted files never block startup.
    pub fn normalized(mut self) -> Self {
        if !matches!(self.mode.as_str(), "option3b" | "option3") {
            self.mode = "option3b".to_string();
        }
        if !matches!(self.detect_route.as_str(), "standard" | "masked" | "vtuber") {
            self.detect_route = "standard".to_string();
        }
        if !matches!(self.codec.as_str(), "copy" | "h264") {
            self.codec = "copy".to_string();
        }
        self.clips_top = self.clips_top.clamp(1, 50);
        if !self.min_match_duration_s.is_finite()
            || !(1.0..=86_400.0).contains(&self.min_match_duration_s)
        {
            self.min_match_duration_s = 300.0;
        }
        if !self.min_blackout_duration_s.is_finite()
            || !(0.25..=60.0).contains(&self.min_blackout_duration_s)
        {
            self.min_blackout_duration_s = 3.0;
        }
        if validate_output_dir(&self.output_dir).is_err() {
            self.output_dir.clear();
        }
        self
    }

    /// Strictly validate and apply a JSON patch from `set_config` Vendor API or C-ABI.
    pub fn apply_patch_json(&self, json_str: &str) -> Result<Self, String> {
        let patch: Value =
            serde_json::from_str(json_str).map_err(|e| format!("invalid JSON: {e}"))?;
        let obj: &Map<String, Value> = patch
            .as_object()
            .ok_or_else(|| "config patch must be a JSON object".to_string())?;
        let mut next = self.clone();
        for (key, val) in obj {
            match key.as_str() {
                "auto_process" => next.auto_process = req_bool(key, val)?,
                "auto_clips" => next.auto_clips = req_bool(key, val)?,
                "auto_minimap" => next.auto_minimap = req_bool(key, val)?,
                "add_chapters" => next.add_chapters = req_bool(key, val)?,
                "mode" => next.mode = req_enum(key, val, &["option3b", "option3"])?,
                "detect_route" => {
                    next.detect_route = req_enum(key, val, &["standard", "masked", "vtuber"])?;
                }
                "codec" => next.codec = req_enum(key, val, &["copy", "h264"])?,
                "clips_top" => {
                    let n = val.as_u64().filter(|n| (1..=50).contains(n));
                    next.clips_top = n
                        .ok_or_else(|| "clips_top must be an integer in 1..=50".to_string())?
                        as u32;
                }
                "min_match_duration_s" => {
                    next.min_match_duration_s = req_f64_range(key, val, 1.0, 86_400.0)?;
                }
                "min_blackout_duration_s" => {
                    next.min_blackout_duration_s = req_f64_range(key, val, 0.25, 60.0)?;
                }
                "output_dir" => {
                    let s = val
                        .as_str()
                        .ok_or_else(|| "output_dir must be a string".to_string())?;
                    validate_output_dir(s)?;
                    next.output_dir = s.to_string();
                }
                other => return Err(format!("unknown config key: {other}")),
            }
        }
        Ok(next)
    }
}

fn req_bool(key: &str, val: &Value) -> Result<bool, String> {
    val.as_bool()
        .ok_or_else(|| format!("{key} must be a boolean"))
}

fn req_enum(key: &str, val: &Value, allowed: &[&str]) -> Result<String, String> {
    let s = val
        .as_str()
        .ok_or_else(|| format!("{key} must be a string"))?;
    if allowed.contains(&s) {
        Ok(s.to_string())
    } else {
        Err(format!("{key} must be one of {allowed:?}, got '{s}'"))
    }
}

fn req_f64_range(key: &str, val: &Value, min: f64, max: f64) -> Result<f64, String> {
    let n = val
        .as_f64()
        .ok_or_else(|| format!("{key} must be a number"))?;
    if !n.is_finite() || !(min..=max).contains(&n) {
        return Err(format!("{key} must be finite and in {min}..={max}"));
    }
    Ok(n)
}

/// Validate configured `output_dir` against control chars, traversal, illegal chars, and Windows reserved names.
pub fn validate_output_dir(raw: &str) -> Result<(), String> {
    if raw.is_empty() {
        return Ok(());
    }
    if raw.len() > MAX_OUTPUT_DIR_BYTES {
        return Err(format!("output_dir exceeds {MAX_OUTPUT_DIR_BYTES} bytes"));
    }
    if raw.chars().any(char::is_control) {
        return Err("output_dir contains control character".to_string());
    }
    for (idx, comp) in raw.split(['/', '\\']).enumerate() {
        if comp.is_empty() {
            continue;
        }
        if comp == ".." {
            return Err("output_dir must not contain '..' traversal".to_string());
        }
        if comp.ends_with('.') || comp.ends_with(' ') {
            return Err("output_dir component must not end with '.' or space".to_string());
        }
        if comp
            .chars()
            .any(|c| matches!(c, '<' | '>' | '"' | '|' | '?' | '*'))
        {
            return Err("output_dir contains illegal path character".to_string());
        }
        if comp.contains(':') {
            let b = comp.as_bytes();
            let is_drive = idx == 0 && b.len() == 2 && b[0].is_ascii_alphabetic() && b[1] == b':';
            if !is_drive {
                return Err("output_dir contains illegal ':' character".to_string());
            }
            continue;
        }
        let stem = comp.split('.').next().unwrap_or(comp);
        if RESERVED_NAMES.iter().any(|r| r.eq_ignore_ascii_case(stem)) {
            return Err(format!("output_dir contains reserved device name '{stem}'"));
        }
    }
    Ok(())
}

/// Validate `process_file` target: non-empty, no control chars, supported extension, existing regular file.
pub fn validate_video_file(path: &Path) -> Result<PathBuf, String> {
    let raw = path.to_string_lossy();
    if raw.is_empty() || raw.chars().any(char::is_control) {
        return Err("invalid video path".to_string());
    }
    if !is_supported_extension(path) {
        return Err(format!("unsupported video extension: {}", path.display()));
    }
    let meta = fs::metadata(path).map_err(|e| format!("video file unavailable: {e}"))?;
    if !meta.is_file() {
        return Err("video path is not a regular file".to_string());
    }
    Ok(path.to_path_buf())
}

/// Resolve runtime mode: Option 3 is allowed only for `standard` route on `.mkv` recordings.
pub fn resolve_effective_mode(
    requested_mode: &str,
    detect_route: &str,
    recording_path: &Path,
) -> (String, Option<String>) {
    if detect_route != "standard" {
        return ("option3b".to_string(), None);
    }
    if requested_mode == "option3" {
        let is_mkv = recording_path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("mkv"));
        if is_mkv {
            return ("option3".to_string(), None);
        }
        return (
            "option3b".to_string(),
            Some("Hybrid MP4/MP4 では末尾欠落を防ぐため案 3b へ自動切替しました".to_string()),
        );
    }
    ("option3b".to_string(), None)
}

/// Derive `<output_base>/<stem>_allaganeye` matching standalone GUI / CLI layout.
pub fn derive_output_dir(video_path: &Path, configured_output_dir: &str) -> PathBuf {
    let stem = video_path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("recording");
    let base = if !configured_output_dir.is_empty() {
        PathBuf::from(configured_output_dir)
    } else {
        video_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."))
    };
    base.join(format!("{stem}_allaganeye"))
}

/// Atomically persist `config.json` via a unique sibling temp file and rename.
pub fn write_config_atomic(path: &Path, cfg: &PluginConfig) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_name = format!(
        "{}.tmp.{}.{}",
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("config.json"),
        std::process::id(),
        seq
    );
    let tmp = path.with_file_name(tmp_name);
    let body = serde_json::to_string_pretty(cfg).map_err(std::io::Error::other)?;
    if let Err(err) = fs::write(&tmp, body).and_then(|()| fs::rename(&tmp, path)) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}
