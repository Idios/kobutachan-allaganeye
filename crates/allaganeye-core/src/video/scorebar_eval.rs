//! Pure, I/O-free scorebar evaluation helpers (ports of pure functions in
//! `allaganeye/video/detector.py` and `allaganeye/video/scorebar.py`).

use crate::video::capture_region::CaptureRegion;
use crate::video::image_ops::{cvt_rgb_to_gray_u8, cvt_rgb_to_hsv_sv_u8, sobel_3x3_f64};
use crate::video::probe_state::PresenceState;

pub const SAMPLE_WIDTH: usize = 320;
pub const SAMPLE_HEIGHT: usize = 180;
pub const FRAME_SIZE: usize = SAMPLE_WIDTH * SAMPLE_HEIGHT;

pub const SCOREBAR_ROI_X_START: f64 = 0.35;
pub const SCOREBAR_ROI_X_END: f64 = 0.65;
pub const SCOREBAR_ROI_Y_START: f64 = 0.0;
pub const SCOREBAR_ROI_Y_END: f64 = 0.04;

pub const SCOREBAR_CHANNEL_STD_THRESHOLD: f64 = 15.0;
pub const SCOREBAR_MIN_SECONDARY_STD: f64 = 12.0;
pub const SCOREBAR_EDGE_THRESHOLD: f64 = 8.0;

pub const SCOREBAR_V2_PROBE_WIDTH: usize = 1920;
pub const SCOREBAR_V2_PROBE_HEIGHT: usize = 1080;
/// Top rows of a 1920x1080 RGB24 frame covering all V2 scorebar and emblem checks.
pub const SCOREBAR_V2_TOP_STRIP_HEIGHT: usize = SCOREBAR_SCAN_Y_END;

pub const EMBLEM_POSITIONS: [(&str, usize, usize, usize, usize); 3] = [
    ("left", 600, 2, 665, 40),
    ("center", 828, 22, 862, 42),
    ("right", 1263, 2, 1318, 40),
];

pub const EMBLEM_RELATIVE_POSITIONS: [(&str, f64, f64, usize, usize); 3] = [
    ("left", 0.0455, 0.0453, 2, 40),
    ("center", 0.3427, 0.0237, 22, 42),
    ("right", 0.9638, 0.0384, 2, 40),
];

pub const EMBLEM_SAT_THRESHOLD: f64 = 70.0;
pub const EMBLEM_EDGE_THRESHOLD: f64 = 40.0;

pub const SCOREBAR_SCAN_Y_START: usize = 0;
pub const SCOREBAR_SCAN_Y_END: usize = 45;
pub const SCOREBAR_SCAN_SAT_THRESHOLD: u8 = 80;
pub const SCOREBAR_SCAN_VAL_THRESHOLD: u8 = 60;
pub const SCOREBAR_SCAN_COL_RATIO: f64 = 0.30;
pub const SCOREBAR_SCAN_MIN_WIDTH_PX: usize = 500;
pub const SCOREBAR_SCAN_MAX_WIDTH_PX: usize = 1440;
pub const SCOREBAR_SCAN_MAX_GAP_PX: usize = 80;

pub const STATIC_SCREEN_MAD_THRESHOLD: f64 = 0.5;
pub const IN_MATCH_MAX_DURATION: f64 = 3.5;

/// Compute aspect-preserving height at [`SAMPLE_WIDTH`], rounded up to even.
pub fn scaled_height(src_width: u32, src_height: u32) -> usize {
    if src_width == 0 {
        return SAMPLE_HEIGHT;
    }
    let mut h = (SAMPLE_WIDTH as f64 * src_height as f64 / src_width as f64).round_ties_even() as usize;
    h += h % 2;
    h
}

/// Gap-merged saturated column runs `(x_left, x_right)` (inclusive) for an RGB band.
pub fn saturated_column_runs(rgb_band: &[u8], height: usize, width: usize) -> Vec<(usize, usize)> {
    let Some(px_count) = height.checked_mul(width) else {
        return Vec::new();
    };
    let Some(needed) = px_count.checked_mul(3) else {
        return Vec::new();
    };
    if height == 0 || width == 0 || rgb_band.len() < needed {
        return Vec::new();
    }
    let (sat, val) = cvt_rgb_to_hsv_sv_u8(&rgb_band[..needed]);
    let mut col_sat = vec![false; width];
    for (x, slot) in col_sat.iter_mut().enumerate() {
        let mut count = 0usize;
        for y in 0..height {
            let idx = y * width + x;
            if sat[idx] > SCOREBAR_SCAN_SAT_THRESHOLD && val[idx] > SCOREBAR_SCAN_VAL_THRESHOLD {
                count += 1;
            }
        }
        *slot = (count as f64 / height as f64) >= SCOREBAR_SCAN_COL_RATIO;
    }

    let mut raw_runs: Vec<(usize, usize)> = Vec::new();
    let mut i = 0;
    while i < width {
        if col_sat[i] {
            let mut j = i;
            while j < width && col_sat[j] {
                j += 1;
            }
            raw_runs.push((i, j - 1));
            i = j;
        } else {
            i += 1;
        }
    }
    if raw_runs.is_empty() {
        return Vec::new();
    }

    let mut merged = vec![raw_runs[0]];
    for (start, end) in raw_runs.into_iter().skip(1) {
        let last = merged.last_mut().expect("non-empty");
        if start - last.1 - 1 <= SCOREBAR_SCAN_MAX_GAP_PX {
            last.1 = end;
        } else {
            merged.push((start, end));
        }
    }
    merged
}

/// Compute `(mean_sat_of_bright_pixels, sobel_edge_density)` for a packed RGB region.
pub fn emblem_metrics(rgb_region: &[u8], height: usize, width: usize) -> (f64, f64) {
    let Some(px_count) = height.checked_mul(width) else {
        return (0.0, 0.0);
    };
    let Some(needed) = px_count.checked_mul(3) else {
        return (0.0, 0.0);
    };
    if height == 0 || width == 0 || rgb_region.len() < needed {
        return (0.0, 0.0);
    }
    let slice = &rgb_region[..needed];
    let (sat, val) = cvt_rgb_to_hsv_sv_u8(slice);
    let gray = cvt_rgb_to_gray_u8(slice);

    let mut bright_count = 0usize;
    let mut sat_sum = 0f64;
    for i in 0..px_count {
        if val[i] > 30 {
            bright_count += 1;
            sat_sum += f64::from(sat[i]);
        }
    }
    let mean_sat = if bright_count > 5 {
        sat_sum / bright_count as f64
    } else {
        0.0
    };

    let (sx, sy) = sobel_3x3_f64(&gray, height, width);
    let mut edge_sum = 0.0f64;
    for i in 0..px_count {
        edge_sum += (sx[i] * sx[i] + sy[i] * sy[i]).sqrt();
    }
    (mean_sat, edge_sum / px_count as f64)
}

/// Detect inclusive horizontal extent `(x_left, x_right)` of the centered FL scorebar
/// from a packed `1920 x strip_height` RGB24 top strip (`strip_height >= SCOREBAR_V2_TOP_STRIP_HEIGHT`).
pub fn find_scorebar_horizontal_range_in_strip(
    raw_rgb: &[u8],
    strip_height: usize,
) -> Option<(usize, usize)> {
    if strip_height < SCOREBAR_V2_TOP_STRIP_HEIGHT {
        return None;
    }
    let min_bytes = SCOREBAR_V2_PROBE_WIDTH
        .checked_mul(strip_height)?
        .checked_mul(3)?;
    if raw_rgb.len() < min_bytes {
        return None;
    }
    let row_bytes = SCOREBAR_V2_PROBE_WIDTH * 3;
    let top = &raw_rgb[SCOREBAR_SCAN_Y_START * row_bytes..SCOREBAR_SCAN_Y_END * row_bytes];
    let band_h = SCOREBAR_SCAN_Y_END - SCOREBAR_SCAN_Y_START;
    let merged = saturated_column_runs(top, band_h, SCOREBAR_V2_PROBE_WIDTH);
    let center_x = SCOREBAR_V2_PROBE_WIDTH / 2;
    let center_run = merged.into_iter().find(|&(s, e)| s <= center_x && center_x <= e)?;
    let span_width = center_run.1 - center_run.0 + 1;
    if !(SCOREBAR_SCAN_MIN_WIDTH_PX..=SCOREBAR_SCAN_MAX_WIDTH_PX).contains(&span_width) {
        return None;
    }
    Some(center_run)
}

/// Detect inclusive horizontal extent `(x_left, x_right)` of the centered FL scorebar (#522/#803).
pub fn find_scorebar_horizontal_range(raw_rgb: &[u8]) -> Option<(usize, usize)> {
    let frame_bytes = SCOREBAR_V2_PROBE_WIDTH * SCOREBAR_V2_PROBE_HEIGHT * 3;
    if raw_rgb.len() < frame_bytes {
        return None;
    }
    find_scorebar_horizontal_range_in_strip(raw_rgb, SCOREBAR_V2_PROBE_HEIGHT)
}

/// Evaluate the 3-point GC-emblem AND check on `positions` `(name, x1, y1, x2, y2)`.
pub fn emblem_and_check(
    frame_rgb: &[u8],
    frame_h: usize,
    frame_w: usize,
    positions: &[(&str, usize, usize, usize, usize)],
) -> bool {
    let Some(px_count) = frame_h.checked_mul(frame_w) else {
        return false;
    };
    let Some(needed) = px_count.checked_mul(3) else {
        return false;
    };
    if frame_rgb.len() < needed {
        return false;
    }
    for &(_name, raw_x1, raw_y1, raw_x2, raw_y2) in positions {
        let x1 = raw_x1.min(frame_w);
        let x2 = raw_x2.min(frame_w);
        let y1 = raw_y1.min(frame_h);
        let y2 = raw_y2.min(frame_h);
        if x2 <= x1 || y2 <= y1 {
            return false;
        }
        let rh = y2 - y1;
        let rw = x2 - x1;
        let mut region = Vec::with_capacity(rh * rw * 3);
        for y in y1..y2 {
            let start = (y * frame_w + x1) * 3;
            let end = (y * frame_w + x2) * 3;
            region.extend_from_slice(&frame_rgb[start..end]);
        }
        let (mean_sat, edge_density) = emblem_metrics(&region, rh, rw);
        if mean_sat <= EMBLEM_SAT_THRESHOLD || edge_density <= EMBLEM_EDGE_THRESHOLD {
            return false;
        }
    }
    true
}

/// Two-path OR scorebar V2 detection on a packed `1920 x strip_height` RGB24 top strip.
///
/// Returns `None` when `raw_rgb` is `None`, `strip_height < SCOREBAR_V2_TOP_STRIP_HEIGHT`,
/// or the slice is shorter than `1920 * strip_height * 3` bytes.
pub fn has_scorebar_v2_top_strip(raw_rgb: Option<&[u8]>, strip_height: usize) -> Option<bool> {
    let raw = raw_rgb?;
    if strip_height < SCOREBAR_V2_TOP_STRIP_HEIGHT {
        return None;
    }
    let min_bytes = SCOREBAR_V2_PROBE_WIDTH
        .checked_mul(strip_height)?
        .checked_mul(3)?;
    if raw.len() < min_bytes {
        return None;
    }
    if emblem_and_check(raw, strip_height, SCOREBAR_V2_PROBE_WIDTH, &EMBLEM_POSITIONS) {
        return Some(true);
    }
    if let Some((x_left, x_right)) = find_scorebar_horizontal_range_in_strip(raw, strip_height) {
        let bar_width = (x_right - x_left) as f64;
        let positions: Vec<(&str, usize, usize, usize, usize)> = EMBLEM_RELATIVE_POSITIONS
            .iter()
            .map(|&(name, cx_rel, hw_rel, y1, y2)| {
                let x1 = (x_left as f64 + cx_rel * bar_width - hw_rel * bar_width)
                    .max(0.0)
                    .min(SCOREBAR_V2_PROBE_WIDTH as f64) as usize;
                let x2 = (x_left as f64 + cx_rel * bar_width + hw_rel * bar_width)
                    .max(0.0)
                    .min(SCOREBAR_V2_PROBE_WIDTH as f64) as usize;
                (name, x1, y1, x2, y2)
            })
            .collect();
        if emblem_and_check(raw, strip_height, SCOREBAR_V2_PROBE_WIDTH, &positions) {
            return Some(true);
        }
    }
    Some(false)
}

/// Two-path OR scorebar V2 detection on a 1920x1080 RGB24 frame (#307/#522).
///
/// Returns `None` when `raw_rgb` is `None` or shorter than a full 1920x1080 RGB24 frame.
pub fn has_scorebar_v2(raw_rgb: Option<&[u8]>) -> Option<bool> {
    let raw = raw_rgb?;
    let frame_bytes = SCOREBAR_V2_PROBE_WIDTH * SCOREBAR_V2_PROBE_HEIGHT * 3;
    if raw.len() < frame_bytes {
        return None;
    }
    has_scorebar_v2_top_strip(Some(raw), SCOREBAR_V2_PROBE_HEIGHT)
}

/// V1 channel-std + horizontal-edge scorebar detector (fallback when V2 is unavailable).
pub fn has_scorebar_v1(raw_rgb: Option<&[u8]>, height: usize) -> Option<bool> {
    let raw = raw_rgb?;
    let needed = height.checked_mul(SAMPLE_WIDTH)?.checked_mul(3)?;
    if height == 0 || raw.len() < needed {
        return None;
    }
    let x1 = (SAMPLE_WIDTH as f64 * SCOREBAR_ROI_X_START) as usize;
    let x2 = (SAMPLE_WIDTH as f64 * SCOREBAR_ROI_X_END) as usize;
    let y1 = (height as f64 * SCOREBAR_ROI_Y_START) as usize;
    let y2 = (height as f64 * SCOREBAR_ROI_Y_END) as usize;
    if x2 <= x1 || y2 <= y1 {
        return Some(false);
    }
    let roi_h = y2 - y1;
    let roi_w = x2 - x1;
    let sec_w = roi_w / 3;
    if sec_w == 0 {
        return Some(false);
    }

    let mut total_sum = 0u64;
    let mut sec_sums = [[0u64; 3]; 3];
    let mut sec_counts = [0u64; 3];
    let mut max_edge = 0i16;
    for y in y1..y2 {
        let row_base = y * SAMPLE_WIDTH * 3;
        for dx in 0..roi_w {
            let idx = row_base + (x1 + dx) * 3;
            let r = raw[idx];
            let g = raw[idx + 1];
            let b = raw[idx + 2];
            total_sum += u64::from(r) + u64::from(g) + u64::from(b);
            let sec = if dx < sec_w {
                0
            } else if dx < 2 * sec_w {
                1
            } else {
                2
            };
            sec_sums[sec][0] += u64::from(r);
            sec_sums[sec][1] += u64::from(g);
            sec_sums[sec][2] += u64::from(b);
            sec_counts[sec] += 1;
            if dx + 1 < roi_w {
                let nidx = idx + 3;
                for c in 0..3 {
                    let diff = (i16::from(raw[nidx + c]) - i16::from(raw[idx + c])).abs();
                    if diff > max_edge {
                        max_edge = diff;
                    }
                }
            }
        }
    }

    let roi_brightness = total_sum as f64 / (roi_h * roi_w * 3) as f64;
    if !(20.0 < roi_brightness && roi_brightness < 140.0) {
        return Some(false);
    }

    let mut channel_stds = [0.0f64; 3];
    for c in 0..3 {
        let means = [
            sec_sums[0][c] as f64 / sec_counts[0] as f64,
            sec_sums[1][c] as f64 / sec_counts[1] as f64,
            sec_sums[2][c] as f64 / sec_counts[2] as f64,
        ];
        let avg = (means[0] + means[1] + means[2]) / 3.0;
        let var = means.iter().map(|m| (m - avg) * (m - avg)).sum::<f64>() / 3.0;
        channel_stds[c] = var.sqrt();
    }
    channel_stds.sort_by(|a, b| a.total_cmp(b));
    let max_channel_std = channel_stds[2];
    let secondary_std = channel_stds[1];
    if max_channel_std <= SCOREBAR_CHANNEL_STD_THRESHOLD {
        return Some(false);
    }
    if secondary_std <= SCOREBAR_MIN_SECONDARY_STD {
        return Some(false);
    }
    if f64::from(max_edge) <= SCOREBAR_EDGE_THRESHOLD {
        return Some(false);
    }
    Some(true)
}

/// Majority vote over optional booleans, ignoring `None` probe failures.
pub fn majority_scorebar(results: &[Option<bool>]) -> Option<bool> {
    let mut trues = 0usize;
    let mut valid = 0usize;
    for r in results.iter().flatten() {
        valid += 1;
        if *r {
            trues += 1;
        }
    }
    if valid == 0 {
        return None;
    }
    Some(trues >= valid.div_ceil(2))
}

/// Majority vote over [`PresenceState`], ignoring `Unknown` and `None` (#824).
pub fn majority_presence(states: &[Option<PresenceState>]) -> Option<bool> {
    let mut present = 0usize;
    let mut valid = 0usize;
    for state in states.iter().flatten() {
        match state {
            PresenceState::Present => {
                valid += 1;
                present += 1;
            }
            PresenceState::Absent => {
                valid += 1;
            }
            PresenceState::Unknown => {}
        }
    }
    if valid == 0 {
        return None;
    }
    Some(present >= valid.div_ceil(2))
}

/// Minimum mean absolute difference (MAD) across consecutive valid RGB frames inside ROI.
pub fn band_mad_min(
    raw_frames: &[Option<&[u8]>],
    height: usize,
    region: Option<&CaptureRegion>,
) -> Option<f64> {
    let needed = height.checked_mul(SAMPLE_WIDTH)?.checked_mul(3)?;
    if height == 0 {
        return None;
    }
    let valid: Vec<&[u8]> = raw_frames
        .iter()
        .filter_map(|opt| opt.filter(|buf| buf.len() >= needed))
        .collect();
    if valid.len() < 2 {
        return None;
    }
    let (x1, x2, y1, y2) = match region {
        None => (
            (SAMPLE_WIDTH as f64 * SCOREBAR_ROI_X_START) as usize,
            (SAMPLE_WIDTH as f64 * SCOREBAR_ROI_X_END) as usize,
            (height as f64 * SCOREBAR_ROI_Y_START) as usize,
            (height as f64 * SCOREBAR_ROI_Y_END) as usize,
        ),
        Some(r) => (
            (r.x * SAMPLE_WIDTH as f64).max(0.0).min(SAMPLE_WIDTH as f64) as usize,
            ((r.x + r.w) * SAMPLE_WIDTH as f64).max(0.0).min(SAMPLE_WIDTH as f64) as usize,
            (r.y * height as f64).max(0.0).min(height as f64) as usize,
            ((r.y + r.h) * height as f64).max(0.0).min(height as f64) as usize,
        ),
    };
    if x2 <= x1 || y2 <= y1 {
        return None;
    }
    let roi_bytes_per_row = (x2 - x1) * 3;
    let total_roi_bytes = (y2 - y1) * roi_bytes_per_row;
    let mut min_mad = f64::INFINITY;
    for pair in valid.windows(2) {
        let a = pair[0];
        let b = pair[1];
        let mut diff_sum = 0u64;
        for y in y1..y2 {
            let start = (y * SAMPLE_WIDTH + x1) * 3;
            let end = start + roi_bytes_per_row;
            for (&pa, &pb) in a[start..end].iter().zip(&b[start..end]) {
                diff_sum += u64::from(pa.abs_diff(pb));
            }
        }
        let mad = diff_sum as f64 / total_roi_bytes as f64;
        if mad < min_mad {
            min_mad = mad;
        }
    }
    Some(min_mad)
}

/// Return `true` when consecutive frames are nearly pixel-identical in the scorebar ROI.
pub fn is_static_from_frames(
    raw_frames: &[Option<&[u8]>],
    height: usize,
    region: Option<&CaptureRegion>,
) -> bool {
    band_mad_min(raw_frames, height, region).is_some_and(|m| m < STATIC_SCREEN_MAD_THRESHOLD)
}
