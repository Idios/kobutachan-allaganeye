//! Detection cache persistence and single-read validation (`#810`, `#821`, `#822`, `#879`, `#895`).

use std::fs;
use std::path::Path;
use std::time::UNIX_EPOCH;

use serde_json::{Map, Number, Value};

pub use crate::config::DETECTION_CACHE_VERSION;
use crate::config::SplitConfig;
use crate::export::paths::{os_path, resolve_for_check};
use crate::pipeline::metadata::sanitize_capture_regions;
use crate::video::capture_region::{CaptureRegion, RegionTimeline};
use crate::video::detector_alg::MatchBoundary;
use crate::video::probe::ProbeResult;

/// Masked-path algorithm version baked into cached boundaries (`#822` Onsal recalibration).
pub const MASKED_ALGO_VERSION: u32 = 3;

/// VTuber-path algorithm version baked into cached boundaries (`#895` P3 R1d).
pub const VTUBER_ALGO_VERSION: u32 = 7;

/// Single-read cache-hit snapshot combining boundaries and provenance (`#879`).
#[derive(Debug, Clone, PartialEq)]
pub struct CacheHit {
    pub boundaries: Vec<MatchBoundary>,
    pub masked_fallback_used: bool,
    pub capture_regions: Option<Value>,
    pub capture_regions_malformed: bool,
    pub raw_params: Option<Map<String, Value>>,
    pub raw_capture_regions: Option<Value>,
}

/// Key metadata matched against a parsed `.detection_cache.json` object.
pub struct CacheKeyContext<'a> {
    pub expected_version: u32,
    pub resolved_source: &'a str,
    pub source_size: u64,
    pub source_mtime: f64,
    pub effective_interval: f64,
}

/// Inputs for [`save_cache`].
pub struct SaveCacheInput<'a> {
    pub cache_path: &'a Path,
    pub video_path: &'a Path,
    pub probe: &'a ProbeResult,
    pub effective_interval: f64,
    pub config: &'a SplitConfig,
    pub boundaries: &'a [MatchBoundary],
    pub masked_fallback_used: bool,
    pub capture_regions: Option<&'a Value>,
}

/// Return Python-compatible truthiness for an optional JSON value.
pub fn json_truthy(val: Option<&Value>) -> bool {
    match val {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|x| x != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(m)) => !m.is_empty(),
    }
}

/// Parse an algorithm version field matching Python `int(params.get(key, 1))`.
///
/// Key absence (`None`) defaults to `Some(1)`; explicit `null` or unparseable values return `None`.
pub fn parse_algo_version(val: Option<&Value>) -> Option<i64> {
    match val {
        None => Some(1),
        Some(Value::Bool(b)) => Some(i64::from(*b)),
        Some(Value::Number(n)) => n
            .as_i64()
            .or_else(|| n.as_f64().filter(|f| f.is_finite()).map(|f| f as i64)),
        Some(Value::String(s)) => s.trim().parse::<i64>().ok(),
        Some(_) => None,
    }
}

/// Extract resolved `masked_fallback_used` flag from parsed cache data (`#879`).
pub fn masked_fallback_from_cache_data(data: &Map<String, Value>) -> bool {
    json_truthy(data.get("masked_fallback_used"))
}

/// Extract sanitized `capture_regions` or synthesize `FULL_FRAME` for legacy OBS caches.
///
/// Returns `(regions, malformed)`. Present-but-invalid `capture_regions` returns `(None, true)`
/// without falling through to `FULL_FRAME` synthesis.
pub fn capture_regions_from_cache_data(data: &Map<String, Value>) -> (Option<Value>, bool) {
    if let Some(cached) = data.get("capture_regions").filter(|v| !v.is_null()) {
        return match sanitize_capture_regions(cached) {
            Some(clean) => (Some(clean), false),
            None => (None, true),
        };
    }
    let params = data.get("params").and_then(Value::as_object);
    if !json_truthy(params.and_then(|p| p.get("vtuber"))) && !masked_fallback_from_cache_data(data) {
        let synthesized = serde_json::to_value(RegionTimeline {
            coarse: CaptureRegion::full_frame(),
            segments: Vec::new(),
            fallback_reason: None,
        })
        .ok();
        return (synthesized, false);
    }
    (None, false)
}

fn parse_boundaries(raw: &Value) -> Option<Vec<MatchBoundary>> {
    let items = raw.as_array()?;
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let obj = item.as_object()?;
        let start = obj.get("start")?.as_f64().filter(|f| f.is_finite())?;
        let end = obj.get("end")?.as_f64().filter(|f| f.is_finite())?;
        let match_type = match obj.get("type") {
            Some(Value::String(s)) => s.clone(),
            None => "unknown".to_string(),
            Some(_) => return None,
        };
        let post_match = match obj.get("post_match") {
            Some(Value::Bool(b)) => Some(*b),
            None | Some(Value::Null) => None,
            Some(_) => return None,
        };
        out.push(MatchBoundary {
            start,
            end,
            match_type,
            post_match,
        });
    }
    Some(out)
}

fn matches_f64_param(val: Option<&Value>, expected: f64) -> bool {
    val.and_then(Value::as_f64).is_some_and(|v| v == expected)
}

/// Compare UNIX epoch `source_mtime` allowing <= 1 us for JSON float parse rounding
/// (without `serde_json/float_roundtrip`, 1 ULP at `1.8e9` is `~2.4e-7` s).
fn matches_mtime(val: Option<&Value>, expected: f64) -> bool {
    val.and_then(Value::as_f64)
        .is_some_and(|v| v.is_finite() && (v - expected).abs() <= 1e-6)
}

/// Validate a parsed `.detection_cache.json` object against `ctx` and `config`.
pub fn validate_cache_data(
    data: &Map<String, Value>,
    ctx: &CacheKeyContext<'_>,
    config: &SplitConfig,
) -> Option<CacheHit> {
    if data.get("cache_version").and_then(Value::as_u64) != Some(u64::from(ctx.expected_version)) {
        return None;
    }
    if data.get("source").and_then(Value::as_str) != Some(ctx.resolved_source) {
        return None;
    }
    if data.get("source_size").and_then(Value::as_u64) != Some(ctx.source_size) {
        return None;
    }
    if !matches_mtime(data.get("source_mtime"), ctx.source_mtime) {
        return None;
    }
    let params = data.get("params").and_then(Value::as_object)?;
    if !matches_f64_param(params.get("sample_interval"), ctx.effective_interval)
        || !matches_f64_param(params.get("blackout_threshold"), config.blackout_threshold)
        || !matches_f64_param(params.get("min_match_duration"), config.min_match_duration)
        || !matches_f64_param(
            params.get("min_blackout_duration"),
            config.min_blackout_duration,
        )
        || json_truthy(params.get("vtuber")) != config.vtuber
        || json_truthy(params.get("masked")) != config.masked
        || json_truthy(params.get("keep_trailing")) != config.keep_trailing
    {
        return None;
    }

    let fallback_used = masked_fallback_from_cache_data(data);
    let masked_affected = fallback_used || json_truthy(params.get("masked")) || config.masked;
    if masked_affected
        && parse_algo_version(params.get("masked_algo")) != Some(i64::from(MASKED_ALGO_VERSION))
    {
        return None;
    }
    let vtuber_affected = json_truthy(params.get("vtuber")) || config.vtuber;
    if vtuber_affected
        && parse_algo_version(params.get("vtuber_algo")) != Some(i64::from(VTUBER_ALGO_VERSION))
    {
        return None;
    }

    let boundaries = parse_boundaries(data.get("boundaries")?)?;
    let (capture_regions, capture_regions_malformed) = capture_regions_from_cache_data(data);
    Some(CacheHit {
        boundaries,
        masked_fallback_used: fallback_used,
        capture_regions,
        capture_regions_malformed,
        raw_params: Some(params.clone()),
        raw_capture_regions: data.get("capture_regions").cloned(),
    })
}

fn stat_size_and_mtime(path: &Path) -> Option<(u64, f64)> {
    let meta = fs::metadata(os_path(path)).ok()?;
    let mtime = meta
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_secs_f64();
    Some((meta.len(), mtime))
}

/// Save detection results to `.detection_cache.json` (best-effort; ignores stat/I/O errors).
pub fn save_cache(input: &SaveCacheInput<'_>) {
    let resolved = resolve_for_check(input.video_path);
    let Some((source_size, source_mtime)) = stat_size_and_mtime(&resolved) else {
        return;
    };
    let Some(mtime_num) = Number::from_f64(source_mtime) else {
        return;
    };
    let Ok(boundaries_val) = serde_json::to_value(input.boundaries) else {
        return;
    };
    let mut probe_map = Map::new();
    if let Some(n) = Number::from_f64(input.probe.duration) {
        probe_map.insert("duration".into(), Value::Number(n));
    }
    probe_map.insert("width".into(), Value::from(input.probe.width));
    probe_map.insert("height".into(), Value::from(input.probe.height));
    if let Some(n) = Number::from_f64(input.probe.fps) {
        probe_map.insert("fps".into(), Value::Number(n));
    }
    probe_map.insert("codec".into(), Value::String(input.probe.codec.clone()));

    let mut params = Map::new();
    if let Some(n) = Number::from_f64(input.effective_interval) {
        params.insert("sample_interval".into(), Value::Number(n));
    }
    if let Some(n) = Number::from_f64(input.config.blackout_threshold) {
        params.insert("blackout_threshold".into(), Value::Number(n));
    }
    if let Some(n) = Number::from_f64(input.config.min_match_duration) {
        params.insert("min_match_duration".into(), Value::Number(n));
    }
    if let Some(n) = Number::from_f64(input.config.min_blackout_duration) {
        params.insert("min_blackout_duration".into(), Value::Number(n));
    }
    params.insert("no_audio".into(), Value::Bool(false));
    params.insert("vtuber".into(), Value::Bool(input.config.vtuber));
    params.insert("masked".into(), Value::Bool(input.config.masked));
    params.insert("keep_trailing".into(), Value::Bool(input.config.keep_trailing));
    params.insert("masked_algo".into(), Value::from(MASKED_ALGO_VERSION));
    params.insert("vtuber_algo".into(), Value::from(VTUBER_ALGO_VERSION));

    let mut root = Map::new();
    root.insert("cache_version".into(), Value::from(DETECTION_CACHE_VERSION));
    root.insert(
        "source".into(),
        Value::String(resolved.to_string_lossy().into_owned()),
    );
    root.insert("source_size".into(), Value::from(source_size));
    root.insert("source_mtime".into(), Value::Number(mtime_num));
    root.insert("probe".into(), Value::Object(probe_map));
    root.insert("params".into(), Value::Object(params));
    root.insert(
        "masked_fallback_used".into(),
        Value::Bool(input.masked_fallback_used),
    );
    root.insert("boundaries".into(), boundaries_val);
    if let Some(cr) = input.capture_regions {
        root.insert("capture_regions".into(), cr.clone());
    }

    if let Some(parent) = input.cache_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        if fs::create_dir_all(os_path(parent)).is_err() {
            return;
        }
    }
    if let Ok(text) = serde_json::to_string_pretty(&Value::Object(root)) {
        let _ = fs::write(os_path(input.cache_path), text.as_bytes());
    }
}

/// Load and validate `.detection_cache.json` from a single file read (`#879`).
pub fn load_cache_hit(
    cache_path: &Path,
    video_path: &Path,
    effective_interval: f64,
    config: &SplitConfig,
) -> Option<CacheHit> {
    if !cache_path.is_file() {
        return None;
    }
    let raw = fs::read_to_string(os_path(cache_path)).ok()?;
    let Value::Object(data) = serde_json::from_str(&raw).ok()? else {
        return None;
    };
    let resolved = resolve_for_check(video_path);
    let (source_size, source_mtime) = stat_size_and_mtime(&resolved)?;
    let resolved_str = resolved.to_string_lossy();
    let ctx = CacheKeyContext {
        expected_version: DETECTION_CACHE_VERSION,
        resolved_source: resolved_str.as_ref(),
        source_size,
        source_mtime,
        effective_interval,
    };
    validate_cache_data(&data, &ctx, config)
}
