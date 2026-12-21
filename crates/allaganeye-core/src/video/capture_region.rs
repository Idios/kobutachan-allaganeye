//! Capture region contracts and geometry helpers (port of `allaganeye/video/capture_region.py`).
//!
//! `PR 3-2a` provides the normalized coordinate contract types and geometry helpers;
//! `PR 3-3` extends this module with variance/band/consensus detectors.

use serde::{Deserialize, Serialize};

fn default_confidence() -> f64 {
    1.0
}

fn default_source() -> String {
    "fallback".to_string()
}

/// Game capture rectangle in normalized `[0, 1]` frame coordinates.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CaptureRegion {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    #[serde(default = "default_confidence")]
    pub confidence: f64,
    #[serde(default = "default_source")]
    pub source: String,
}

impl CaptureRegion {
    /// Return the default full-frame fallback region.
    pub fn full_frame() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            w: 1.0,
            h: 1.0,
            confidence: 1.0,
            source: "fallback".to_string(),
        }
    }

    /// Clamp `(x, y, w, h)` into `[0, 1]` with `x + w <= 1` and `y + h <= 1`.
    pub fn clamp(&self) -> Self {
        let x = if self.x.is_nan() { 0.0 } else { self.x.clamp(0.0, 1.0) };
        let y = if self.y.is_nan() { 0.0 } else { self.y.clamp(0.0, 1.0) };
        let w = if self.w.is_nan() { 0.0 } else { self.w.clamp(0.0, 1.0 - x) };
        let h = if self.h.is_nan() { 0.0 } else { self.h.clamp(0.0, 1.0 - y) };
        Self {
            x,
            y,
            w,
            h,
            confidence: self.confidence,
            source: self.source.clone(),
        }
    }

    /// Return `true` when this region covers the entire frame (OBS bit-exact fast path).
    pub fn is_full_frame(&self) -> bool {
        self.x == 0.0 && self.y == 0.0 && self.w == 1.0 && self.h == 1.0
    }
}

/// Scorebar localization result in 1920x1080 probe pixel coordinates (inclusive).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ScorebarLocalization {
    pub x_left: usize,
    pub x_right: usize,
    pub y_top: usize,
    pub y_bottom: usize,
    pub confidence: f64,
}

/// Per-segment entry inside [`RegionTimeline`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SegmentRegionEntry {
    pub time_range: (f64, f64),
    pub region: CaptureRegion,
}

/// Coarse Pass-1 region plus optional per-segment precise regions and fallback provenance.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RegionTimeline {
    pub coarse: CaptureRegion,
    #[serde(default)]
    pub segments: Vec<SegmentRegionEntry>,
    #[serde(default)]
    pub fallback_reason: Option<String>,
}

/// Compute mean brightness of a 2D grayscale frame inside normalized `region`.
///
/// Uses round-to-even (`f64::round_ties_even`) to match Python's `round()`.
/// Guarantees at least a 1x1 crop when frame dimensions are non-zero; returns `0.0`
/// on empty or truncated buffers.
pub fn region_mean(frame_gray: &[u8], height: usize, width: usize, region: &CaptureRegion) -> f64 {
    let Some(needed) = height.checked_mul(width) else {
        return 0.0;
    };
    if height == 0 || width == 0 || frame_gray.len() < needed {
        return 0.0;
    }
    let wf = width as f64;
    let hf = height as f64;
    let x0 = (region.x * wf).round_ties_even().max(0.0).min((width - 1) as f64) as usize;
    let y0 = (region.y * hf).round_ties_even().max(0.0).min((height - 1) as f64) as usize;
    let x1 = ((region.x + region.w) * wf)
        .round_ties_even()
        .max((x0 + 1) as f64)
        .min(wf) as usize;
    let y1 = ((region.y + region.h) * hf)
        .round_ties_even()
        .max((y0 + 1) as f64)
        .min(hf) as usize;
    let mut sum = 0u64;
    let mut count = 0u64;
    for y in y0..y1 {
        let row = &frame_gray[y * width + x0..y * width + x1];
        for &px in row {
            sum += u64::from(px);
        }
        count += row.len() as u64;
    }
    sum as f64 / count as f64
}

/// Convert a pixel-space [`ScorebarLocalization`] to a clamped normalized `"band"` region.
pub fn band_region_from_localization(
    loc: &ScorebarLocalization,
    probe_w: usize,
    probe_h: usize,
) -> CaptureRegion {
    if probe_w == 0 || probe_h == 0 {
        return CaptureRegion::full_frame();
    }
    let pw = probe_w as f64;
    let ph = probe_h as f64;
    CaptureRegion {
        x: loc.x_left as f64 / pw,
        y: loc.y_top as f64 / ph,
        w: (loc.x_right as f64 - loc.x_left as f64) / pw,
        h: (loc.y_bottom as f64 - loc.y_top as f64) / ph,
        confidence: loc.confidence,
        source: "band".to_string(),
    }
    .clamp()
}

/// Compute Intersection-over-Union of two normalized [`CaptureRegion`] rectangles.
pub fn iou(a: &CaptureRegion, b: &CaptureRegion) -> f64 {
    let ax2 = a.x + a.w;
    let ay2 = a.y + a.h;
    let bx2 = b.x + b.w;
    let by2 = b.y + b.h;
    let ix1 = a.x.max(b.x);
    let iy1 = a.y.max(b.y);
    let ix2 = ax2.min(bx2);
    let iy2 = ay2.min(by2);
    let inter = (ix2 - ix1).max(0.0) * (iy2 - iy1).max(0.0);
    let union = a.w * a.h + b.w * b.h - inter;
    if union > 0.0 {
        inter / union
    } else {
        0.0
    }
}

/// Compute vertical top-edge distance in pixels for a frame of height `frame_h`.
pub fn top_edge_error_px(a: &CaptureRegion, b: &CaptureRegion, frame_h: usize) -> f64 {
    (a.y - b.y).abs() * frame_h as f64
}
