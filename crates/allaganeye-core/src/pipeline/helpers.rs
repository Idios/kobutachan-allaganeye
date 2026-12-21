//! Pure helpers for the split/detect pipeline (port of `allaganeye/commands/split_matches.py`).

use std::ffi::OsStr;
use std::fs;
use std::path::{Component, Path};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{AllaganEyeError, Result};
use crate::export::paths::{os_path, resolve_for_check};
use crate::ffmpeg_path::find_ffmpeg;
use crate::system_info::disk_free_bytes;
use crate::video::detector_alg::MatchBoundary;
use crate::video::gpu_detector::{select_gpu_vendor, vendor_hwaccel};
use crate::video::probe::{run_command_with_timeout, CommandOutcome};
use crate::video::scorebar::resolve_workers_with_cpu;

/// Codecs where GPU decode is auto-selected when `use_gpu` is `None` (`#334`, `#414`).
pub const GPU_PREFERRED_CODECS: &[&str] = &["h264", "hevc", "av1", "vp9"];

/// Safety margin multiplier for estimated `-c copy` output size (10% overhead).
pub const DISK_SPACE_SAFETY_MARGIN: f64 = 1.1;

/// Warn when estimated output exceeds this fraction of available free space.
pub const DISK_SPACE_WARNING_RATIO: f64 = 0.8;

/// Display length cap for free-string tokens inside verbose region output.
pub const REGION_TOKEN_MAX_LEN: usize = 32;

const GIB: f64 = 1_073_741_824.0;
const MIB: f64 = 1_048_576.0;
const KIB: f64 = 1_024.0;
const FFMPEG_VERSION_TIMEOUT: Duration = Duration::from_secs(5);

/// Significant idle gap between adjacent detected matches.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Gap {
    pub start: f64,
    pub end: f64,
    pub duration: f64,
}

/// Outcome of [`check_disk_space`] / [`check_disk_space_with_free`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiskSpaceStatus {
    Ok,
    TightWarning {
        estimated: u64,
        free: u64,
        message: String,
    },
}

/// Resolved GPU/CPU execution mode and vendor list (`#334`, `#546`, `#553`, `#550`, `#591`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuModeResolution {
    pub use_gpu: bool,
    pub vendor: Option<String>,
    pub available_vendors: Vec<String>,
    pub auto_selected: bool,
}

/// Raise default `sample_interval == 1.0` for long recordings (`#68`).
pub fn auto_sample_interval(duration: f64, configured_interval: f64) -> f64 {
    if configured_interval != 1.0 {
        return configured_interval;
    }
    if duration > 7200.0 {
        return 3.0;
    }
    if duration > 3600.0 {
        return 2.0;
    }
    configured_interval
}

/// Find inter-match idle gaps whose duration is at least `min_gap` seconds.
pub fn find_gaps(boundaries: &[MatchBoundary], min_gap: f64) -> Vec<Gap> {
    let mut gaps = Vec::new();
    for pair in boundaries.windows(2) {
        let gap_start = pair[0].end;
        let gap_end = pair[1].start;
        let gap_dur = gap_end - gap_start;
        if gap_dur >= min_gap {
            gaps.push(Gap {
                start: gap_start,
                end: gap_end,
                duration: gap_dur,
            });
        }
    }
    gaps
}

/// Partition boundaries into `(active, post_match)` preserving order (`#805`).
pub fn partition_post_match(boundaries: &[MatchBoundary]) -> (Vec<MatchBoundary>, Vec<MatchBoundary>) {
    let mut active = Vec::new();
    let mut post_match = Vec::new();
    for b in boundaries {
        if b.post_match == Some(true) {
            post_match.push(b.clone());
        } else {
            active.push(b.clone());
        }
    }
    (active, post_match)
}

/// Format an ETA in compact form (`45s`, `3m20s`, `2h02m`) for GPU chunk labels (`#333`).
pub fn format_eta(seconds: f64) -> String {
    let total = if !seconds.is_finite() || seconds <= 0.0 {
        0u64
    } else {
        seconds as u64
    };
    if total < 60 {
        return format!("{total}s");
    }
    let (m, s) = (total / 60, total % 60);
    if m < 60 {
        return format!("{m}m{s:02}s");
    }
    let (h, m) = (m / 60, m % 60);
    format!("{h}h{m:02}m")
}

/// Format a byte count as human-readable binary units (`GB`, `MB`, or `KB`).
pub fn format_bytes(n: u64) -> String {
    if n >= 1_073_741_824 {
        format!("{:.1} GB", n as f64 / GIB)
    } else if n >= 1_048_576 {
        format!("{:.1} MB", n as f64 / MIB)
    } else {
        format!("{:.1} KB", n as f64 / KIB)
    }
}

/// Pure output size estimate assuming `-c copy` matches source bitrate plus 10% margin.
pub fn estimate_output_size_bytes(
    source_size: u64,
    boundaries: &[MatchBoundary],
    source_duration: f64,
) -> u64 {
    if !source_duration.is_finite() || source_duration <= 0.0 {
        return 0;
    }
    let total_match_duration: f64 = boundaries.iter().map(|b| b.end - b.start).sum();
    if !total_match_duration.is_finite() || total_match_duration <= 0.0 {
        return 0;
    }
    let ratio = total_match_duration / source_duration;
    ((source_size as f64) * ratio * DISK_SPACE_SAFETY_MARGIN) as u64
}

/// Estimate output size in bytes by reading `video_path`'s size; returns `0` on I/O error.
pub fn estimate_output_size(
    video_path: &Path,
    boundaries: &[MatchBoundary],
    source_duration: f64,
) -> u64 {
    let Ok(meta) = fs::metadata(os_path(video_path)) else {
        return 0;
    };
    estimate_output_size_bytes(meta.len(), boundaries, source_duration)
}

fn disk_location_label(output_dir: &Path) -> String {
    let resolved = resolve_for_check(output_dir);
    if let Some(Component::Prefix(prefix)) = resolved.components().next() {
        let drive = prefix.as_os_str().to_string_lossy();
        if !drive.is_empty() {
            return drive.into_owned();
        }
    }
    output_dir.display().to_string()
}

/// Check an already-computed `estimated` output size against optional `free_bytes` (`#338`).
pub fn check_disk_space_for_estimated(
    video_path: &Path,
    estimated: u64,
    output_dir: &Path,
    free_bytes: Option<u64>,
) -> Result<DiskSpaceStatus> {
    if estimated == 0 {
        return Ok(DiskSpaceStatus::Ok);
    }
    let Some(free) = free_bytes else {
        return Ok(DiskSpaceStatus::Ok);
    };
    if estimated > free {
        let raw_video = video_path.display().to_string();
        let quoted_video = if raw_video.contains(' ') {
            format!("\"{raw_video}\"")
        } else {
            raw_video
        };
        let location = disk_location_label(output_dir);
        return Err(AllaganEyeError::general(format!(
            "Not enough disk space for split output.\n  Estimated output: {}\n  Free space: {} ({location})\n\nDetection results are cached. Free up space and re-run:\n  allaganeye split {quoted_video}",
            format_bytes(estimated),
            format_bytes(free)
        )));
    }
    if (estimated as f64) > (free as f64) * DISK_SPACE_WARNING_RATIO {
        return Ok(DiskSpaceStatus::TightWarning {
            estimated,
            free,
            message: format!(
                "Warning: free space is tight (estimated: {}, free: {})",
                format_bytes(estimated),
                format_bytes(free)
            ),
        });
    }
    Ok(DiskSpaceStatus::Ok)
}

/// Check estimated output size for `video_path` and `boundaries` against `free_bytes`.
pub fn check_disk_space_with_free(
    video_path: &Path,
    boundaries: &[MatchBoundary],
    source_duration: f64,
    output_dir: &Path,
    free_bytes: Option<u64>,
) -> Result<DiskSpaceStatus> {
    let estimated = estimate_output_size(video_path, boundaries, source_duration);
    check_disk_space_for_estimated(video_path, estimated, output_dir, free_bytes)
}

/// Check free space on `output_dir`'s filesystem before splitting (`#338`).
///
/// Silently skips when `estimated == 0`, directory creation fails, or disk probing fails.
pub fn check_disk_space(
    video_path: &Path,
    boundaries: &[MatchBoundary],
    source_duration: f64,
    output_dir: &Path,
) -> Result<DiskSpaceStatus> {
    let estimated = estimate_output_size(video_path, boundaries, source_duration);
    if estimated == 0 {
        return Ok(DiskSpaceStatus::Ok);
    }
    if fs::create_dir_all(os_path(output_dir)).is_err() {
        return Ok(DiskSpaceStatus::Ok);
    }
    let free = disk_free_bytes(output_dir);
    check_disk_space_for_estimated(video_path, estimated, output_dir, free)
}

/// Neutralize non-printable characters to `'?'` and cap length for terminal safety.
pub fn clean_region_text(value: &str) -> String {
    let mut cleaned: String = value
        .chars()
        .map(|ch| {
            if ch == ' ' || (!ch.is_control() && !ch.is_whitespace()) {
                ch
            } else {
                '?'
            }
        })
        .collect();
    if cleaned.chars().count() > REGION_TOKEN_MAX_LEN {
        cleaned = cleaned.chars().take(REGION_TOKEN_MAX_LEN).collect();
        cleaned.push_str("...");
    }
    cleaned
}

fn value_as_py_str(value: &Value) -> String {
    match value {
        Value::Null => "None".to_string(),
        Value::Bool(true) => "True".to_string(),
        Value::Bool(false) => "False".to_string(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn truthy_reason_str(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::Bool(true) => Some("True".to_string()),
        Value::Bool(false) => None,
        Value::String(s) => (!s.is_empty()).then(|| s.clone()),
        Value::Number(n) => n
            .as_f64()
            .filter(|&x| x != 0.0)
            .map(|_| n.to_string()),
        Value::Array(a) => (!a.is_empty()).then(|| value.to_string()),
        Value::Object(m) => (!m.is_empty()).then(|| value.to_string()),
    }
}

fn finite_json_number(value: Option<&Value>) -> Option<f64> {
    let num = value?.as_f64()?;
    num.is_finite().then_some(num)
}

/// Format a raw `capture_regions` JSON object into a tolerant verbose 1-line token (`#810`).
pub fn format_region_token(regions: Option<&Value>) -> String {
    let Some(root) = regions.and_then(Value::as_object) else {
        return "unknown".to_string();
    };
    let Some(coarse) = root.get("coarse").and_then(Value::as_object) else {
        return "unknown".to_string();
    };
    let source = coarse
        .get("source")
        .map(value_as_py_str)
        .unwrap_or_else(|| "?".to_string());
    let label = if source == "fallback" {
        "full_frame".to_string()
    } else {
        let (Some(x), Some(y), Some(w), Some(h)) = (
            finite_json_number(coarse.get("x")),
            finite_json_number(coarse.get("y")),
            finite_json_number(coarse.get("w")),
            finite_json_number(coarse.get("h")),
        ) else {
            return "invalid".to_string();
        };
        format!("{}({x:.2},{y:.2},{w:.2},{h:.2})", clean_region_text(&source))
    };
    if let Some(reason) = root.get("fallback_reason").and_then(truthy_reason_str) {
        format!("{label}, fallback={}", clean_region_text(&reason))
    } else {
        label
    }
}

fn parse_major_minor_patch(text: &str) -> Option<&str> {
    let bytes = text.as_bytes();
    let mut i = 0;
    let d1_start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == d1_start || i >= bytes.len() || bytes[i] != b'.' {
        return None;
    }
    i += 1;
    let d2_start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == d2_start {
        return None;
    }
    let mut end = i;
    if i < bytes.len() && bytes[i] == b'.' {
        let mut j = i + 1;
        let d3_start = j;
        while j < bytes.len() && bytes[j].is_ascii_digit() {
            j += 1;
        }
        if j > d3_start {
            end = j;
        }
    }
    Some(&text[..end])
}

/// Extract `major.minor[.patch]` from the first line of `ffmpeg -version` output (`#383`).
pub fn parse_ffmpeg_version_line(first_line: &str) -> String {
    let parts: Vec<&str> = first_line.split_whitespace().collect();
    if parts.len() < 3 || parts[0] != "ffmpeg" || parts[1] != "version" {
        return "(unknown)".to_string();
    }
    let raw = parts[2];
    let stripped = raw
        .strip_prefix('n')
        .or_else(|| raw.strip_prefix('v'))
        .unwrap_or(raw);
    parse_major_minor_patch(stripped)
        .unwrap_or(raw)
        .to_string()
}

/// Run `ffmpeg_bin -version` with a 5s timeout and parse the version string.
pub fn probe_ffmpeg_version_with(ffmpeg_bin: &Path) -> String {
    let args = [OsStr::new("-version")];
    match run_command_with_timeout(ffmpeg_bin.as_os_str(), &args, FFMPEG_VERSION_TIMEOUT) {
        CommandOutcome::Success { stdout } => stdout
            .lines()
            .next()
            .map(parse_ffmpeg_version_line)
            .unwrap_or_else(|| "(unknown)".to_string()),
        _ => "(unknown)".to_string(),
    }
}

/// Locate the system `ffmpeg` binary and probe its version string.
pub fn probe_ffmpeg_version() -> String {
    let Ok(bin) = find_ffmpeg() else {
        return "(unknown)".to_string();
    };
    probe_ffmpeg_version_with(&bin)
}

/// Resolve GPU/CPU mode and vendor from flags, codec, and probed available vendors.
pub fn resolve_gpu_mode_with_available(
    use_gpu: Option<bool>,
    gpu_vendor_option: Option<&str>,
    codec: Option<&str>,
    available: Vec<String>,
) -> Result<GpuModeResolution> {
    if let Some(opt) = gpu_vendor_option.filter(|s| !s.is_empty() && *s != "auto") {
        if vendor_hwaccel(opt).is_none() {
            return Err(AllaganEyeError::config_validation(format!(
                "--gpu-vendor {opt}: not implemented. Use --gpu-vendor auto / nvidia / amd / intel."
            )));
        }
        if !available.iter().any(|v| v == opt) {
            let detected = if available.is_empty() {
                "(none)".to_string()
            } else {
                available.join(", ")
            };
            return Err(AllaganEyeError::config_validation(format!(
                "--gpu-vendor {opt} was requested, but detected GPU vendors are {detected}. Use --gpu-vendor auto or --no-gpu."
            )));
        }
    }

    let vendor = select_gpu_vendor(gpu_vendor_option, &available);
    if let Some(explicit) = use_gpu {
        return Ok(GpuModeResolution {
            use_gpu: explicit,
            vendor,
            available_vendors: available,
            auto_selected: false,
        });
    }

    let selected = codec.is_some_and(|c| {
        let lower = c.to_ascii_lowercase();
        GPU_PREFERRED_CODECS.contains(&lower.as_str())
    });
    Ok(GpuModeResolution {
        use_gpu: selected,
        vendor: if selected { vendor } else { None },
        available_vendors: available,
        auto_selected: true,
    })
}

/// Probe host GPU vendors and resolve GPU/CPU mode and vendor.
pub fn resolve_gpu_mode_with_probe(
    use_gpu: Option<bool>,
    gpu_vendor_option: Option<&str>,
    codec: Option<&str>,
) -> Result<GpuModeResolution> {
    resolve_gpu_mode_with_available(
        use_gpu,
        gpu_vendor_option,
        codec,
        crate::system_info::probe_gpu_vendors(),
    )
}

/// Format workers count for verbose summaries, resolving `None` to `auto (N)` (`#389`).
pub fn workers_summary_str(workers: Option<usize>, cpu_count: usize) -> String {
    match workers {
        Some(w) => w.to_string(),
        None => format!("auto ({})", resolve_workers_with_cpu(None, cpu_count)),
    }
}
