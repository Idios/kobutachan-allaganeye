//! Appearance-based FF14 area-map detection and per-match windowed consensus.
//!
//! Detects the rectangular warm-parchment area-map window surrounded by its 4-sided dark bronze
//! rim on a `480x270` RGB temporal median, rejecting circular minimaps, white cards, black chat
//! masks, and translucent background motion without relying on hard temporal-std thresholds.

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::video::capture_region::CaptureRegion;
use crate::video::frame_source::FfmpegFrameSource;
use crate::video::image_ops::cvt_rgb_to_gray_u8;

pub const AREAMAP_FRAME_W: usize = 1920;
pub const AREAMAP_FRAME_H: usize = 1080;
pub const AREAMAP_WORK_W: usize = 480;
pub const AREAMAP_WORK_H: usize = 270;

const AREAMAP_PROBE_WORKERS: usize = 4;
const MIN_DETECT_DIM: usize = 32;

// Warm sepia/parchment RGB/HSV signature gates.
const PARCHMENT_MAX_MIN: u8 = 75;
const PARCHMENT_MAX_CEIL: u8 = 235;
const PARCHMENT_SAT_MIN_PCT: u32 = 7;
const PARCHMENT_SAT_MAX_PCT: u32 = 56;
const PARCHMENT_RG_TOL: i32 = 8;
const PARCHMENT_GB_MIN: i32 = 5;
const PARCHMENT_HUE_RED_MIN_DEG: i32 = 28;
const PARCHMENT_HUE_GREEN_COEFF: i32 = 50; // (r - b) * 60 >= 50 * d => H <= 70 deg

// High-brightness neutral white gate (rejects white anime masks, chat bubbles, result sheets).
const WHITE_MAX_THRESH: u8 = 225;
const WHITE_SAT_MAX_PCT: u32 = 12;
const MAX_WHITE_RATIO: f64 = 0.05;

// Directional dark-rim drop and 1D projection peak parameters (tuned at 480x270).
const RIM_DROP_THRESH: u8 = 18;
const RIM_DROP_SCORE_CAP: u8 = 80;
const RIM_DROP_DEPTH_CAP: u8 = 90;
const PEAK_MIN_SCORE_AT_REF: f64 = 900.0;
const PEAK_NMS_RADIUS_AT_REF: f64 = 3.0;
const PEAK_TOP_K: usize = 22;
const SCREEN_EDGE_TOL_AT_REF: f64 = 2.0;
const SCREEN_EDGE_DEPTH: f64 = 55.0;
const SCREEN_EDGE_MIN_PARCHMENT: f64 = 0.40;

// Candidate rectangle geometry and appearance acceptance thresholds.
const MIN_WIDTH_FRAC: f64 = 0.09;
const MAX_WIDTH_FRAC: f64 = 0.45;
const MIN_HEIGHT_FRAC: f64 = 0.20;
const MAX_HEIGHT_FRAC: f64 = 0.65;
// Note: MAX_WIDTH_FRAC * MAX_HEIGHT_FRAC = 0.2925 bounds area from above automatically.
const MIN_AREA_FRAC: f64 = 0.025;
const MIN_ASPECT_RATIO: f64 = 0.45;
const MAX_ASPECT_RATIO: f64 = 1.75;
const MIN_PARCHMENT_RATIO: f64 = 0.72;
const CORNER_QUADRANT_FRAC: f64 = 0.22;
const MIN_THIRD_CORNER_PARCHMENT: f64 = 0.65;
const MIN_REAL_SIDES: usize = 2;
const MIN_RIM_FRAC_WORST: f64 = 0.78;
const MIN_RIM_FRAC_SECOND: f64 = 0.88;
const MIN_RIM_FRAC_MEAN: f64 = 0.90;
const MIN_REAL_RIM_DEPTH: f64 = 24.0;
const MIN_MEAN_REAL_RIM_DEPTH: f64 = 32.0;
const RIM_DEPTH_NORM: f64 = 65.0;

/// Single-window normalized area-map detection `(x, y, w, h, score)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AreaMapDetection {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub score: f64,
}

/// Per-match consensus output from [`resolve_match_regions_with`].
#[derive(Debug, Clone, PartialEq)]
pub struct MatchRegionResult {
    pub match_index: usize,
    pub region: CaptureRegion,
    pub scattered: bool,
}

/// Windowing and clustering parameters for [`resolve_match_regions_with`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResolveMatchRegionsOptions {
    pub windows: usize,
    pub frames_per_window: usize,
    pub edge_margin: f64,
    pub iou_cluster: f64,
}

impl Default for ResolveMatchRegionsOptions {
    fn default() -> Self {
        Self {
            windows: 3,
            frames_per_window: 5,
            edge_margin: 60.0,
            iou_cluster: 0.75,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct EdgeStats {
    frac: f64,
    depth: f64,
    is_screen: bool,
}

fn median_f64_slice(vals: &mut [f64]) -> f64 {
    vals.sort_by(|a, b| a.total_cmp(b));
    let mid = vals.len() / 2;
    if vals.len() % 2 == 1 {
        vals[mid]
    } else {
        (vals[mid - 1] + vals[mid]) * 0.5
    }
}

fn scale_offset(base: f64, scale: f64) -> usize {
    (base * scale).round().max(1.0) as usize
}

/// Return `true` if `(r, g, b)` matches the FF14 area-map warm parchment/sepia hue band.
pub fn is_parchment_rgb(r: u8, g: u8, b: u8) -> bool {
    let mx = r.max(g).max(b);
    let mn = r.min(g).min(b);
    if !(PARCHMENT_MAX_MIN..=PARCHMENT_MAX_CEIL).contains(&mx) {
        return false;
    }
    let d = u32::from(mx - mn);
    let mx_u = u32::from(mx);
    if d == 0 || d * 100 < mx_u * PARCHMENT_SAT_MIN_PCT || d * 100 > mx_u * PARCHMENT_SAT_MAX_PCT {
        return false;
    }
    let ri = i32::from(r);
    let gi = i32::from(g);
    let bi = i32::from(b);
    if ri + PARCHMENT_RG_TOL < gi || gi <= bi + PARCHMENT_GB_MIN {
        return false;
    }
    let di = d as i32;
    if mx == r {
        (gi - bi) * 60 >= PARCHMENT_HUE_RED_MIN_DEG * di
    } else if mx == g {
        (ri - bi) * 60 >= PARCHMENT_HUE_GREEN_COEFF * di
    } else {
        false
    }
}

fn downscale_rgb_area(
    rgb: &[u8],
    src_h: usize,
    src_w: usize,
    dst_h: usize,
    dst_w: usize,
) -> Vec<u8> {
    if src_h == 0 || src_w == 0 || dst_h == 0 || dst_w == 0 {
        return Vec::new();
    }
    let Some(src_len) = src_h.checked_mul(src_w).and_then(|px| px.checked_mul(3)) else {
        return Vec::new();
    };
    let Some(dst_len) = dst_h.checked_mul(dst_w).and_then(|px| px.checked_mul(3)) else {
        return Vec::new();
    };
    if rgb.len() < src_len {
        return Vec::new();
    }
    if src_h == dst_h && src_w == dst_w {
        return rgb[..src_len].to_vec();
    }

    let mut out = vec![0u8; dst_len];
    let src_hu = src_h as u128;
    let src_wu = src_w as u128;
    let dst_hu = dst_h as u128;
    let dst_wu = dst_w as u128;
    for dy in 0..dst_h {
        let dyu = dy as u128;
        let sy0 = ((dyu * src_hu) / dst_hu).min(src_hu - 1) as usize;
        let sy1 = (((dyu + 1) * src_hu) / dst_hu)
            .max(sy0 as u128 + 1)
            .min(src_hu) as usize;
        for dx in 0..dst_w {
            let dxu = dx as u128;
            let sx0 = ((dxu * src_wu) / dst_wu).min(src_wu - 1) as usize;
            let sx1 = (((dxu + 1) * src_wu) / dst_wu)
                .max(sx0 as u128 + 1)
                .min(src_wu) as usize;
            let mut sum_r = 0u64;
            let mut sum_g = 0u64;
            let mut sum_b = 0u64;
            let mut count = 0u64;
            for sy in sy0..sy1 {
                let row = sy * src_w;
                for sx in sx0..sx1 {
                    let i = (row + sx) * 3;
                    sum_r += u64::from(rgb[i]);
                    sum_g += u64::from(rgb[i + 1]);
                    sum_b += u64::from(rgb[i + 2]);
                    count += 1;
                }
            }
            let half = count / 2;
            let di = (dy * dst_w + dx) * 3;
            out[di] = ((sum_r + half) / count) as u8;
            out[di + 1] = ((sum_g + half) / count) as u8;
            out[di + 2] = ((sum_b + half) / count) as u8;
        }
    }
    out
}

/// Compute per-byte exact temporal median across packed RGB24 frames.
pub fn temporal_median_rgb(frames: &[&[u8]], height: usize, width: usize) -> Vec<u8> {
    let Some(rgb_len) = height.checked_mul(width).and_then(|px| px.checked_mul(3)) else {
        return Vec::new();
    };
    if frames.is_empty() || rgb_len == 0 || frames.iter().any(|f| f.len() < rgb_len) {
        return Vec::new();
    }
    let n = frames.len();
    let mid = n / 2;
    let is_odd = n % 2 == 1;
    let mut out = vec![0u8; rgb_len];
    let mut col = vec![0u8; n];
    for (byte_idx, slot) in out.iter_mut().enumerate() {
        for (fi, f) in frames.iter().enumerate() {
            col[fi] = f[byte_idx];
        }
        col.sort_unstable();
        *slot = if is_odd {
            col[mid]
        } else {
            ((u16::from(col[mid - 1]) + u16::from(col[mid])) / 2) as u8
        };
    }
    out
}

fn build_integral(mask: &[u8], height: usize, width: usize) -> Vec<u32> {
    let stride = width + 1;
    let mut ii = vec![0u32; (height + 1) * stride];
    for y in 0..height {
        let mut row_sum = 0u32;
        let row_off = y * width;
        let prev = y * stride;
        let curr = (y + 1) * stride;
        for x in 0..width {
            row_sum += u32::from(mask[row_off + x]);
            ii[curr + x + 1] = ii[prev + x + 1] + row_sum;
        }
    }
    ii
}

#[inline]
fn rect_sum(ii: &[u32], stride: usize, x0: usize, y0: usize, x1: usize, y1: usize) -> u32 {
    ii[y1 * stride + x1] + ii[y0 * stride + x0] - ii[y0 * stride + x1] - ii[y1 * stride + x0]
}

fn top_peaks(
    arr: &[f64],
    min_val: f64,
    nms_r: usize,
    max_k: usize,
    force_idx: usize,
    prefer_rightmost: bool,
) -> Vec<usize> {
    let mut peaks: Vec<(usize, f64)> = Vec::new();
    for (i, &val) in arr.iter().enumerate() {
        if val < min_val {
            continue;
        }
        let lo = i.saturating_sub(nms_r);
        let hi = (i + nms_r + 1).min(arr.len());
        // Break flat-plateau ties toward the map interior (rightmost for left/top rims,
        // leftmost for right/bottom rims) so rims next to dark backgrounds do not drift outward.
        let shadowed = if prefer_rightmost {
            arr[lo..i].iter().any(|&other| other > val)
                || arr[i + 1..hi].iter().any(|&other| other >= val)
        } else {
            arr[lo..i].iter().any(|&other| other >= val)
                || arr[i + 1..hi].iter().any(|&other| other > val)
        };
        if shadowed {
            continue;
        }
        peaks.push((i, val));
    }
    peaks.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let mut out: Vec<usize> = peaks.into_iter().take(max_k).map(|(idx, _)| idx).collect();
    if !out.contains(&force_idx) {
        out.push(force_idx);
    }
    out
}

fn edge_stats_v(
    drop: &[u8],
    x: usize,
    y0: usize,
    y1: usize,
    width: usize,
    screen_tol: usize,
) -> EdgeStats {
    if x <= screen_tol || x + screen_tol + 1 >= width {
        return EdgeStats {
            frac: 1.0,
            depth: SCREEN_EDGE_DEPTH,
            is_screen: true,
        };
    }
    let mut hits = 0usize;
    let mut sum = 0.0f64;
    for y in y0..y1 {
        let i = y * width + x;
        let mut d = drop[i];
        if x > 0 {
            d = d.max(drop[i - 1]);
        }
        if x + 1 < width {
            d = d.max(drop[i + 1]);
        }
        if d >= RIM_DROP_THRESH {
            hits += 1;
        }
        sum += f64::from(d.min(RIM_DROP_DEPTH_CAP));
    }
    let len = (y1 - y0).max(1) as f64;
    EdgeStats {
        frac: hits as f64 / len,
        depth: sum / len,
        is_screen: false,
    }
}

fn edge_stats_h(
    drop: &[u8],
    y: usize,
    x0: usize,
    x1: usize,
    height: usize,
    width: usize,
    screen_tol: usize,
) -> EdgeStats {
    if y <= screen_tol || y + screen_tol + 1 >= height {
        return EdgeStats {
            frac: 1.0,
            depth: SCREEN_EDGE_DEPTH,
            is_screen: true,
        };
    }
    let mut hits = 0usize;
    let mut sum = 0.0f64;
    for x in x0..x1 {
        let i = y * width + x;
        let mut d = drop[i];
        if y > 0 {
            d = d.max(drop[i - width]);
        }
        if y + 1 < height {
            d = d.max(drop[i + width]);
        }
        if d >= RIM_DROP_THRESH {
            hits += 1;
        }
        sum += f64::from(d.min(RIM_DROP_DEPTH_CAP));
    }
    let len = (x1 - x0).max(1) as f64;
    EdgeStats {
        frac: hits as f64 / len,
        depth: sum / len,
        is_screen: false,
    }
}

/// Detect the FF14 area-map window in a single packed RGB24 image.
///
/// Axes larger than `480x270` are box-area downscaled to fit within `480x270` without upscaling
/// shorter axes; smaller images (`>= 32x32`) run natively with scale-proportional offsets.
pub fn detect_areamap_in_rgb(rgb: &[u8], height: usize, width: usize) -> Option<AreaMapDetection> {
    if height < MIN_DETECT_DIM || width < MIN_DETECT_DIM {
        return None;
    }
    let rgb_len = height.checked_mul(width)?.checked_mul(3)?;
    if rgb.len() < rgb_len {
        return None;
    }

    let dst_h = height.min(AREAMAP_WORK_H);
    let dst_w = width.min(AREAMAP_WORK_W);
    let scaled;
    let (work_rgb, h, w): (&[u8], usize, usize) = if dst_h != height || dst_w != width {
        scaled = downscale_rgb_area(rgb, height, width, dst_h, dst_w);
        if scaled.is_empty() {
            return None;
        }
        (&scaled, dst_h, dst_w)
    } else {
        (&rgb[..rgb_len], height, width)
    };

    let px_count = h * w;
    let mut parch = vec![0u8; px_count];
    let mut white = vec![0u8; px_count];
    for (i, px) in work_rgb.as_chunks::<3>().0.iter().enumerate() {
        let (r, g, b) = (px[0], px[1], px[2]);
        if is_parchment_rgb(r, g, b) {
            parch[i] = 1;
        }
        let mx = r.max(g).max(b);
        let mn = r.min(g).min(b);
        if mx > WHITE_MAX_THRESH && u32::from(mx - mn) * 100 < u32::from(mx) * WHITE_SAT_MAX_PCT {
            white[i] = 1;
        }
    }
    let gray = cvt_rgb_to_gray_u8(work_rgb);

    let sx = (w as f64 / AREAMAP_WORK_W as f64).max(0.25);
    let sy = (h as f64 / AREAMAP_WORK_H as f64).max(0.25);
    let dx1 = scale_offset(3.0, sx);
    let dx2 = scale_offset(5.0, sx).max(dx1 + 1);
    let dx3 = scale_offset(6.0, sx).max(dx2 + 1);
    let dy1 = scale_offset(3.0, sy);
    let dy2 = scale_offset(5.0, sy).max(dy1 + 1);
    let dy3 = scale_offset(6.0, sy).max(dy2 + 1);

    let px1 = scale_offset(4.0, sx);
    let px2 = scale_offset(7.0, sx).max(px1 + 1);
    let px3 = scale_offset(10.0, sx).max(px2 + 1);
    let py1 = scale_offset(4.0, sy);
    let py2 = scale_offset(7.0, sy).max(py1 + 1);
    let py3 = scale_offset(10.0, sy).max(py2 + 1);

    let mut drop_l = vec![0u8; px_count];
    let mut drop_r = vec![0u8; px_count];
    let mut drop_t = vec![0u8; px_count];
    let mut drop_b = vec![0u8; px_count];
    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let idx = row + x;
            let g0 = gray[idx];
            if x + dx3 < w {
                let g_in = gray[idx + dx1].max(gray[idx + dx2]).max(gray[idx + dx3]);
                drop_l[idx] = g_in.saturating_sub(g0);
            }
            if x >= dx3 {
                let g_in = gray[idx - dx1].max(gray[idx - dx2]).max(gray[idx - dx3]);
                drop_r[idx] = g_in.saturating_sub(g0);
            }
            if y + dy3 < h {
                let g_in = gray[idx + dy1 * w]
                    .max(gray[idx + dy2 * w])
                    .max(gray[idx + dy3 * w]);
                drop_t[idx] = g_in.saturating_sub(g0);
            }
            if y >= dy3 {
                let g_in = gray[idx - dy1 * w]
                    .max(gray[idx - dy2 * w])
                    .max(gray[idx - dy3 * w]);
                drop_b[idx] = g_in.saturating_sub(g0);
            }
        }
    }

    let p_ii = build_integral(&parch, h, w);
    let w_ii = build_integral(&white, h, w);
    let stride = w + 1;

    let mut col_score_l = vec![0.0f64; w];
    let mut col_score_r = vec![0.0f64; w];
    for x in 0..w {
        let mut s_l = 0.0f64;
        let mut s_r = 0.0f64;
        for y in 0..h {
            let idx = y * w + x;
            if x + px3 < w && (parch[idx + px1] | parch[idx + px2] | parch[idx + px3]) != 0 {
                let nb = (if x > 0 { drop_l[idx - 1] } else { 0 }).max(if x + 1 < w {
                    drop_l[idx + 1]
                } else {
                    0
                });
                let d = drop_l[idx].saturating_add(nb / 2);
                if d >= RIM_DROP_THRESH {
                    s_l += f64::from(d.min(RIM_DROP_SCORE_CAP));
                }
            }
            if x >= px3 && (parch[idx - px1] | parch[idx - px2] | parch[idx - px3]) != 0 {
                let nb = (if x > 0 { drop_r[idx - 1] } else { 0 }).max(if x + 1 < w {
                    drop_r[idx + 1]
                } else {
                    0
                });
                let d = drop_r[idx].saturating_add(nb / 2);
                if d >= RIM_DROP_THRESH {
                    s_r += f64::from(d.min(RIM_DROP_SCORE_CAP));
                }
            }
        }
        col_score_l[x] = s_l;
        col_score_r[x] = s_r;
    }

    let mut row_score_t = vec![0.0f64; h];
    let mut row_score_b = vec![0.0f64; h];
    for y in 0..h {
        let row = y * w;
        let mut s_t = 0.0f64;
        let mut s_b = 0.0f64;
        for x in 0..w {
            let idx = row + x;
            if y + py3 < h
                && (parch[idx + py1 * w] | parch[idx + py2 * w] | parch[idx + py3 * w]) != 0
            {
                let nb = (if y > 0 { drop_t[idx - w] } else { 0 }).max(if y + 1 < h {
                    drop_t[idx + w]
                } else {
                    0
                });
                let d = drop_t[idx].saturating_add(nb / 2);
                if d >= RIM_DROP_THRESH {
                    s_t += f64::from(d.min(RIM_DROP_SCORE_CAP));
                }
            }
            if y >= py3 && (parch[idx - py1 * w] | parch[idx - py2 * w] | parch[idx - py3 * w]) != 0
            {
                let nb = (if y > 0 { drop_b[idx - w] } else { 0 }).max(if y + 1 < h {
                    drop_b[idx + w]
                } else {
                    0
                });
                let d = drop_b[idx].saturating_add(nb / 2);
                if d >= RIM_DROP_THRESH {
                    s_b += f64::from(d.min(RIM_DROP_SCORE_CAP));
                }
            }
        }
        row_score_t[y] = s_t;
        row_score_b[y] = s_b;
    }

    let nms_r_x = (PEAK_NMS_RADIUS_AT_REF * sx).round().max(2.0) as usize;
    let nms_r_y = (PEAK_NMS_RADIUS_AT_REF * sy).round().max(2.0) as usize;
    let min_col_peak = PEAK_MIN_SCORE_AT_REF * (h as f64 / AREAMAP_WORK_H as f64);
    let min_row_peak = PEAK_MIN_SCORE_AT_REF * (w as f64 / AREAMAP_WORK_W as f64);

    let xs_l = top_peaks(&col_score_l, min_col_peak, nms_r_x, PEAK_TOP_K, 0, true);
    let xs_r = top_peaks(
        &col_score_r,
        min_col_peak,
        nms_r_x,
        PEAK_TOP_K,
        w - 1,
        false,
    );
    let ys_t = top_peaks(&row_score_t, min_row_peak, nms_r_y, PEAK_TOP_K, 0, true);
    let ys_b = top_peaks(
        &row_score_b,
        min_row_peak,
        nms_r_y,
        PEAK_TOP_K,
        h - 1,
        false,
    );

    let pad_x = scale_offset(2.0, sx);
    let pad_y = scale_offset(2.0, sy);
    let screen_tol_x = (SCREEN_EDGE_TOL_AT_REF * sx).round() as usize;
    let screen_tol_y = (SCREEN_EDGE_TOL_AT_REF * sy).round() as usize;
    let wf = w as f64;
    let hf = h as f64;
    let img_area = wf * hf;

    let mut best: Option<AreaMapDetection> = None;
    for &x0 in &xs_l {
        for &x1 in &xs_r {
            if x1 <= x0 {
                continue;
            }
            let box_w = (x1 - x0 + 1).min(w - x0);
            let box_wf = box_w as f64;
            if box_wf < wf * MIN_WIDTH_FRAC || box_wf > wf * MAX_WIDTH_FRAC {
                continue;
            }
            for &y0 in &ys_t {
                for &y1 in &ys_b {
                    if y1 <= y0 {
                        continue;
                    }
                    let box_h = (y1 - y0 + 1).min(h - y0);
                    let box_hf = box_h as f64;
                    if box_hf < hf * MIN_HEIGHT_FRAC || box_hf > hf * MAX_HEIGHT_FRAC {
                        continue;
                    }
                    let area_frac = (box_wf * box_hf) / img_area;
                    if area_frac < MIN_AREA_FRAC {
                        continue;
                    }
                    let ar = box_wf / box_hf;
                    if !(MIN_ASPECT_RATIO..=MAX_ASPECT_RATIO).contains(&ar) {
                        continue;
                    }

                    let ix0 = (x0 + pad_x).min(x1 - 1);
                    let ix1 = x1.saturating_sub(pad_x).max(ix0 + 1);
                    let iy0 = (y0 + pad_y).min(y1 - 1);
                    let iy1 = y1.saturating_sub(pad_y).max(iy0 + 1);
                    let i_area = ((ix1 - ix0) * (iy1 - iy0)) as f64;
                    let p_ratio = rect_sum(&p_ii, stride, ix0, iy0, ix1, iy1) as f64 / i_area;
                    if p_ratio < MIN_PARCHMENT_RATIO {
                        continue;
                    }
                    let w_ratio = rect_sum(&w_ii, stride, ix0, iy0, ix1, iy1) as f64 / i_area;
                    if w_ratio > MAX_WHITE_RATIO {
                        continue;
                    }

                    let cw = (((ix1 - ix0) as f64 * CORNER_QUADRANT_FRAC).floor() as usize)
                        .max(2)
                        .min(ix1 - ix0);
                    let ch = (((iy1 - iy0) as f64 * CORNER_QUADRANT_FRAC).floor() as usize)
                        .max(2)
                        .min(iy1 - iy0);
                    let c_area = (cw * ch) as f64;
                    let mut corners = [
                        rect_sum(&p_ii, stride, ix0, iy0, ix0 + cw, iy0 + ch) as f64 / c_area,
                        rect_sum(&p_ii, stride, ix1 - cw, iy0, ix1, iy0 + ch) as f64 / c_area,
                        rect_sum(&p_ii, stride, ix0, iy1 - ch, ix0 + cw, iy1) as f64 / c_area,
                        rect_sum(&p_ii, stride, ix1 - cw, iy1 - ch, ix1, iy1) as f64 / c_area,
                    ];
                    corners.sort_by(|a, b| a.total_cmp(b));
                    if corners[1] < MIN_THIRD_CORNER_PARCHMENT {
                        continue;
                    }

                    let s_l = edge_stats_v(&drop_l, x0, y0, y1, w, screen_tol_x);
                    let s_r = edge_stats_v(&drop_r, x1, y0, y1, w, screen_tol_x);
                    let s_t = edge_stats_h(&drop_t, y0, x0, x1, h, w, screen_tol_y);
                    let s_b = edge_stats_h(&drop_b, y1, x0, x1, h, w, screen_tol_y);
                    // Reject forced screen-edge candidates when parchment does not reach that edge.
                    if s_l.is_screen {
                        let sx1 = (x0 + pad_x).min(ix1).max(x0 + 1);
                        let strip = rect_sum(&p_ii, stride, x0, iy0, sx1, iy1) as f64
                            / ((sx1 - x0) * (iy1 - iy0)) as f64;
                        if strip < SCREEN_EDGE_MIN_PARCHMENT {
                            continue;
                        }
                    }
                    if s_r.is_screen {
                        let sx0 = (x1 + 1).saturating_sub(pad_x).max(ix0).min(x1);
                        let strip = rect_sum(&p_ii, stride, sx0, iy0, x1 + 1, iy1) as f64
                            / ((x1 + 1 - sx0) * (iy1 - iy0)) as f64;
                        if strip < SCREEN_EDGE_MIN_PARCHMENT {
                            continue;
                        }
                    }
                    if s_t.is_screen {
                        let sy1 = (y0 + pad_y).min(iy1).max(y0 + 1);
                        let strip = rect_sum(&p_ii, stride, ix0, y0, ix1, sy1) as f64
                            / ((ix1 - ix0) * (sy1 - y0)) as f64;
                        if strip < SCREEN_EDGE_MIN_PARCHMENT {
                            continue;
                        }
                    }
                    if s_b.is_screen {
                        let sy0 = (y1 + 1).saturating_sub(pad_y).max(iy0).min(y1);
                        let strip = rect_sum(&p_ii, stride, ix0, sy0, ix1, y1 + 1) as f64
                            / ((ix1 - ix0) * (y1 + 1 - sy0)) as f64;
                        if strip < SCREEN_EDGE_MIN_PARCHMENT {
                            continue;
                        }
                    }
                    let all_sides = [s_l, s_r, s_t, s_b];

                    let mut real_count = 0usize;
                    let mut d_real_min = f64::INFINITY;
                    let mut d_real_sum = 0.0f64;
                    for s in all_sides {
                        if !s.is_screen {
                            real_count += 1;
                            d_real_min = d_real_min.min(s.depth);
                            d_real_sum += s.depth;
                        }
                    }
                    if real_count < MIN_REAL_SIDES {
                        continue;
                    }

                    let mut fracs = [s_l.frac, s_r.frac, s_t.frac, s_b.frac];
                    fracs.sort_by(|a, b| a.total_cmp(b));
                    let f_mean = (fracs[0] + fracs[1] + fracs[2] + fracs[3]) * 0.25;
                    let d_real_mean = d_real_sum / real_count as f64;
                    if fracs[0] < MIN_RIM_FRAC_WORST
                        || fracs[1] < MIN_RIM_FRAC_SECOND
                        || f_mean < MIN_RIM_FRAC_MEAN
                        || d_real_min < MIN_REAL_RIM_DEPTH
                        || d_real_mean < MIN_MEAN_REAL_RIM_DEPTH
                    {
                        continue;
                    }

                    let depth_term = (d_real_mean / RIM_DEPTH_NORM).min(1.0);
                    let score =
                        p_ratio * p_ratio * f_mean * f_mean * fracs[0] * (0.5 + 0.5 * depth_term);
                    if best.is_none_or(|b| score > b.score) {
                        best = Some(AreaMapDetection {
                            x: x0 as f64 / wf,
                            y: y0 as f64 / hf,
                            w: box_wf / wf,
                            h: box_hf / hf,
                            score,
                        });
                    }
                }
            }
        }
    }
    best
}

/// Detect the area-map region from a temporal median of RGB24 frames (requires `>= 3` frames).
pub fn detect_areamap_seed(
    frames: &[&[u8]],
    height: usize,
    width: usize,
) -> Option<AreaMapDetection> {
    if frames.len() < 3 || height < MIN_DETECT_DIM || width < MIN_DETECT_DIM {
        return None;
    }
    let rgb_len = height.checked_mul(width)?.checked_mul(3)?;
    if frames.iter().any(|f| f.len() < rgb_len) {
        return None;
    }
    let dst_h = height.min(AREAMAP_WORK_H);
    let dst_w = width.min(AREAMAP_WORK_W);
    if dst_h != height || dst_w != width {
        let downscaled: Vec<Vec<u8>> = frames
            .iter()
            .map(|f| downscale_rgb_area(&f[..rgb_len], height, width, dst_h, dst_w))
            .collect();
        if downscaled.iter().any(Vec::is_empty) {
            return None;
        }
        let refs: Vec<&[u8]> = downscaled.iter().map(Vec::as_slice).collect();
        let med = temporal_median_rgb(&refs, dst_h, dst_w);
        detect_areamap_in_rgb(&med, dst_h, dst_w)
    } else {
        let med = temporal_median_rgb(frames, height, width);
        detect_areamap_in_rgb(&med, height, width)
    }
}

/// IoU between two `(x, y, w, h)` rectangles.
pub fn iou_xywh(a: (f64, f64, f64, f64), b: (f64, f64, f64, f64)) -> f64 {
    let (ax0, ay0, aw, ah) = a;
    let (bx0, by0, bw, bh) = b;
    let ix = (ax0 + aw).min(bx0 + bw) - ax0.max(bx0);
    let iy = (ay0 + ah).min(by0 + bh) - ay0.max(by0);
    let inter = ix.max(0.0) * iy.max(0.0);
    let union = aw * ah + bw * bh - inter;
    if union > 0.0 {
        inter / union
    } else {
        0.0
    }
}

fn compute_window_timestamps(
    start_time: f64,
    end_time: f64,
    options: &ResolveMatchRegionsOptions,
) -> Vec<Vec<f64>> {
    let windows = options.windows;
    let fpw = options.frames_per_window;
    if windows == 0
        || fpw == 0
        || !start_time.is_finite()
        || !end_time.is_finite()
        || end_time < start_time
        || end_time < 0.0
    {
        return Vec::new();
    }
    let start_time = start_time.max(0.0);
    let mut usable_start = start_time + options.edge_margin;
    let mut usable_end = end_time - options.edge_margin;
    let min_usable_span = windows.saturating_mul(fpw) as f64 * 2.0;
    if usable_end - usable_start < min_usable_span {
        usable_start = start_time;
        usable_end = end_time;
    }
    let centers: Vec<f64> = if windows == 1 {
        vec![(usable_start + usable_end) / 2.0]
    } else {
        let step = (usable_end - usable_start) / (windows - 1) as f64;
        (0..windows)
            .map(|i| usable_start + i as f64 * step)
            .collect()
    };

    let half_span = (fpw - 1) as f64 * 2.0;
    centers
        .into_iter()
        .map(|center| {
            let ts_start = (center - half_span / 2.0).max(start_time);
            let ts_end = (center + half_span / 2.0).min(end_time);
            if fpw == 1 {
                vec![center]
            } else {
                (0..fpw)
                    .map(|i| ts_start + i as f64 * (ts_end - ts_start) / (fpw - 1) as f64)
                    .collect()
            }
        })
        .collect()
}

fn resolve_single_match_with_min_bytes<P, D>(
    match_spec: (usize, f64, f64),
    window_ts: Vec<Vec<f64>>,
    options: &ResolveMatchRegionsOptions,
    min_frame_bytes: usize,
    probe_fn: &mut P,
    detect_fn: &mut D,
) -> (Option<MatchRegionResult>, Vec<String>)
where
    P: FnMut(f64) -> Option<Vec<u8>>,
    D: FnMut(&[&[u8]]) -> Option<AreaMapDetection>,
{
    let (match_index, start_time, end_time) = match_spec;
    let mut warn_msgs = Vec::new();
    if window_ts.is_empty() {
        warn_msgs.push(format!(
            "match {match_index}: invalid timestamp range ({start_time}..{end_time}) -- skipped"
        ));
        return (None, warn_msgs);
    }
    let windows = options.windows;
    let majority_thresh = windows.div_ceil(2);
    let mut valid_results: Vec<AreaMapDetection> = Vec::new();
    for timestamps in window_ts {
        let mut owned_frames: Vec<Vec<u8>> = Vec::new();
        for t in timestamps {
            if let Some(raw) = probe_fn(t) {
                if raw.len() >= min_frame_bytes {
                    owned_frames.push(raw);
                }
            }
        }
        let refs: Vec<&[u8]> = owned_frames.iter().map(Vec::as_slice).collect();
        if let Some(det) = detect_fn(&refs) {
            valid_results.push(det);
        }
    }

    let valid_count = valid_results.len();
    if valid_count == 0 {
        warn_msgs.push(format!(
            "match {match_index}: all {windows} windows produced no detection -- skipped"
        ));
        return (None, warn_msgs);
    }

    let mut best_cluster: Vec<AreaMapDetection> = Vec::new();
    for (i, &seed) in valid_results.iter().enumerate() {
        let mut cluster = vec![seed];
        let seed_box = (seed.x, seed.y, seed.w, seed.h);
        for (j, &other) in valid_results.iter().enumerate() {
            if i == j {
                continue;
            }
            if iou_xywh(seed_box, (other.x, other.y, other.w, other.h)) >= options.iou_cluster {
                cluster.push(other);
            }
        }
        if cluster.len() > best_cluster.len() {
            best_cluster = cluster;
        }
    }

    if best_cluster.len() < majority_thresh {
        warn_msgs.push(format!(
            "match {match_index}: no majority cluster (best={}/{windows}) -- skipped",
            best_cluster.len()
        ));
        return (None, warn_msgs);
    }

    let mut xs: Vec<f64> = best_cluster.iter().map(|r| r.x).collect();
    let mut ys: Vec<f64> = best_cluster.iter().map(|r| r.y).collect();
    let mut ws: Vec<f64> = best_cluster.iter().map(|r| r.w).collect();
    let mut hs: Vec<f64> = best_cluster.iter().map(|r| r.h).collect();
    let confidence = best_cluster.len() as f64 / valid_count as f64;
    let scattered = best_cluster.len() < valid_count;
    if scattered {
        warn_msgs.push(format!(
            "match {match_index}: {} window(s) outside cluster -- possible map movement",
            valid_count - best_cluster.len()
        ));
    }
    let region = CaptureRegion {
        x: median_f64_slice(&mut xs),
        y: median_f64_slice(&mut ys),
        w: median_f64_slice(&mut ws),
        h: median_f64_slice(&mut hs),
        confidence,
        source: "auto".to_string(),
    }
    .clamp();
    (
        Some(MatchRegionResult {
            match_index,
            region,
            scattered,
        }),
        warn_msgs,
    )
}

fn resolve_match_regions_with_min_bytes<P, D>(
    matches: &[(usize, f64, f64)],
    options: &ResolveMatchRegionsOptions,
    min_frame_bytes: usize,
    mut probe_fn: P,
    mut detect_fn: D,
) -> (Vec<MatchRegionResult>, Vec<String>)
where
    P: FnMut(f64) -> Option<Vec<u8>>,
    D: FnMut(&[&[u8]]) -> Option<AreaMapDetection>,
{
    let mut results = Vec::new();
    let mut warn_msgs = Vec::new();
    if options.windows == 0 || options.frames_per_window == 0 {
        return (results, warn_msgs);
    }

    for &match_spec in matches {
        let (_, start_time, end_time) = match_spec;
        let window_ts = compute_window_timestamps(start_time, end_time, options);
        let (m_res, mut m_warns) = resolve_single_match_with_min_bytes(
            match_spec,
            window_ts,
            options,
            min_frame_bytes,
            &mut probe_fn,
            &mut detect_fn,
        );
        if let Some(res) = m_res {
            results.push(res);
        }
        warn_msgs.append(&mut m_warns);
    }
    (results, warn_msgs)
}

/// Per-match windowed consensus with injectable `probe_fn` and `detect_fn`.
///
/// Requires each probed frame to contain at least `AREAMAP_FRAME_H * AREAMAP_FRAME_W * 3` bytes.
pub fn resolve_match_regions_with<P, D>(
    matches: &[(usize, f64, f64)],
    options: &ResolveMatchRegionsOptions,
    probe_fn: P,
    detect_fn: D,
) -> (Vec<MatchRegionResult>, Vec<String>)
where
    P: FnMut(f64) -> Option<Vec<u8>>,
    D: FnMut(&[&[u8]]) -> Option<AreaMapDetection>,
{
    resolve_match_regions_with_min_bytes(
        matches,
        options,
        AREAMAP_FRAME_H * AREAMAP_FRAME_W * 3,
        probe_fn,
        detect_fn,
    )
}

/// Production entry point probing `480x270` RGB frames in parallel via FFmpeg and running
/// appearance-based area-map detection per match.
pub fn resolve_match_regions(
    video_path: &Path,
    matches: &[(usize, f64, f64)],
    options: &ResolveMatchRegionsOptions,
) -> (Vec<MatchRegionResult>, Vec<String>) {
    if options.windows == 0 || options.frames_per_window == 0 {
        return (Vec::new(), Vec::new());
    }
    let source = FfmpegFrameSource::new(video_path.to_path_buf());
    let work_bytes = AREAMAP_WORK_H * AREAMAP_WORK_W * 3;
    let mut results = Vec::new();
    let mut warn_msgs = Vec::new();

    for &(match_index, start_time, end_time) in matches {
        let window_ts = compute_window_timestamps(start_time, end_time, options);
        if window_ts.is_empty() {
            warn_msgs.push(format!(
                "match {match_index}: invalid timestamp range ({start_time}..{end_time}) -- skipped"
            ));
            continue;
        }
        let flat_ts: Vec<f64> = window_ts.iter().flatten().copied().collect();
        let mut frames: Vec<Option<Vec<u8>>> = vec![None; flat_ts.len()];
        let workers = AREAMAP_PROBE_WORKERS.min(flat_ts.len()).max(1);
        let next_idx = AtomicUsize::new(0);
        let outcomes = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..workers)
                .map(|_| {
                    let source = &source;
                    let flat_ts = &flat_ts;
                    let next_idx = &next_idx;
                    scope.spawn(move || {
                        let mut local = Vec::new();
                        let mut first_err: Option<String> = None;
                        loop {
                            let idx = next_idx.fetch_add(1, Ordering::Relaxed);
                            if idx >= flat_ts.len() {
                                break;
                            }
                            match source.probe_rgb_scaled(
                                flat_ts[idx],
                                AREAMAP_WORK_W,
                                AREAMAP_WORK_H,
                            ) {
                                Ok(frame) => local.push((idx, frame)),
                                Err(err) => {
                                    if first_err.is_none() {
                                        first_err = Some(err.message().to_string());
                                    }
                                    local.push((idx, None));
                                }
                            }
                        }
                        (local, first_err)
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join()).collect::<Vec<_>>()
        });
        let mut first_probe_err: Option<String> = None;
        for outcome in outcomes {
            match outcome {
                Ok((batch, worker_err)) => {
                    if first_probe_err.is_none() {
                        first_probe_err = worker_err;
                    }
                    for (idx, frame) in batch {
                        frames[idx] = frame;
                    }
                }
                Err(_) => {
                    warn_msgs.push(format!("match {match_index}: frame-probe worker panicked"));
                }
            }
        }
        if let Some(err_msg) = first_probe_err {
            warn_msgs.push(format!(
                "match {match_index}: frame-probe error ({err_msg})"
            ));
        }

        let mut cursor = 0usize;
        let mut probe_cached = |_| {
            let item = frames.get_mut(cursor).and_then(Option::take);
            cursor += 1;
            item
        };
        let mut detect = |fs: &[&[u8]]| detect_areamap_seed(fs, AREAMAP_WORK_H, AREAMAP_WORK_W);
        let (m_res, mut m_warns) = resolve_single_match_with_min_bytes(
            (match_index, start_time, end_time),
            window_ts,
            options,
            work_bytes,
            &mut probe_cached,
            &mut detect,
        );
        if let Some(res) = m_res {
            results.push(res);
        }
        warn_msgs.append(&mut m_warns);
    }
    (results, warn_msgs)
}
