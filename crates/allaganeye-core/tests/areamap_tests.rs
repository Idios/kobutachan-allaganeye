use allaganeye_core::video::areamap::{
    detect_areamap_in_rgb, detect_areamap_seed, iou_xywh, is_parchment_rgb,
    resolve_match_regions_with, temporal_median_rgb, AreaMapDetection, ResolveMatchRegionsOptions,
    AREAMAP_WORK_H, AREAMAP_WORK_W,
};
use allaganeye_core::video::image_ops::{
    canny_edges_u8, morph_close_rect, morph_dilate_rect, morph_erode_rect, morph_open_rect,
};
use proptest::prelude::*;

const PARCHMENT: [u8; 3] = [175, 162, 122];
const BRONZE_RIM: [u8; 3] = [55, 48, 35];
const DARK_BG: [u8; 3] = [30, 38, 48];

fn fill_rect(img: &mut [u8], w: usize, x0: usize, y0: usize, x1: usize, y1: usize, color: [u8; 3]) {
    for y in y0..y1 {
        let row = y * w;
        for x in x0..x1 {
            let idx = (row + x) * 3;
            img[idx..idx + 3].copy_from_slice(&color);
        }
    }
}

fn draw_bordered_rect(
    img: &mut [u8],
    dims: (usize, usize),
    rect: (usize, usize, usize, usize),
    fill: [u8; 3],
    border: [u8; 3],
    border_px: usize,
) {
    let (h, w) = dims;
    let (x0, y0, x1, y1) = rect;
    let x1c = x1.min(w);
    let y1c = y1.min(h);
    fill_rect(img, w, x0, y0, x1c, y1c, border);
    let ix0 = (x0 + border_px).min(x1c);
    let iy0 = (y0 + border_px).min(y1c);
    let ix1 = x1c.saturating_sub(border_px).max(ix0);
    let iy1 = y1c.saturating_sub(border_px).max(iy0);
    fill_rect(img, w, ix0, iy0, ix1, iy1, fill);
}

fn draw_filled_circle(
    img: &mut [u8],
    dims: (usize, usize),
    circle: (isize, isize, isize),
    fill: [u8; 3],
    border: [u8; 3],
) {
    let (h, w) = dims;
    let (cx, cy, radius) = circle;
    let r2 = radius * radius;
    let ir2 = (radius - 2).max(0) * (radius - 2).max(0);
    for y in 0..h as isize {
        let dy = y - cy;
        for x in 0..w as isize {
            let dx = x - cx;
            let d2 = dx * dx + dy * dy;
            if d2 <= r2 {
                let color = if d2 >= ir2 { border } else { fill };
                let idx = (y as usize * w + x as usize) * 3;
                img[idx..idx + 3].copy_from_slice(&color);
            }
        }
    }
}

fn make_bg(h: usize, w: usize, color: [u8; 3]) -> Vec<u8> {
    let mut img = vec![0u8; h * w * 3];
    for px in img.as_chunks_mut::<3>().0 {
        *px = color;
    }
    img
}

fn assert_box_close(det: AreaMapDetection, exp: (f64, f64, f64, f64), tol: f64) {
    assert!((det.x - exp.0).abs() <= tol, "x: {} vs {}", det.x, exp.0);
    assert!((det.y - exp.1).abs() <= tol, "y: {} vs {}", det.y, exp.1);
    assert!((det.w - exp.2).abs() <= tol, "w: {} vs {}", det.w, exp.2);
    assert!((det.h - exp.3).abs() <= tol, "h: {} vs {}", det.h, exp.3);
    assert!(det.x >= 0.0 && det.y >= 0.0);
    assert!(det.x + det.w <= 1.0 + 1e-9 && det.y + det.h <= 1.0 + 1e-9);
    assert!(det.score > 0.0);
}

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
    assert_eq!(
        canny_edges_u8(&step, 16, 16, 150.0, 50.0),
        canny_edges_u8(&step, 16, 16, 50.0, 150.0)
    );
}

#[test]
fn parchment_color_and_temporal_median_boundaries() {
    // Representative FF14 parchment/sepia map tones.
    assert!(is_parchment_rgb(175, 162, 122));
    assert!(is_parchment_rgb(155, 148, 110));
    assert!(is_parchment_rgb(198, 180, 130));
    assert!(is_parchment_rgb(120, 112, 85));

    // Rejected tones: too dark, too bright/white, neutral gray, vivid orange/cork, vivid lava, blue/cyan.
    assert!(!is_parchment_rgb(44, 41, 30));
    assert!(!is_parchment_rgb(55, 48, 35)); // dark bronze rim must not count as parchment
    assert!(!is_parchment_rgb(74, 68, 50)); // below PARCHMENT_MAX_MIN = 75
    assert!(!is_parchment_rgb(236, 224, 180));
    assert!(!is_parchment_rgb(150, 150, 150));
    assert!(!is_parchment_rgb(250, 250, 248));
    assert!(!is_parchment_rgb(0, 0, 0));
    assert!(!is_parchment_rgb(200, 125, 65)); // corkboard / orange hue < 28 deg
    assert!(!is_parchment_rgb(210, 140, 30)); // vivid lava / saturation > 56%
    assert!(!is_parchment_rgb(80, 140, 200)); // cyan/blue UI

    // Temporal median guards and odd/even values + flash suppression.
    assert!(temporal_median_rgb(&[], 2, 2).is_empty());
    assert!(temporal_median_rgb(&[&[1u8; 3]], 2, 2).is_empty());
    assert!(temporal_median_rgb(&[&[1u8; 3]], usize::MAX, 2).is_empty());
    assert!(temporal_median_rgb(&[&[1u8; 3]], 0, 2).is_empty());

    let f0 = vec![10u8; 6];
    let f1 = vec![250u8; 6]; // transient flash
    let f2 = vec![14u8; 6];
    let f3 = vec![18u8; 6];
    let f4 = vec![12u8; 6];
    assert_eq!(
        temporal_median_rgb(&[&f0, &f1, &f2, &f3, &f4], 1, 2),
        vec![14u8; 6]
    );
    assert_eq!(
        temporal_median_rgb(&[&f0, &f2, &f3, &f1], 1, 2),
        vec![16u8; 6] // (14 + 18) / 2
    );
}

#[test]
fn detector_handles_layouts_distractors_flash_and_hires_downscale() {
    let (h, w) = (AREAMAP_WORK_H, AREAMAP_WORK_W);

    // 1. Top-left flush window with bronze border on right & bottom (screen edges left & top).
    let mut top_left = make_bg(h, w, DARK_BG);
    fill_rect(&mut top_left, w, 0, 0, 91, 95, PARCHMENT);
    fill_rect(&mut top_left, w, 89, 0, 91, 95, BRONZE_RIM);
    fill_rect(&mut top_left, w, 0, 93, 91, 95, BRONZE_RIM);
    let d_tl = detect_areamap_in_rgb(&top_left, h, w).expect("top-left map");
    assert_box_close(d_tl, (0.0, 0.0, 90.0 / w as f64, 94.0 / h as f64), 0.02);

    // 1b. Flush top-left map with 2px dark bronze rim on ALL 4 sides (incl. x=0..1, y=0..1)
    // and a 5px dark top ribbon must still pass the screen-edge parchment continuity check.
    let mut top_left_rimmed = make_bg(h, w, DARK_BG);
    draw_bordered_rect(
        &mut top_left_rimmed,
        (h, w),
        (0, 0, 91, 95),
        PARCHMENT,
        BRONZE_RIM,
        2,
    );
    fill_rect(&mut top_left_rimmed, w, 2, 2, 89, 5, BRONZE_RIM);
    let d_tlr = detect_areamap_in_rgb(&top_left_rimmed, h, w).expect("flush top-left rimmed map");
    assert_box_close(d_tlr, (0.0, 0.0, 90.0 / w as f64, 94.0 / h as f64), 0.02);

    // 2. Center, bottom-right, ultrawide (ar ~ 0.73), and wide (ar ~ 1.21) layouts.
    let cases = [
        (160usize, 65usize, 250usize, 155usize), // center-ish
        (356, 154, 476, 258),                    // bottom-right
        (22, 46, 108, 160),                      // ultrawide (~0.75 AR)
        (365, 156, 471, 244),                    // wide (~1.20 AR)
    ];
    for (x0, y0, x1, y1) in cases {
        let mut img = make_bg(h, w, DARK_BG);
        draw_bordered_rect(&mut img, (h, w), (x0, y0, x1, y1), PARCHMENT, BRONZE_RIM, 2);
        let det = detect_areamap_in_rgb(&img, h, w)
            .unwrap_or_else(|| panic!("expected detection for ({x0},{y0},{x1},{y1})"));
        assert_box_close(
            det,
            (
                x0 as f64 / w as f64,
                y0 as f64 / h as f64,
                (x1 - x0) as f64 / w as f64,
                (y1 - y0) as f64 / h as f64,
            ),
            0.02,
        );
    }

    // 3. Coexistence with white anime card, black chat mask, orange corkboard, and circular minimap.
    let mut busy = make_bg(h, w, [60, 70, 55]);
    draw_bordered_rect(
        &mut busy,
        (h, w),
        (4, 164, 104, 258),
        [245, 245, 248],
        BRONZE_RIM,
        2,
    ); // white card
    fill_rect(&mut busy, w, 0, 195, 125, 268, [2, 2, 2]); // black chat mask
    draw_bordered_rect(
        &mut busy,
        (h, w),
        (385, 10, 472, 110),
        [205, 130, 70],
        BRONZE_RIM,
        2,
    ); // corkboard
    draw_filled_circle(&mut busy, (h, w), (448, 36, 22), PARCHMENT, BRONZE_RIM); // circular minimap
    draw_bordered_rect(
        &mut busy,
        (h, w),
        (326, 70, 412, 154),
        PARCHMENT,
        BRONZE_RIM,
        2,
    ); // real area map
    let d_busy = detect_areamap_in_rgb(&busy, h, w).expect("map among distractors");
    assert_box_close(
        d_busy,
        (
            326.0 / w as f64,
            70.0 / h as f64,
            86.0 / w as f64,
            84.0 / h as f64,
        ),
        0.02,
    );

    // 4. Semi-transparent parchment over flashing spells across 5 frames -> temporal median recovers map.
    let flashes = [
        [255u8, 40, 220],
        [40, 255, 255],
        [20, 30, 40],
        [180, 168, 126],
        [176, 162, 120],
    ];
    let mut flash_frames = Vec::new();
    for bg in flashes {
        let mut img = make_bg(h, w, bg);
        draw_bordered_rect(
            &mut img,
            (h, w),
            (24, 48, 110, 158),
            PARCHMENT,
            BRONZE_RIM,
            2,
        );
        // Corrupt the interior on two minority frames to simulate bright spell bloom bleeding through.
        if bg[0] == 255 || bg[1] == 255 {
            fill_rect(&mut img, w, 28, 52, 106, 154, [240, 240, 255]);
        }
        flash_frames.push(img);
    }
    let refs: Vec<&[u8]> = flash_frames.iter().map(Vec::as_slice).collect();
    let d_flash = detect_areamap_seed(&refs, h, w).expect("temporal median recovers map");
    assert_box_close(
        d_flash,
        (
            24.0 / w as f64,
            48.0 / h as f64,
            86.0 / w as f64,
            110.0 / h as f64,
        ),
        0.02,
    );

    // 5. Full 1920x1080 input downscales cleanly and detects the same normalized box.
    let (fh, fw) = (1080usize, 1920usize);
    let mut hires = make_bg(fh, fw, DARK_BG);
    draw_bordered_rect(
        &mut hires,
        (fh, fw),
        (96, 192, 440, 632),
        PARCHMENT,
        BRONZE_RIM,
        8,
    );
    let d_hi = detect_areamap_in_rgb(&hires, fh, fw).expect("hires downscale detection");
    assert_box_close(
        d_hi,
        (
            96.0 / fw as f64,
            192.0 / fh as f64,
            344.0 / fw as f64,
            440.0 / fh as f64,
        ),
        0.02,
    );
}

#[test]
fn detector_rejects_negatives_and_invalid_inputs() {
    let (h, w) = (AREAMAP_WORK_H, AREAMAP_WORK_W);

    // Input guards.
    let small = vec![128u8; 20 * 20 * 3];
    assert_eq!(detect_areamap_in_rgb(&small, 20, 20), None);
    assert_eq!(detect_areamap_in_rgb(&small, h, w), None);
    let blank = make_bg(h, w, DARK_BG);
    assert_eq!(detect_areamap_seed(&[&blank, &blank], h, w), None);
    assert_eq!(detect_areamap_seed(&[&blank, &blank, &blank], 0, w), None);
    assert_eq!(detect_areamap_seed(&[&small, &small, &small], h, w), None);

    // Sub-minimum asymmetric strips must be rejected identically by seed and single-frame APIs.
    let strip = vec![128u8; 10 * 600 * 3];
    assert_eq!(detect_areamap_in_rgb(&strip, 10, 600), None);
    assert_eq!(
        detect_areamap_seed(&[&strip, &strip, &strip], 10, 600),
        None
    );
    assert_eq!(
        detect_areamap_seed(&[&strip, &strip, &strip], 600, 10),
        None
    );

    // Dark brown/bronze rectangle on black background must not falsely pass as parchment.
    let mut dark_brown = make_bg(h, w, [0, 0, 0]);
    fill_rect(&mut dark_brown, w, 24, 48, 110, 158, BRONZE_RIM);
    assert_eq!(detect_areamap_in_rgb(&dark_brown, h, w), None);

    // Near-edge map (x0=5) with slightly degraded left rim must not snap to screen edge x=0.
    let mut near_edge = make_bg(h, w, DARK_BG);
    draw_bordered_rect(
        &mut near_edge,
        (h, w),
        (5, 48, 95, 158),
        PARCHMENT,
        BRONZE_RIM,
        2,
    );
    // Partially interrupt 14% of the left rim with parchment.
    fill_rect(&mut near_edge, w, 5, 70, 7, 85, PARCHMENT);
    let d_near = detect_areamap_in_rgb(&near_edge, h, w).expect("near-edge map");
    assert!(
        d_near.x > 0.005,
        "near-edge map snapped to screen edge: {d_near:?}"
    );

    // Whole-frame solid parchment.
    let all_parch = make_bg(h, w, PARCHMENT);
    assert_eq!(detect_areamap_in_rgb(&all_parch, h, w), None);

    // Flat gray / white / black blocks with dark borders.
    for flat in [[128u8, 128, 128], [245, 245, 245], [10, 10, 10]] {
        let mut img = make_bg(h, w, DARK_BG);
        draw_bordered_rect(&mut img, (h, w), (24, 48, 110, 158), flat, BRONZE_RIM, 2);
        assert_eq!(detect_areamap_in_rgb(&img, h, w), None);
    }

    // Small circular parchment minimap alone.
    let mut circle_only = make_bg(h, w, DARK_BG);
    draw_filled_circle(
        &mut circle_only,
        (h, w),
        (440, 42, 24),
        PARCHMENT,
        BRONZE_RIM,
    );
    assert_eq!(detect_areamap_in_rgb(&circle_only, h, w), None);

    // Borderless parchment blob on a matching-luminance cool background (no dark bronze rim).
    let mut no_rim = make_bg(h, w, [155, 168, 178]);
    fill_rect(&mut no_rim, w, 24, 48, 110, 158, PARCHMENT);
    assert_eq!(detect_areamap_in_rgb(&no_rim, h, w), None);

    // Orange corkboard with white chat bubbles inside.
    let mut cork = make_bg(h, w, DARK_BG);
    draw_bordered_rect(
        &mut cork,
        (h, w),
        (380, 10, 470, 115),
        [205, 130, 70],
        BRONZE_RIM,
        2,
    );
    fill_rect(&mut cork, w, 392, 24, 458, 48, [250, 250, 250]);
    fill_rect(&mut cork, w, 392, 58, 458, 86, [250, 250, 250]);
    assert_eq!(detect_areamap_in_rgb(&cork, h, w), None);

    // Parchment rectangle flooded with >5% bright white panel.
    let mut white_overlay = make_bg(h, w, DARK_BG);
    draw_bordered_rect(
        &mut white_overlay,
        (h, w),
        (24, 48, 110, 158),
        PARCHMENT,
        BRONZE_RIM,
        2,
    );
    fill_rect(&mut white_overlay, w, 40, 70, 80, 120, [250, 250, 250]);
    assert_eq!(detect_areamap_in_rgb(&white_overlay, h, w), None);
}

#[test]
fn areamap_consensus_branches_short_buffer_and_window_timestamps() {
    assert_eq!(iou_xywh((0.0, 0.0, 0.0, 0.0), (0.0, 0.0, 0.0, 0.0)), 0.0);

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
    let b1 = Some(AreaMapDetection {
        x: 0.01,
        y: 0.02,
        w: 0.28,
        h: 0.35,
        score: 0.9,
    });
    let b2 = Some(AreaMapDetection {
        x: 0.50,
        y: 0.50,
        w: 0.20,
        h: 0.20,
        score: 0.5,
    });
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
    let mut seen_short = Vec::new();
    let (res_short, warns_short) = resolve_match_regions_with(
        &[(1, 0.0, 90.0)],
        &ResolveMatchRegionsOptions {
            windows: 1,
            frames_per_window: 1,
            ..ResolveMatchRegionsOptions::default()
        },
        |t| {
            seen_short.push(t);
            Some(vec![0u8; 1920 * 1080 * 3])
        },
        |_| b1,
    );
    assert_eq!(seen_short, vec![45.0]);
    assert_eq!(res_short.len(), 1);
    assert!(!res_short[0].scattered && warns_short.is_empty());
    assert!(resolve_match_regions_with(
        &[(1, 0.0, 100.0)],
        &ResolveMatchRegionsOptions {
            windows: 0,
            ..ResolveMatchRegionsOptions::default()
        },
        |_| None,
        |_| None,
    )
    .0
    .is_empty());

    // Exact 3-window x 5-frame timestamp schedule, short buffer filtering, and even-length median bbox.
    let mut seen_ts = Vec::new();
    let mut frame_counts = Vec::new();
    let boxes = [
        Some(AreaMapDetection {
            x: 0.10,
            y: 0.20,
            w: 0.30,
            h: 0.40,
            score: 0.8,
        }),
        Some(AreaMapDetection {
            x: 0.12,
            y: 0.22,
            w: 0.30,
            h: 0.40,
            score: 0.8,
        }),
        Some(AreaMapDetection {
            x: 0.70,
            y: 0.70,
            w: 0.10,
            h: 0.10,
            score: 0.5,
        }),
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
        156.0, 158.0, 160.0, 162.0, 164.0, 596.0, 598.0, 600.0, 602.0, 604.0, 1036.0, 1038.0,
        1040.0, 1042.0, 1044.0,
    ];
    assert_eq!(seen_ts, expected_ts);
    assert_eq!(frame_counts, vec![4, 5, 5]);
    assert_eq!(res.len(), 1);
    assert!(res[0].scattered && warns.len() == 1);
    let r = &res[0].region;
    assert!((r.x - 0.11).abs() < 1e-12 && (r.y - 0.21).abs() < 1e-12);
    assert!((r.w - 0.30).abs() < 1e-12 && (r.h - 0.40).abs() < 1e-12);

    // Invalid timestamp ranges (NaN, Inf, reversed, fully negative) warn and skip without probing.
    let mut bad_probed = 0usize;
    let (res_bad, warns_bad) = resolve_match_regions_with(
        &[
            (1, f64::NAN, 100.0),
            (2, 0.0, f64::INFINITY),
            (3, 200.0, 100.0),
            (4, -50.0, -10.0),
        ],
        &ResolveMatchRegionsOptions::default(),
        |_| {
            bad_probed += 1;
            Some(vec![0u8; 1920 * 1080 * 3])
        },
        |_| b1,
    );
    assert_eq!(bad_probed, 0);
    assert!(res_bad.is_empty());
    assert_eq!(warns_bad.len(), 4);
    assert!(warns_bad
        .iter()
        .all(|w| w.contains("invalid timestamp range")));

    // Partial negative start clamps cleanly to 0.0.
    let mut clamped_ts = Vec::new();
    let (res_clamped, _) = resolve_match_regions_with(
        &[(5, -5.0, 90.0)],
        &ResolveMatchRegionsOptions {
            windows: 1,
            frames_per_window: 1,
            ..ResolveMatchRegionsOptions::default()
        },
        |t| {
            clamped_ts.push(t);
            Some(vec![0u8; 1920 * 1080 * 3])
        },
        |_| b1,
    );
    assert_eq!(clamped_ts, vec![45.0]);
    assert_eq!(res_clamped.len(), 1);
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

    #[test]
    fn prop_detect_areamap_in_rgb_always_valid_normalized_box(
        x0 in 8usize..320,
        y0 in 8usize..150,
        bw in 50usize..120,
        bh in 60usize..110,
    ) {
        let (h, w) = (AREAMAP_WORK_H, AREAMAP_WORK_W);
        let x1 = (x0 + bw).min(w - 1);
        let y1 = (y0 + bh).min(h - 1);
        let mut img = make_bg(h, w, DARK_BG);
        draw_bordered_rect(&mut img, (h, w), (x0, y0, x1, y1), PARCHMENT, BRONZE_RIM, 2);
        if let Some(det) = detect_areamap_in_rgb(&img, h, w) {
            prop_assert!(det.x >= 0.0 && det.y >= 0.0);
            prop_assert!(det.w > 0.0 && det.h > 0.0);
            prop_assert!(det.x + det.w <= 1.0 + 1e-9);
            prop_assert!(det.y + det.h <= 1.0 + 1e-9);
            prop_assert!(det.score.is_finite() && det.score > 0.0);
        }
    }
}
