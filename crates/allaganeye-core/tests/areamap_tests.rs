use allaganeye_core::video::areamap::{
    component_luma_stats, detect_areamap_seed, iou_xywh, resolve_match_regions_with, seed_score,
    static_components, temporal_stack, AreaMapDetection, ResolveMatchRegionsOptions,
};
use allaganeye_core::video::image_ops::{
    canny_edges_u8, morph_close_rect, morph_dilate_rect, morph_erode_rect, morph_open_rect,
};
use proptest::prelude::*;

#[test]
fn image_ops_morph_and_canny_edge_cases() {
    assert!(morph_dilate_rect(&[], 0, 0, 3).is_empty());
    assert!(morph_dilate_rect(&[1, 0], 2, 2, 3).is_empty());
    assert_eq!(morph_dilate_rect(&[1, 0, 1, 0], 2, 2, 1), vec![1, 0, 1, 0]);
    assert_eq!(morph_erode_rect(&[1, 1, 1, 0], 2, 2, 3), vec![0, 0, 0, 0]);
    assert_eq!(morph_close_rect(&[0, 0, 0, 0], 2, 2, 3), vec![0, 0, 0, 0]);
    assert_eq!(morph_open_rect(&[1, 1, 1, 1], 2, 2, 3), vec![1, 1, 1, 1]);
    assert!(canny_edges_u8(&[], 0, 0, 50.0, 150.0).is_empty());
    assert!(canny_edges_u8(&[10u8; 4], 4, 4, 50.0, 150.0).is_empty());

    let mut step = vec![0u8; 16 * 16];
    for y in 0..16 {
        for x in 8..16 {
            step[y * 16 + x] = 255;
        }
    }
    assert_eq!(canny_edges_u8(&step, 16, 16, 150.0, 50.0), canny_edges_u8(&step, 16, 16, 50.0, 150.0));
}

#[test]
fn areamap_edge_cases_whole_frame_guard_and_consensus_branches() {
    assert!(temporal_stack(&[], 10, 10).0.is_empty());
    assert!(temporal_stack(&[&[0u8; 3]], 10, 10).0.is_empty());
    assert!(static_components(&[], &[], 0, 0).is_empty());
    assert_eq!(component_luma_stats(&[], &[], 10, 10, (0, 0, 0, 0)), (0.0, 0.0));
    assert_eq!(iou_xywh((0.0, 0.0, 0.0, 0.0), (0.0, 0.0, 0.0, 0.0)), 0.0);

    // Fewer than 3 frames -> None.
    let frame = vec![128u8; 100 * 160 * 3];
    assert_eq!(detect_areamap_seed(&[&frame, &frame], 100, 160), None);
    assert_eq!(detect_areamap_seed(&[&frame, &frame, &frame], 0, 160), None);

    // Whole-frame static texture -> A_MAX_DIM_FRAC guard rejects -> None.
    let mut full = vec![128u8; 100 * 160 * 3];
    for y in 0..100 {
        for x in (0..160).step_by(8) {
            let idx = (y * 160 + x) * 3;
            full[idx..idx + 3].copy_from_slice(&[200, 200, 200]);
        }
    }
    assert_eq!(detect_areamap_seed(&[&full, &full, &full], 100, 160), None);

    // Flat static block (zero edges) fails A_MIN_EDGE_DENSITY.
    let mut f0 = vec![20u8; 100 * 160 * 3];
    let mut f1 = vec![200u8; 100 * 160 * 3];
    let mut f2 = vec![30u8; 100 * 160 * 3];
    for y in 10..50 {
        for x in 10..60 {
            let idx = (y * 160 + x) * 3;
            f0[idx..idx + 3].copy_from_slice(&[130, 130, 130]);
            f1[idx..idx + 3].copy_from_slice(&[130, 130, 130]);
            f2[idx..idx + 3].copy_from_slice(&[130, 130, 130]);
        }
    }
    assert_eq!(detect_areamap_seed(&[&f0, &f1, &f2], 100, 160), None);

    // All windows miss -> dropped with warning.
    let (res_miss, warns_miss) = resolve_match_regions_with(
        &[(1, 100.0, 1100.0)],
        &ResolveMatchRegionsOptions::default(),
        |_| None,
        |_| None,
    );
    assert!(res_miss.is_empty());
    assert!(warns_miss[0].contains("all 3 windows produced no detection"));

    // No majority cluster (1-1 split across 3 windows).
    let b1 = Some(AreaMapDetection { x: 0.01, y: 0.02, w: 0.28, h: 0.35, score: 0.9 });
    let b2 = Some(AreaMapDetection { x: 0.50, y: 0.50, w: 0.20, h: 0.20, score: 0.5 });
    let seq = [b1, None, b2];
    let mut i = 0;
    let (res_split, warns_split) = resolve_match_regions_with(
        &[(2, 100.0, 1100.0)],
        &ResolveMatchRegionsOptions::default(),
        |_| Some(vec![0u8; 1920 * 1080 * 3]),
        |_| {
            let v = seq[i];
            i += 1;
            v
        },
    );
    assert!(res_split.is_empty());
    assert!(warns_split[0].contains("no majority cluster"));

    // Short match (< 2 * edge_margin) falls back to full interval; windows=1, fpw=1 path.
    let mut seen_ts = Vec::new();
    let (res_short, warns_short) = resolve_match_regions_with(
        &[(1, 0.0, 90.0)],
        &ResolveMatchRegionsOptions { windows: 1, frames_per_window: 1, ..ResolveMatchRegionsOptions::default() },
        |t| {
            seen_ts.push(t);
            Some(vec![0u8; 1920 * 1080 * 3])
        },
        |_| b1,
    );
    assert_eq!(seen_ts, vec![45.0]);
    assert_eq!(res_short.len(), 1);
    assert!(!res_short[0].scattered && warns_short.is_empty());
    assert!(resolve_match_regions_with(&[(1, 0.0, 100.0)], &ResolveMatchRegionsOptions { windows: 0, ..ResolveMatchRegionsOptions::default() }, |_| None, |_| None).0.is_empty());
    assert!(seed_score(130.0, 35.0) < seed_score(220.0, 35.0));
    assert!(seed_score(130.0, 35.0) < seed_score(130.0, 70.0));
}

#[test]
fn areamap_mutation_hardening_medians_luma_ordering_and_window_timestamps() {
    // 1. Even-length temporal_stack median & std check (n=4).
    let (h, w) = (4usize, 4usize);
    let f0 = vec![10u8; h * w * 3];
    let f1 = vec![20u8; h * w * 3];
    let f2 = vec![40u8; h * w * 3];
    let f3 = vec![90u8; h * w * 3];
    let (med, std_g) = temporal_stack(&[&f0, &f1, &f2, &f3], h, w);
    assert!((med[0] - 30.0).abs() < 1e-4, "med={}", med[0]); // (20 + 40) / 2
    assert!((std_g[0] - 30.82207).abs() < 1e-3, "std={}", std_g[0]);

    // 1b. High-frame-count f64 accumulation preserves exact 0.5 std without f32 drift.
    let f_lo = vec![254u8; 3];
    let f_hi = vec![255u8; 3];
    let many_refs: Vec<&[u8]> = (0..2000)
        .map(|k| if k % 2 == 0 { f_lo.as_slice() } else { f_hi.as_slice() })
        .collect();
    let (many_med, many_std) = temporal_stack(&many_refs, 1, 1);
    assert!((many_med[0] - 254.5).abs() < 1e-6, "many_med={}", many_med[0]);
    assert!((many_std[0] - 0.5).abs() < 1e-6, "many_std={}", many_std[0]);

    // 2. UI panel ABOVE map box (first in scan order) MUST lose to map box via component_luma_stats.
    let (fh, fw) = (180usize, 320usize);
    let bgs = [[20u8, 30, 40], [200, 190, 180], [25, 35, 45], [195, 185, 175]];
    let mut frames: Vec<Vec<u8>> = Vec::new();
    for bg in bgs {
        let mut img = vec![0u8; fh * fw * 3];
        for px in img.as_chunks_mut::<3>().0 {
            *px = bg;
        }
        // High-contrast UI panel at top-left (y=10..60, x=10..90): std_lum >> 50
        for y in 10..60 {
            for x in 10..90 {
                let v = if ((y / 4) + (x / 4)) % 2 == 0 { 245 } else { 5 };
                let i = (y * fw + x) * 3;
                img[i..i + 3].copy_from_slice(&[v, v, v]);
            }
        }
        // Semi-transparent map panel lower down (y=90..145, x=180..270): mean ~130, std ~25
        for y in 90..145 {
            for x in 180..270 {
                let v = if ((y / 6) + (x / 6)) % 2 == 0 { 155 } else { 105 };
                let i = (y * fw + x) * 3;
                img[i..i + 3].copy_from_slice(&[v, v, v]);
            }
        }
        frames.push(img);
    }
    let refs: Vec<&[u8]> = frames.iter().map(Vec::as_slice).collect();
    let chosen = detect_areamap_seed(&refs, fh, fw).expect("should choose map over UI");
    assert!(chosen.y > 0.45 && chosen.x > 0.50, "wrongly picked top UI: {chosen:?}");

    // 3. Exact 3-window x 5-frame timestamp schedule, short buffer filtering, and even-length median bbox.
    let mut seen_ts = Vec::new();
    let mut frame_counts = Vec::new();
    let boxes = [
        Some(AreaMapDetection { x: 0.10, y: 0.20, w: 0.30, h: 0.40, score: 0.8 }),
        Some(AreaMapDetection { x: 0.12, y: 0.22, w: 0.30, h: 0.40, score: 0.8 }),
        Some(AreaMapDetection { x: 0.70, y: 0.70, w: 0.10, h: 0.10, score: 0.5 }),
    ];
    let mut w_idx = 0usize;
    let (res, warns) = resolve_match_regions_with(
        &[(1, 100.0, 1100.0)],
        &ResolveMatchRegionsOptions::default(),
        |t| {
            seen_ts.push(t);
            if seen_ts.len() == 1 {
                Some(vec![0u8; 16]) // truncated -> must be filtered out
            } else {
                Some(vec![0u8; 1920 * 1080 * 3])
            }
        },
        |fs| {
            frame_counts.push(fs.len());
            let v = boxes[w_idx];
            w_idx += 1;
            v
        },
    );
    let expected_ts = vec![
        156.0, 158.0, 160.0, 162.0, 164.0,
        596.0, 598.0, 600.0, 602.0, 604.0,
        1036.0, 1038.0, 1040.0, 1042.0, 1044.0,
    ];
    assert_eq!(seen_ts, expected_ts);
    assert_eq!(frame_counts, vec![4, 5, 5]);
    assert_eq!(res.len(), 1);
    assert!(res[0].scattered && warns.len() == 1);
    let r = &res[0].region;
    assert!((r.x - 0.11).abs() < 1e-12 && (r.y - 0.21).abs() < 1e-12);
    assert!((r.w - 0.30).abs() < 1e-12 && (r.h - 0.40).abs() < 1e-12);
}

proptest! {
    #[test]
    fn prop_iou_xywh_symmetric_and_bounded(
        ax in 0.0f64..0.5, ay in 0.0f64..0.5, aw in 0.05f64..0.5, ah in 0.05f64..0.5,
        bx in 0.0f64..0.5, by in 0.0f64..0.5, bw in 0.05f64..0.5, bh in 0.05f64..0.5,
    ) {
        let ab = iou_xywh((ax, ay, aw, ah), (bx, by, bw, bh));
        let ba = iou_xywh((bx, by, bw, bh), (ax, ay, aw, ah));
        prop_assert!((ab - ba).abs() < 1e-12);
        prop_assert!((0.0..=1.0 + 1e-12).contains(&ab));
    }

    #[test]
    fn prop_morph_dilate_ge_src_and_erode_le_src(
        h in 2usize..10,
        w in 2usize..10,
        bits in prop::collection::vec(0u8..=1u8, 4..=100),
    ) {
        let mut src = vec![0u8; h * w];
        for (i, slot) in src.iter_mut().enumerate() {
            *slot = bits[i % bits.len()];
        }
        let d = morph_dilate_rect(&src, h, w, 3);
        let e = morph_erode_rect(&src, h, w, 3);
        for i in 0..src.len() {
            prop_assert!(d[i] >= src[i]);
            prop_assert!(e[i] <= src[i]);
        }
    }
}
