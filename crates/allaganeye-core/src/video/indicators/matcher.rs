//! Masked-NCC text classification, multi-frame anchor consensus calibration,
//! and indicator scanning (port of vision matching in `allaganeye/video/indicators.py`).

use std::collections::BTreeMap;
use std::sync::OnceLock;
use std::thread;

use crate::error::Result;
use crate::video::frames::GrayFrame;
use crate::video::image_ops::{
    box_blur_f32, fft_1d, morph_dilate_rect, resize_area_f32, resize_area_u8,
};
use crate::video::indicators::layout::{
    band_crop_rect, group_detections, IndicatorEvent, IndicatorHit, IndicatorLayout, TextMatch,
};
use crate::video::indicators::{bundled_templates, IndicatorTemplates};

/// Default anchor calibration scales (`0.50..=2.00` in `0.05` steps, 31 scales).
pub const DEFAULT_SCALES: [f64; 31] = [
    0.50, 0.55, 0.60, 0.65, 0.70, 0.75, 0.80, 0.85, 0.90, 0.95, 1.00, 1.05, 1.10, 1.15, 1.20, 1.25,
    1.30, 1.35, 1.40, 1.45, 1.50, 1.55, 1.60, 1.65, 1.70, 1.75, 1.80, 1.85, 1.90, 1.95, 2.00,
];

/// Full diagnostic text scale-factor ladder (`-10%..+20%`).
pub const DEFAULT_SCALE_FACTORS: [f64; 7] = [0.90, 0.95, 1.00, 1.05, 1.10, 1.15, 1.20];

/// Scanning text scale-factor ladder (`+-5%`, `#1147` SSoT).
pub const SCAN_SCALE_FACTORS: [f64; 3] = [0.95, 1.00, 1.05];

/// Per-kind NCC decision thresholds.
pub const MIN_SCORE_KO: f64 = 0.55;
pub const MIN_SCORE_ASSIST: f64 = 0.68;

/// Glyph brightness gate threshold (0..=255) and minimum bright fraction.
pub const BRIGHT_CORE: u8 = 150;
pub const MIN_BRIGHT_FRACTION: f64 = 0.45;

/// Sentinel NCC value below `-1.0` denoting gated-out / unset positions.
pub const GATED_OUT: f64 = -2.0;

/// Anchor high-pass box blur kernel size.
pub const HIGH_PASS_KERNEL: usize = 11;

/// Per-frame peak extraction count and NMS radius (px).
pub const PEAKS_PER_FRAME: usize = 10;
pub const PEAK_NMS_PX: usize = 16;

/// Consensus bucketing tolerances and minimum acceptance thresholds.
pub const CONSENSUS_DX: f64 = 10.0;
pub const CONSENSUS_DY: f64 = 6.0;
pub const CONSENSUS_DS: f64 = 0.08;
pub const MIN_SUPPORT: usize = 2;
pub const MIN_CONFIDENCE: f64 = 0.70;

/// Best match per indicator text kind (`ko` and `assist`).
#[derive(Debug, Clone, PartialEq)]
pub struct TextMatches {
    pub ko: TextMatch,
    pub assist: TextMatch,
}

impl TextMatches {
    pub fn get(&self, kind: &str) -> Option<&TextMatch> {
        match kind {
            "ko" => Some(&self.ko),
            "assist" => Some(&self.assist),
            _ => None,
        }
    }
}

fn min_score_for(kind: &str) -> f64 {
    match kind {
        "ko" => MIN_SCORE_KO,
        "assist" => MIN_SCORE_ASSIST,
        _ => f64::INFINITY,
    }
}

/// Subtract local box-blur mean and shift by `+128.0` (`indicators._high_pass`).
pub fn high_pass(gray: &GrayFrame, kernel: usize) -> Vec<f32> {
    let src: Vec<f32> = gray.data.iter().map(|&b| f32::from(b)).collect();
    let blurred = box_blur_f32(&src, gray.height, gray.width, kernel);
    src.iter()
        .zip(blurred.iter())
        .map(|(&s, &b)| s - b + 128.0)
        .collect()
}

/// Resize grayscale image via `INTER_AREA`, clamping output dimensions to `>= 8`.
pub fn resize_min8(img: &GrayFrame, width: usize, height: usize) -> GrayFrame {
    let dw = width.max(8);
    let dh = height.max(8);
    GrayFrame {
        width: dw,
        height: dh,
        data: resize_area_u8(&img.data, img.height, img.width, dh, dw),
    }
}

/// Bright glyph core mask (`tpl >= BRIGHT_CORE`; falls back to all-ones if `< 20` pixels).
pub fn glyph_core(tpl: &GrayFrame) -> Vec<u8> {
    let mut core: Vec<u8> = tpl
        .data
        .iter()
        .map(|&b| u8::from(b >= BRIGHT_CORE))
        .collect();
    let count: usize = core.iter().map(|&v| usize::from(v)).sum();
    if count < 20 {
        core.fill(1);
    }
    core
}

/// Glyph core dilated by a 3x3 ones kernel (includes glyph border for masked NCC).
pub fn glyph_mask(tpl: &GrayFrame) -> Vec<u8> {
    let core = glyph_core(tpl);
    morph_dilate_rect(&core, tpl.height, tpl.width, 3)
}

/// Minimum total bright pixels in a band patch required for any template to pass brightness gating (`#1149` SSoT).
pub fn prefilter_threshold_for(templates: &IndicatorTemplates) -> f64 {
    let ko_sum: usize = glyph_core(&templates.ko)
        .iter()
        .map(|&v| usize::from(v))
        .sum();
    let assist_sum: usize = glyph_core(&templates.assist)
        .iter()
        .map(|&v| usize::from(v))
        .sum();
    MIN_BRIGHT_FRACTION * (ko_sum.min(assist_sum) as f64)
}

/// Brightness prefilter threshold for the bundled templates.
pub fn prefilter_threshold() -> f64 {
    prefilter_threshold_for(&bundled_templates())
}

/// Maximum sparse-mask pixel count for overflow-free `u32` accumulation (`u32::MAX / 255^2`).
const U32_MAX_MASK_ENTRIES: usize = (u32::MAX / (255 * 255)) as usize;

struct PreparedTemplate {
    height: usize,
    width: usize,
    m_sum: f64,
    t_sum: f64,
    var_t: f64,
    /// Sparse `(ky, kx, tpl_val)` for all pixels where `mask != 0` (`tpl_val` in `0..=255`).
    mask_entries: Vec<(usize, usize, u32)>,
    /// Sparse `(ky, kx)` for all pixels where `core != 0`.
    core_entries: Vec<(usize, usize)>,
}

/// Reusable precomputed `ko` and `assist` templates plus their brightness prefilter threshold.
pub struct PreparedTextTemplates {
    ko: PreparedTemplate,
    assist: PreparedTemplate,
    prefilter_threshold: f64,
}

impl PreparedTextTemplates {
    /// Precompute sparse masks, core entries, and template statistics once for repeated matching.
    pub fn from_templates(tpls: &IndicatorTemplates) -> Self {
        let ko = PreparedTemplate::from_frame(&tpls.ko);
        let assist = PreparedTemplate::from_frame(&tpls.assist);
        let prefilter_threshold =
            MIN_BRIGHT_FRACTION * (ko.core_entries.len().min(assist.core_entries.len()) as f64);
        Self {
            ko,
            assist,
            prefilter_threshold,
        }
    }
}

/// Process-wide cached [`PreparedTextTemplates`] for the bundled 1080p indicator templates.
pub fn bundled_prepared_templates() -> &'static PreparedTextTemplates {
    static PREPARED: OnceLock<PreparedTextTemplates> = OnceLock::new();
    PREPARED.get_or_init(|| PreparedTextTemplates::from_templates(&bundled_templates()))
}

struct RowScratch {
    bright_counts: Vec<u32>,
    sum_p: Vec<u32>,
    sum_p2: Vec<u32>,
    corr: Vec<u32>,
    ncc_out: Vec<f32>,
}

impl RowScratch {
    fn new() -> Self {
        Self {
            bright_counts: Vec::new(),
            sum_p: Vec::new(),
            sum_p2: Vec::new(),
            corr: Vec::new(),
            ncc_out: Vec::new(),
        }
    }

    fn ensure_len(&mut self, len: usize) {
        if self.bright_counts.len() < len {
            self.bright_counts.resize(len, 0);
            self.sum_p.resize(len, 0);
            self.sum_p2.resize(len, 0);
            self.corr.resize(len, 0);
            self.ncc_out.resize(len, 0.0);
        }
    }
}

impl PreparedTemplate {
    fn from_frame(tpl: &GrayFrame) -> Self {
        let core = glyph_core(tpl);
        let mask = morph_dilate_rect(&core, tpl.height, tpl.width, 3);
        let mut mask_entries = Vec::new();
        let mut m_sum = 0.0f64;
        let mut t_sum = 0.0f64;
        let mut t2_sum = 0.0f64;
        for y in 0..tpl.height {
            for x in 0..tpl.width {
                let idx = y * tpl.width + x;
                if mask[idx] != 0 {
                    let t_u32 = u32::from(tpl.data[idx]);
                    let t = f64::from(t_u32);
                    m_sum += 1.0;
                    t_sum += t;
                    t2_sum += t * t;
                    mask_entries.push((y, x, t_u32));
                }
            }
        }
        let var_t = if m_sum >= 1.0 {
            t2_sum - (t_sum * t_sum) / m_sum
        } else {
            0.0
        };
        let mut core_entries = Vec::new();
        for y in 0..tpl.height {
            for x in 0..tpl.width {
                if core[y * tpl.width + x] != 0 {
                    core_entries.push((y, x));
                }
            }
        }
        Self {
            height: tpl.height,
            width: tpl.width,
            m_sum,
            t_sum,
            var_t,
            mask_entries,
            core_entries,
        }
    }

    /// Accumulate exact bright-core counts (`0`/`1` bytes) for output row `y`.
    fn bright_row(&self, bright: &[u8], y: usize, pw: usize, res_w: usize, counts: &mut [u32]) {
        counts[..res_w].fill(0);
        for &(ky, kx) in &self.core_entries {
            let src = &bright[(y + ky) * pw + kx..(y + ky) * pw + kx + res_w];
            for (d, &s) in counts[..res_w].iter_mut().zip(src) {
                *d += u32::from(s);
            }
        }
    }

    /// Finalize masked NCC in `f64` from exact integer sums, preventing `f32` cancellation.
    fn finalize_ncc(&self, sp: f64, sp2: f64, c: f64) -> f32 {
        let var_p = (sp2 - (sp * sp) / self.m_sum).max(0.0);
        let denom = (var_p * self.var_t).sqrt();
        if denom > 1e-6 {
            ((c - sp * self.t_sum / self.m_sum) / denom).clamp(-1.0, 1.0) as f32
        } else {
            GATED_OUT as f32
        }
    }

    /// Compute one row of masked NCC using overflow-free `u32` sums (or `u64` for huge masks).
    #[allow(clippy::too_many_arguments)]
    fn ncc_row(
        &self,
        p: &[u32],
        p2: &[u32],
        y: usize,
        pw: usize,
        res_w: usize,
        sum_p: &mut [u32],
        sum_p2: &mut [u32],
        corr: &mut [u32],
        out: &mut [f32],
    ) {
        if self.var_t <= 1e-6 {
            out[..res_w].fill(GATED_OUT as f32);
            return;
        }
        if self.mask_entries.len() <= U32_MAX_MASK_ENTRIES {
            let dp = &mut sum_p[..res_w];
            let dp2 = &mut sum_p2[..res_w];
            let dc = &mut corr[..res_w];
            dp.fill(0);
            dp2.fill(0);
            dc.fill(0);
            for &(ky, kx, tv) in &self.mask_entries {
                let src_off = (y + ky) * pw + kx;
                let sp = &p[src_off..src_off + res_w];
                let sp2 = &p2[src_off..src_off + res_w];
                for i in 0..res_w {
                    let v = sp[i];
                    dp[i] += v;
                    dp2[i] += sp2[i];
                    dc[i] += v * tv;
                }
            }
            for i in 0..res_w {
                out[i] = self.finalize_ncc(f64::from(dp[i]), f64::from(dp2[i]), f64::from(dc[i]));
            }
        } else {
            let mut dp = vec![0u64; res_w];
            let mut dp2 = vec![0u64; res_w];
            let mut dc = vec![0u64; res_w];
            for &(ky, kx, tv) in &self.mask_entries {
                let src_off = (y + ky) * pw + kx;
                let sp = &p[src_off..src_off + res_w];
                let sp2 = &p2[src_off..src_off + res_w];
                let tv64 = u64::from(tv);
                for i in 0..res_w {
                    let v = u64::from(sp[i]);
                    dp[i] += v;
                    dp2[i] += u64::from(sp2[i]);
                    dc[i] += v * tv64;
                }
            }
            for i in 0..res_w {
                out[i] = self.finalize_ncc(dp[i] as f64, dp2[i] as f64, dc[i] as f64);
            }
        }
    }
}

fn match_text_core(
    patch: &GrayFrame,
    prepared: &PreparedTextTemplates,
    scale: f64,
    scale_factors: &[f64],
    prefilter: bool,
    qualified_only: bool,
) -> TextMatches {
    let skip_below = if prefilter {
        prepared.prefilter_threshold
    } else {
        -1.0
    };

    let unset = |kind: &str| TextMatch {
        kind: kind.to_string(),
        score: GATED_OUT,
        scale_factor: 1.0,
        bright_fraction: 0.0,
    };
    let mut qualified_ko = unset("ko");
    let mut qualified_assist = unset("assist");
    let mut overall_ko = unset("ko");
    let mut overall_assist = unset("assist");

    let min_bf = MIN_BRIGHT_FRACTION as f32;
    let mut scratch = RowScratch::new();

    for &factor in scale_factors {
        let effective = scale * factor;
        let dst_w = ((patch.width as f64) / effective)
            .round_ties_even()
            .max(8.0) as usize;
        let dst_h = ((patch.height as f64) / effective)
            .round_ties_even()
            .max(8.0) as usize;
        let normalised = resize_min8(patch, dst_w, dst_h);

        let mut bright_count = 0usize;
        let mut bright = Vec::with_capacity(normalised.data.len());
        for &b in &normalised.data {
            if b >= BRIGHT_CORE {
                bright_count += 1;
                bright.push(1u8);
            } else {
                bright.push(0u8);
            }
        }
        if (bright_count as f64) < skip_below {
            continue;
        }

        let mut p_and_p2: Option<(Vec<u32>, Vec<u32>)> = None;
        for (prep, overall, qualified) in [
            (&prepared.ko, &mut overall_ko, &mut qualified_ko),
            (&prepared.assist, &mut overall_assist, &mut qualified_assist),
        ] {
            if prep.m_sum < 1.0
                || prep.core_entries.is_empty()
                || normalised.height < prep.height
                || normalised.width < prep.width
            {
                continue;
            }
            let res_h = normalised.height - prep.height + 1;
            let res_w = normalised.width - prep.width + 1;
            let inv_total = 1.0f32 / (prep.core_entries.len() as f32);
            scratch.ensure_len(res_w);

            for y in 0..res_h {
                prep.bright_row(&bright, y, normalised.width, res_w, &mut scratch.bright_counts);
                let has_qualified = scratch.bright_counts[..res_w]
                    .iter()
                    .any(|&c| (c as f32) * inv_total >= min_bf);
                if qualified_only && !has_qualified {
                    continue;
                }

                let (p, p2) = p_and_p2.get_or_insert_with(|| {
                    let mut p = Vec::with_capacity(normalised.data.len());
                    let mut p2 = Vec::with_capacity(normalised.data.len());
                    for &b in &normalised.data {
                        let v = u32::from(b);
                        p.push(v);
                        p2.push(v * v);
                    }
                    (p, p2)
                });
                prep.ncc_row(
                    p,
                    p2,
                    y,
                    normalised.width,
                    res_w,
                    &mut scratch.sum_p,
                    &mut scratch.sum_p2,
                    &mut scratch.corr,
                    &mut scratch.ncc_out,
                );

                for i in 0..res_w {
                    let bf = (scratch.bright_counts[i] as f32) * inv_total;
                    let score = f64::from(scratch.ncc_out[i]);
                    if !qualified_only && score > overall.score {
                        overall.score = score;
                        overall.scale_factor = factor;
                        overall.bright_fraction = f64::from(bf);
                    }
                    if bf >= min_bf && score > qualified.score {
                        qualified.score = score;
                        qualified.scale_factor = factor;
                        qualified.bright_fraction = f64::from(bf);
                    }
                }
            }
        }
    }

    TextMatches {
        ko: if qualified_ko.score > GATED_OUT {
            qualified_ko
        } else {
            overall_ko
        },
        assist: if qualified_assist.score > GATED_OUT {
            qualified_assist
        } else {
            overall_assist
        },
    }
}

/// Match a text-band patch using precomputed templates across `scale_factors`.
pub fn match_text_prepared(
    patch: &GrayFrame,
    prepared: &PreparedTextTemplates,
    scale: f64,
    scale_factors: &[f64],
    prefilter: bool,
) -> TextMatches {
    match_text_core(patch, prepared, scale, scale_factors, prefilter, false)
}

/// Match a text-band patch against `ko` and `assist` templates across `scale_factors`.
///
/// Selects the best location/scale **within brightness-gated positions** first, falling back
/// to the overall best only if no position passes `MIN_BRIGHT_FRACTION`.
pub fn match_text(
    patch: &GrayFrame,
    templates: Option<&IndicatorTemplates>,
    scale: f64,
    scale_factors: &[f64],
    prefilter: bool,
) -> TextMatches {
    match templates {
        Some(t) => {
            let prepared = PreparedTextTemplates::from_templates(t);
            match_text_prepared(patch, &prepared, scale, scale_factors, prefilter)
        }
        None => match_text_prepared(
            patch,
            bundled_prepared_templates(),
            scale,
            scale_factors,
            prefilter,
        ),
    }
}

fn select_best_kind(matches: &TextMatches) -> (String, f64) {
    let mut passed: Vec<(f64, &TextMatch)> = [&matches.ko, &matches.assist]
        .into_iter()
        .filter(|m| m.score >= min_score_for(&m.kind) && m.bright_fraction >= MIN_BRIGHT_FRACTION)
        .map(|m| (m.score / min_score_for(&m.kind), m))
        .collect();
    if passed.is_empty() {
        return ("other".to_string(), matches.ko.score.max(matches.assist.score));
    }
    passed.sort_by(|a, b| b.0.total_cmp(&a.0));
    (passed[0].1.kind.clone(), passed[0].1.score)
}

/// Classify a text-band patch into `("ko" | "assist" | "other", score)`.
pub fn classify_text(
    patch: &GrayFrame,
    templates: Option<&IndicatorTemplates>,
    scale: f64,
    scale_factors: &[f64],
) -> (String, f64) {
    let matches = match_text(patch, templates, scale, scale_factors, true);
    select_best_kind(&matches)
}

/// Detect an indicator directly from a cropped text-band patch using precomputed templates (`#1140`).
///
/// Skips NCC rows with zero brightness-qualified positions for scanning speed while keeping
/// decisions identical to [`classify_text`].
pub fn detect_indicator_patch_prepared(
    patch_gray: &GrayFrame,
    layout: &IndicatorLayout,
    prepared: &PreparedTextTemplates,
    scale_factors: &[f64],
) -> Option<IndicatorHit> {
    let matches = match_text_core(patch_gray, prepared, layout.scale, scale_factors, true, true);
    let (kind, score) = select_best_kind(&matches);
    if kind == "other" {
        return None;
    }
    Some(IndicatorHit {
        kind,
        score,
        band: layout.text_band(),
    })
}

/// Detect an indicator directly from a cropped text-band patch (`#1140`).
pub fn detect_indicator_patch(
    patch_gray: &GrayFrame,
    layout: &IndicatorLayout,
    templates: Option<&IndicatorTemplates>,
    scale_factors: &[f64],
) -> Option<IndicatorHit> {
    match templates {
        Some(t) => {
            let prepared = PreparedTextTemplates::from_templates(t);
            detect_indicator_patch_prepared(patch_gray, layout, &prepared, scale_factors)
        }
        None => detect_indicator_patch_prepared(
            patch_gray,
            layout,
            bundled_prepared_templates(),
            scale_factors,
        ),
    }
}

/// Detect an indicator from a full grayscale frame; returns `Err` if `layout`'s band is incompatible.
pub fn detect_indicator(
    frame_gray: &GrayFrame,
    layout: &IndicatorLayout,
    templates: Option<&IndicatorTemplates>,
) -> Result<Option<IndicatorHit>> {
    let (x, y, w, h) = band_crop_rect(layout, frame_gray.width, frame_gray.height)?;
    let mut patch_data = Vec::with_capacity(w * h);
    for row in y..y + h {
        let off = row * frame_gray.width + x;
        patch_data.extend_from_slice(&frame_gray.data[off..off + w]);
    }
    let patch = GrayFrame {
        width: w,
        height: h,
        data: patch_data,
    };
    Ok(detect_indicator_patch(
        &patch,
        layout,
        templates,
        &SCAN_SCALE_FACTORS,
    ))
}

// ---------------------------------------------------------------------------
// Multi-scale calibration with per-frame FFT + integral image reuse
// ---------------------------------------------------------------------------

struct PrecomputedFrame {
    height: usize,
    width: usize,
    fft_h: usize,
    fft_w: usize,
    fft_re: Vec<f64>,
    fft_im: Vec<f64>,
    int_sum: Vec<f64>,
    int_sq: Vec<f64>,
}

impl PrecomputedFrame {
    fn new(img: &[f32], height: usize, width: usize) -> Self {
        let fft_h = height.next_power_of_two();
        let fft_w = width.next_power_of_two();
        let total = fft_h * fft_w;
        let mut fft_re = vec![0.0f64; total];
        let mut fft_im = vec![0.0f64; total];
        for y in 0..height {
            let src_off = y * width;
            let dst_off = y * fft_w;
            for x in 0..width {
                fft_re[dst_off + x] = f64::from(img[src_off + x]);
            }
        }
        // Forward 2D FFT of frame (rows 0..height only since height..fft_h are zero!).
        for r in 0..height {
            let off = r * fft_w;
            fft_1d(&mut fft_re[off..off + fft_w], &mut fft_im[off..off + fft_w], false);
        }
        let mut col_re = vec![0.0f64; fft_h];
        let mut col_im = vec![0.0f64; fft_h];
        for c in 0..fft_w {
            for r in 0..fft_h {
                col_re[r] = fft_re[r * fft_w + c];
                col_im[r] = fft_im[r * fft_w + c];
            }
            fft_1d(&mut col_re, &mut col_im, false);
            for r in 0..fft_h {
                fft_re[r * fft_w + c] = col_re[r];
                fft_im[r * fft_w + c] = col_im[r];
            }
        }

        // Exact 2D integral images for O(HW) window variance across all scales.
        let stride = width + 1;
        let mut int_sum = vec![0.0f64; (height + 1) * stride];
        let mut int_sq = vec![0.0f64; (height + 1) * stride];
        for y in 0..height {
            let mut row_s = 0.0f64;
            let mut row_s2 = 0.0f64;
            for x in 0..width {
                let v = f64::from(img[y * width + x]);
                row_s += v;
                row_s2 += v * v;
                let idx = (y + 1) * stride + (x + 1);
                let above = y * stride + (x + 1);
                int_sum[idx] = int_sum[above] + row_s;
                int_sq[idx] = int_sq[above] + row_s2;
            }
        }

        Self {
            height,
            width,
            fft_h,
            fft_w,
            fft_re,
            fft_im,
            int_sum,
            int_sq,
        }
    }

    fn ccoeff_normed(&self, tpl: &[f32], tpl_h: usize, tpl_w: usize) -> Vec<f32> {
        let res_h = self.height - tpl_h + 1;
        let res_w = self.width - tpl_w + 1;
        let n = (tpl_h * tpl_w) as f64;
        let t_mean = tpl[..tpl_h * tpl_w].iter().map(|&v| f64::from(v)).sum::<f64>() / n;
        let total = self.fft_h * self.fft_w;
        let mut b_re = vec![0.0f64; total];
        let mut b_im = vec![0.0f64; total];
        let mut t_norm_sq = 0.0f64;
        for y in 0..tpl_h {
            for x in 0..tpl_w {
                let d = f64::from(tpl[y * tpl_w + x]) - t_mean;
                t_norm_sq += d * d;
                b_re[y * self.fft_w + x] = d;
            }
        }
        if t_norm_sq <= 1e-12 {
            return vec![0.0f32; res_h * res_w];
        }

        // Forward 2D FFT of template (only rows 0..tpl_h are non-zero!).
        for r in 0..tpl_h {
            let off = r * self.fft_w;
            fft_1d(&mut b_re[off..off + self.fft_w], &mut b_im[off..off + self.fft_w], false);
        }
        let mut col_re = vec![0.0f64; self.fft_h];
        let mut col_im = vec![0.0f64; self.fft_h];
        for c in 0..self.fft_w {
            for r in 0..self.fft_h {
                col_re[r] = b_re[r * self.fft_w + c];
                col_im[r] = b_im[r * self.fft_w + c];
            }
            fft_1d(&mut col_re, &mut col_im, false);
            // Multiply by frame FFT * conj(template FFT) and column-IFFT in place!
            for r in 0..self.fft_h {
                let idx = r * self.fft_w + c;
                let ar = self.fft_re[idx];
                let ai = self.fft_im[idx];
                let br = col_re[r];
                let bi = col_im[r];
                col_re[r] = ar * br + ai * bi;
                col_im[r] = ai * br - ar * bi;
            }
            fft_1d(&mut col_re, &mut col_im, true);
            for r in 0..res_h {
                b_re[r * self.fft_w + c] = col_re[r];
                b_im[r * self.fft_w + c] = col_im[r];
            }
        }
        // Row IFFT only on rows 0..res_h!
        for r in 0..res_h {
            let off = r * self.fft_w;
            fft_1d(&mut b_re[off..off + self.fft_w], &mut b_im[off..off + self.fft_w], true);
        }

        let stride = self.width + 1;
        let mut out = vec![0.0f32; res_h * res_w];
        for y in 0..res_h {
            let y0 = y * stride;
            let y1 = (y + tpl_h) * stride;
            let fft_off = y * self.fft_w;
            let out_off = y * res_w;
            for x in 0..res_w {
                let s = self.int_sum[y1 + x + tpl_w]
                    - self.int_sum[y0 + x + tpl_w]
                    - self.int_sum[y1 + x]
                    + self.int_sum[y0 + x];
                let s2 = self.int_sq[y1 + x + tpl_w]
                    - self.int_sq[y0 + x + tpl_w]
                    - self.int_sq[y1 + x]
                    + self.int_sq[y0 + x];
                let var_p = (s2 - (s * s) / n).max(0.0);
                let denom = (var_p * t_norm_sq).sqrt();
                out[out_off + x] = if denom > 1e-12 {
                    (b_re[fft_off + x] / denom).clamp(-1.0, 1.0) as f32
                } else {
                    0.0
                };
            }
        }
        out
    }
}

/// Multi-scale peak candidate `(score, scale, x, y)`.
pub type PeakCandidate = (f64, f64, usize, usize);

/// Multi-scale top peak candidates `(score, scale, x, y)` for one high-passed frame.
#[allow(clippy::too_many_arguments)]
pub fn peak_candidates(
    frame_hp: &[f32],
    frame_h: usize,
    frame_w: usize,
    anchor_hp: &[f32],
    anchor_h: usize,
    anchor_w: usize,
    scales: &[f64],
    peaks: usize,
    nms: usize,
) -> Vec<PeakCandidate> {
    let pre = PrecomputedFrame::new(frame_hp, frame_h, frame_w);
    let mut found: Vec<(f64, f64, usize, usize)> = Vec::new();
    for &scale in scales {
        let w = ((anchor_w as f64) * scale).round_ties_even().max(6.0) as usize;
        let h = ((anchor_h as f64) * scale).round_ties_even().max(6.0) as usize;
        if w >= frame_w || h >= frame_h {
            continue;
        }
        let scaled = resize_area_f32(anchor_hp, anchor_h, anchor_w, h, w);
        let mut work = pre.ccoeff_normed(&scaled, h, w);
        let res_h = frame_h - h + 1;
        let res_w = frame_w - w + 1;
        for _ in 0..peaks {
            let mut best_idx = 0usize;
            let mut best_val = f32::NEG_INFINITY;
            for (idx, &v) in work.iter().enumerate() {
                if v > best_val {
                    best_val = v;
                    best_idx = idx;
                }
            }
            if best_val <= -1.0 {
                break;
            }
            let loc_y = best_idx / res_w;
            let loc_x = best_idx % res_w;
            found.push((f64::from(best_val), scale, loc_x, loc_y));
            let y0 = loc_y.saturating_sub(nms);
            let y1 = (loc_y + nms).min(res_h);
            let x0 = loc_x.saturating_sub(nms);
            let x1 = (loc_x + nms).min(res_w);
            for yy in y0..y1 {
                work[yy * res_w + x0..yy * res_w + x1].fill(-2.0);
            }
        }
    }
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut kept: Vec<(f64, f64, usize, usize)> = Vec::new();
    for cand in found {
        let distinct = kept.iter().all(|other| {
            cand.2.abs_diff(other.2) > nms
                || cand.3.abs_diff(other.3) > nms
                || (cand.1 - other.1).abs() > 0.12
        });
        if distinct {
            kept.push(cand);
            if kept.len() >= peaks {
                break;
            }
        }
    }
    kept
}

fn median_usize(mut vals: Vec<usize>) -> f64 {
    vals.sort_unstable();
    let mid = vals.len() / 2;
    if vals.len() % 2 == 1 {
        vals[mid] as f64
    } else {
        ((vals[mid - 1] as f64) + (vals[mid] as f64)) * 0.5
    }
}

/// Resolve anchor position and scale via multi-frame consensus (`indicators.calibrate_layout`).
pub fn calibrate_layout(
    frames: &[Option<&GrayFrame>],
    templates: Option<&IndicatorTemplates>,
    scales: &[f64],
    min_support: usize,
    min_confidence: f64,
) -> Option<IndicatorLayout> {
    let owned_default;
    let tpls = match templates {
        Some(t) => t,
        None => {
            owned_default = bundled_templates();
            &owned_default
        }
    };
    let anchor_hp = high_pass(&tpls.anchor, HIGH_PASS_KERNEL);
    let anchor_h = tpls.anchor.height;
    let anchor_w = tpls.anchor.width;

    // Extract peak candidates per frame in parallel, then merge deterministically by frame index.
    let per_frame_peaks: Vec<(usize, Vec<PeakCandidate>)> = thread::scope(|scope| {
        let mut handles = Vec::new();
        for (index, maybe_frame) in frames.iter().enumerate() {
            if let Some(frame) = *maybe_frame {
                let anchor_hp = &anchor_hp;
                handles.push(scope.spawn(move || {
                    let filtered = high_pass(frame, HIGH_PASS_KERNEL);
                    let cands = peak_candidates(
                        &filtered,
                        frame.height,
                        frame.width,
                        anchor_hp,
                        anchor_h,
                        anchor_w,
                        scales,
                        PEAKS_PER_FRAME,
                        PEAK_NMS_PX,
                    );
                    (index, cands)
                }));
            }
        }
        handles
            .into_iter()
            .map(|h| h.join().expect("calibration worker panicked"))
            .collect()
    });

    type BucketKey = (i64, i64, i64);
    let mut buckets: BTreeMap<BucketKey, BTreeMap<usize, PeakCandidate>> = BTreeMap::new();
    for (index, cands) in per_frame_peaks {
        for (score, scale, x, y) in cands {
            let key = (
                ((x as f64) / CONSENSUS_DX).round_ties_even() as i64,
                ((y as f64) / CONSENSUS_DY).round_ties_even() as i64,
                (scale / CONSENSUS_DS).round_ties_even() as i64,
            );
            let per_frame = buckets.entry(key).or_default();
            match per_frame.get(&index) {
                Some(cur) if score <= cur.0 => {}
                _ => {
                    per_frame.insert(index, (score, scale, x, y));
                }
            }
        }
    }

    let mut best: Option<IndicatorLayout> = None;
    let mut best_rank: Option<(f64, usize)> = None;
    for per_frame in buckets.values() {
        let support = per_frame.len();
        if support < min_support {
            continue;
        }
        let values: Vec<&(f64, f64, usize, usize)> = per_frame.values().collect();
        let mean_score = values.iter().map(|v| v.0).sum::<f64>() / (support as f64);
        let rank = (mean_score, support);
        if let Some(prev) = best_rank {
            let cmp = rank
                .0
                .total_cmp(&prev.0)
                .then_with(|| rank.1.cmp(&prev.1));
            if !cmp.is_gt() {
                continue;
            }
        }
        best_rank = Some(rank);
        let mean_scale = values.iter().map(|v| v.1).sum::<f64>() / (support as f64);
        let med_x = median_usize(values.iter().map(|v| v.2).collect());
        let med_y = median_usize(values.iter().map(|v| v.3).collect());
        best = Some(IndicatorLayout {
            scale: mean_scale,
            x: med_x,
            y: med_y,
            support,
            confidence: mean_score,
            source: "anchor".to_string(),
        });
    }

    best.filter(|lay| lay.confidence >= min_confidence)
}

/// Resolve anchor layout using default scales and bundled templates (`indicators.resolve_layout`).
pub fn resolve_layout(
    frames: &[Option<&GrayFrame>],
    templates: Option<&IndicatorTemplates>,
) -> Option<IndicatorLayout> {
    calibrate_layout(
        frames,
        templates,
        &DEFAULT_SCALES,
        MIN_SUPPORT,
        MIN_CONFIDENCE,
    )
}

/// Scan a sequence of `(timestamp, GrayFrame)` pairs and group detected indicator spans.
pub fn scan_indicators<'a, I>(
    frames: I,
    layout: &IndicatorLayout,
    templates: Option<&IndicatorTemplates>,
    max_gap: f64,
    min_samples: usize,
) -> Result<Vec<IndicatorEvent>>
where
    I: IntoIterator<Item = (f64, &'a GrayFrame)>,
{
    let owned_prepared;
    let prepared = match templates {
        Some(t) => {
            owned_prepared = PreparedTextTemplates::from_templates(t);
            &owned_prepared
        }
        None => bundled_prepared_templates(),
    };
    let mut detections = Vec::new();
    for (timestamp, frame) in frames {
        let (x, y, w, h) = band_crop_rect(layout, frame.width, frame.height)?;
        let mut patch_data = Vec::with_capacity(w * h);
        for row in y..y + h {
            let off = row * frame.width + x;
            patch_data.extend_from_slice(&frame.data[off..off + w]);
        }
        let patch = GrayFrame {
            width: w,
            height: h,
            data: patch_data,
        };
        let hit =
            detect_indicator_patch_prepared(&patch, layout, prepared, &SCAN_SCALE_FACTORS);
        let (kind, score) = match hit {
            Some(h) => (Some(h.kind), h.score),
            None => (None, 0.0),
        };
        detections.push((timestamp, kind, score));
    }
    Ok(group_detections(detections, max_gap, min_samples))
}
