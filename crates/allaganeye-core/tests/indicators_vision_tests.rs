//! Unit tests for `video::indicators::matcher` (vision matching, calibration, and scanning;
//! completes full port of `tests/test_indicators.py` 51 functions).

use allaganeye_core::video::frames::GrayFrame;
use allaganeye_core::video::indicators::{
    band_crop_rect, bundled_templates, calibrate_layout, classify_text, detect_indicator,
    detect_indicator_patch, glyph_core, match_text, prefilter_threshold, prefilter_threshold_for,
    resize_min8, resolve_layout, scan_indicators, IndicatorLayout, IndicatorTemplates, TextMatches,
    BRIGHT_CORE, DEFAULT_MAX_GAP, DEFAULT_MIN_SAMPLES, DEFAULT_SCALES, DEFAULT_SCALE_FACTORS,
    GATED_OUT, MIN_BRIGHT_FRACTION, MIN_CONFIDENCE, MIN_SCORE_ASSIST, MIN_SCORE_KO, MIN_SUPPORT,
    SCAN_SCALE_FACTORS,
};

/// Deterministic LCG pseudo-noise image in `[0, level)`.
fn noise(h: usize, w: usize, seed: u64, level: u8) -> GrayFrame {
    let mut state = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    let mut data = Vec::with_capacity(h * w);
    let m = u64::from(level.max(1));
    for _ in 0..h * w {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
        data.push(((state >> 33) % m) as u8);
    }
    GrayFrame { width: w, height: h, data }
}

fn paste(frame: &mut GrayFrame, patch: &GrayFrame, x: usize, y: usize) {
    for py in 0..patch.height {
        let src = &patch.data[py * patch.width..(py + 1) * patch.width];
        let dst_off = (y + py) * frame.width + x;
        frame.data[dst_off..dst_off + patch.width].copy_from_slice(src);
    }
}

fn scaled(patch: &GrayFrame, scale: f64) -> GrayFrame {
    let w = ((patch.width as f64) * scale).round_ties_even().max(8.0) as usize;
    let h = ((patch.height as f64) * scale).round_ties_even().max(8.0) as usize;
    resize_min8(patch, w, h)
}

fn frame_with_anchor(scale: f64, x: usize, y: usize, seed: u64, h: usize, w: usize) -> GrayFrame {
    let tpls = bundled_templates();
    let mut frame = noise(h, w, seed, 60);
    paste(&mut frame, &scaled(&tpls.anchor, scale), x, y);
    frame
}

fn band_patch(scale: f64, kind: Option<&str>, seed: u64) -> GrayFrame {
    let lay = IndicatorLayout::new(scale, 618.0, 614.0);
    let band = lay.text_band();
    let w = (band.width() / scale).round_ties_even() as usize;
    let h = (band.height() / scale).round_ties_even() as usize;
    let mut patch = noise(h, w, seed, 60);
    if let Some(k) = kind {
        let tpls = bundled_templates();
        let tpl = if k == "ko" { &tpls.ko } else { &tpls.assist };
        paste(&mut patch, tpl, 40, 12);
    }
    patch
}

fn classify_from_matches(matches: &TextMatches) -> &'static str {
    let mut passed: Vec<(f64, &'static str)> = Vec::new();
    if matches.ko.score >= MIN_SCORE_KO && matches.ko.bright_fraction >= MIN_BRIGHT_FRACTION {
        passed.push((matches.ko.score / MIN_SCORE_KO, "ko"));
    }
    if matches.assist.score >= MIN_SCORE_ASSIST
        && matches.assist.bright_fraction >= MIN_BRIGHT_FRACTION
    {
        passed.push((matches.assist.score / MIN_SCORE_ASSIST, "assist"));
    }
    if passed.is_empty() {
        return "other";
    }
    passed.sort_by(|a, b| b.0.total_cmp(&a.0));
    passed[0].1
}

// ---------------------------------------------------------------------------
// 1. Text classification, brightness gate, scale ladders, and prefilter
// ---------------------------------------------------------------------------

#[test]
fn classify_recognises_ko_assist_rejects_empty_unknown_and_dimmed() {
    for expected in ["ko", "assist"] {
        let (kind, score) = classify_text(&band_patch(1.0, Some(expected), 3), None, 1.0, &SCAN_SCALE_FACTORS);
        assert_eq!(kind, expected);
        assert!(score >= 0.55);
    }

    // Empty band -> other
    assert_eq!(
        classify_text(&band_patch(1.0, None, 11), None, 1.0, &SCAN_SCALE_FACTORS).0,
        "other"
    );

    // Unknown bright strokes (BOOSTED-like) -> other
    let mut unk = band_patch(1.0, None, 17);
    for y in 14..24 {
        for x in 60..200 {
            unk.data[y * unk.width + x] = 235;
        }
    }
    for y in 14..46 {
        for x in 100..112 {
            unk.data[y * unk.width + x] = 235;
        }
        for x in 150..162 {
            unk.data[y * unk.width + x] = 235;
        }
    }
    assert_eq!(classify_text(&unk, None, 1.0, &SCAN_SCALE_FACTORS).0, "other");

    // Bright background (+80 clipped) still recognises assist
    let mut bright_bg = band_patch(1.0, None, 21);
    for px in &mut bright_bg.data {
        *px = px.saturating_add(80);
    }
    paste(&mut bright_bg, &bundled_templates().assist, 40, 12);
    let (kind, score) = classify_text(&bright_bg, None, 1.0, &SCAN_SCALE_FACTORS);
    assert_eq!(kind, "assist");
    assert!(score >= 0.55);

    // Faded (0.6x) glyphs rejected
    let mut faded = band_patch(1.0, Some("assist"), 23);
    for px in &mut faded.data {
        *px = (f32::from(*px) * 0.6) as u8;
    }
    assert_eq!(classify_text(&faded, None, 1.0, &SCAN_SCALE_FACTORS).0, "other");
}

#[test]
fn brightness_gating_precedes_location_and_scale_selection() {
    let tpls = bundled_templates();
    let dimmed = GrayFrame {
        width: tpls.assist.width,
        height: tpls.assist.height,
        data: tpls.assist.data.iter().map(|&b| (f32::from(b) * 0.5) as u8).collect(),
    };

    // Across scales (dimmed at 1.0 vs bright scaled at 1.1)
    let mut p_cross = noise(54, 252, 29, 60);
    paste(&mut p_cross, &dimmed, 10, 4);
    paste(&mut p_cross, &scaled(&tpls.assist, 1.1), 60, 32);
    let (kind, score) = classify_text(&p_cross, None, 1.0, &DEFAULT_SCALE_FACTORS);
    assert_eq!(kind, "assist");
    assert!(score >= 0.55);

    // Same scale (dimmed perfect copy vs slightly noisy bright real text)
    let mut p_same = noise(54, 252, 31, 60);
    paste(&mut p_same, &dimmed, 8, 4);
    let noisy = GrayFrame {
        width: tpls.assist.width,
        height: tpls.assist.height,
        data: tpls
            .assist
            .data
            .iter()
            .enumerate()
            .map(|(i, &b)| {
                let delta = ((i % 7) as i16) - 3;
                (i16::from(b) + delta).clamp(0, 255) as u8
            })
            .collect(),
    };
    paste(&mut p_same, &noisy, 60, 32);
    let m = match_text(&p_same, None, 1.0, &[1.0], true);
    assert!(m.assist.bright_fraction >= MIN_BRIGHT_FRACTION);
    assert!(m.assist.score >= 0.55);
    assert_eq!(classify_text(&p_same, None, 1.0, &SCAN_SCALE_FACTORS).0, "assist");

    // Scan ladder contract (#1147): +-5% rejects 1.10/1.20 while full ladder accepts them
    assert_eq!(SCAN_SCALE_FACTORS, [0.95, 1.00, 1.05]);
    assert!(SCAN_SCALE_FACTORS.iter().all(|s| DEFAULT_SCALE_FACTORS.contains(s)));
    for factor in [1.10, 1.20] {
        let mut pf = noise(54, 252, 41, 60);
        paste(&mut pf, &scaled(&tpls.assist, factor), 60, 32);
        assert_eq!(classify_text(&pf, None, 1.0, &SCAN_SCALE_FACTORS).0, "other");
        assert_eq!(classify_text(&pf, None, 1.0, &DEFAULT_SCALE_FACTORS).0, "assist");
    }
}

#[test]
fn bright_prefilter_invariance_skip_and_custom_templates() {
    let tpls = bundled_templates();
    let mut cases = Vec::new();
    for seed in 0..4u64 {
        cases.push(noise(54, 252, seed, 40));
        cases.push(noise(54, 252, 100 + seed, 240));
    }
    for tpl in [&tpls.ko, &tpls.assist] {
        let mut p = noise(54, 252, 200, 36);
        paste(&mut p, tpl, 60, 6);
        let faded = GrayFrame {
            width: p.width,
            height: p.height,
            data: p.data.iter().map(|&b| (f32::from(b) * 0.5) as u8).collect(),
        };
        cases.push(p);
        cases.push(faded);
    }
    for patch in &cases {
        let (with_k, _) = classify_text(patch, None, 1.0, &SCAN_SCALE_FACTORS);
        let without = classify_from_matches(&match_text(patch, None, 1.0, &SCAN_SCALE_FACTORS, false));
        assert_eq!(with_k, without);
    }

    // Dark band is actually skipped (returns GATED_OUT), whereas prefilter=false yields real NCC > GATED_OUT
    let dark = noise(54, 252, 7, 30);
    assert_eq!(
        classify_text(&dark, None, 1.0, &SCAN_SCALE_FACTORS),
        ("other".to_string(), GATED_OUT)
    );
    let ungated = match_text(&dark, None, 1.0, &SCAN_SCALE_FACTORS, false);
    assert!(ungated.ko.score.max(ungated.assist.score) > GATED_OUT);

    // Hit scores identical with/without prefilter
    let mut hit_p = noise(54, 252, 11, 40);
    paste(&mut hit_p, &tpls.assist, 60, 32);
    let with_pf = match_text(&hit_p, None, 1.0, &SCAN_SCALE_FACTORS, true);
    let without_pf = match_text(&hit_p, None, 1.0, &SCAN_SCALE_FACTORS, false);
    assert_eq!(with_pf, without_pf);
    assert!(with_pf.assist.score >= 0.55);

    // Custom small 8x8 checkerboard templates use their own prefilter threshold (codex P2)
    let mut ko_data = Vec::with_capacity(64);
    let mut assist_data = Vec::with_capacity(64);
    for y in 0..8 {
        for x in 0..8 {
            let bit = (x + y) % 2;
            ko_data.push(if bit == 1 { 255 } else { 0 });
            assist_data.push(if bit == 0 { 255 } else { 0 });
        }
    }
    let custom = IndicatorTemplates {
        anchor: tpls.anchor.clone(),
        ko: GrayFrame { width: 8, height: 8, data: ko_data },
        assist: GrayFrame { width: 8, height: 8, data: assist_data },
    };
    let mut cp = noise(54, 252, 5, 30);
    paste(&mut cp, &custom.ko, 60, 20);
    let bright_px = cp.data.iter().filter(|&&b| b >= BRIGHT_CORE).count() as f64;
    assert!(bright_px < prefilter_threshold());
    assert!(bright_px >= prefilter_threshold_for(&custom));
    let (ck, _) = classify_text(&cp, Some(&custom), 1.0, &SCAN_SCALE_FACTORS);
    assert_eq!(ck, "ko");
}

// ---------------------------------------------------------------------------
// 2. Full-frame detection, crop patch equivalence, and scan_indicators
// ---------------------------------------------------------------------------

#[test]
fn detect_indicator_full_frame_patch_scaled_and_scan_loop() {
    let tpls = bundled_templates();
    let lay = IndicatorLayout::new(1.0, 618.0, 614.0);
    let band = lay.text_band();

    // Plain frame -> None
    assert!(detect_indicator(&noise(1080, 1920, 31, 60), &lay, None).unwrap().is_none());

    // Incompatible / partially clipped layout -> Err
    assert!(detect_indicator(&noise(540, 960, 33, 60), &IndicatorLayout::new(1.0, -5000.0, -5000.0), None).is_err());
    assert!(detect_indicator(&noise(650, 640, 35, 60), &lay, None).is_err());

    // KO in band: full-frame and cropped patch paths return identical hit
    let mut frame = noise(1080, 1920, 7, 60);
    paste(&mut frame, &tpls.ko, band.x0.round_ties_even() as usize + 60, band.y0.round_ties_even() as usize + 6);
    let (cx, cy, cw, ch) = band_crop_rect(&lay, 1920, 1080).unwrap();
    let mut crop_data = Vec::with_capacity(cw * ch);
    for r in cy..cy + ch {
        crop_data.extend_from_slice(&frame.data[r * 1920 + cx..r * 1920 + cx + cw]);
    }
    let full = detect_indicator(&frame, &lay, None).unwrap().unwrap();
    let patched = detect_indicator_patch(
        &GrayFrame { width: cw, height: ch, data: crop_data },
        &lay,
        None,
        &SCAN_SCALE_FACTORS,
    )
    .unwrap();
    assert_eq!(full.kind, "ko");
    assert_eq!((full.kind, full.score), (patched.kind, patched.score));

    // Scaled 0.8 layout detects scaled assist
    let lay08 = IndicatorLayout::new(0.8, 621.0, 289.0);
    let band08 = lay08.text_band();
    let mut f08 = noise(1080, 1920, 7, 60);
    paste(
        &mut f08,
        &scaled(&tpls.assist, 0.8),
        band08.x0.round_ties_even() as usize + 10,
        band08.y0.round_ties_even() as usize + 8,
    );
    let hit08 = detect_indicator(&f08, &lay08, None).unwrap().unwrap();
    assert_eq!(hit08.kind, "assist");

    // scan_indicators across 20 frames (assist visible at indices 5..=12 -> 0.5..=1.2, samples=8)
    let mut seq: Vec<(f64, GrayFrame)> = Vec::with_capacity(20);
    for i in 0..20usize {
        let mut fr = noise(1080, 1920, 40 + i as u64, 60);
        if (5..=12).contains(&i) {
            paste(
                &mut fr,
                &tpls.assist,
                band.x0.round_ties_even() as usize + 60,
                band.y0.round_ties_even() as usize + 6,
            );
        }
        seq.push(((i as f64) * 0.1, fr));
    }
    let events = scan_indicators(
        seq.iter().map(|(t, f)| (*t, f)),
        &lay,
        None,
        DEFAULT_MAX_GAP,
        DEFAULT_MIN_SAMPLES,
    )
    .unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, "assist");
    assert!((events[0].start - 0.5).abs() < 1e-9);
    assert!((events[0].end - 1.2).abs() < 1e-9);
    assert_eq!(events[0].samples, 8);
}

// ---------------------------------------------------------------------------
// 3. Multi-frame anchor calibration consensus tests
// ---------------------------------------------------------------------------

#[test]
fn calibrate_recovers_scales_rejects_noise_single_frame_inconsistent_and_low_conf() {
    let tpls = bundled_templates();
    // Use compact 320x200 frames for fast multi-scale consensus tests, plus 1920x1080 resolve_layout below
    let scales = &DEFAULT_SCALES;
    for scale in [0.8, 1.0, 1.4] {
        let frames: Vec<GrayFrame> = (0..4u64)
            .map(|i| frame_with_anchor(scale, 140, 80, i, 200, 320))
            .collect();
        let refs: Vec<Option<&GrayFrame>> = frames.iter().map(Some).collect();
        let lay = calibrate_layout(&refs, None, scales, MIN_SUPPORT, MIN_CONFIDENCE)
            .unwrap_or_else(|| panic!("calibration failed for scale={scale}"));
        assert!((lay.scale - scale).abs() <= 0.09, "scale={scale} got {}", lay.scale);
        assert!((lay.x - 140.0).abs() <= 6.0);
        assert!((lay.y - 80.0).abs() <= 6.0);
        assert_eq!(lay.support, 4);
    }

    // No anchor -> None
    let plain: Vec<GrayFrame> = (0..4u64).map(|i| noise(200, 320, i, 60)).collect();
    let plain_refs: Vec<Option<&GrayFrame>> = plain.iter().map(Some).collect();
    assert!(calibrate_layout(&plain_refs, None, scales, MIN_SUPPORT, MIN_CONFIDENCE).is_none());

    // Single frame only -> None (requires consensus across >= 2 frames)
    let mut single: Vec<GrayFrame> = (0..4u64).map(|i| noise(200, 320, i, 60)).collect();
    paste(&mut single[0], &tpls.anchor, 140, 80);
    let single_refs: Vec<Option<&GrayFrame>> = single.iter().map(Some).collect();
    assert!(calibrate_layout(&single_refs, None, scales, MIN_SUPPORT, MIN_CONFIDENCE).is_none());

    // Inconsistent positions across frames -> None
    let mut moving = Vec::new();
    for (i, (x, y)) in [(20, 20), (100, 60), (180, 110), (250, 150)].into_iter().enumerate() {
        let mut fr = noise(200, 320, i as u64, 60);
        paste(&mut fr, &tpls.anchor, x, y);
        moving.push(fr);
    }
    let moving_refs: Vec<Option<&GrayFrame>> = moving.iter().map(Some).collect();
    assert!(calibrate_layout(&moving_refs, None, scales, MIN_SUPPORT, MIN_CONFIDENCE).is_none());

    // Static non-anchor UI (assist slice) rejected by min_confidence
    let mut other_data = Vec::with_capacity(15 * 42);
    for y in 0..15 {
        for x in 0..42 {
            other_data.push(tpls.assist.data[y * tpls.assist.width + x]);
        }
    }
    let other_ui = GrayFrame { width: 42, height: 15, data: other_data };
    let mut static_other = Vec::new();
    for seed in 0..4u64 {
        let mut fr = noise(200, 320, seed, 60);
        paste(&mut fr, &other_ui, 140, 80);
        static_other.push(fr);
    }
    let other_refs: Vec<Option<&GrayFrame>> = static_other.iter().map(Some).collect();
    assert!(calibrate_layout(&other_refs, None, scales, MIN_SUPPORT, MIN_CONFIDENCE).is_none());

    // resolve_layout on bundled templates with None frame tolerated
    let res_frames: Vec<GrayFrame> = (0..3u64)
        .map(|i| frame_with_anchor(1.0, 200, 120, i, 260, 420))
        .collect();
    let res_refs = vec![Some(&res_frames[0]), None, Some(&res_frames[1]), Some(&res_frames[2])];
    let resolved = resolve_layout(&res_refs, None).expect("resolve_layout must succeed");
    assert_eq!(resolved.source, "anchor");
    assert_eq!(resolved.support, 3);
}

#[test]
fn matcher_mutation_hardening_boundaries() {
    // 1. glyph_core: < 20 bright pixels falls back to all-ones; exact 20 bright pixels keeps only those 20.
    let mut data19 = vec![0u8; 64];
    data19[..19].fill(BRIGHT_CORE);
    let c19 = glyph_core(&GrayFrame { width: 8, height: 8, data: data19 });
    assert_eq!(c19.iter().map(|&v| usize::from(v)).sum::<usize>(), 64);

    let mut data20 = vec![0u8; 64];
    data20[..20].fill(BRIGHT_CORE);
    let c20 = glyph_core(&GrayFrame { width: 8, height: 8, data: data20 });
    assert_eq!(c20.iter().map(|&v| usize::from(v)).sum::<usize>(), 20);

    // 2. classify_text ranks competing KO & ASSIST matches by score / min_score ratio (KO 1.0/0.55 > ASSIST 1.0/0.68).
    let tpls = bundled_templates();
    let mut both = noise(54, 252, 77, 40);
    paste(&mut both, &tpls.ko, 10, 4);
    paste(&mut both, &tpls.assist, 60, 32);
    let (winner, score) = classify_text(&both, None, 1.0, &[1.0]);
    assert_eq!(winner, "ko");
    assert!(score > 0.95);

    // 3. Even-support calibration computes exact midpoint median of x/y across 2 frames (90 & 94 -> 92.0; 60 & 62 -> 61.0).
    let mut f0 = noise(140, 200, 10, 40);
    let mut f1 = noise(140, 200, 11, 40);
    paste(&mut f0, &tpls.anchor, 90, 60);
    paste(&mut f1, &tpls.anchor, 94, 62);
    let even_lay = calibrate_layout(&[Some(&f0), Some(&f1)], None, &[1.0], MIN_SUPPORT, MIN_CONFIDENCE)
        .expect("2-frame calibration must succeed");
    assert_eq!(even_lay.support, 2);
    assert!((even_lay.x - 92.0).abs() < 1e-6, "expected median x=92.0, got {}", even_lay.x);
    assert!((even_lay.y - 61.0).abs() < 1e-6, "expected median y=61.0, got {}", even_lay.y);
}

#[test]
fn uniform_and_near_uniform_bright_patches_never_exceed_unit_ncc() {
    // Regression for PR 3-7 Windows real-video bug: in f32, bright uniform patches
    // (p = 255 -> sum_p2 ~ 6.5e7) suffered catastrophic cancellation in
    // `sum_p2 - sum_p^2 / m_sum`, yielding score > 1.0 (up to 3.096) and false positives.
    for constant_val in [255u8, 254, 240, 200] {
        let uniform = GrayFrame {
            width: 260,
            height: 70,
            data: vec![constant_val; 260 * 70],
        };
        let matches = match_text(&uniform, None, 1.0, &[1.0], true);
        assert_eq!(
            matches.ko.score, GATED_OUT,
            "uniform bright ({constant_val}) must gate out KO, got {}",
            matches.ko.score
        );
        assert_eq!(
            matches.assist.score, GATED_OUT,
            "uniform bright ({constant_val}) must gate out ASSIST, got {}",
            matches.assist.score
        );
        let (kind, score) = classify_text(&uniform, None, 1.0, &[1.0]);
        assert_eq!(kind, "other", "uniform bright ({constant_val}) must not classify as KO/ASSIST");
        assert!(score <= 1.0, "score must never exceed 1.0, got {score}");
    }

    // Near-uniform bright patch (255 with tiny 1-LSB perturbation) must stay strictly within [-1.0, 1.0].
    let mut near_uniform = vec![255u8; 260 * 70];
    for (idx, px) in near_uniform.iter_mut().enumerate() {
        if idx % 37 == 0 {
            *px = 254;
        }
    }
    let patch = GrayFrame { width: 260, height: 70, data: near_uniform };
    let matches = match_text(&patch, None, 1.0, &[1.0], true);
    for (label, s) in [("ko", matches.ko.score), ("assist", matches.assist.score)] {
        assert!(
            (-1.0..=1.0).contains(&s),
            "near-uniform bright {label} score out of [-1, 1]: {s}"
        );
    }
    let (kind, score) = classify_text(&patch, None, 1.0, &[1.0]);
    assert_eq!(kind, "other");
    assert!((-1.0..=1.0).contains(&score));
}
