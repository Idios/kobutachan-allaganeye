//! Human-readable stdout formatters for the split/detect pipeline
//! (port of display helpers in `allaganeye/commands/split_matches.py`).

use std::fs;
use std::path::Path;

use serde_json::Value;

use crate::detection::format::{format_duration, format_timestamp};
use crate::export::paths::os_path;
use crate::pipeline::cache::{json_truthy, masked_fallback_from_cache_data, parse_algo_version};
use crate::pipeline::helpers::{format_region_token, Gap};
use crate::video::detector_alg::{DetectionStats, MatchBoundary};

/// Read/parse failure surfaced by [`format_cache_hit_params_lines`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CacheReadError {
    Io(String),
    InvalidJson,
}

/// Inputs for [`format_environment_header_lines`] (`#336`, `#377`).
pub struct EnvHeaderInput<'a> {
    pub version: &'a str,
    pub ffmpeg_version: &'a str,
    pub runtime_label: &'a str,
    pub os_label: &'a str,
    pub cpu_info: &'a str,
    pub gpus: &'a [String],
    pub gpu_warning: Option<&'a str>,
    pub memory_info: &'a str,
    pub disk_info: &'a str,
}

/// Format detected match summary lines matching `_display_results` (`#382`).
pub fn format_results_lines(
    boundaries: &[MatchBoundary],
    source_duration: f64,
    video_name: &str,
    cached: bool,
) -> Vec<String> {
    let suffix = if cached { " (cached)" } else { "" };
    let mut lines = Vec::with_capacity(boundaries.len() + 2);
    lines.push(format!(
        "Detected {} match(es) in {video_name} ({}){suffix}",
        boundaries.len(),
        format_timestamp(source_duration)
    ));
    lines.push(String::new());
    for (idx, b) in boundaries.iter().enumerate() {
        let dur = b.end - b.start;
        let marker = if b.match_type == "unknown" {
            "  [unknown]"
        } else {
            ""
        };
        lines.push(format!(
            "  Match {}: {:>7} - {:>7}  ({}){marker}",
            idx + 1,
            format_timestamp(b.start),
            format_timestamp(b.end),
            format_duration(dur)
        ));
    }
    lines
}

/// Format significant inter-match gaps matching `_display_gaps`.
pub fn format_gaps_lines(gaps: &[Gap]) -> Vec<String> {
    if gaps.is_empty() {
        return Vec::new();
    }
    let mut lines = Vec::with_capacity(gaps.len() + 1);
    lines.push(String::new());
    for g in gaps {
        lines.push(format!(
            "  Gap: {} - {} ({})",
            format_timestamp(g.start),
            format_timestamp(g.end),
            format_duration(g.duration)
        ));
    }
    lines
}

fn format_scalar(val: Option<&Value>) -> String {
    match val {
        None => "?".to_string(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) => "None".to_string(),
        Some(Value::Bool(true)) => "True".to_string(),
        Some(Value::Bool(false)) => "False".to_string(),
        Some(other) => other.to_string(),
    }
}

fn on_off(flag: bool) -> &'static str {
    if flag {
        "on"
    } else {
        "off"
    }
}

/// Format verbose cache-hit parameter summary from an already-read JSON value (`#380`).
pub fn format_cache_hit_params_from_value(
    cache_file_name: &str,
    parsed: Result<&Value, CacheReadError>,
) -> Vec<String> {
    let header = format!("Cache hit: detection params from {cache_file_name}");
    let value = match parsed {
        Ok(v) => v,
        Err(CacheReadError::Io(kind)) => {
            return vec![
                header,
                format!("  (unavailable: cache file unreadable - {kind})"),
            ];
        }
        Err(CacheReadError::InvalidJson) => {
            return vec![
                header,
                "  (unavailable: cache file is not valid JSON)".to_string(),
            ];
        }
    };
    let Some(data) = value.as_object() else {
        return vec![
            header,
            "  (unavailable: cache file has no params section)".to_string(),
        ];
    };
    let Some(params) = data
        .get("params")
        .and_then(Value::as_object)
        .filter(|p| !p.is_empty())
    else {
        return vec![
            header,
            "  (unavailable: cache file has no params section)".to_string(),
        ];
    };

    let cached_vtuber = json_truthy(params.get("vtuber"));
    let cached_masked = json_truthy(params.get("masked"));
    let cached_keep_trailing = json_truthy(params.get("keep_trailing"));
    let cached_fallback = masked_fallback_from_cache_data(data);
    let masked_affected = cached_masked || cached_fallback;

    let algo_token = if masked_affected {
        let val = parse_algo_version(params.get("masked_algo"))
            .map_or_else(|| "?".to_string(), |n| n.to_string());
        format!(", masked_algo={val}")
    } else {
        String::new()
    };
    let vtuber_algo_token = if cached_vtuber {
        let val = parse_algo_version(params.get("vtuber_algo"))
            .map_or_else(|| "?".to_string(), |n| n.to_string());
        format!(", vtuber_algo={val}")
    } else {
        String::new()
    };

    let summary = format!(
        "  sample_interval={}s, threshold={}, min_match={}s, min_blackout={}s, audio=frozen, vtuber={}, masked={}, keep_trailing={}, masked_fallback={}{algo_token}{vtuber_algo_token}, region={}",
        format_scalar(params.get("sample_interval")),
        format_scalar(params.get("blackout_threshold")),
        format_scalar(params.get("min_match_duration")),
        format_scalar(params.get("min_blackout_duration")),
        on_off(cached_vtuber),
        on_off(cached_masked),
        on_off(cached_keep_trailing),
        on_off(cached_fallback),
        format_region_token(data.get("capture_regions")),
    );
    vec![header, summary]
}

/// Read `cache_path` and format verbose cache-hit parameter summary lines (`#380`).
pub fn format_cache_hit_params_lines(cache_path: &Path) -> Vec<String> {
    let name = cache_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| cache_path.display().to_string());
    let raw = match fs::read_to_string(os_path(cache_path)) {
        Ok(s) => s,
        Err(err) => {
            return format_cache_hit_params_from_value(
                &name,
                Err(CacheReadError::Io(format!("{:?}", err.kind()))),
            );
        }
    };
    match serde_json::from_str::<Value>(&raw) {
        Ok(val) => format_cache_hit_params_from_value(&name, Ok(&val)),
        Err(_) => format_cache_hit_params_from_value(&name, Err(CacheReadError::InvalidJson)),
    }
}

/// Format verbose pipeline statistics lines matching `_print_detection_stats` (`#336`, `#895`).
pub fn format_detection_stats_lines(stats: &DetectionStats) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some(mode) = &stats.mode {
        let samples = stats.pass1_samples.unwrap_or(0);
        let blackouts = stats.pass1_blackout_frames.unwrap_or(0);
        let elapsed = stats.pass1_elapsed_s.unwrap_or(0.0);
        let pct = if samples > 0 {
            100.0 * blackouts as f64 / samples as f64
        } else {
            0.0
        };
        lines.push(format!(
            "  Pass 1 ({mode}): {samples} samples, {blackouts} blackout frames ({pct:.1}%), {}",
            format_duration(elapsed)
        ));
    }

    if let Some(regions) = stats.pass2_regions {
        let elapsed = stats.pass2_elapsed_s.unwrap_or(0.0);
        lines.push(format!(
            "  Pass 2: {regions} regions refined, {}",
            format_duration(elapsed)
        ));
    }

    let has_scorebar = stats.scorebar_match_boundary.is_some()
        || stats.scorebar_in_match.is_some()
        || stats.scorebar_non_fl.is_some()
        || stats.scorebar_unknown.is_some();
    if has_scorebar {
        let mut parts = vec![
            format!("{} match_boundary", stats.scorebar_match_boundary.unwrap_or(0)),
            format!("{} in_match", stats.scorebar_in_match.unwrap_or(0)),
            format!("{} non_fl", stats.scorebar_non_fl.unwrap_or(0)),
        ];
        let unknown = stats.scorebar_unknown.unwrap_or(0);
        if unknown != 0 {
            parts.push(format!("{unknown} unknown"));
        }
        if let Some(elapsed) = stats.scorebar_elapsed_s {
            parts.push(format_duration(elapsed));
        }
        lines.push(format!("  Scorebar: {}", parts.join(", ")));
    }

    if let Some(promotions) = stats.audio_promotions.filter(|&p| p > 0) {
        lines.push(format!(
            "  Audio promotion: {promotions} in_match -> match_boundary"
        ));
    }

    if let (Some(candidates), Some(drops)) = (stats.filter_candidates, &stats.filter_drops) {
        let total_drops: usize = drops.values().sum();
        if candidates > 0 || total_drops > 0 {
            let kept = candidates as i64 - total_drops as i64;
            lines.push(format!("  Filter: {candidates} candidates -> {kept} matches"));
            if let Some(&n) = drops.get("below_min_match_duration").filter(|&&n| n > 0) {
                lines.push(format!("    {n} dropped (below min_match_duration)"));
            }
            if let Some(&n) = drops.get("pre_match_leading").filter(|&&n| n > 0) {
                lines.push(format!("    {n} dropped (pre_match_leading)"));
            }
            if let Some(&n) = drops.get("other").filter(|&&n| n > 0) {
                lines.push(format!("    {n} dropped (other)"));
            }
        }
    }

    if let Some(n) = stats.masked_segments_dropped.filter(|&n| n > 0) {
        lines.push(format!(
            "  masked L2 validation: {n} segment(s) dropped (below quorum)"
        ));
    }
    if let Some(n) = stats.masked_l2_zero_gap_merges.filter(|&n| n > 0) {
        lines.push(format!(
            "  masked L2 zero-gap merge: {n} pair(s) merged (flank flicker split)"
        ));
    }
    if let Some(n) = stats.filter_unknown.filter(|&n| n > 0) {
        let label = if n == 1 { "match" } else { "matches" };
        lines.push(format!("  + {n} unknown {label} (録画途中試合)"));
    }

    if let Some(probes) = stats.vtuber_timeline_probes {
        let conf = stats.vtuber_anchor_confidence.unwrap_or(0.0);
        lines.push(format!(
            "  Timeline (vtuber): {probes} probes, anchor conf {conf:.2}"
        ));
        lines.push(format!(
            "  V3: {} gaps tested, {} merged, {} peek-overridden; V4: {} dropped, {} low-confidence",
            stats.vtuber_gaps_tested.unwrap_or(0),
            stats.vtuber_gaps_merged.unwrap_or(0),
            stats.vtuber_merge_overridden.unwrap_or(0),
            stats.vtuber_v4_dropped.unwrap_or(0),
            stats.vtuber_low_confidence_segments.unwrap_or(0),
        ));
    }
    lines
}

/// Format verbose environment header lines matching `_print_environment_header`.
pub fn format_environment_header_lines(input: &EnvHeaderInput<'_>) -> Vec<String> {
    let mut lines = vec![
        format!(
            "allaganeye {} (ffmpeg {}, {}, {})",
            input.version, input.ffmpeg_version, input.runtime_label, input.os_label
        ),
        format!("  CPU: {}", input.cpu_info),
    ];
    match input.gpus {
        [] => lines.push("  GPU: (unavailable)".to_string()),
        [one] => lines.push(format!("  GPU: {one}")),
        many => {
            lines.push("  GPU:".to_string());
            for gpu in many {
                lines.push(format!("    - {gpu}"));
            }
        }
    }
    if let Some(warning) = input.gpu_warning {
        lines.push(format!("  ! {warning}"));
    }
    lines.push(format!("  Memory: {}", input.memory_info));
    lines.push(format!("  Disk: {}", input.disk_info));
    lines
}
