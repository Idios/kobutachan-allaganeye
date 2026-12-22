//! Indicator geometry, bar-region inversion, metadata payload validation,
//! L4 event serialization, and temporal detection grouping
//! (port of pure layout/event helpers in `allaganeye/video/indicators.py`).

use serde_json::{json, Value};

use crate::error::{AllaganEyeError, Result};
use crate::pipeline::metadata::round_decimals;

/// Reference 1080p anchor (left cap of battle-high gauge bar) top-left pixel coordinates.
pub const ANCHOR_X: f64 = 618.0;
pub const ANCHOR_Y: f64 = 614.0;

/// Reference 1080p gauge bar body `(x0, y0, x1, y1)` (`width = 153`, `height = 13`).
pub const REF_BAR: (f64, f64, f64, f64) = (626.0, 618.0, 779.0, 631.0);

/// Text-band relative geometry in units of gauge bar width `w`.
pub const BAND_LEFT_RATIO: f64 = 0.5;
pub const BAND_RIGHT_RATIO: f64 = 0.15;
pub const BAND_TOP_RATIO: f64 = 0.05;
pub const BAND_BOTTOM_RATIO: f64 = 0.30;

/// Minimum allowed rounded text-band dimension (px).
pub const MIN_BAND_PX: usize = 16;

/// Bounds for user-supplied gauge bar regions.
pub const REGION_MIN_WIDTH_PX: f64 = 20.0;
pub const REGION_MIN_HEIGHT_PX: f64 = 2.0;
pub const REGION_ASPECT_TOLERANCE: f64 = 4.0;

/// Default grouping parameters matching `allaganeye/video/indicators.py::group_detections`.
pub const DEFAULT_MAX_GAP: f64 = 0.25;
pub const DEFAULT_MIN_SAMPLES: usize = 2;

/// Continuous pixel-space rectangle (`x0..x1`, `y0..y1`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
}

impl Rect {
    pub fn new(x0: f64, y0: f64, x1: f64, y1: f64) -> Self {
        Self { x0, y0, x1, y1 }
    }

    pub fn width(&self) -> f64 {
        self.x1 - self.x0
    }

    pub fn height(&self) -> f64 {
        self.y1 - self.y0
    }
}

/// Per-video resolved indicator geometry (anchor position + scale relative to 1080p reference).
#[derive(Debug, Clone, PartialEq)]
pub struct IndicatorLayout {
    pub scale: f64,
    pub x: f64,
    pub y: f64,
    pub support: usize,
    pub confidence: f64,
    pub source: String,
}

impl IndicatorLayout {
    pub fn new(scale: f64, x: f64, y: f64) -> Self {
        Self {
            scale,
            x,
            y,
            support: 1,
            confidence: 0.0,
            source: "anchor".to_string(),
        }
    }

    /// Compute indicator text search band relative to the gauge bar width `w`.
    pub fn text_band(&self) -> Rect {
        let bar_x0 = self.x + (REF_BAR.0 - ANCHOR_X) * self.scale;
        let bar_x1 = self.x + (REF_BAR.2 - ANCHOR_X) * self.scale;
        let bar_y1 = self.y + (REF_BAR.3 - ANCHOR_Y) * self.scale;
        let w = bar_x1 - bar_x0;
        Rect {
            x0: bar_x0 - BAND_LEFT_RATIO * w,
            y0: bar_y1 - BAND_TOP_RATIO * w,
            x1: bar_x1 + BAND_RIGHT_RATIO * w,
            y1: bar_y1 + BAND_BOTTOM_RATIO * w,
        }
    }
}

/// Single-frame indicator detection.
#[derive(Debug, Clone, PartialEq)]
pub struct IndicatorHit {
    pub kind: String,
    pub score: f64,
    pub band: Rect,
}

/// Grouped consecutive detection span.
#[derive(Debug, Clone, PartialEq)]
pub struct IndicatorEvent {
    pub kind: String,
    pub start: f64,
    pub end: f64,
    pub score: f64,
    pub samples: usize,
}

/// Best match for one text template across scale factors.
#[derive(Debug, Clone, PartialEq)]
pub struct TextMatch {
    pub kind: String,
    pub score: f64,
    pub scale_factor: f64,
    pub bright_fraction: f64,
}

/// Map internal indicator kind (`"ko"` / `"assist"`) to L4 `signal_id`.
pub fn kind_to_signal_id(kind: &str) -> Option<&'static str> {
    match kind {
        "ko" => Some("ko_indicator"),
        "assist" => Some("assist_indicator"),
        _ => None,
    }
}

/// Invert a user-supplied gauge bar rectangle `(x, y, width, height)` into an `IndicatorLayout`.
pub fn layout_from_bar_region(x: f64, y: f64, width: f64, height: f64) -> Result<IndicatorLayout> {
    if !x.is_finite() || !y.is_finite() || !width.is_finite() || !height.is_finite() {
        return Err(AllaganEyeError::config_validation(format!(
            "region must be finite numbers, got ({x}, {y}, {width}, {height})"
        )));
    }
    if x < 0.0 || y < 0.0 {
        return Err(AllaganEyeError::config_validation(format!(
            "region origin must be >= 0, got x={x}, y={y}"
        )));
    }
    if width < REGION_MIN_WIDTH_PX || height < REGION_MIN_HEIGHT_PX {
        return Err(AllaganEyeError::config_validation(format!(
            "region is too small ({width}x{height}); expected at least {REGION_MIN_WIDTH_PX:.0}x{REGION_MIN_HEIGHT_PX:.0} px"
        )));
    }
    let (ref_w, ref_h) = (REF_BAR.2 - REF_BAR.0, REF_BAR.3 - REF_BAR.1);
    let scale = width / ref_w;
    let expected_h = ref_h * scale;
    if !(expected_h / REGION_ASPECT_TOLERANCE <= height
        && height <= expected_h * REGION_ASPECT_TOLERANCE)
    {
        return Err(AllaganEyeError::config_validation(format!(
            "region aspect ratio looks wrong ({width}x{height}); enclose the gauge bar only (reference {ref_w:.0}x{ref_h:.0} px)"
        )));
    }
    let (anchor_x, anchor_y) = (x - (REF_BAR.0 - ANCHOR_X) * scale, y - (REF_BAR.1 - ANCHOR_Y) * scale);
    if anchor_x < 0.0 || anchor_y < 0.0 {
        return Err(AllaganEyeError::config_validation(format!(
            "region origin is too close to the frame edge ({x}, {y}); the gauge bar cannot be that near the top-left corner"
        )));
    }
    Ok(IndicatorLayout { scale, x: anchor_x, y: anchor_y, support: 1, confidence: 0.0, source: "user".to_string() })
}

/// Compute integer crop rectangle `(x, y, width, height)` for the text band inside a frame.
///
/// Uses round-half-to-even (`round_ties_even`) on endpoints so FFmpeg `-vf crop` and
/// in-memory frame slicing read identical pixels (`#1140`).
pub fn band_crop_rect(
    layout: &IndicatorLayout,
    frame_width: usize,
    frame_height: usize,
) -> Result<(usize, usize, usize, usize)> {
    let band = layout.text_band();
    let fw = frame_width as f64;
    let fh = frame_height as f64;
    if band.x0 < 0.0 || band.y0 < 0.0 || band.x1 > fw || band.y1 > fh {
        return Err(AllaganEyeError::config_validation(format!(
            "テキストバンドがフレームに収まっていません (band={band:?}, frame={frame_width}x{frame_height})。レイアウトの解決結果とフレームの解像度が食い違っています。"
        )));
    }
    let x0 = (band.x0.round_ties_even() as isize).max(0) as usize;
    let y0 = (band.y0.round_ties_even() as isize).max(0) as usize;
    let x1 = (band.x1.round_ties_even() as isize).min(frame_width as isize) as usize;
    let y1 = (band.y1.round_ties_even() as isize).min(frame_height as isize) as usize;
    let w = x1.saturating_sub(x0);
    let h = y1.saturating_sub(y0);
    if w < MIN_BAND_PX || h < MIN_BAND_PX {
        return Err(AllaganEyeError::config_validation(format!(
            "テキストバンドが小さすぎます (band={band:?}, frame={frame_width}x{frame_height})。"
        )));
    }
    Ok((x0, y0, w, h))
}

/// Serialize `IndicatorLayout` into normalized coordinates for `metadata.json`.
pub fn layout_to_payload(
    layout: &IndicatorLayout,
    frame_width: usize,
    frame_height: usize,
) -> Result<Value> {
    if frame_width == 0 || frame_height == 0 {
        return Err(AllaganEyeError::config_validation(format!(
            "frame size must be positive, got {frame_width}x{frame_height}"
        )));
    }
    Ok(json!({
        "anchor_x": layout.x / (frame_width as f64),
        "anchor_y": layout.y / (frame_height as f64),
        "scale": layout.scale,
        "support": layout.support,
        "confidence": layout.confidence,
        "source": layout.source,
    }))
}

/// Serialize an `IndicatorEvent` into a `$defs/HighlightEvent` JSON object (`#127`).
pub fn event_to_payload(event: &IndicatorEvent, match_index: Option<i64>) -> Result<Value> {
    let signal_id = kind_to_signal_id(&event.kind).ok_or_else(|| {
        AllaganEyeError::config_validation(format!("unknown indicator kind: {}", event.kind))
    })?;
    Ok(json!({
        "signal_id": signal_id,
        "timestamp": round_decimals(event.start, 2),
        "end": round_decimals(event.end, 2),
        "score": round_decimals(event.score, 3),
        "evidence": { "samples": event.samples },
        "match_index": match_index,
    }))
}

fn payload_number(
    obj: &serde_json::Map<String, Value>,
    key: &str,
    minimum: f64,
    maximum: Option<f64>,
    exclusive_minimum: bool,
) -> Result<f64> {
    let Some(Value::Number(num)) = obj.get(key) else {
        return Err(AllaganEyeError::input_file(format!("indicator_layout.{key} は数値が必要です")));
    };
    let Some(number) = num.as_f64() else {
        return Err(AllaganEyeError::input_file(format!("indicator_layout.{key} が大きすぎて数値に変換できません")));
    };
    if !number.is_finite() {
        return Err(AllaganEyeError::input_file(format!("indicator_layout.{key} に有限でない値が入っています: {number}")));
    }
    let too_small = if exclusive_minimum { number <= minimum } else { number < minimum };
    if too_small || maximum.is_some_and(|max| number > max) {
        return Err(AllaganEyeError::input_file(format!("indicator_layout.{key} が範囲外です: {number}")));
    }
    Ok(number)
}

fn payload_int(obj: &serde_json::Map<String, Value>, key: &str, minimum: usize) -> Result<usize> {
    let Some(Value::Number(num)) = obj.get(key) else {
        return Err(AllaganEyeError::input_file(format!("indicator_layout.{key} は整数が必要です")));
    };
    let parsed: i64 = if let Some(i) = num.as_i64() {
        i
    } else if let Some(u) = num.as_u64() {
        i64::try_from(u).map_err(|_| AllaganEyeError::input_file(format!("indicator_layout.{key} が範囲外です: {u}")))?
    } else {
        return Err(AllaganEyeError::input_file(format!("indicator_layout.{key} は整数が必要です")));
    };
    if parsed < minimum as i64 {
        return Err(AllaganEyeError::input_file(format!("indicator_layout.{key} が範囲外です: {parsed} (期待 >= {minimum})")));
    }
    Ok(parsed as usize)
}

/// Deserialize and strictly validate `metadata.json["indicator_layout"]`.
pub fn layout_from_payload(payload: &Value, frame_width: usize, frame_height: usize) -> Result<IndicatorLayout> {
    let Some(obj) = payload.as_object() else {
        return Err(AllaganEyeError::input_file("indicator_layout は JSON オブジェクトである必要があります"));
    };
    if frame_width == 0 || frame_height == 0 {
        return Err(AllaganEyeError::config_validation(format!("frame size must be positive, got {frame_width}x{frame_height}")));
    }
    let anchor_x = payload_number(obj, "anchor_x", 0.0, Some(1.0), false)?;
    let anchor_y = payload_number(obj, "anchor_y", 0.0, Some(1.0), false)?;
    let scale = payload_number(obj, "scale", 0.0, None, true)?;
    let confidence = payload_number(obj, "confidence", 0.0, Some(1.0), false)?;
    let support = payload_int(obj, "support", 1)?;
    let Some(source) = obj.get("source").and_then(Value::as_str).filter(|s| !s.is_empty()) else {
        return Err(AllaganEyeError::input_file("indicator_layout.source は空でない文字列が必要です"));
    };
    Ok(IndicatorLayout {
        scale,
        x: anchor_x * (frame_width as f64),
        y: anchor_y * (frame_height as f64),
        support,
        confidence,
        source: source.to_string(),
    })
}

/// Validate before scanning that `layout`'s text band fits inside the frame and meets `MIN_BAND_PX`.
pub fn validate_layout_for_frame(
    layout: &IndicatorLayout,
    frame_width: usize,
    frame_height: usize,
) -> Result<()> {
    if frame_width == 0 || frame_height == 0 {
        return Err(AllaganEyeError::config_validation(format!(
            "frame size must be positive, got {frame_width}x{frame_height}"
        )));
    }
    let band = layout.text_band();
    let fw = frame_width as f64;
    let fh = frame_height as f64;
    if band.x0 < 0.0 || band.y0 < 0.0 || band.x1 > fw || band.y1 > fh {
        return Err(AllaganEyeError::input_file(format!(
            "indicator_layout から導出した探索領域がフレームに収まっていません (band=({:.1}, {:.1}, {:.1}, {:.1}), frame={frame_width}x{frame_height})。--recalibrate で再解決するか、metadata.json の値を確認してください。",
            band.x0, band.y0, band.x1, band.y1
        )));
    }
    let width = (band.x1.round_ties_even() as isize) - (band.x0.round_ties_even() as isize);
    let height = (band.y1.round_ties_even() as isize) - (band.y0.round_ties_even() as isize);
    if width < MIN_BAND_PX as isize || height < MIN_BAND_PX as isize {
        return Err(AllaganEyeError::input_file(format!(
            "indicator_layout から導出した探索領域が小さすぎます (band=({:.1}, {:.1}, {:.1}, {:.1}) = {width}x{height} px)。scale が小さすぎる可能性があります。",
            band.x0, band.y0, band.x1, band.y1
        )));
    }
    Ok(())
}

/// Group chronological `(timestamp, kind_or_none, score)` detections into `IndicatorEvent` spans.
///
/// Spans with fewer than `min_samples` samples are discarded as single-frame blips.
pub fn group_detections<I>(
    detections: I,
    max_gap: f64,
    min_samples: usize,
) -> Vec<IndicatorEvent>
where
    I: IntoIterator<Item = (f64, Option<String>, f64)>,
{
    let mut events: Vec<IndicatorEvent> = Vec::new();
    let mut current: Option<IndicatorEvent> = None;

    let flush = |current: &mut Option<IndicatorEvent>, events: &mut Vec<IndicatorEvent>| {
        if let Some(ev) = current.take() {
            if ev.samples >= min_samples {
                events.push(ev);
            }
        }
    };

    for (timestamp, kind, score) in detections {
        if let (Some(open), Some(k)) = (current.as_mut(), kind.as_deref()) {
            if open.kind == k && timestamp - open.end <= max_gap {
                open.end = timestamp;
                open.score = open.score.max(score);
                open.samples += 1;
                continue;
            }
        }
        flush(&mut current, &mut events);
        if let Some(k) = kind {
            current = Some(IndicatorEvent {
                kind: k,
                start: timestamp,
                end: timestamp,
                score,
                samples: 1,
            });
        }
    }
    flush(&mut current, &mut events);
    events
}
