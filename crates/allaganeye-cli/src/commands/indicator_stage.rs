//! Shared KO / ASSIST detection stage (#1141).
//!
//! Port of `allaganeye/detection/indicator_stage.py`.
//! Used by both `allaganeye indicators` (standalone) and `allaganeye detect` / `split` (`--indicators`).

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use allaganeye_core::detection::metadata_writer::read_metadata;
use allaganeye_core::error::{AllaganEyeError, ErrorKind, Result};
use allaganeye_core::highlights::scoring::DEFAULT_WINDOW_SECONDS;
use allaganeye_core::highlights::selection::{highlight_payloads, sanitize_highlights};
use allaganeye_core::video::frames::{iter_gray_frames, resolve_hwaccel, GrayFrame, HwaccelSpec};
use allaganeye_core::video::indicator_scan::{
    resolve_scan_workers, scan_detections, Detection,
};
use allaganeye_core::video::indicators::layout::{
    band_crop_rect, event_to_payload, group_detections, layout_from_bar_region,
    layout_from_payload, layout_to_payload, validate_layout_for_frame, IndicatorLayout,
};
use allaganeye_core::video::indicators::matcher::{
    bundled_prepared_templates, calibrate_layout, detect_indicator_patch_prepared, DEFAULT_SCALES,
    MIN_CONFIDENCE, MIN_SUPPORT, SCAN_SCALE_FACTORS,
};
use serde_json::{json, Map, Value};

/// Default scan interval in seconds (note 4-9: <= 0.1s catches consecutive KO updates).
pub const DEFAULT_INTERVAL: f64 = 0.1;
/// Minimum allowed scan interval (20 Hz ceiling).
pub const MIN_INTERVAL: f64 = 0.05;
/// Number of in-match frames sampled for auto-calibration.
pub const CALIBRATION_SAMPLES: usize = 6;
/// Video-time interval between structured progress notices.
pub const PROGRESS_STEP_SECONDS: f64 = 30.0;
/// Warning code recorded in `warnings[]` when integrated indicator detection fails.
pub const INDICATORS_FAILED_CODE: &str = "indicators_failed";

pub const INDICATOR_STATUS_DETECTED: &str = "detected";
pub const INDICATOR_STATUS_SKIPPED: &str = "skipped";
pub const INDICATOR_STATUS_FAILED: &str = "failed";

/// CLI default for `detect` / `split` `--indicators` (`#1141`).
pub const CLI_DEFAULT_INDICATORS: bool = true;

const INDICATOR_LAYOUT_KEYS: [&str; 6] = [
    "anchor_x",
    "anchor_y",
    "scale",
    "support",
    "confidence",
    "source",
];

/// Structured stage progress emitted by [`detect_indicator_events`].
#[derive(Debug, Clone, PartialEq)]
pub enum StageNotice {
    Calibrating,
    Layout {
        layout: Value,
    },
    Progress {
        processed_s: f64,
        total_s: f64,
        eta_s: Option<f64>,
    },
}

/// Output of one indicator detection pass (metadata-ready JSON payloads).
#[derive(Debug, Clone, PartialEq)]
pub struct IndicatorRun {
    pub layout: Value,
    pub events: Vec<Value>,
    pub recalibrated: bool,
    pub interval: f64,
}

/// Parameters controlling [`detect_indicator_events`].
#[derive(Debug, Clone)]
pub struct DetectStageOptions {
    pub frame_size: (usize, usize),
    pub duration: f64,
    pub codec: Option<String>,
    pub interval: f64,
    pub gpu: bool,
    pub region: Option<(f64, f64, f64, f64)>,
    pub recalibrate: bool,
    pub progress_step: f64,
}

impl DetectStageOptions {
    pub fn new(frame_size: (usize, usize), duration: f64) -> Self {
        Self {
            frame_size,
            duration,
            codec: None,
            interval: DEFAULT_INTERVAL,
            gpu: false,
            region: None,
            recalibrate: false,
            progress_step: PROGRESS_STEP_SECONDS,
        }
    }
}

fn round_decimals(v: f64, factor: f64) -> f64 {
    (v * factor).round_ties_even() / factor
}

/// Compute rounded ETA in seconds from elapsed wall time and scanned video time.
pub fn compute_eta(elapsed_s: f64, scanned_s: f64, duration: f64) -> Option<f64> {
    if scanned_s > 0.0 && duration > scanned_s {
        let v = elapsed_s * (duration - scanned_s) / scanned_s;
        v.is_finite().then_some(round_decimals(v, 10.0))
    } else {
        None
    }
}

fn inset(start: f64, end: f64, timestamp: f64, margin: f64) -> f64 {
    let effective = margin.min((end - start) / 4.0);
    let clamped = timestamp.max(start + effective).min(end - effective);
    round_decimals(clamped, 1000.0)
}

/// Pick frame timestamps for calibration, preferring in-match moments.
pub fn calibration_timestamps(matches: &[Value], duration: f64, samples: usize) -> Vec<f64> {
    if samples == 0 {
        return Vec::new();
    }
    let spans: Vec<(f64, f64)> = matches
        .iter()
        .filter_map(|m| {
            let obj = m.as_object()?;
            let s = finite_number(obj.get("start_time"))?;
            let e = finite_number(obj.get("end_time"))?;
            (e > s).then_some((s, e))
        })
        .collect();

    if spans.is_empty() {
        if duration <= 0.0 || !duration.is_finite() {
            return Vec::new();
        }
        let step = duration / ((samples + 1) as f64);
        return (0..samples)
            .map(|i| inset(0.0, duration, step * ((i + 1) as f64), 0.5))
            .collect();
    }

    if spans.len() >= samples {
        let stride = if samples > 1 {
            (spans.len() - 1) as f64 / (samples - 1) as f64
        } else {
            0.0
        };
        return (0..samples)
            .map(|i| {
                let idx = ((i as f64) * stride).round_ties_even() as usize;
                let (s, e) = spans[idx.min(spans.len() - 1)];
                inset(s, e, (s + e) * 0.5, 0.5)
            })
            .collect();
    }

    let total: f64 = spans.iter().map(|(s, e)| e - s).sum();
    let mut unique: Vec<f64> = Vec::with_capacity(samples);
    for i in 0..samples {
        let target = total * ((i as f64) + 0.5) / (samples as f64);
        let mut offset = 0.0;
        for &(s, e) in &spans {
            let len = e - s;
            if offset + len >= target {
                unique.push(inset(s, e, s + (target - offset), 0.5));
                break;
            }
            offset += len;
        }
    }
    unique.sort_by(f64::total_cmp);
    unique.dedup();
    unique
}

/// Resolve layout by sampling frames inside detected matches using a custom frame fetcher.
pub fn resolve_indicator_layout_with<F>(
    payload: &Map<String, Value>,
    frame_size: (usize, usize),
    duration: f64,
    mut fetch_frame: F,
) -> Result<IndicatorLayout>
where
    F: FnMut(f64) -> Result<Option<GrayFrame>>,
{
    let matches_slice = payload
        .get("matches")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let timestamps = calibration_timestamps(matches_slice, duration, CALIBRATION_SAMPLES);
    let mut frames: Vec<GrayFrame> = Vec::new();
    for ts in timestamps {
        if let Some(frame) = fetch_frame(ts)? {
            frames.push(frame);
        }
    }
    let refs: Vec<Option<&GrayFrame>> = frames.iter().map(Some).collect();
    let layout = calibrate_layout(&refs, None, &DEFAULT_SCALES, MIN_SUPPORT, MIN_CONFIDENCE)
        .ok_or_else(|| {
            AllaganEyeError::detection(format!(
                "インジケータの探索領域を解決できませんでした ({} フレームの合意が取れず)。戦意値ゲージが映っていない録画か、HUD レイアウトが想定外の可能性があります。",
                frames.len()
            ))
        })?;
    validate_layout_for_frame(&layout, frame_size.0, frame_size.1).map_err(|exc| {
        if exc.kind() == ErrorKind::InputFile {
            AllaganEyeError::detection(format!("探索領域を解決できませんでした: {}", exc.message()))
        } else {
            exc
        }
    })?;
    Ok(layout)
}

/// Production layout calibration probing frames via FFmpeg.
pub fn resolve_indicator_layout(
    source: &Path,
    payload: &Map<String, Value>,
    frame_size: (usize, usize),
    duration: f64,
) -> Result<IndicatorLayout> {
    resolve_indicator_layout_with(payload, frame_size, duration, |ts| {
        let mut stream =
            iter_gray_frames(source, 1.0, Some(frame_size), ts, Some(0.2), None, None)?;
        match stream.next() {
            Some(Ok((_, frame))) => Ok(Some(frame)),
            Some(Err(e)) => Err(e),
            None => Ok(None),
        }
    })
}

fn match_index_at(matches: &[Value], timestamp: f64) -> Option<i64> {
    for m in matches {
        let Some(obj) = m.as_object() else {
            continue;
        };
        let Some(s) = finite_number(obj.get("start_time")) else {
            continue;
        };
        let Some(e) = finite_number(obj.get("end_time")) else {
            continue;
        };
        if s <= timestamp && timestamp <= e {
            if let Some(idx) = integral_number(obj.get("index")) {
                return Some(idx);
            }
        }
    }
    None
}

/// Run calibration -> scan -> grouped events using injectable calibrator, hwaccel resolver, and scanner.
#[allow(clippy::too_many_arguments)]
pub fn detect_indicator_events_with<C, H, S>(
    payload: &Map<String, Value>,
    opts: &DetectStageOptions,
    notice: &mut (dyn FnMut(StageNotice) + Send),
    progress: &mut dyn FnMut(&str),
    calibrate_fn: C,
    hwaccel_fn: H,
    mut scan_fn: S,
) -> Result<IndicatorRun>
where
    C: FnOnce() -> Result<IndicatorLayout>,
    H: FnOnce(Option<&str>) -> Option<HwaccelSpec>,
    S: FnMut(
        &IndicatorLayout,
        (i32, i32, i32, i32),
        Option<&HwaccelSpec>,
        &(dyn Fn(f64) + Sync),
    ) -> Result<Vec<Detection>>,
{
    let matches_slice = payload
        .get("matches")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);

    let mut was_recalibrated = false;
    let layout = if let Some((x, y, w, h)) = opts.region {
        let lay = layout_from_bar_region(x, y, w, h).map_err(|e| {
            AllaganEyeError::config_validation(format!("--region: {}", e.message()))
        })?;
        validate_layout_for_frame(&lay, opts.frame_size.0, opts.frame_size.1)?;
        progress("using --region (auto calibration skipped)");
        lay
    } else if !opts.recalibrate
        && payload
            .get("indicator_layout")
            .is_some_and(Value::is_object)
    {
        let cached = payload.get("indicator_layout").expect("checked is_object");
        let lay = layout_from_payload(cached, opts.frame_size.0, opts.frame_size.1)?;
        validate_layout_for_frame(&lay, opts.frame_size.0, opts.frame_size.1)?;
        progress("reused indicator_layout from metadata.json");
        lay
    } else {
        notice(StageNotice::Calibrating);
        progress("resolving indicator layout ...");
        was_recalibrated = true;
        calibrate_fn()?
    };

    let layout_payload = layout_to_payload(&layout, opts.frame_size.0, opts.frame_size.1)?;
    notice(StageNotice::Layout {
        layout: layout_payload.clone(),
    });

    let (bx, by, bw, bh) = band_crop_rect(&layout, opts.frame_size.0, opts.frame_size.1)?;
    let crop = (bx as i32, by as i32, bw as i32, bh as i32);

    let hwaccel = if opts.gpu {
        hwaccel_fn(opts.codec.as_deref())
    } else {
        None
    };
    if opts.gpu && hwaccel.is_none() {
        progress("GPU decode unavailable (no supported GPU / codec); using CPU");
    } else if let Some(ref hw) = hwaccel {
        progress(&format!("GPU decode enabled (vendor={})", hw.vendor));
    }

    let started_at = Instant::now();
    let duration = opts.duration;
    let notice_mu = std::sync::Mutex::new(notice);
    let on_progress = |scanned_s: f64| {
        let elapsed = started_at.elapsed().as_secs_f64();
        let eta = compute_eta(elapsed, scanned_s, duration);
        let mut guard = notice_mu.lock().unwrap_or_else(|e| e.into_inner());
        (**guard)(StageNotice::Progress {
            processed_s: round_decimals(scanned_s.min(duration), 10.0),
            total_s: round_decimals(duration, 10.0),
            eta_s: eta,
        });
    };

    let detections = match scan_fn(&layout, crop, hwaccel.as_ref(), &on_progress) {
        Ok(d) => d,
        Err(exc) if exc.kind() == ErrorKind::VideoProcessing && hwaccel.is_some() => {
            progress(&format!(
                "GPU decode failed ({}); falling back to CPU ...",
                exc.message()
            ));
            scan_fn(&layout, crop, None, &on_progress)?
        }
        Err(exc) => return Err(exc),
    };

    let grouped = group_detections(detections, opts.interval * 1.2, 2);
    let mut event_payloads = Vec::with_capacity(grouped.len());
    for ev in &grouped {
        let midx = match_index_at(matches_slice, ev.start);
        event_payloads.push(event_to_payload(ev, midx)?);
    }

    Ok(IndicatorRun {
        layout: layout_payload,
        events: event_payloads,
        recalibrated: was_recalibrated,
        interval: opts.interval,
    })
}

/// Production indicator detection using FFmpeg frame streaming and parallel chunk workers.
pub fn detect_indicator_events(
    source: &Path,
    payload: &Map<String, Value>,
    opts: &DetectStageOptions,
    notice: &mut (dyn FnMut(StageNotice) + Send),
    progress: &mut dyn FnMut(&str),
    stop: Option<&AtomicBool>,
) -> Result<IndicatorRun> {
    let prepared = bundled_prepared_templates();
    let workers = resolve_scan_workers();
    detect_indicator_events_with(
        payload,
        opts,
        notice,
        progress,
        || resolve_indicator_layout(source, payload, opts.frame_size, opts.duration),
        resolve_hwaccel,
        |layout, crop, hwaccel, on_progress| {
            scan_detections(
                source,
                opts.interval,
                opts.duration,
                None,
                Some(crop),
                workers,
                |frame| {
                    let hit = detect_indicator_patch_prepared(
                        frame,
                        layout,
                        prepared,
                        &SCAN_SCALE_FACTORS,
                    );
                    Ok(match hit {
                        Some(h) => (Some(h.kind), h.score),
                        None => (None, 0.0),
                    })
                },
                Some(on_progress),
                opts.progress_step,
                stop,
                hwaccel,
            )
        },
    )
}

fn finite_number(v: Option<&Value>) -> Option<f64> {
    let val = v?;
    if val.is_boolean() {
        return None;
    }
    let f = val.as_f64()?;
    f.is_finite().then_some(f)
}

fn integral_number(v: Option<&Value>) -> Option<i64> {
    let val = v?;
    if val.is_boolean() {
        return None;
    }
    if let Some(i) = val.as_i64() {
        return Some(i);
    }
    if let Some(u) = val.as_u64() {
        return i64::try_from(u).ok();
    }
    let f = val.as_f64()?;
    // `i64::MAX as f64` rounds up to 2^63, so strict `>=` rejects values outside `i64`.
    if !f.is_finite() || f.fract() != 0.0 || f < (i64::MIN as f64) || f >= (i64::MAX as f64) {
        return None;
    }
    Some(f as i64)
}

fn is_valid_json_depth(value: &Value, depth: usize) -> bool {
    if depth > 32 {
        return false;
    }
    match value {
        Value::Array(arr) => arr.iter().all(|v| is_valid_json_depth(v, depth + 1)),
        Value::Object(map) => map.values().all(|v| is_valid_json_depth(v, depth + 1)),
        _ => true,
    }
}

/// Preserve sanitizer for `indicator_layout` matching `$defs/IndicatorLayout` (`#1141`).
pub fn sanitize_indicator_layout(value: Option<&Value>) -> Option<Value> {
    let obj = value?.as_object()?;
    let expected: BTreeSet<&str> = INDICATOR_LAYOUT_KEYS.into_iter().collect();
    let actual: BTreeSet<&str> = obj.keys().map(String::as_str).collect();
    if actual != expected {
        return None;
    }
    if !is_valid_json_depth(value?, 0) {
        return None;
    }
    for key in ["anchor_x", "anchor_y", "confidence"] {
        let num = finite_number(obj.get(key))?;
        if !(0.0..=1.0).contains(&num) {
            return None;
        }
    }
    let scale = finite_number(obj.get("scale"))?;
    if scale <= 0.0 {
        return None;
    }
    let support = integral_number(obj.get("support"))?;
    if support < 1 {
        return None;
    }
    let source = obj.get("source").and_then(Value::as_str)?;
    if source.is_empty() {
        return None;
    }
    let mut sanitized = obj.clone();
    sanitized.insert("support".into(), json!(support));
    Some(Value::Object(sanitized))
}

/// Preserve sanitizer for `indicator_status` matching schema enum (`#1141`).
pub fn sanitize_indicator_status(value: Option<&Value>) -> Option<&'static str> {
    match value.and_then(Value::as_str) {
        Some(INDICATOR_STATUS_DETECTED) => Some(INDICATOR_STATUS_DETECTED),
        Some(INDICATOR_STATUS_SKIPPED) => Some(INDICATOR_STATUS_SKIPPED),
        Some(INDICATOR_STATUS_FAILED) => Some(INDICATOR_STATUS_FAILED),
        _ => None,
    }
}

/// Preserve sanitizer for `events[]` matching `$defs/HighlightEvent` (`#1141`).
pub fn sanitize_highlight_events(value: Option<&Value>) -> Option<Vec<Value>> {
    let arr = value?.as_array()?;
    let mut kept = Vec::new();
    for entry in arr {
        let Some(obj) = entry.as_object() else {
            continue;
        };
        let Some(signal_id) = obj.get("signal_id").and_then(Value::as_str) else {
            continue;
        };
        if signal_id.is_empty() {
            continue;
        }
        let Some(timestamp) = finite_number(obj.get("timestamp")) else {
            continue;
        };
        let Some(end) = finite_number(obj.get("end")) else {
            continue;
        };
        let Some(score) = finite_number(obj.get("score")) else {
            continue;
        };
        if timestamp < 0.0 || end < 0.0 || !(0.0..=1.0).contains(&score) {
            continue;
        }
        if !obj.get("evidence").is_some_and(Value::is_object) {
            continue;
        }
        let Some(raw_midx) = obj.get("match_index") else {
            continue;
        };
        let normalized_midx = if raw_midx.is_null() {
            Value::Null
        } else {
            let Some(n) = integral_number(Some(raw_midx)) else {
                continue;
            };
            if n < 1 {
                continue;
            }
            json!(n)
        };
        let mut bounds_ok = true;
        for key in ["clip_start", "clip_end"] {
            if let Some(bound_val) = obj.get(key) {
                let Some(b) = finite_number(Some(bound_val)) else {
                    bounds_ok = false;
                    break;
                };
                if b < 0.0 {
                    bounds_ok = false;
                    break;
                }
            }
        }
        if !bounds_ok || !is_valid_json_depth(entry, 0) {
            continue;
        }
        let mut clean = obj.clone();
        clean.insert("match_index".into(), normalized_midx);
        kept.push(Value::Object(clean));
    }
    if kept.is_empty() {
        None
    } else {
        Some(kept)
    }
}

fn lexical_abspath(path: &Path) -> PathBuf {
    let base = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(path)
    };
    let mut out = PathBuf::new();
    for comp in base.components() {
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

/// Reuse previous `indicator_layout` + `events[]` from an existing `metadata.json` on cache hit (`#1141`).
///
/// Follows the events-first policy: valid `layout` + `events` promotes `indicator_status` to `"detected"`.
pub fn reuse_indicators(
    payload: &mut Map<String, Value>,
    video: &Path,
    metadata_path: &Path,
) -> Option<usize> {
    if !metadata_path.is_file() {
        return None;
    }
    let previous = read_metadata(metadata_path).ok()?;
    let prev_source = previous.get("source").and_then(Value::as_str)?;
    if prev_source.is_empty() {
        return None;
    }
    if lexical_abspath(Path::new(prev_source)) != lexical_abspath(video) {
        return None;
    }
    let layout = sanitize_indicator_layout(previous.get("indicator_layout"))?;
    let raw_events = previous.get("events");
    let events = sanitize_highlight_events(raw_events)?;

    let raw_len = raw_events.and_then(Value::as_array).map(Vec::len);
    let mut highlights = if raw_len != Some(events.len()) {
        Vec::new()
    } else {
        previous
            .get("highlights")
            .map(|h| sanitize_highlights(h, Some(&events)))
            .unwrap_or_default()
    };
    if highlights.is_empty() {
        highlights = highlight_payloads(&events, DEFAULT_WINDOW_SECONDS).unwrap_or_default();
    }

    let count = events.len();
    payload.insert("indicator_layout".into(), layout);
    payload.insert("events".into(), Value::Array(events));
    payload.insert("highlights".into(), Value::Array(highlights));
    payload.insert("indicator_status".into(), json!(INDICATOR_STATUS_DETECTED));
    Some(count)
}

/// Attach indicator results in-place into `payload`, recording `indicators_failed` on error without losing boundaries.
pub fn attach_indicators_with<F>(
    payload: &mut Map<String, Value>,
    run_fn: F,
) -> Option<Value>
where
    F: FnOnce(&Map<String, Value>) -> Result<IndicatorRun>,
{
    match run_fn(payload) {
        Ok(run) => {
            let highlights =
                highlight_payloads(&run.events, DEFAULT_WINDOW_SECONDS).unwrap_or_default();
            payload.insert("indicator_layout".into(), run.layout);
            payload.insert("events".into(), Value::Array(run.events));
            payload.insert("highlights".into(), Value::Array(highlights));
            payload.insert("indicator_status".into(), json!(INDICATOR_STATUS_DETECTED));
            None
        }
        Err(exc) => {
            let warning = json!({
                "code": INDICATORS_FAILED_CODE,
                "severity": "warn",
                "context": {"error": exc.message()},
            });
            match payload.get_mut("warnings") {
                Some(Value::Array(arr)) => arr.push(warning.clone()),
                _ => {
                    payload.insert("warnings".into(), Value::Array(vec![warning.clone()]));
                }
            }
            payload.insert("indicator_status".into(), json!(INDICATOR_STATUS_FAILED));
            Some(warning)
        }
    }
}

/// Production `attach_indicators` wired to [`detect_indicator_events`].
pub fn attach_indicators(
    payload: &mut Map<String, Value>,
    source: &Path,
    opts: &DetectStageOptions,
    notice: &mut (dyn FnMut(StageNotice) + Send),
    progress: &mut dyn FnMut(&str),
    stop: Option<&AtomicBool>,
) -> Option<Value> {
    attach_indicators_with(payload, |p| {
        detect_indicator_events(source, p, opts, notice, progress, stop)
    })
}

#[cfg(test)]
mod tests {
    use super::integral_number;
    use serde_json::json;

    #[test]
    fn integral_number_handles_exact_i64_float_bounds() {
        let min_f64 = json!(i64::MIN as f64);
        assert_eq!(integral_number(Some(&min_f64)), Some(i64::MIN));
        let below_min = json!(-1e20_f64);
        assert_eq!(integral_number(Some(&below_min)), None);
        let at_2p63 = json!(9_223_372_036_854_775_808.0_f64);
        assert_eq!(integral_number(Some(&at_2p63)), None);
        let frac = json!(1.5_f64);
        assert_eq!(integral_number(Some(&frac)), None);
    }
}
