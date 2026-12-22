//! Capture region contracts, geometry helpers, and candidate detectors (port of `allaganeye/video/capture_region.py`).
//!
//! `PR 3-2a` provided the normalized coordinate contract types and geometry helpers;
//! `PR 3-3a` adds S1 variance, S3 blackout-overlap, mask-free maximal rectangle,
//! position-independent/at-anchor scorebar localization, and dominant-cluster consensus.

use serde::{Deserialize, Serialize};

use crate::error::{AllaganEyeError, Result};
use crate::video::image_ops::connected_components_8;
use crate::video::scorebar_eval::{
    emblem_metrics, saturated_column_runs, EMBLEM_EDGE_THRESHOLD, EMBLEM_RELATIVE_POSITIONS,
    EMBLEM_SAT_THRESHOLD, SCOREBAR_SCAN_MAX_WIDTH_PX, SCOREBAR_SCAN_MIN_WIDTH_PX,
    SCOREBAR_SCAN_Y_END, SCOREBAR_SCAN_Y_START, SCOREBAR_V2_PROBE_HEIGHT, SCOREBAR_V2_PROBE_WIDTH,
};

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

pub const SNAP_FULL_FRAME_WH: f64 = 0.92;
pub const VAR_THRESHOLD: f64 = 80.0;
pub const MIN_REGION_AREA_FRAC: f64 = 0.08;
pub const OVERLAP_BRIGHT: f64 = 60.0;
pub const OVERLAP_DARK: f64 = 20.0;
pub const BAND_SCAN_STRIDE: usize = 6;
pub const BAND_Y_MAX_FRAC: f64 = 0.55;
pub const LOCALIZE_TARGET_RATIO: f64 = 2.0;
pub const ANCHOR_Y_TOL: usize = 60;
pub const ANCHOR_X_IOU_MIN: f64 = 0.5;
pub const BAND_CONSENSUS_MIN_HITS: usize = 2;
pub const CLUSTER_Y_TOL: usize = 60;

/// Tri-state sample returned by a sparse scorebar localization probe (`#824`).
#[derive(Debug, Clone, PartialEq)]
pub enum LocalizationSample {
    Hit(ScorebarLocalization),
    Miss,
    Unknown,
}

/// Snap near-full-frame rectangles (`w >= 0.92 && h >= 0.92`) back to [`CaptureRegion::full_frame`].
pub fn maybe_snap_full_frame(region: CaptureRegion) -> CaptureRegion {
    if region.w >= SNAP_FULL_FRAME_WH && region.h >= SNAP_FULL_FRAME_WH {
        CaptureRegion::full_frame()
    } else {
        region
    }
}

/// Convert the largest 8-connected foreground component of `mask` into a normalized [`CaptureRegion`].
pub fn largest_component_region(
    mask: &[u8],
    height: usize,
    width: usize,
    min_area_frac: f64,
    source: &str,
    confidence: Option<f64>,
) -> CaptureRegion {
    if height == 0 || width == 0 {
        return CaptureRegion::full_frame();
    }
    let (_, stats) = connected_components_8(mask, height, width);
    if stats.len() <= 1 {
        return CaptureRegion::full_frame();
    }
    let mut best = stats[1];
    for &st in &stats[2..] {
        if st.area > best.area {
            best = st;
        }
    }
    if ((best.width * best.height) as f64) < min_area_frac * (width * height) as f64 {
        return CaptureRegion::full_frame();
    }
    let conf = confidence.unwrap_or_else(|| best.area as f64 / (best.width * best.height) as f64);
    let region = CaptureRegion {
        x: best.left as f64 / width as f64,
        y: best.top as f64 / height as f64,
        w: best.width as f64 / width as f64,
        h: best.height as f64 / height as f64,
        confidence: conf,
        source: source.to_string(),
    }
    .clamp();
    maybe_snap_full_frame(region)
}

/// S1: Largest 8-connected component of temporal grayscale variance (`ddof=0`, `f32`).
pub fn detect_region_variance(
    frames: &[&[u8]],
    height: usize,
    width: usize,
    var_threshold: f64,
    min_area_frac: f64,
) -> CaptureRegion {
    let Some(len) = height.checked_mul(width) else {
        return CaptureRegion::full_frame();
    };
    if frames.len() < 2 || len == 0 || frames.iter().any(|f| f.len() < len) {
        return CaptureRegion::full_frame();
    }
    let n = frames.len() as f32;
    let thresh = var_threshold as f32;
    let mut mask = vec![0u8; len];
    for (i, slot) in mask.iter_mut().enumerate() {
        let mut sum = 0.0f32;
        for f in frames {
            sum += f32::from(f[i]);
        }
        let mean = sum / n;
        let mut sq = 0.0f32;
        for f in frames {
            let d = f32::from(f[i]) - mean;
            sq += d * d;
        }
        if (sq / n) > thresh {
            *slot = 1;
        }
    }
    largest_component_region(&mask, height, width, min_area_frac, "tierA", None)
}

fn game_overlap_mask(
    frames: &[&[u8]],
    height: usize,
    width: usize,
    bright_thresh: f64,
    dark_thresh: f64,
) -> Option<Vec<u8>> {
    let len = height.checked_mul(width)?;
    if frames.len() < 2 || len == 0 || frames.iter().any(|f| f.len() < len) {
        return None;
    }
    let mut mask = vec![0u8; len];
    for (i, slot) in mask.iter_mut().enumerate() {
        let mut pmax = 0u8;
        let mut pmin = 255u8;
        for f in frames {
            let v = f[i];
            if v > pmax {
                pmax = v;
            }
            if v < pmin {
                pmin = v;
            }
        }
        if f64::from(pmax) > bright_thresh && f64::from(pmin) < dark_thresh {
            *slot = 1;
        }
    }
    Some(mask)
}

/// S3: Largest 8-connected component of pixels bright during play and dark during blackouts.
pub fn detect_region_blackout_overlap(
    frames: &[&[u8]],
    height: usize,
    width: usize,
    bright_thresh: f64,
    dark_thresh: f64,
    min_area_frac: f64,
) -> CaptureRegion {
    let Some(mask) = game_overlap_mask(frames, height, width, bright_thresh, dark_thresh) else {
        return CaptureRegion::full_frame();
    };
    largest_component_region(&mask, height, width, min_area_frac, "tierA", Some(0.8))
}

/// Largest all-ones axis-aligned rectangle `(x0, y0, x1, y1)` (half-open) in `mask`, O(H*W).
pub fn maximal_ones_rectangle(
    mask: &[u8],
    height: usize,
    width: usize,
) -> Option<(usize, usize, usize, usize)> {
    let len = height.checked_mul(width)?;
    if height == 0 || width == 0 || mask.len() < len {
        return None;
    }
    let mut heights = vec![0usize; width];
    let mut best_area = 0usize;
    let mut best = None;
    let mut stack: Vec<usize> = Vec::with_capacity(width + 1);
    for y in 0..height {
        let row = &mask[y * width..(y + 1) * width];
        for (h, &px) in heights.iter_mut().zip(row) {
            *h = if px > 0 { *h + 1 } else { 0 };
        }
        stack.clear();
        let mut x = 0usize;
        while x <= width {
            let cur = if x < width { heights[x] } else { 0 };
            if stack.last().is_none_or(|&top| heights[top] <= cur) {
                stack.push(x);
                x += 1;
            } else {
                let top = stack.pop().expect("non-empty stack");
                let rect_h = heights[top];
                let left = stack.last().map_or(0, |&prev| prev + 1);
                let rect_w = x - left;
                let area = rect_h * rect_w;
                if area > best_area {
                    best_area = area;
                    best = Some((left, y + 1 - rect_h, left + rect_w, y + 1));
                }
            }
        }
    }
    best
}

/// Largest hole-free game rectangle excluding static bright masks (`#753` masked-OBS).
pub fn detect_mask_free_region(
    frames: &[&[u8]],
    height: usize,
    width: usize,
    bright_thresh: f64,
    dark_thresh: f64,
    min_area_frac: f64,
) -> CaptureRegion {
    let Some(mask) = game_overlap_mask(frames, height, width, bright_thresh, dark_thresh) else {
        return CaptureRegion::full_frame();
    };
    let Some((x0, y0, x1, y1)) = maximal_ones_rectangle(&mask, height, width) else {
        return CaptureRegion::full_frame();
    };
    if (((x1 - x0) * (y1 - y0)) as f64) < min_area_frac * (width * height) as f64 {
        return CaptureRegion::full_frame();
    }
    let region = CaptureRegion {
        x: x0 as f64 / width as f64,
        y: y0 as f64 / height as f64,
        w: (x1 - x0) as f64 / width as f64,
        h: (y1 - y0) as f64 / height as f64,
        confidence: 0.8,
        source: "tierA".to_string(),
    }
    .clamp();
    maybe_snap_full_frame(region)
}

/// Return all width-gated saturated column runs `(x_left, x_right)` without center-straddling (`#753`).
pub fn scorebar_saturated_runs(rgb_band: &[u8], height: usize, width: usize) -> Vec<(usize, usize)> {
    saturated_column_runs(rgb_band, height, width)
        .into_iter()
        .filter(|&(s, e)| {
            let span = e - s + 1;
            (SCOREBAR_SCAN_MIN_WIDTH_PX..=SCOREBAR_SCAN_MAX_WIDTH_PX).contains(&span)
        })
        .collect()
}

/// 3-point emblem AND returning weakest margin ratio (`> 1.0`), or `None` if any emblem fails.
pub fn emblem_and_margin(
    frame_rgb: &[u8],
    frame_h: usize,
    frame_w: usize,
    positions: &[(&str, usize, usize, usize, usize)],
) -> Option<f64> {
    let needed = frame_h.checked_mul(frame_w)?.checked_mul(3)?;
    if frame_rgb.len() < needed {
        return None;
    }
    let mut min_ratio: Option<f64> = None;
    for &(_name, x1, y1, x2, y2) in positions {
        if x1 >= x2 || y1 >= y2 || x2 > frame_w || y2 > frame_h {
            return None;
        }
        let rh = y2 - y1;
        let rw = x2 - x1;
        let mut patch = Vec::with_capacity(rh * rw * 3);
        for y in y1..y2 {
            let start = (y * frame_w + x1) * 3;
            patch.extend_from_slice(&frame_rgb[start..start + rw * 3]);
        }
        let (mean_sat, edge_density) = emblem_metrics(&patch, rh, rw);
        if mean_sat <= EMBLEM_SAT_THRESHOLD || edge_density <= EMBLEM_EDGE_THRESHOLD {
            return None;
        }
        let ratio = (mean_sat / EMBLEM_SAT_THRESHOLD).min(edge_density / EMBLEM_EDGE_THRESHOLD);
        min_ratio = Some(min_ratio.map_or(ratio, |prev| prev.min(ratio)));
    }
    min_ratio
}

fn scan_scorebar_bands(
    frame_rgb: &[u8],
    y_start: usize,
    y_stop: usize,
    stride: usize,
    x_gate: Option<(usize, usize)>,
    band_h: usize,
) -> Option<(f64, usize, usize, usize)> {
    let w = SCOREBAR_V2_PROBE_WIDTH;
    let h = SCOREBAR_V2_PROBE_HEIGHT;
    let row_bytes = w * 3;
    let mut best: Option<(f64, usize, usize, usize)> = None;
    let mut y = y_start;
    while y < y_stop {
        let band = &frame_rgb[y * row_bytes..(y + band_h) * row_bytes];
        for (x_left, x_right) in scorebar_saturated_runs(band, band_h, w) {
            if let Some((ax_left, ax_right)) = x_gate {
                let inter_left = x_left.max(ax_left);
                let inter_right = x_right.min(ax_right);
                let inter = inter_right.saturating_sub(inter_left);
                let union = x_right.max(ax_right) - x_left.min(ax_left);
                if union == 0 || (inter as f64 / union as f64) < ANCHOR_X_IOU_MIN {
                    continue;
                }
            }
            let bar_w = (x_right - x_left) as f64;
            let mut positions = Vec::with_capacity(EMBLEM_RELATIVE_POSITIONS.len());
            let mut valid = true;
            for &(name, cx_rel, hw_rel, ey1, ey2) in &EMBLEM_RELATIVE_POSITIONS {
                let px1_f = x_left as f64 + cx_rel * bar_w - hw_rel * bar_w;
                let px2_f = x_left as f64 + cx_rel * bar_w + hw_rel * bar_w;
                if px1_f < 0.0 || px2_f < 0.0 {
                    valid = false;
                    break;
                }
                let px1 = px1_f as usize;
                let px2 = px2_f as usize;
                let py1 = y + ey1;
                let py2 = y + ey2;
                if px2 > w || py2 > h || px2 <= px1 {
                    valid = false;
                    break;
                }
                positions.push((name, px1, py1, px2, py2));
            }
            if !valid {
                continue;
            }
            if let Some(margin) = emblem_and_margin(frame_rgb, h, w, &positions) {
                if best.is_none_or(|b| margin > b.0) {
                    best = Some((margin, x_left, x_right, y));
                }
            }
        }
        y += stride;
    }
    best
}

fn validate_localize_params(stride: usize, target_ratio: f64) -> Result<()> {
    if !target_ratio.is_finite() || target_ratio <= 1.0 {
        return Err(AllaganEyeError::config_validation(
            "target_ratio must be > 1.0 (confidence denominator)",
        ));
    }
    if stride == 0 {
        return Err(AllaganEyeError::config_validation("stride must be >= 1"));
    }
    Ok(())
}

/// Position-independent FL scorebar localization on a 1920x1080 RGB24 frame (`#753`).
pub fn localize_scorebar(
    frame_rgb: &[u8],
    frame_h: usize,
    frame_w: usize,
    stride: usize,
    target_ratio: f64,
) -> Result<Option<ScorebarLocalization>> {
    validate_localize_params(stride, target_ratio)?;
    let expected = SCOREBAR_V2_PROBE_HEIGHT * SCOREBAR_V2_PROBE_WIDTH * 3;
    if frame_h != SCOREBAR_V2_PROBE_HEIGHT
        || frame_w != SCOREBAR_V2_PROBE_WIDTH
        || frame_rgb.len() < expected
    {
        return Ok(None);
    }
    let band_h = SCOREBAR_SCAN_Y_END - SCOREBAR_SCAN_Y_START;
    let y_max = (SCOREBAR_V2_PROBE_HEIGHT as f64 * BAND_Y_MAX_FRAC) as usize;
    let Some((margin, x_left, x_right, y)) =
        scan_scorebar_bands(frame_rgb, 0, y_max, stride, None, band_h)
    else {
        return Ok(None);
    };
    let confidence = ((margin - 1.0) / (target_ratio - 1.0)).clamp(0.0, 1.0);
    Ok(Some(ScorebarLocalization {
        x_left,
        x_right,
        y_top: y,
        y_bottom: y + band_h,
        confidence,
    }))
}

/// Anchor-constrained FL scorebar localization on a 1920x1080 RGB24 frame (`#822`).
pub fn localize_scorebar_at_anchor(
    frame_rgb: &[u8],
    frame_h: usize,
    frame_w: usize,
    anchor: &ScorebarLocalization,
    stride: usize,
    target_ratio: f64,
) -> Result<Option<ScorebarLocalization>> {
    validate_localize_params(stride, target_ratio)?;
    let expected = SCOREBAR_V2_PROBE_HEIGHT * SCOREBAR_V2_PROBE_WIDTH * 3;
    if frame_h != SCOREBAR_V2_PROBE_HEIGHT
        || frame_w != SCOREBAR_V2_PROBE_WIDTH
        || frame_rgb.len() < expected
    {
        return Ok(None);
    }
    let band_h = SCOREBAR_SCAN_Y_END - SCOREBAR_SCAN_Y_START;
    let y_start = anchor.y_top.saturating_sub(ANCHOR_Y_TOL);
    let y_stop = anchor
        .y_top
        .saturating_add(ANCHOR_Y_TOL)
        .saturating_add(stride)
        .min(SCOREBAR_V2_PROBE_HEIGHT - band_h + 1);
    let Some((margin, x_left, x_right, y)) = scan_scorebar_bands(
        frame_rgb,
        y_start,
        y_stop,
        stride,
        Some((anchor.x_left, anchor.x_right)),
        band_h,
    ) else {
        return Ok(None);
    };
    let confidence = ((margin - 1.0) / (target_ratio - 1.0)).clamp(0.0, 1.0);
    Ok(Some(ScorebarLocalization {
        x_left,
        x_right,
        y_top: y,
        y_bottom: y + band_h,
        confidence,
    }))
}

/// Shared raw-bytes wrapper for [`localize_scorebar`] with default stride/target ratio.
pub fn localize_from_rgb_bytes(
    raw: Option<&[u8]>,
    height: usize,
    width: usize,
) -> Option<ScorebarLocalization> {
    let bytes = raw?;
    localize_scorebar(bytes, height, width, BAND_SCAN_STRIDE, LOCALIZE_TARGET_RATIO)
        .ok()
        .flatten()
}

/// Shared raw-bytes wrapper for [`localize_scorebar_at_anchor`] with default stride/target ratio.
pub fn localize_from_rgb_bytes_at_anchor(
    raw: Option<&[u8]>,
    anchor: &ScorebarLocalization,
    height: usize,
    width: usize,
) -> Option<ScorebarLocalization> {
    let bytes = raw?;
    localize_scorebar_at_anchor(
        bytes,
        height,
        width,
        anchor,
        BAND_SCAN_STRIDE,
        LOCALIZE_TARGET_RATIO,
    )
    .ok()
    .flatten()
}

/// Production [`crate::video::scorebar::ScorebarLocalizer`] callback backed by pure Rust localization.
pub fn default_scorebar_localizer(
    raw: &[u8],
    anchor: Option<&ScorebarLocalization>,
) -> Option<ScorebarLocalization> {
    match anchor {
        Some(a) => localize_from_rgb_bytes_at_anchor(
            Some(raw),
            a,
            SCOREBAR_V2_PROBE_HEIGHT,
            SCOREBAR_V2_PROBE_WIDTH,
        ),
        None => localize_from_rgb_bytes(Some(raw), SCOREBAR_V2_PROBE_HEIGHT, SCOREBAR_V2_PROBE_WIDTH),
    }
}

fn median_usize_trunc(vals: &mut [usize]) -> usize {
    vals.sort_unstable();
    let mid = vals.len() / 2;
    if vals.len() % 2 == 1 {
        vals[mid]
    } else {
        (vals[mid - 1] + vals[mid]) / 2
    }
}

fn median_f64(vals: &mut [f64]) -> f64 {
    vals.sort_by(|a, b| a.total_cmp(b));
    let mid = vals.len() / 2;
    if vals.len() % 2 == 1 {
        vals[mid]
    } else {
        (vals[mid - 1] + vals[mid]) / 2.0
    }
}

/// Dominant-cluster consensus over sparse multi-frame scorebar localizations (`#753`, `#824`).
pub fn consensus_scorebar_localization<F>(
    duration: f64,
    num_samples: usize,
    min_hits: usize,
    mut localize_fn: F,
) -> Option<ScorebarLocalization>
where
    F: FnMut(f64) -> LocalizationSample,
{
    if !duration.is_finite() || duration <= 0.0 || num_samples == 0 {
        return None;
    }
    let mut hits: Vec<ScorebarLocalization> = Vec::new();
    for i in 0..num_samples {
        let t = duration * (i + 1) as f64 / (num_samples + 1) as f64;
        if let LocalizationSample::Hit(loc) = localize_fn(t) {
            hits.push(loc);
        }
    }
    if hits.len() < min_hits {
        return None;
    }
    hits.sort_by_key(|h| h.y_top);
    let mut clusters: Vec<Vec<ScorebarLocalization>> = Vec::new();
    for h in hits {
        if let Some(last) = clusters.last_mut() {
            if h.y_top - last.last().expect("non-empty").y_top <= CLUSTER_Y_TOL {
                last.push(h);
                continue;
            }
        }
        clusters.push(vec![h]);
    }
    let mut best_idx = 0usize;
    let mut best_key = (
        clusters[0].len(),
        clusters[0].iter().map(|h| h.confidence).sum::<f64>() / clusters[0].len() as f64,
    );
    for (idx, c) in clusters.iter().enumerate().skip(1) {
        let key = (c.len(), c.iter().map(|h| h.confidence).sum::<f64>() / c.len() as f64);
        if key.0 > best_key.0 || (key.0 == best_key.0 && key.1 > best_key.1) {
            best_idx = idx;
            best_key = key;
        }
    }
    let best = &clusters[best_idx];
    if best.len() < min_hits {
        return None;
    }
    let mut x_lefts: Vec<usize> = best.iter().map(|h| h.x_left).collect();
    let mut x_rights: Vec<usize> = best.iter().map(|h| h.x_right).collect();
    let mut y_tops: Vec<usize> = best.iter().map(|h| h.y_top).collect();
    let mut y_bottoms: Vec<usize> = best.iter().map(|h| h.y_bottom).collect();
    let mut confs: Vec<f64> = best.iter().map(|h| h.confidence).collect();
    Some(ScorebarLocalization {
        x_left: median_usize_trunc(&mut x_lefts),
        x_right: median_usize_trunc(&mut x_rights),
        y_top: median_usize_trunc(&mut y_tops),
        y_bottom: median_usize_trunc(&mut y_bottoms),
        confidence: median_f64(&mut confs),
    })
}

/// Resolve a stable normalized scorebar band ROI via dominant-cluster consensus, falling back to `FULL_FRAME`.
pub fn detect_scorebar_band_region<F>(
    duration: f64,
    probe_w: usize,
    probe_h: usize,
    num_samples: usize,
    min_hits: usize,
    localize_fn: F,
) -> CaptureRegion
where
    F: FnMut(f64) -> LocalizationSample,
{
    match consensus_scorebar_localization(duration, num_samples, min_hits, localize_fn) {
        None => CaptureRegion::full_frame(),
        Some(loc) => band_region_from_localization(&loc, probe_w, probe_h),
    }
}
