//! Area-map seed detection and per-match windowed consensus (port of `allaganeye/video/areamap.py`).

use std::path::Path;

use crate::video::capture_region::CaptureRegion;
use crate::video::frame_source::{FfmpegFrameSource, FrameSource};
use crate::video::image_ops::{
    canny_edges_u8, connected_components_8, cvt_rgb_to_gray_u8, morph_close_rect, morph_open_rect,
};

pub const AREAMAP_FRAME_W: usize = 1920;
pub const AREAMAP_FRAME_H: usize = 1080;

pub const A_STD_THRESH: f32 = 12.0;
pub const A_MIN_AREA_FRAC: f64 = 0.03;
pub const A_AR_MIN: f64 = 0.6;
pub const A_AR_MAX: f64 = 2.0;
pub const A_MIN_EDGE_DENSITY: f64 = 0.05;
pub const A_MAX_DIM_FRAC: f64 = 0.95;

pub const SEED_LUM_FLOOR: f64 = 105.0;
pub const SEED_LUM_CEIL: f64 = 175.0;
pub const SEED_STD_LUM_MAX: f64 = 50.0;
pub const SEED_STD_LUM_PENALTY: f64 = 5.0;

const MORPH_KSIZE: usize = 9;

/// Single-window normalized area-map detection `(x, y, w, h, score)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AreaMapDetection {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub score: f64,
}

/// Static candidate bbox `(x, y, w, h, edge_density)` in pixel space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StaticCandidate {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
    pub edge_density: f64,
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

fn median_f32_slice(vals: &mut [f32]) -> f32 {
    vals.sort_by(|a, b| a.total_cmp(b));
    let mid = vals.len() / 2;
    if vals.len() % 2 == 1 {
        vals[mid]
    } else {
        (vals[mid - 1] + vals[mid]) * 0.5
    }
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

/// Compute per-pixel `(median_gray, std_gray)` across packed RGB24 frames (`ddof=0`, `f32`).
pub fn temporal_stack(frames: &[&[u8]], height: usize, width: usize) -> (Vec<f32>, Vec<f32>) {
    let Some(px_count) = height.checked_mul(width) else {
        return (Vec::new(), Vec::new());
    };
    let Some(rgb_len) = px_count.checked_mul(3) else {
        return (Vec::new(), Vec::new());
    };
    if frames.is_empty() || px_count == 0 || frames.iter().any(|f| f.len() < rgb_len) {
        return (Vec::new(), Vec::new());
    }
    let grays: Vec<Vec<u8>> = frames.iter().map(|f| cvt_rgb_to_gray_u8(&f[..rgb_len])).collect();
    let n = grays.len();
    let nf = n as f64;
    let mut med = vec![0.0f32; px_count];
    let mut std_out = vec![0.0f32; px_count];
    let mut col = vec![0.0f32; n];
    for i in 0..px_count {
        let mut sum = 0.0f64;
        for (fi, g) in grays.iter().enumerate() {
            let v = f64::from(g[i]);
            col[fi] = v as f32;
            sum += v;
        }
        let mean = sum / nf;
        let mut sq = 0.0f64;
        for &v in &col {
            let d = f64::from(v) - mean;
            sq += d * d;
        }
        std_out[i] = (sq / nf).sqrt() as f32;
        med[i] = median_f32_slice(&mut col);
    }
    (med, std_out)
}

fn build_static_mask(std_gray: &[f32], height: usize, width: usize) -> Vec<u8> {
    let raw: Vec<u8> = std_gray.iter().map(|&s| u8::from(s < A_STD_THRESH)).collect();
    let closed = morph_close_rect(&raw, height, width, MORPH_KSIZE);
    morph_open_rect(&closed, height, width, MORPH_KSIZE)
}

/// Extract static-overlay candidate bounding boxes passing area, whole-frame, aspect, and Canny gates.
pub fn static_components(
    med: &[f32],
    std_gray: &[f32],
    height: usize,
    width: usize,
) -> Vec<StaticCandidate> {
    let Some(px_count) = height.checked_mul(width) else {
        return Vec::new();
    };
    if px_count == 0 || med.len() < px_count || std_gray.len() < px_count {
        return Vec::new();
    }
    let mask = build_static_mask(&std_gray[..px_count], height, width);
    let (_, stats) = connected_components_8(&mask, height, width);
    let img_area = (width * height) as f64;
    let mut out = Vec::new();
    for st in stats.into_iter().skip(1) {
        if (st.area as f64) < A_MIN_AREA_FRAC * img_area {
            continue;
        }
        if (st.width as f64) >= A_MAX_DIM_FRAC * width as f64
            && (st.height as f64) >= A_MAX_DIM_FRAC * height as f64
        {
            continue;
        }
        let ar = st.width as f64 / st.height.max(1) as f64;
        if !(A_AR_MIN..=A_AR_MAX).contains(&ar) {
            continue;
        }
        let mut roi = Vec::with_capacity(st.height * st.width);
        for ry in st.top..(st.top + st.height) {
            let row = ry * width;
            for rx in st.left..(st.left + st.width) {
                roi.push(med[row + rx] as u8);
            }
        }
        let edges = canny_edges_u8(&roi, st.height, st.width, 50.0, 150.0);
        let nonzero = edges.iter().filter(|&&e| e > 0).count();
        let density = nonzero as f64 / edges.len().max(1) as f64;
        if density < A_MIN_EDGE_DENSITY {
            continue;
        }
        out.push(StaticCandidate {
            x: st.left,
            y: st.top,
            w: st.width,
            h: st.height,
            edge_density: density,
        });
    }
    out
}

/// Compute `(mean_lum, std_lum)` over static-component RGB pixels inside `bbox` (`#481`).
pub fn component_luma_stats(
    frames: &[&[u8]],
    std_gray: &[f32],
    height: usize,
    width: usize,
    bbox: (usize, usize, usize, usize),
) -> (f64, f64) {
    let (bx, by, bw, bh) = bbox;
    let Some(px_count) = height.checked_mul(width) else {
        return (0.0, 0.0);
    };
    let Some(rgb_len) = px_count.checked_mul(3) else {
        return (0.0, 0.0);
    };
    if frames.is_empty()
        || bw == 0
        || bh == 0
        || bx + bw > width
        || by + bh > height
        || std_gray.len() < px_count
        || frames.iter().any(|f| f.len() < rgb_len)
    {
        return (0.0, 0.0);
    }
    let mask = build_static_mask(&std_gray[..px_count], height, width);
    let (labels, stats) = connected_components_8(&mask, height, width);
    let comp_idx = stats
        .iter()
        .enumerate()
        .skip(1)
        .find(|(_, st)| st.left == bx && st.top == by && st.width == bw && st.height == bh)
        .map(|(i, _)| i as u32);

    let mut col = vec![0.0f32; frames.len()];
    let mut collect_region = |use_label: Option<u32>| -> Vec<f32> {
        let mut out = Vec::new();
        for ry in by..(by + bh) {
            for rx in bx..(bx + bw) {
                let pidx = ry * width + rx;
                if let Some(lbl) = use_label {
                    if labels[pidx] != lbl {
                        continue;
                    }
                }
                for ch in 0..3 {
                    let bidx = pidx * 3 + ch;
                    for (fi, f) in frames.iter().enumerate() {
                        col[fi] = f32::from(f[bidx]);
                    }
                    out.push(median_f32_slice(&mut col));
                }
            }
        }
        out
    };
    let mut samples = collect_region(comp_idx);
    if samples.is_empty() {
        samples = collect_region(None);
    }
    let n = samples.len() as f64;
    let mean = samples.iter().map(|&v| f64::from(v)).sum::<f64>() / n;
    let var = samples
        .iter()
        .map(|&v| {
            let d = f64::from(v) - mean;
            d * d
        })
        .sum::<f64>()
        / n;
    (mean, var.sqrt())
}

/// Soft geometric/texture seed selection score (lower is better, `#481`).
pub fn seed_score(mean_lum: f64, std_lum: f64) -> f64 {
    let lum_penalty = (mean_lum - SEED_LUM_CEIL).max(0.0) + (SEED_LUM_FLOOR - mean_lum).max(0.0);
    let std_penalty = SEED_STD_LUM_PENALTY * (std_lum - SEED_STD_LUM_MAX).max(0.0);
    std_lum + lum_penalty + std_penalty
}

/// Detect the area-map seed region from a temporal stack of RGB24 frames (requires >= 3 frames).
pub fn detect_areamap_seed(
    frames: &[&[u8]],
    height: usize,
    width: usize,
) -> Option<AreaMapDetection> {
    if frames.len() < 3 || height == 0 || width == 0 {
        return None;
    }
    let (med, std_gray) = temporal_stack(frames, height, width);
    if med.is_empty() {
        return None;
    }
    let cands = static_components(&med, &std_gray, height, width);
    if cands.is_empty() {
        return None;
    }
    let mut best: Option<(f64, StaticCandidate)> = None;
    for cand in cands {
        let (mean_lum, std_lum) =
            component_luma_stats(frames, &std_gray, height, width, (cand.x, cand.y, cand.w, cand.h));
        let sc = seed_score(mean_lum, std_lum);
        if best.is_none_or(|(b_sc, _)| sc < b_sc) {
            best = Some((sc, cand));
        }
    }
    let c = best?.1;
    Some(AreaMapDetection {
        x: c.x as f64 / width as f64,
        y: c.y as f64 / height as f64,
        w: c.w as f64 / width as f64,
        h: c.h as f64 / height as f64,
        score: c.edge_density,
    })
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

/// Per-match windowed consensus with injectable `probe_fn` and `detect_fn` (`#481`).
pub fn resolve_match_regions_with<P, D>(
    matches: &[(usize, f64, f64)],
    options: &ResolveMatchRegionsOptions,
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
    let windows = options.windows;
    let fpw = options.frames_per_window;
    let majority_thresh = windows.div_ceil(2);
    let expected_bytes = AREAMAP_FRAME_H * AREAMAP_FRAME_W * 3;

    for &(match_index, start_time, end_time) in matches {
        let mut usable_start = start_time + options.edge_margin;
        let mut usable_end = end_time - options.edge_margin;
        let min_usable_span = (windows * fpw) as f64 * 2.0;
        if usable_end - usable_start < min_usable_span {
            usable_start = start_time;
            usable_end = end_time;
        }
        let centers: Vec<f64> = if windows == 1 {
            vec![(usable_start + usable_end) / 2.0]
        } else {
            let step = (usable_end - usable_start) / (windows - 1) as f64;
            (0..windows).map(|i| usable_start + i as f64 * step).collect()
        };

        let mut valid_results: Vec<AreaMapDetection> = Vec::new();
        for center in centers {
            let half_span = (fpw - 1) as f64 * 2.0;
            let ts_start = (center - half_span / 2.0).max(start_time);
            let ts_end = (center + half_span / 2.0).min(end_time);
            let timestamps: Vec<f64> = if fpw == 1 {
                vec![center]
            } else {
                (0..fpw)
                    .map(|i| ts_start + i as f64 * (ts_end - ts_start) / (fpw - 1) as f64)
                    .collect()
            };
            let mut owned_frames: Vec<Vec<u8>> = Vec::new();
            for t in timestamps {
                if let Some(raw) = probe_fn(t) {
                    if raw.len() >= expected_bytes {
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
            continue;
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
            continue;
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
        results.push(MatchRegionResult {
            match_index,
            region,
            scattered,
        });
    }
    (results, warn_msgs)
}

/// Production entry point probing 1920x1080 RGB frames via FFmpeg and detecting area-map seeds.
pub fn resolve_match_regions(
    video_path: &Path,
    matches: &[(usize, f64, f64)],
    options: &ResolveMatchRegionsOptions,
) -> (Vec<MatchRegionResult>, Vec<String>) {
    let source = FfmpegFrameSource::new(video_path.to_path_buf());
    resolve_match_regions_with(
        matches,
        options,
        |t| source.probe_rgb_hires(t).ok().flatten(),
        |frames| detect_areamap_seed(frames, AREAMAP_FRAME_H, AREAMAP_FRAME_W),
    )
}
