//! Metadata payload builder, sanitizers, and lexical path helpers
//! (port of `allaganeye/commands/split_matches.py`).

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Number, Value};

use crate::config::SplitConfig;
use crate::detection::format::{format_duration, format_timestamp};
use crate::detection::warnings::{build_warnings, MetadataWarning};
use crate::error::{AllaganEyeError, Result};
use crate::pipeline::helpers::Gap;
use crate::system_info::get_gpu_info_lines;
use crate::video::detector_alg::MatchBoundary;
use crate::video::gpu_detector::VENDOR_PREFERENCE;

/// Default target sample count for the GUI complete-screen brightness timeline (`#569`).
pub const BRIGHTNESS_TIMELINE_TARGET_SAMPLES: usize = 512;

/// Down-sampled Pass 1 brightness series persisted in `metadata.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BrightnessSamples {
    pub interval_s: f64,
    pub values: Vec<f64>,
}

/// Host GPU probe snapshot recorded inside `metadata.json["system_info"]` (`#591`, `#761`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemInfoPayload {
    pub gpu_vendors_available: Vec<String>,
    pub gpu_vendor_used: Option<String>,
    pub vendor_preference: Vec<String>,
    pub gpu: Vec<String>,
}

/// Inputs for [`build_metadata_payload`].
pub struct MetadataBuildInput<'a> {
    pub video_path: &'a Path,
    pub source_duration: f64,
    pub source_fps: f64,
    pub detected_at: &'a str,
    pub detection_started_at: &'a str,
    pub detection_completed_at: &'a str,
    pub effective_interval: f64,
    pub config: &'a SplitConfig,
    pub boundaries: &'a [MatchBoundary],
    pub post_match_boundaries: &'a [MatchBoundary],
    pub output_files: &'a [PathBuf],
    pub gaps: &'a [Gap],
    pub system_info: &'a SystemInfoPayload,
    pub brightness_samples: Option<&'a BrightnessSamples>,
    pub masked_fallback_used: bool,
    pub warnings: Option<&'a [MetadataWarning]>,
    pub capture_regions: Option<&'a Value>,
    pub cwd_override: Option<&'a Path>,
}

pub(crate) fn round_decimals(value: f64, decimals: usize) -> f64 {
    format!("{value:.decimals$}")
        .parse::<f64>()
        .unwrap_or(value)
        + 0.0
}

fn json_f64(value: f64, field: &str) -> Result<Value> {
    Number::from_f64(value)
        .map(Value::Number)
        .ok_or_else(|| AllaganEyeError::general(format!("Non-finite float for metadata field '{field}': {value}")))
}

/// Down-sample Pass 1 `(timestamp_s, brightness)` pairs into `BrightnessSamples` (`#569`).
pub fn build_brightness_samples(
    raw_brightness: &[(f64, f64)],
    target_samples: usize,
) -> Option<BrightnessSamples> {
    if raw_brightness.is_empty() {
        return None;
    }
    let mut ordered: BTreeMap<ordered_key::TsKey, (f64, f64)> = BTreeMap::new();
    for &(t, v) in raw_brightness {
        if t.is_finite() {
            ordered.insert(ordered_key::TsKey(t), (t, v));
        }
    }
    if ordered.is_empty() {
        return None;
    }
    let entries: Vec<(f64, f64)> = ordered.into_values().collect();
    let n = entries.len();
    let last_t = entries[n - 1].0;
    let stride = (n / target_samples.max(1)).max(1);
    let selected: Vec<(f64, f64)> = entries.into_iter().step_by(stride).collect();
    if selected.is_empty() {
        return None;
    }
    let interval_s = if selected.len() >= 2 {
        selected[1].0 - selected[0].0
    } else if last_t > 0.0 {
        last_t
    } else {
        1.0
    };
    let values: Vec<f64> = selected
        .into_iter()
        .map(|(_, v)| round_decimals(v, 3))
        .collect();
    Some(BrightnessSamples {
        interval_s: round_decimals(interval_s, 6),
        values,
    })
}

mod ordered_key {
    use std::cmp::Ordering;

    #[derive(Debug, Clone, Copy)]
    pub struct TsKey(pub f64);

    impl PartialEq for TsKey {
        fn eq(&self, other: &Self) -> bool {
            self.0.total_cmp(&other.0) == Ordering::Equal
        }
    }

    impl Eq for TsKey {}

    impl PartialOrd for TsKey {
        fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
            Some(self.cmp(other))
        }
    }

    impl Ord for TsKey {
        fn cmp(&self, other: &Self) -> Ordering {
            let a = if self.0 == 0.0 { 0.0 } else { self.0 };
            let b = if other.0 == 0.0 { 0.0 } else { other.0 };
            a.total_cmp(&b)
        }
    }
}

/// Strictly validate a `BrightnessSamples` JSON object (`#879`).
pub fn sanitize_brightness_samples(value: &Value) -> Option<BrightnessSamples> {
    let map = value.as_object()?;
    if map.len() != 2 {
        return None;
    }
    let interval_s = map.get("interval_s")?.as_f64()?;
    if !interval_s.is_finite() || interval_s <= 0.0 {
        return None;
    }
    let arr = map.get("values")?.as_array()?;
    let mut values = Vec::with_capacity(arr.len());
    for item in arr {
        let v = item.as_f64()?;
        if !v.is_finite() || !(0.0..=255.0).contains(&v) {
            return None;
        }
        values.push(v);
    }
    Some(BrightnessSamples { interval_s, values })
}

/// Return `true` iff `region` matches the strict `CaptureRegion` JSON contract.
pub fn is_valid_capture_region(region: &Value) -> bool {
    let Some(map) = region.as_object() else {
        return false;
    };
    if map.len() != 6 {
        return false;
    }
    for key in ["x", "y", "w", "h", "confidence"] {
        let Some(v) = map.get(key).and_then(Value::as_f64) else {
            return false;
        };
        if !v.is_finite() || !(0.0..=1.0).contains(&v) {
            return false;
        }
    }
    map.get("source")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty())
}

/// Strictly validate a `CaptureRegions` JSON object, returning a cloned value on success.
pub fn sanitize_capture_regions(value: &Value) -> Option<Value> {
    let map = value.as_object()?;
    if map.len() != 3 {
        return None;
    }
    let coarse = map.get("coarse")?;
    if !is_valid_capture_region(coarse) {
        return None;
    }
    let segments = map.get("segments")?.as_array()?;
    for seg in segments {
        let seg_map = seg.as_object()?;
        if seg_map.len() != 2 {
            return None;
        }
        let tr = seg_map.get("time_range")?.as_array()?;
        if tr.len() != 2 {
            return None;
        }
        for t in tr {
            let num = t.as_f64()?;
            if !num.is_finite() || num < 0.0 {
                return None;
            }
        }
        if !is_valid_capture_region(seg_map.get("region")?) {
            return None;
        }
    }
    match map.get("fallback_reason")? {
        Value::Null | Value::String(_) => Some(value.clone()),
        _ => None,
    }
}

/// Build a [`SystemInfoPayload`] using caller-supplied GPU lines (`#591`, `#761`).
pub fn build_system_info_with(
    available_vendors: Vec<String>,
    vendor_used: Option<String>,
    gpu_lines: Vec<String>,
) -> SystemInfoPayload {
    SystemInfoPayload {
        gpu_vendors_available: available_vendors,
        gpu_vendor_used: vendor_used,
        vendor_preference: VENDOR_PREFERENCE.iter().map(|s| (*s).to_string()).collect(),
        gpu: gpu_lines,
    }
}

/// Build a [`SystemInfoPayload`] by probing host GPU model lines.
pub fn build_system_info(
    available_vendors: Vec<String>,
    vendor_used: Option<String>,
) -> SystemInfoPayload {
    build_system_info_with(available_vendors, vendor_used, get_gpu_info_lines())
}

fn normalize_components(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                } else if !path.has_root() {
                    out.push(comp.as_os_str());
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Compute a lexical absolute path anchored at `cwd` without resolving symlinks (`#930`).
pub fn lexical_abspath_with_cwd(path: &Path, cwd: &Path) -> PathBuf {
    if path.is_absolute() {
        normalize_components(path)
    } else {
        normalize_components(&cwd.join(path))
    }
}

/// Compute a lexical absolute path anchored at the current working directory (`#930`).
pub fn lexical_abspath(path: &Path) -> PathBuf {
    match std::env::current_dir() {
        Ok(cwd) => lexical_abspath_with_cwd(path, &cwd),
        Err(_) => normalize_components(path),
    }
}

fn to_posix_str(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn strip_leading_curdir(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    let mut leading = true;
    for comp in path.components() {
        if leading && matches!(comp, Component::CurDir) {
            continue;
        }
        leading = false;
        out.push(comp.as_os_str());
    }
    out
}

/// Compute a POSIX relative path from `base` to `target`, or `None` if roots/prefixes differ.
pub fn relpath_posix(target: &Path, base: &Path) -> Option<String> {
    let t_comps: Vec<Component<'_>> = target.components().collect();
    let b_comps: Vec<Component<'_>> = base.components().collect();

    if t_comps.first() != b_comps.first()
        && (matches!(t_comps.first(), Some(Component::Prefix(_) | Component::RootDir))
            || matches!(b_comps.first(), Some(Component::Prefix(_) | Component::RootDir)))
    {
        return None;
    }

    let mut common = 0;
    while common < t_comps.len() && common < b_comps.len() && t_comps[common] == b_comps[common] {
        common += 1;
    }

    let mut parts: Vec<String> = Vec::new();
    for comp in &b_comps[common..] {
        if !matches!(comp, Component::CurDir) {
            parts.push("..".to_string());
        }
    }
    for comp in &t_comps[common..] {
        if !matches!(comp, Component::CurDir) {
            parts.push(comp.as_os_str().to_string_lossy().replace('\\', "/"));
        }
    }
    if parts.is_empty() {
        Some(".".to_string())
    } else {
        Some(parts.join("/"))
    }
}

/// Serialize `matches[].output_file` relative to `output_dir` using explicit `cwd` (`#934`).
pub fn output_file_field_with_cwd(path: &Path, output_dir: &Path, cwd: &Path) -> String {
    let p_norm = strip_leading_curdir(path);
    let o_norm = strip_leading_curdir(output_dir);
    if let Ok(rel) = p_norm.strip_prefix(&o_norm) {
        return to_posix_str(rel);
    }
    if path.is_absolute() {
        let abs_target = lexical_abspath_with_cwd(path, cwd);
        let abs_base = lexical_abspath_with_cwd(output_dir, cwd);
        return relpath_posix(&abs_target, &abs_base).unwrap_or_else(|| to_posix_str(path));
    }
    to_posix_str(path)
}

/// Serialize `matches[].output_file` relative to `output_dir` using process cwd (`#934`).
pub fn output_file_field(path: &Path, output_dir: &Path) -> String {
    let cwd = std::env::current_dir().unwrap_or_default();
    output_file_field_with_cwd(path, output_dir, &cwd)
}

/// Build the schema v1 `metadata.json` object matching `allaganeye/commands/split_matches.py`.
pub fn build_metadata_payload(input: &MetadataBuildInput<'_>) -> Result<Map<String, Value>> {
    if input.boundaries.len() != input.output_files.len() {
        return Err(AllaganEyeError::general(format!(
            "boundaries count ({}) does not match output_files count ({})",
            input.boundaries.len(),
            input.output_files.len()
        )));
    }
    let cwd_owned = match input.cwd_override {
        Some(c) => c.to_path_buf(),
        None => std::env::current_dir().unwrap_or_default(),
    };
    let source_abs = lexical_abspath_with_cwd(input.video_path, &cwd_owned);

    let mut params = Map::new();
    params.insert(
        "sample_interval".into(),
        json_f64(input.effective_interval, "detection_params.sample_interval")?,
    );
    params.insert(
        "blackout_threshold".into(),
        json_f64(
            input.config.blackout_threshold,
            "detection_params.blackout_threshold",
        )?,
    );
    params.insert(
        "min_match_duration".into(),
        json_f64(
            input.config.min_match_duration,
            "detection_params.min_match_duration",
        )?,
    );
    params.insert(
        "min_blackout_duration".into(),
        json_f64(
            input.config.min_blackout_duration,
            "detection_params.min_blackout_duration",
        )?,
    );
    // Required boolean in schemas/metadata.schema.json until PR 3-8 (spec §7.2).
    params.insert("no_audio".into(), Value::Bool(false));
    params.insert(
        "use_gpu".into(),
        input.config.use_gpu.map_or(Value::Null, Value::Bool),
    );
    params.insert(
        "workers".into(),
        input
            .config
            .workers
            .map_or(Value::Null, |w| Value::Number(Number::from(w))),
    );
    params.insert("vtuber".into(), Value::Bool(input.config.vtuber));
    params.insert("masked".into(), Value::Bool(input.config.masked));
    params.insert(
        "masked_fallback_used".into(),
        Value::Bool(input.masked_fallback_used),
    );

    let mut matches = Vec::with_capacity(input.boundaries.len() + input.post_match_boundaries.len());
    for (i, (b, f)) in input.boundaries.iter().zip(input.output_files.iter()).enumerate() {
        let dur = b.end - b.start;
        let match_type = if b.match_type == "fl_match" {
            "fl_match"
        } else {
            "unknown"
        };
        let mut entry = Map::new();
        entry.insert("index".into(), Value::from(i + 1));
        entry.insert("start_time".into(), json_f64(b.start, "matches[].start_time")?);
        entry.insert("end_time".into(), json_f64(b.end, "matches[].end_time")?);
        entry.insert("start_display".into(), Value::String(format_timestamp(b.start)));
        entry.insert("end_display".into(), Value::String(format_timestamp(b.end)));
        entry.insert("duration".into(), json_f64(dur, "matches[].duration")?);
        entry.insert("duration_display".into(), Value::String(format_duration(dur)));
        entry.insert("type".into(), Value::String(match_type.to_string()));
        entry.insert(
            "output_file".into(),
            Value::String(output_file_field_with_cwd(
                f,
                &input.config.output_dir,
                &cwd_owned,
            )),
        );
        matches.push(Value::Object(entry));
    }
    for (j, b) in input.post_match_boundaries.iter().enumerate() {
        let dur = b.end - b.start;
        let match_type = if b.match_type == "fl_match" {
            "fl_match"
        } else {
            "unknown"
        };
        let mut entry = Map::new();
        entry.insert("index".into(), Value::from(input.boundaries.len() + j + 1));
        entry.insert("start_time".into(), json_f64(b.start, "matches[].start_time")?);
        entry.insert("end_time".into(), json_f64(b.end, "matches[].end_time")?);
        entry.insert("start_display".into(), Value::String(format_timestamp(b.start)));
        entry.insert("end_display".into(), Value::String(format_timestamp(b.end)));
        entry.insert("duration".into(), json_f64(dur, "matches[].duration")?);
        entry.insert("duration_display".into(), Value::String(format_duration(dur)));
        entry.insert("type".into(), Value::String(match_type.to_string()));
        entry.insert("post_match".into(), Value::Bool(true));
        matches.push(Value::Object(entry));
    }

    let mut gaps = Vec::with_capacity(input.gaps.len());
    for g in input.gaps {
        let mut entry = Map::new();
        entry.insert("start_time".into(), json_f64(g.start, "gaps[].start_time")?);
        entry.insert("end_time".into(), json_f64(g.end, "gaps[].end_time")?);
        entry.insert("start_display".into(), Value::String(format_timestamp(g.start)));
        entry.insert("end_display".into(), Value::String(format_timestamp(g.end)));
        entry.insert("duration".into(), json_f64(g.duration, "gaps[].duration")?);
        entry.insert(
            "duration_display".into(),
            Value::String(format_duration(g.duration)),
        );
        gaps.push(Value::Object(entry));
    }

    let warnings_value = match input.warnings {
        Some(w) => serde_json::to_value(w)
            .map_err(|e| AllaganEyeError::general(format!("Cannot serialize warnings: {e}")))?,
        None => serde_json::to_value(build_warnings())
            .map_err(|e| AllaganEyeError::general(format!("Cannot serialize warnings: {e}")))?,
    };
    let sys_info_value = serde_json::to_value(input.system_info)
        .map_err(|e| AllaganEyeError::general(format!("Cannot serialize system_info: {e}")))?;

    let mut payload = Map::new();
    payload.insert("schema_version".into(), Value::String("1".to_string()));
    payload.insert("source".into(), Value::String(source_abs.to_string_lossy().into_owned()));
    payload.insert(
        "source_duration".into(),
        json_f64(input.source_duration, "source_duration")?,
    );
    payload.insert(
        "source_duration_display".into(),
        Value::String(format_timestamp(input.source_duration)),
    );
    payload.insert("source_fps".into(), json_f64(input.source_fps, "source_fps")?);
    payload.insert("detected_at".into(), Value::String(input.detected_at.to_string()));
    payload.insert(
        "detection_started_at".into(),
        Value::String(input.detection_started_at.to_string()),
    );
    payload.insert(
        "detection_completed_at".into(),
        Value::String(input.detection_completed_at.to_string()),
    );
    payload.insert("detection_params".into(), Value::Object(params));
    payload.insert("system_info".into(), sys_info_value);
    payload.insert("matches".into(), Value::Array(matches));
    payload.insert("gaps".into(), Value::Array(gaps));
    payload.insert("warnings".into(), warnings_value);

    if let Some(bs) = input.brightness_samples {
        let bs_val = serde_json::to_value(bs).map_err(|e| {
            AllaganEyeError::general(format!("Cannot serialize brightness_samples: {e}"))
        })?;
        payload.insert("brightness_samples".into(), bs_val);
    }
    if let Some(cr) = input.capture_regions {
        payload.insert("capture_regions".into(), cr.clone());
    }
    Ok(payload)
}
