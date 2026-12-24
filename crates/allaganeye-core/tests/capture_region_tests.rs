use allaganeye_core::error::ErrorKind;
use allaganeye_core::video::capture_region::{
    band_region_from_localization, consensus_scorebar_localization, default_scorebar_localizer,
    detect_mask_free_region, detect_region_blackout_overlap, detect_region_variance,
    detect_scorebar_band_region, emblem_and_margin, iou, largest_component_region,
    localize_from_rgb_bytes, localize_from_rgb_bytes_at_anchor, localize_scorebar,
    localize_scorebar_at_anchor, maximal_ones_rectangle, maybe_snap_full_frame, region_mean,
    scorebar_saturated_runs, top_edge_error_px, CaptureRegion, LocalizationSample, RegionTimeline,
    ScorebarLocalization, SegmentRegionEntry, BAND_SCAN_STRIDE, LOCALIZE_TARGET_RATIO,
    MIN_REGION_AREA_FRAC, OVERLAP_BRIGHT, OVERLAP_DARK, VAR_THRESHOLD,
};
use allaganeye_core::video::image_ops::connected_components_8;
use allaganeye_core::video::scorebar_eval::{
    has_scorebar_v2, EMBLEM_RELATIVE_POSITIONS, SCOREBAR_V2_PROBE_HEIGHT, SCOREBAR_V2_PROBE_WIDTH,
};
use proptest::prelude::*;
use serde_json::json;

fn synth_bar(y_top: usize, x_left: usize, x_right: usize) -> Vec<u8> {
    let (w, h) = (SCOREBAR_V2_PROBE_WIDTH, SCOREBAR_V2_PROBE_HEIGHT);
    let mut frame = vec![40u8; h * w * 3];
    for y in y_top..y_top + 45 {
        for x in x_left..=x_right {
            let idx = (y * w + x) * 3;
            frame[idx..idx + 3].copy_from_slice(&[50, 50, 200]);
        }
    }
    let bar_w = (x_right - x_left) as f64;
    for &(_name, cx_rel, hw_rel, ey1, ey2) in &EMBLEM_RELATIVE_POSITIONS {
        let cx = (x_left as f64 + cx_rel * bar_w) as usize;
        let hw = ((hw_rel * bar_w) as usize).max(2);
        for y in (y_top + ey1)..(y_top + ey2) {
            for (col, x) in (cx - hw..cx + hw).enumerate() {
                let rgb = if (col / 2) % 2 == 0 { [200, 30, 30] } else { [0, 0, 0] };
                let idx = (y * w + x) * 3;
                frame[idx..idx + 3].copy_from_slice(&rgb);
            }
        }
    }
    frame
}

#[test]
fn connected_components_and_grayscale_detector_edges() {
    assert!(connected_components_8(&[], 0, 0).0.is_empty());
    assert!(connected_components_8(&[1, 0], 2, 2).0.is_empty());

    // Diagonal 8-connectivity merges (0,0) and (1,1); separate (0,3) gets label 2.
    let mask = [
        1, 0, 0, 1,
        0, 1, 0, 0,
        0, 0, 0, 1,
    ];
    let (labels, stats) = connected_components_8(&mask, 3, 4);
    assert_eq!(stats.len(), 4); // bg + 3 components: (0,0)+(1,1), (3,0), (3,2)
    assert_eq!(stats[0].area, 8);
    assert_eq!(labels[0], labels[5]);
    assert_eq!(stats[1].area, 2);
    assert_eq!((stats[1].left, stats[1].top, stats[1].width, stats[1].height), (0, 0, 2, 2));

    // Snap full frame threshold boundary (>= 0.92 both w & h).
    let near_full = CaptureRegion { x: 0.02, y: 0.02, w: 0.92, h: 0.92, confidence: 0.9, source: "tierA".into() };
    assert_eq!(maybe_snap_full_frame(near_full), CaptureRegion::full_frame());
    let small = CaptureRegion { x: 0.1, y: 0.1, w: 0.5, h: 0.95, confidence: 0.9, source: "tierA".into() };
    assert_eq!(maybe_snap_full_frame(small.clone()), small);

    // Static frames, single frame, tiny speck, empty mask -> FULL_FRAME.
    let f_static = vec![100u8; 40 * 50];
    assert_eq!(detect_region_variance(&[&f_static, &f_static], 40, 50, VAR_THRESHOLD, MIN_REGION_AREA_FRAC), CaptureRegion::full_frame());
    assert_eq!(detect_region_variance(&[&f_static], 40, 50, VAR_THRESHOLD, MIN_REGION_AREA_FRAC), CaptureRegion::full_frame());

    // High-frame-count f64 variance preserves exact 0.25 variance across 1000 bright frames.
    let hi_a = vec![254u8; 20 * 20];
    let mut hi_b = vec![254u8; 20 * 20];
    for y in 2..12 {
        for x in 2..12 {
            hi_b[y * 20 + x] = 255;
        }
    }
    let many_var: Vec<&[u8]> = (0..1000)
        .map(|k| if k % 2 == 0 { hi_a.as_slice() } else { hi_b.as_slice() })
        .collect();
    let reg_hi = detect_region_variance(&many_var, 20, 20, 0.24, 0.08);
    assert_eq!(reg_hi.source, "tierA");
    assert_eq!(detect_region_variance(&many_var, 20, 20, 0.26, 0.08), CaptureRegion::full_frame());
    assert_eq!(detect_region_blackout_overlap(&[&f_static], 40, 50, OVERLAP_BRIGHT, OVERLAP_DARK, MIN_REGION_AREA_FRAC), CaptureRegion::full_frame());
    assert_eq!(detect_mask_free_region(&[&f_static], 40, 50, OVERLAP_BRIGHT, OVERLAP_DARK, MIN_REGION_AREA_FRAC), CaptureRegion::full_frame());

    // Tiny speck below min_area_frac -> FULL_FRAME.
    let mut s0 = vec![100u8; 60 * 100];
    let mut s1 = vec![100u8; 60 * 100];
    for y in 0..5 {
        for x in 0..5 {
            s0[y * 100 + x] = 200;
            s1[y * 100 + x] = 0;
        }
    }
    assert_eq!(detect_region_variance(&[&s0, &s1], 60, 100, VAR_THRESHOLD, MIN_REGION_AREA_FRAC), CaptureRegion::full_frame());
    assert_eq!(detect_mask_free_region(&[&s0, &s1], 60, 100, OVERLAP_BRIGHT, OVERLAP_DARK, MIN_REGION_AREA_FRAC), CaptureRegion::full_frame());
    assert_eq!(largest_component_region(&[], 0, 10, 0.08, "tierA", None), CaptureRegion::full_frame());

    // Two disjoint moving components -> picks strictly larger one.
    let mut m = vec![0u8; 50 * 100];
    for y in 0..10 { for x in 0..20 { m[y * 100 + x] = 1; } } // 200 px
    for y in 20..45 { for x in 30..70 { m[y * 100 + x] = 1; } } // 1000 px
    let reg = largest_component_region(&m, 50, 100, 0.08, "tierA", None);
    assert!((reg.x - 0.3).abs() < 1e-9 && (reg.y - 0.4).abs() < 1e-9 && (reg.confidence - 1.0).abs() < 1e-9);

    // Geometry / RegionTimeline serialization round-trip (legacy missing fallback_reason).
    let legacy = json!({"coarse": {"x": 0.0, "y": 0.0, "w": 1.0, "h": 1.0, "confidence": 1.0, "source": "fallback"}});
    let parsed: RegionTimeline = serde_json::from_value(legacy).unwrap();
    assert!(parsed.segments.is_empty() && parsed.fallback_reason.is_none());
    let with_seg = RegionTimeline {
        coarse: CaptureRegion::full_frame(),
        segments: vec![SegmentRegionEntry { time_range: (10.0, 20.0), region: small.clone() }],
        fallback_reason: Some("consensus_miss".into()),
    };
    let rt: RegionTimeline = serde_json::from_value(serde_json::to_value(&with_seg).unwrap()).unwrap();
    assert_eq!(rt, with_seg);
    assert!((iou(&small, &small) - 1.0).abs() < 1e-12);
    assert_eq!(top_edge_error_px(&small, &CaptureRegion::full_frame(), 1080), 108.0);
    assert!((region_mean(&f_static, 40, 50, &CaptureRegion::full_frame()) - 100.0).abs() < 1e-9);
}

#[test]
fn localize_scorebar_validation_agreement_and_anchor_boundaries() {
    let blank = vec![40u8; SCOREBAR_V2_PROBE_HEIGHT * SCOREBAR_V2_PROBE_WIDTH * 3];
    assert_eq!(localize_scorebar(&blank, 1080, 1920, BAND_SCAN_STRIDE, 1.0).unwrap_err().kind(), ErrorKind::ConfigValidation);
    assert_eq!(localize_scorebar(&blank, 1080, 1920, 0, LOCALIZE_TARGET_RATIO).unwrap_err().kind(), ErrorKind::ConfigValidation);
    assert_eq!(localize_scorebar(&blank, 720, 1280, BAND_SCAN_STRIDE, LOCALIZE_TARGET_RATIO).unwrap(), None);
    assert_eq!(localize_scorebar(&blank, 1080, 1920, BAND_SCAN_STRIDE, LOCALIZE_TARGET_RATIO).unwrap(), None);
    assert_eq!(localize_from_rgb_bytes(None, 1080, 1920), None);

    // Uniform cyan banner (high sat, zero edges) rejected; overwide band (>1440px) rejected.
    let mut cyan = blank.clone();
    for y in 100..145 {
        for x in 500..=1400 {
            let idx = (y * 1920 + x) * 3;
            cyan[idx..idx + 3].copy_from_slice(&[0, 220, 220]);
        }
    }
    assert_eq!(localize_scorebar(&cyan, 1080, 1920, BAND_SCAN_STRIDE, LOCALIZE_TARGET_RATIO).unwrap(), None);
    assert_eq!(emblem_and_margin(&cyan, 1080, 1920, &[("e", 600, 102, 665, 140)]), None);
    assert_eq!(emblem_and_margin(&cyan, 1080, 1920, &[("e", 665, 102, 600, 140)]), None);

    let mut overwide_band = vec![40u8; 45 * 1920 * 3];
    for y in 0..45 {
        for x in 100..=1800 {
            let idx = (y * 1920 + x) * 3;
            overwide_band[idx..idx + 3].copy_from_slice(&[50, 50, 200]);
        }
    }
    assert!(scorebar_saturated_runs(&overwide_band, 45, 1920).is_empty());

    // Centered top bar agrees with has_scorebar_v2 and works through default_scorebar_localizer.
    let top_bar = synth_bar(0, 580, 1340);
    assert_eq!(has_scorebar_v2(Some(&top_bar)), Some(true));
    let loc = default_scorebar_localizer(&top_bar, None).expect("localize top bar");
    assert_eq!(loc.y_top, 0);
    assert_eq!(loc.y_bottom, 45);
    assert!(loc.confidence > 0.0 && loc.confidence <= 1.0);
    let at_loc = default_scorebar_localizer(&top_bar, Some(&loc)).expect("at-anchor top bar");
    assert_eq!(at_loc.y_top, 0);

    // At-anchor validation & near-bottom H clamp guard.
    assert_eq!(localize_scorebar_at_anchor(&top_bar, 1080, 1920, &loc, BAND_SCAN_STRIDE, 1.0).unwrap_err().kind(), ErrorKind::ConfigValidation);
    assert_eq!(localize_scorebar_at_anchor(&top_bar, 720, 1280, &loc, BAND_SCAN_STRIDE, LOCALIZE_TARGET_RATIO).unwrap(), None);
    assert_eq!(localize_from_rgb_bytes_at_anchor(None, &loc, 1080, 1920), None);
    let bottom_anchor = ScorebarLocalization { x_left: 614, x_right: 1305, y_top: 1050, y_bottom: 1095, confidence: 1.0 };
    assert_eq!(localize_scorebar_at_anchor(&top_bar, 1080, 1920, &bottom_anchor, BAND_SCAN_STRIDE, LOCALIZE_TARGET_RATIO).unwrap(), None);
}

#[test]
fn consensus_edge_cases_and_band_region_clamping() {
    assert_eq!(consensus_scorebar_localization(0.0, 8, 2, |_| LocalizationSample::Miss), None);
    assert_eq!(consensus_scorebar_localization(100.0, 0, 2, |_| LocalizationSample::Miss), None);
    assert_eq!(detect_scorebar_band_region(600.0, 1920, 1080, 4, 2, |_| LocalizationSample::Unknown), CaptureRegion::full_frame());

    // Scattered 1-hit clusters -> dominant cluster < min_hits -> None.
    let scattered = [
        ScorebarLocalization { x_left: 500, x_right: 1200, y_top: 10, y_bottom: 55, confidence: 0.9 },
        ScorebarLocalization { x_left: 500, x_right: 1200, y_top: 200, y_bottom: 245, confidence: 0.9 },
        ScorebarLocalization { x_left: 500, x_right: 1200, y_top: 400, y_bottom: 445, confidence: 0.9 },
    ];
    let mut idx = 0;
    assert_eq!(
        consensus_scorebar_localization(300.0, 3, 2, |_| {
            let v = LocalizationSample::Hit(scattered[idx]);
            idx += 1;
            v
        }),
        None
    );

    // Higher mean confidence breaks equal cluster size tie even when later in y_top order.
    let conf_tie = [
        ScorebarLocalization { x_left: 500, x_right: 1200, y_top: 10, y_bottom: 55, confidence: 0.4 },
        ScorebarLocalization { x_left: 500, x_right: 1200, y_top: 16, y_bottom: 61, confidence: 0.5 },
        ScorebarLocalization { x_left: 600, x_right: 1300, y_top: 300, y_bottom: 345, confidence: 0.9 },
        ScorebarLocalization { x_left: 600, x_right: 1300, y_top: 306, y_bottom: 351, confidence: 0.95 },
    ];
    let mut k = 0;
    let picked = consensus_scorebar_localization(400.0, 4, 2, |_| {
        let v = LocalizationSample::Hit(conf_tie[k]);
        k += 1;
        v
    })
    .unwrap();
    assert_eq!(picked.y_top, 303);
    assert!((picked.confidence - 0.925).abs() < 1e-12);

    // band_region_from_localization clamps out-of-range coordinates.
    let oob = ScorebarLocalization { x_left: 1800, x_right: 2200, y_top: 1060, y_bottom: 1200, confidence: 0.7 };
    let r = band_region_from_localization(&oob, 1920, 1080);
    assert!(r.x + r.w <= 1.0 + 1e-12 && r.y + r.h <= 1.0 + 1e-12 && r.source == "band");
}

#[test]
fn mutation_hardening_boundaries() {
    // 1. Consensus timestamp grid, NaN duration, exact min_hits boundary.
    assert_eq!(consensus_scorebar_localization(f64::NAN, 4, 2, |_| LocalizationSample::Miss), None);
    let mut seen_times = Vec::new();
    let base_loc = ScorebarLocalization { x_left: 500, x_right: 1200, y_top: 12, y_bottom: 57, confidence: 0.8 };
    let got = consensus_scorebar_localization(100.0, 3, 2, |t| {
        seen_times.push(t);
        if seen_times.len() <= 2 {
            LocalizationSample::Hit(base_loc)
        } else {
            LocalizationSample::Miss
        }
    });
    assert_eq!(seen_times, vec![25.0, 50.0, 75.0]);
    assert_eq!(got, Some(base_loc));

    // 2. Non-zero origin mask-free region (mask on top and left) + exact min_area_frac boundary.
    let (h, w) = (60usize, 100usize);
    let mut m0 = vec![220u8; h * w];
    let mut m1 = vec![220u8; h * w];
    for y in 12..42 {
        for x in 20..70 {
            m0[y * w + x] = 160;
            m1[y * w + x] = 5;
        }
    }
    let mf = detect_mask_free_region(&[&m0, &m1], h, w, OVERLAP_BRIGHT, OVERLAP_DARK, MIN_REGION_AREA_FRAC);
    assert!((mf.x - 0.2).abs() < 1e-12 && (mf.y - 0.2).abs() < 1e-12);
    assert!((mf.w - 0.5).abs() < 1e-12 && (mf.h - 0.5).abs() < 1e-12);
    // Exact area fraction 0.25 == min_area_frac 0.25 is accepted (strict `<`).
    let mf_exact = detect_mask_free_region(&[&m0, &m1], h, w, OVERLAP_BRIGHT, OVERLAP_DARK, 0.25);
    assert!(!mf_exact.is_full_frame());

    // 3. Variance exact threshold (var = 49 < 80, var = 81 == 81 rejected, > 80 accepted) + truncated frames.
    let mut v0 = vec![100u8; h * w];
    let mut v1 = vec![100u8; h * w];
    for y in 10..40 {
        for x in 20..70 {
            v0[y * w + x] = 100;
            v1[y * w + x] = 114; // mean=107, var=49 (sq=98, sq/2=49 < 80, sq*2=196 > 80)
        }
    }
    assert_eq!(detect_region_variance(&[&v0, &v1], h, w, 80.0, MIN_REGION_AREA_FRAC), CaptureRegion::full_frame());
    assert_eq!(detect_region_variance(&[&v0, &v1], h, w, 49.0, MIN_REGION_AREA_FRAC), CaptureRegion::full_frame());
    assert!(!detect_region_variance(&[&v0, &v1], h, w, 48.0, MIN_REGION_AREA_FRAC).is_full_frame());
    assert_eq!(detect_region_variance(&[&[0u8; 5], &[0u8; 5]], h, w, 80.0, MIN_REGION_AREA_FRAC), CaptureRegion::full_frame());
    assert_eq!(detect_region_blackout_overlap(&[&[0u8; 5], &[0u8; 5]], h, w, OVERLAP_BRIGHT, OVERLAP_DARK, MIN_REGION_AREA_FRAC), CaptureRegion::full_frame());
    assert_eq!(maximal_ones_rectangle(&[1u8; 2], 4, 4), None);
    assert!(connected_components_8(&[1u8; 4], 2, 0).0.is_empty());

    // 4. Scorebar width gate exact endpoints (499px rejected, 500px kept, 1440px kept, 1441px rejected).
    let make_band = |x0: usize, width: usize| {
        let mut band = vec![40u8; 45 * 1920 * 3];
        for y in 0..45 {
            for x in x0..(x0 + width) {
                let idx = (y * 1920 + x) * 3;
                band[idx..idx + 3].copy_from_slice(&[50, 50, 200]);
            }
        }
        band
    };
    assert!(scorebar_saturated_runs(&make_band(100, 499), 45, 1920).is_empty());
    assert_eq!(scorebar_saturated_runs(&make_band(100, 500), 45, 1920), vec![(100, 599)]);
    assert_eq!(scorebar_saturated_runs(&make_band(100, 1440), 45, 1920), vec![(100, 1539)]);
    assert!(scorebar_saturated_runs(&make_band(100, 1441), 45, 1920).is_empty());

    // 5. Non-clamped confidence with target_ratio = 10.0 on both localize_scorebar and localize_scorebar_at_anchor + truncated buffer.
    let bar = synth_bar(120, 500, 1400);
    let loc10 = localize_scorebar(&bar, 1080, 1920, BAND_SCAN_STRIDE, 10.0).unwrap().unwrap();
    assert!(loc10.confidence > 0.0 && loc10.confidence < 1.0, "got {}", loc10.confidence);
    let at10 = localize_scorebar_at_anchor(&bar, 1080, 1920, &loc10, BAND_SCAN_STRIDE, 10.0).unwrap().unwrap();
    assert!((at10.confidence - loc10.confidence).abs() < 1e-12);
    assert_eq!(localize_scorebar(&[0u8; 16], 1080, 1920, BAND_SCAN_STRIDE, 2.0).unwrap(), None);
    assert_eq!(localize_scorebar_at_anchor(&[0u8; 16], 1080, 1920, &loc10, BAND_SCAN_STRIDE, 2.0).unwrap(), None);
    assert_eq!(emblem_and_margin(&[0u8; 16], 1080, 1920, &[("e", 0, 0, 10, 10)]), None);
}

proptest! {
    #[test]
    fn prop_maximal_ones_rectangle_contains_only_ones(
        h in 1usize..12,
        w in 1usize..12,
        bits in prop::collection::vec(0u8..=1u8, 1..=144)
    ) {
        let mut mask = vec![0u8; h * w];
        for (i, slot) in mask.iter_mut().enumerate() {
            *slot = bits[i % bits.len()];
        }
        let rect = maximal_ones_rectangle(&mask, h, w);
        let any_one = mask.iter().any(|&b| b > 0);
        prop_assert_eq!(rect.is_some(), any_one);
        if let Some((x0, y0, x1, y1)) = rect {
            prop_assert!(x0 < x1 && x1 <= w && y0 < y1 && y1 <= h);
            for y in y0..y1 {
                for x in x0..x1 {
                    prop_assert_eq!(mask[y * w + x], 1);
                }
            }
        }
    }

    #[test]
    fn prop_connected_components_partition_all_pixels(
        h in 1usize..10,
        w in 1usize..10,
        bits in prop::collection::vec(0u8..=1u8, 1..=100)
    ) {
        let mut mask = vec![0u8; h * w];
        for (i, slot) in mask.iter_mut().enumerate() {
            *slot = bits[i % bits.len()];
        }
        let (labels, stats) = connected_components_8(&mask, h, w);
        prop_assert_eq!(labels.len(), h * w);
        let total_area: usize = stats.iter().map(|s| s.area).sum();
        prop_assert_eq!(total_area, h * w);
        for (i, &px) in mask.iter().enumerate() {
            prop_assert_eq!(labels[i] != 0, px != 0);
        }
    }
}
