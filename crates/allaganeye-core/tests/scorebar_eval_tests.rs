use allaganeye_core::video::capture_region::CaptureRegion;
use allaganeye_core::video::probe_state::PresenceState;
use allaganeye_core::video::scorebar_eval::{
    band_mad_min, emblem_and_check, emblem_metrics, find_scorebar_horizontal_range,
    find_scorebar_horizontal_range_in_strip, has_scorebar_v1, has_scorebar_v2,
    has_scorebar_v2_top_strip, is_static_from_frames, majority_presence, majority_scorebar,
    saturated_column_runs, scaled_height, SAMPLE_HEIGHT, SAMPLE_WIDTH, SCOREBAR_SCAN_MAX_GAP_PX,
    SCOREBAR_V2_PROBE_HEIGHT, SCOREBAR_V2_PROBE_WIDTH, SCOREBAR_V2_TOP_STRIP_HEIGHT,
};
use proptest::prelude::*;

fn solid_rgb(h: usize, w: usize, rgb: [u8; 3]) -> Vec<u8> {
    let mut out = vec![0u8; h * w * 3];
    for px in out.as_chunks_mut::<3>().0 {
        px.copy_from_slice(&rgb);
    }
    out
}

fn fill_rect(buf: &mut [u8], w: usize, x1: usize, y1: usize, x2: usize, y2: usize, rgb: [u8; 3]) {
    for y in y1..y2 {
        for x in x1..x2 {
            let i = (y * w + x) * 3;
            buf[i..i + 3].copy_from_slice(&rgb);
        }
    }
}

fn fill_checker(buf: &mut [u8], w: usize, rect: [usize; 4], a: [u8; 3], b: [u8; 3]) {
    let [x1, y1, x2, y2] = rect;
    for y in y1..y2 {
        for x in x1..x2 {
            let c = if ((x / 2) + (y / 2)).is_multiple_of(2) { a } else { b };
            let i = (y * w + x) * 3;
            buf[i..i + 3].copy_from_slice(&c);
        }
    }
}

#[test]
fn scaled_height_and_saturated_runs_boundaries() {
    assert_eq!(scaled_height(0, 1080), SAMPLE_HEIGHT);
    assert_eq!(scaled_height(1920, 1080), 180);
    assert_eq!(scaled_height(1920, 1074), 180); // 179 -> rounded up to even 180
    assert_eq!(scaled_height(3440, 1440), 134);

    assert!(saturated_column_runs(&[], 0, 10).is_empty());
    assert!(saturated_column_runs(&[255; 10], 10, 10).is_empty());
    assert!(saturated_column_runs(&[0; 3], usize::MAX, 2).is_empty());

    // Exact HSV sat=80 / val=60 exclusion vs sat>80 && val>60 inclusion.
    // For v=255, diff=80 -> exact S=80 (excluded); diff=81 -> S=81 (included).
    let mut hsv_band = solid_rgb(10, 10, [0, 0, 0]);
    fill_rect(&mut hsv_band, 10, 1, 0, 2, 10, [60, 0, 0]); // V=60 -> miss
    fill_rect(&mut hsv_band, 10, 3, 0, 4, 10, [61, 0, 0]); // V=61, S=255 -> hit
    fill_rect(&mut hsv_band, 10, 5, 0, 6, 10, [255, 175, 175]); // V=255, S=80 -> miss
    assert_eq!(saturated_column_runs(&hsv_band, 10, 10), vec![(3, 3)]);

    // Ratio boundary isolated from gap merging (2/10 fails alone; 3/10 at rows 1..4 passes).
    let mut ratio_miss = solid_rgb(10, 20, [0, 0, 0]);
    fill_rect(&mut ratio_miss, 20, 5, 0, 6, 2, [255, 0, 0]); // 2/10 -> miss
    assert!(saturated_column_runs(&ratio_miss, 10, 20).is_empty());
    let mut ratio_row = solid_rgb(10, 20, [0, 0, 0]);
    fill_rect(&mut ratio_row, 20, 15, 2, 16, 5, [255, 0, 0]); // rows 2..5 only (row 0 black)
    assert_eq!(saturated_column_runs(&ratio_row, 10, 20), vec![(15, 15)]);

    // Gap == 80 merges; gap == 81 splits.
    let mut band = solid_rgb(10, 200, [0, 0, 0]);
    fill_rect(&mut band, 200, 10, 0, 11, 3, [255, 0, 0]); // 3/10 -> hit
    fill_rect(&mut band, 200, 20, 0, 21, 2, [255, 0, 0]); // 2/10 -> miss
    fill_rect(&mut band, 200, 91, 0, 92, 3, [255, 0, 0]); // gap = 91 - 10 - 1 = 80 -> merged
    assert_eq!(saturated_column_runs(&band, 10, 200), vec![(10, 91)]);

    let mut band_gap81 = solid_rgb(10, 200, [0, 0, 0]);
    fill_rect(&mut band_gap81, 200, 10, 0, 11, 3, [255, 0, 0]);
    fill_rect(&mut band_gap81, 200, 92, 0, 93, 3, [255, 0, 0]); // gap = 81 -> split
    assert_eq!(saturated_column_runs(&band_gap81, 10, 200), vec![(10, 10), (92, 92)]);
}

#[test]
fn emblem_metrics_and_horizontal_range_boundaries() {
    assert_eq!(emblem_metrics(&[], 0, 5), (0.0, 0.0));
    assert_eq!(emblem_metrics(&[255; 6], 4, 4), (0.0, 0.0));
    assert_eq!(emblem_metrics(&[255; 3], usize::MAX, 2), (0.0, 0.0));

    // val == 30 excluded; bright_count == 5 -> 0.0, == 6 -> 255.0.
    let mut patch = solid_rgb(4, 4, [30, 0, 0]);
    for i in 0..5 {
        patch[i * 3..i * 3 + 3].copy_from_slice(&[31, 0, 0]);
    }
    assert_eq!(emblem_metrics(&patch, 4, 4).0, 0.0);
    patch[5 * 3..5 * 3 + 3].copy_from_slice(&[31, 0, 0]);
    assert_eq!(emblem_metrics(&patch, 4, 4).0, 255.0);

    // emblem_and_check: empty/short/overflow guards + independent sat vs edge failure.
    assert!(!emblem_and_check(&[0u8; 10], 10, 10, &[("a", 0, 0, 2, 2)]));
    assert!(!emblem_and_check(&[0u8; 300], 10, 10, &[("empty_x", 5, 0, 5, 2)]));
    assert!(!emblem_and_check(&[0u8; 300], 10, 10, &[("empty_y", 0, 5, 2, 5)]));
    assert!(!emblem_and_check(&[0u8; 300], usize::MAX, 2, &[("ovf", 0, 0, 1, 1)]));

    let mut frame = solid_rgb(40, 40, [0, 0, 0]);
    fill_checker(&mut frame, 40, [0, 0, 20, 20], [255, 255, 255], [20, 20, 20]); // high edge, low sat
    assert!(!emblem_and_check(&frame, 40, 40, &[("low_sat", 0, 0, 20, 20)]));
    fill_rect(&mut frame, 40, 20, 0, 40, 20, [255, 0, 0]); // high sat, zero edge
    assert!(!emblem_and_check(&frame, 40, 40, &[("low_edge", 20, 0, 40, 20)]));
    fill_checker(&mut frame, 40, [0, 20, 20, 40], [255, 0, 0], [20, 20, 20]); // both high
    assert!(emblem_and_check(&frame, 40, 40, &[("pass", 0, 20, 20, 40)]));

    // Width boundaries & center straddle boundaries (center_x = 960).
    for (x1, x2, expected) in [
        (711, 1210, None),             // width 499
        (710, 1210, Some((710, 1209))), // width 500
        (240, 1680, Some((240, 1679))), // width 1440
        (240, 1681, None),             // width 1441
        (400, 960, None),              // ends at 959 -> does not straddle 960
        (400, 961, Some((400, 960))),  // ends at 960 -> straddles
        (960, 1500, Some((960, 1499))), // starts at 960 -> straddles
        (961, 1500, None),             // starts at 961 -> does not straddle
    ] {
        let mut hi = solid_rgb(SCOREBAR_V2_PROBE_HEIGHT, SCOREBAR_V2_PROBE_WIDTH, [0, 0, 0]);
        fill_rect(&mut hi, SCOREBAR_V2_PROBE_WIDTH, x1, 0, x2, 45, [255, 0, 0]);
        assert_eq!(find_scorebar_horizontal_range(&hi), expected, "span=({x1},{x2})");
    }
    assert_eq!(find_scorebar_horizontal_range(&[0u8; 10]), None);
    let mut one_short = vec![0u8; SCOREBAR_V2_PROBE_WIDTH * SCOREBAR_V2_PROBE_HEIGHT * 3 - 1];
    fill_rect(&mut one_short, SCOREBAR_V2_PROBE_WIDTH, 600, 0, 1300, 45, [255, 0, 0]);
    assert_eq!(find_scorebar_horizontal_range(&one_short), None);
    assert_eq!(has_scorebar_v2(Some(&[0u8; 10])), None);
    assert_eq!(has_scorebar_v2(Some(&one_short)), None);

    // Dynamic relative emblem bounds: left-half-only kills x1 collapse; right-half-only kills x2 collapse.
    let (xl, xr) = (650usize, 1270usize);
    let bw = (xr - xl) as f64;
    for keep_left in [true, false] {
        let mut half = solid_rgb(SCOREBAR_V2_PROBE_HEIGHT, SCOREBAR_V2_PROBE_WIDTH, [0, 0, 0]);
        fill_rect(&mut half, SCOREBAR_V2_PROBE_WIDTH, xl, 0, xr + 1, 45, [220, 40, 40]);
        for &(cx, hw, y1, y2) in &[
            (0.0455f64, 0.0453f64, 2usize, 40usize),
            (0.3427, 0.0237, 22, 42),
            (0.9638, 0.0384, 2, 40),
        ] {
            let ex1 = (xl as f64 + cx * bw - hw * bw) as usize;
            let ex2 = (xl as f64 + cx * bw + hw * bw) as usize;
            let mid = (ex1 + ex2) / 2;
            fill_rect(&mut half, SCOREBAR_V2_PROBE_WIDTH, ex1, y1, ex2, y2, [0, 0, 0]);
            let (cx1, cx2) = if keep_left { (ex1, mid) } else { (mid, ex2) };
            fill_checker(&mut half, SCOREBAR_V2_PROBE_WIDTH, [cx1, y1, cx2, y2], [255, 20, 20], [20, 20, 20]);
        }
        assert_eq!(has_scorebar_v2(Some(&half)), Some(true), "keep_left={keep_left}");
        let strip_bytes = SCOREBAR_V2_PROBE_WIDTH * SCOREBAR_V2_TOP_STRIP_HEIGHT * 3;
        assert_eq!(
            has_scorebar_v2_top_strip(Some(&half[..strip_bytes]), SCOREBAR_V2_TOP_STRIP_HEIGHT),
            has_scorebar_v2(Some(&half)),
            "top strip parity keep_left={keep_left}"
        );
    }

    // Top-strip helper parity on fixed-emblem positive, negative, short height, and truncated slice.
    let mut neg = solid_rgb(SCOREBAR_V2_PROBE_HEIGHT, SCOREBAR_V2_PROBE_WIDTH, [30, 30, 30]);
    let strip_bytes = SCOREBAR_V2_PROBE_WIDTH * SCOREBAR_V2_TOP_STRIP_HEIGHT * 3;
    assert_eq!(
        has_scorebar_v2_top_strip(Some(&neg[..strip_bytes]), SCOREBAR_V2_TOP_STRIP_HEIGHT),
        Some(false)
    );
    assert_eq!(has_scorebar_v2_top_strip(Some(&neg[..strip_bytes]), SCOREBAR_V2_TOP_STRIP_HEIGHT - 1), None);
    assert_eq!(has_scorebar_v2_top_strip(Some(&neg[..strip_bytes - 1]), SCOREBAR_V2_TOP_STRIP_HEIGHT), None);
    assert_eq!(has_scorebar_v2_top_strip(None, SCOREBAR_V2_TOP_STRIP_HEIGHT), None);
    assert_eq!(
        find_scorebar_horizontal_range_in_strip(&neg[..strip_bytes], SCOREBAR_V2_TOP_STRIP_HEIGHT - 1),
        None
    );
    for rect in [[600, 2, 665, 40], [828, 22, 862, 42], [1263, 2, 1318, 40]] {
        fill_checker(&mut neg, SCOREBAR_V2_PROBE_WIDTH, rect, [255, 20, 20], [20, 20, 20]);
    }
    assert_eq!(has_scorebar_v2(Some(&neg)), Some(true));
    assert_eq!(
        has_scorebar_v2_top_strip(Some(&neg[..strip_bytes]), SCOREBAR_V2_TOP_STRIP_HEIGHT),
        Some(true)
    );
}

#[test]
fn scorebar_v1_majority_and_band_mad_boundaries() {
    assert_eq!(has_scorebar_v1(None, 180), None);
    assert_eq!(has_scorebar_v1(Some(&[0u8; 10]), 180), None);
    assert_eq!(has_scorebar_v1(Some(&[]), 0), None);
    assert_eq!(has_scorebar_v1(Some(&solid_rgb(10, SAMPLE_WIDTH, [100, 100, 100])), 10), Some(false));
    assert_eq!(has_scorebar_v1(Some(&solid_rgb(180, SAMPLE_WIDTH, [20, 20, 20])), 180), Some(false));
    assert_eq!(has_scorebar_v1(Some(&solid_rgb(180, SAMPLE_WIDTH, [140, 140, 140])), 180), Some(false));

    // Exact brightness bounds (20 fails, 21 passes; 139 passes, 140 fails) with high std/edge.
    let mut b_low = solid_rgb(180, SAMPLE_WIDTH, [0, 0, 0]);
    fill_rect(&mut b_low, SAMPLE_WIDTH, 112, 0, 144, 7, [60, 0, 0]);
    fill_rect(&mut b_low, SAMPLE_WIDTH, 144, 0, 176, 7, [0, 60, 0]);
    fill_rect(&mut b_low, SAMPLE_WIDTH, 176, 0, 208, 7, [0, 0, 60]);
    assert_eq!(has_scorebar_v1(Some(&b_low), 180), Some(false)); // mean = 20.0 exactly
    let mut b_low_ok = b_low.clone();
    fill_rect(&mut b_low_ok, SAMPLE_WIDTH, 112, 0, 144, 7, [63, 0, 0]); // mean = 21.0
    assert_eq!(has_scorebar_v1(Some(&b_low_ok), 180), Some(true));

    let mut b_high = solid_rgb(180, SAMPLE_WIDTH, [0, 0, 0]);
    fill_rect(&mut b_high, SAMPLE_WIDTH, 112, 0, 144, 7, [200, 110, 110]);
    fill_rect(&mut b_high, SAMPLE_WIDTH, 144, 0, 176, 7, [110, 200, 110]);
    fill_rect(&mut b_high, SAMPLE_WIDTH, 176, 0, 208, 7, [110, 110, 200]);
    assert_eq!(has_scorebar_v1(Some(&b_high), 180), Some(false)); // mean = 140.0 exactly
    let mut b_high_ok = b_high.clone();
    fill_rect(&mut b_high_ok, SAMPLE_WIDTH, 112, 0, 144, 7, [197, 110, 110]); // mean = 139.0
    assert_eq!(has_scorebar_v1(Some(&b_high_ok), 180), Some(true));

    // Exact max_edge == 8 fails, == 9 passes (with B>G>R stds).
    let mut edge_8 = solid_rgb(180, SAMPLE_WIDTH, [0, 0, 0]);
    for dx in 0..96usize {
        let ramp = (dx / 12) as u8 * 8; // steps of exactly 8, span 0..56
        let b_val = (dx / 12) as u8 * 8;
        let g_val = ((dx / 16) as u8) * 8;
        fill_rect(&mut edge_8, SAMPLE_WIDTH, 112 + dx, 0, 113 + dx, 7, [40, 40 + g_val, 40 + ramp.max(b_val)]);
    }
    assert_eq!(has_scorebar_v1(Some(&edge_8), 180), Some(false));
    let mut edge_9 = edge_8.clone();
    fill_rect(&mut edge_9, SAMPLE_WIDTH, 160, 0, 161, 7, [40, 40 + 24 + 9, 40 + 40]);
    assert_eq!(has_scorebar_v1(Some(&edge_9), 180), Some(true));

    // R as secondary channel (G flat) kills sec_sums[sec][0] += -> *=.
    let mut r_sec = solid_rgb(180, SAMPLE_WIDTH, [0, 0, 0]);
    fill_rect(&mut r_sec, SAMPLE_WIDTH, 112, 0, 144, 7, [40, 50, 120]);
    fill_rect(&mut r_sec, SAMPLE_WIDTH, 144, 0, 176, 7, [60, 50, 60]);
    fill_rect(&mut r_sec, SAMPLE_WIDTH, 176, 0, 208, 7, [80, 50, 20]);
    assert_eq!(has_scorebar_v1(Some(&r_sec), 180), Some(true));

    // Row-stride check: row 0 dark, rows 1..7 hold valid 3GC bars -> kills y * SAMPLE_WIDTH * 3 / -> .
    let mut row0_dark = solid_rgb(180, SAMPLE_WIDTH, [0, 0, 0]);
    fill_rect(&mut row0_dark, SAMPLE_WIDTH, 112, 1, 144, 7, [200, 30, 30]);
    fill_rect(&mut row0_dark, SAMPLE_WIDTH, 144, 1, 176, 7, [30, 200, 30]);
    fill_rect(&mut row0_dark, SAMPLE_WIDTH, 176, 1, 208, 7, [30, 30, 200]);
    assert_eq!(has_scorebar_v1(Some(&row0_dark), 180), Some(true));

    // Low-std (10.0 < 15.0) + high internal edge kills / 3.0 -> * 3.0 and (m - avg) -> (m + avg).
    let mut low_std_sharp = solid_rgb(180, SAMPLE_WIDTH, [0, 0, 0]);
    fill_checker(&mut low_std_sharp, SAMPLE_WIDTH, [112, 0, 208, 7], [100, 100, 100], [60, 60, 60]);
    assert_eq!(has_scorebar_v1(Some(&low_std_sharp), 180), Some(false));
    let mut std_10 = solid_rgb(180, SAMPLE_WIDTH, [0, 0, 0]);
    fill_rect(&mut std_10, SAMPLE_WIDTH, 112, 0, 144, 7, [60, 60, 60]);
    fill_rect(&mut std_10, SAMPLE_WIDTH, 144, 0, 176, 7, [72, 72, 72]);
    fill_rect(&mut std_10, SAMPLE_WIDTH, 176, 0, 208, 7, [84, 84, 84]);
    assert_eq!(has_scorebar_v1(Some(&std_10), 180), Some(false));

    // Section boundary dx == sec_w (32): calibrated so flipping dx=32 from sec 1 to sec 0 fails.
    let mut sec_edge = solid_rgb(180, SAMPLE_WIDTH, [0, 0, 0]);
    fill_rect(&mut sec_edge, SAMPLE_WIDTH, 112, 0, 144, 7, [100, 100, 100]); // sec 0
    fill_rect(&mut sec_edge, SAMPLE_WIDTH, 144, 0, 176, 7, [82, 82, 82]); // sec 1
    fill_rect(&mut sec_edge, SAMPLE_WIDTH, 144, 0, 145, 7, [255, 255, 255]); // dx=32
    fill_rect(&mut sec_edge, SAMPLE_WIDTH, 176, 0, 208, 7, [64, 64, 64]); // sec 2
    assert_eq!(has_scorebar_v1(Some(&sec_edge), 180), Some(false));

    // band_mad_min: 0.5 boundary + 3-frame min tracking + custom non-zero y1 region.
    let a = solid_rgb(180, SAMPLE_WIDTH, [100, 100, 100]);
    let mut b = a.clone();
    for i in 0..336 {
        let px = (112 + i % 96) + (i / 96) * SAMPLE_WIDTH;
        b[px * 3..px * 3 + 3].copy_from_slice(&[101, 101, 101]);
    }
    assert_eq!(band_mad_min(&[Some(&a), Some(&b)], 180, None), Some(0.5));
    assert!(!is_static_from_frames(&[Some(&a), Some(&b)], 180, None));
    assert_eq!(band_mad_min(&[Some(&a), Some(&b)], 0, None), None);
    assert_eq!(band_mad_min(&[Some(&a), Some(&[0u8; 5])], 180, None), None);

    let mut c = solid_rgb(180, SAMPLE_WIDTH, [100, 100, 100]);
    fill_rect(&mut c, SAMPLE_WIDTH, 112, 0, 208, 7, [102, 102, 102]);
    // Pair (a, c) MAD = 2.0, pair (c, b) MAD < 2.0.
    let min3 = band_mad_min(&[Some(&a), Some(&c), Some(&b)], 180, None).unwrap();
    assert!((min3 - 1.5).abs() <= 1e-9, "expected min over pair 2 (1.5), got {min3}");
    let degen_x = CaptureRegion { x: 0.5, y: 0.0, w: 0.0, h: 0.5, confidence: 1.0, source: "band".into() };
    let degen_y = CaptureRegion { x: 0.0, y: 0.5, w: 0.5, h: 0.0, confidence: 1.0, source: "band".into() };
    assert_eq!(band_mad_min(&[Some(&a), Some(&b)], 180, Some(&degen_x)), None);
    assert_eq!(band_mad_min(&[Some(&a), Some(&b)], 180, Some(&degen_y)), None);
    let mid_reg = CaptureRegion { x: 0.0, y: 0.5, w: 0.5, h: 0.2, confidence: 1.0, source: "band".into() };
    let mut d = a.clone();
    fill_rect(&mut d, SAMPLE_WIDTH, 0, 90, 160, 126, [104, 104, 104]);
    let mid_mad = band_mad_min(&[Some(&a), Some(&d)], 180, Some(&mid_reg)).unwrap();
    assert!((mid_mad - 4.0).abs() <= 1e-9, "expected 4.0, got {mid_mad}");

    assert_eq!(majority_scorebar(&[Some(true), Some(true)]), Some(true));
    assert_eq!(majority_scorebar(&[Some(true), Some(false), None]), Some(true));
    assert_eq!(
        majority_presence(&[Some(PresenceState::Absent), Some(PresenceState::Absent)]),
        Some(false)
    );
}

proptest! {
    #[test]
    fn scaled_height_is_always_even(sw in 1u32..8000, sh in 1u32..8000) {
        prop_assert_eq!(scaled_height(sw, sh) % 2, 0);
    }

    #[test]
    fn saturated_runs_are_sorted_disjoint_and_gapped(
        cols in prop::collection::vec(any::<bool>(), 1..300),
    ) {
        let h = 4usize;
        let w = cols.len();
        let mut band = vec![0u8; h * w * 3];
        for (x, &sat) in cols.iter().enumerate() {
            if sat {
                for y in 0..h {
                    let i = (y * w + x) * 3;
                    band[i..i + 3].copy_from_slice(&[255, 0, 0]);
                }
            }
        }
        let runs = saturated_column_runs(&band, h, w);
        for &(s, e) in &runs {
            prop_assert!(s <= e && e < w);
        }
        for pair in runs.windows(2) {
            prop_assert!(pair[1].0 > pair[0].1 + SCOREBAR_SCAN_MAX_GAP_PX + 1);
        }
    }
}
