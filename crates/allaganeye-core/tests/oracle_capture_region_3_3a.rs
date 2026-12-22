use allaganeye_core::video::capture_region::{
    consensus_scorebar_localization, detect_mask_free_region, detect_region_blackout_overlap,
    detect_region_variance, detect_scorebar_band_region, emblem_and_margin, localize_scorebar,
    localize_scorebar_at_anchor, maximal_ones_rectangle, scorebar_saturated_runs, CaptureRegion,
    LocalizationSample, ScorebarLocalization, BAND_SCAN_STRIDE, LOCALIZE_TARGET_RATIO,
    MIN_REGION_AREA_FRAC, OVERLAP_BRIGHT, OVERLAP_DARK, VAR_THRESHOLD,
};
use allaganeye_core::video::scorebar_eval::{
    EMBLEM_RELATIVE_POSITIONS, SCOREBAR_V2_PROBE_HEIGHT, SCOREBAR_V2_PROBE_WIDTH,
};
use serde_json::Value;

fn fixture() -> Value {
    let raw = include_str!("../../../tests/fixtures/oracle/capture_region_3_3a.json");
    serde_json::from_str(raw).expect("valid oracle JSON")
}

fn draw_bar(
    frame: &mut [u8],
    y_top: usize,
    x_left: usize,
    x_right: usize,
    bar_rgb: [u8; 3],
    stripe_rgb: [u8; 3],
) {
    let w = SCOREBAR_V2_PROBE_WIDTH;
    for y in y_top..y_top + 45 {
        for x in x_left..=x_right {
            let idx = (y * w + x) * 3;
            frame[idx..idx + 3].copy_from_slice(&bar_rgb);
        }
    }
    let bar_w = (x_right - x_left) as f64;
    for &(_name, cx_rel, hw_rel, ey1, ey2) in &EMBLEM_RELATIVE_POSITIONS {
        let cx = (x_left as f64 + cx_rel * bar_w) as usize;
        let hw = ((hw_rel * bar_w) as usize).max(2);
        for y in (y_top + ey1)..(y_top + ey2) {
            for (col, x) in (cx - hw..cx + hw).enumerate() {
                let rgb = if (col / 2) % 2 == 0 { stripe_rgb } else { [0, 0, 0] };
                let idx = (y * w + x) * 3;
                frame[idx..idx + 3].copy_from_slice(&rgb);
            }
        }
    }
}

fn synth_hires_scorebar(y_top: usize, x_left: usize, x_right: usize) -> Vec<u8> {
    let mut frame = vec![40u8; SCOREBAR_V2_PROBE_HEIGHT * SCOREBAR_V2_PROBE_WIDTH * 3];
    draw_bar(&mut frame, y_top, x_left, x_right, [50, 50, 200], [200, 30, 30]);
    frame
}

fn assert_region_eq(got: &CaptureRegion, exp: &Value, label: &str) {
    let exp_r: CaptureRegion = serde_json::from_value(exp.clone()).unwrap();
    assert!((got.x - exp_r.x).abs() < 1e-12, "{label}: x {got:?} vs {exp_r:?}");
    assert!((got.y - exp_r.y).abs() < 1e-12, "{label}: y {got:?} vs {exp_r:?}");
    assert!((got.w - exp_r.w).abs() < 1e-12, "{label}: w {got:?} vs {exp_r:?}");
    assert!((got.h - exp_r.h).abs() < 1e-12, "{label}: h {got:?} vs {exp_r:?}");
    assert!((got.confidence - exp_r.confidence).abs() < 1e-12, "{label}: conf");
    assert_eq!(got.source, exp_r.source, "{label}: source");
}

fn assert_loc_eq(got: Option<ScorebarLocalization>, exp: &Value, label: &str) {
    if exp.is_null() {
        assert_eq!(got, None, "{label}");
        return;
    }
    let g = got.unwrap_or_else(|| panic!("{label}: expected Some, got None"));
    assert_eq!(g.x_left, exp["x_left"].as_u64().unwrap() as usize, "{label}");
    assert_eq!(g.x_right, exp["x_right"].as_u64().unwrap() as usize, "{label}");
    assert_eq!(g.y_top, exp["y_top"].as_u64().unwrap() as usize, "{label}");
    assert_eq!(g.y_bottom, exp["y_bottom"].as_u64().unwrap() as usize, "{label}");
    assert!((g.confidence - exp["confidence"].as_f64().unwrap()).abs() < 1e-9, "{label}");
}

#[test]
fn oracle_capture_region_3_3a_matches_python() {
    let fx = fixture();

    // 1. Grayscale detectors
    let (h, w) = (60usize, 100usize);
    let mut f0 = vec![100u8; h * w];
    let mut f1 = vec![100u8; h * w];
    for y in 10..40 {
        for x in 20..70 {
            f0[y * w + x] = 200;
            f1[y * w + x] = 10;
        }
    }
    let gd = &fx["grayscale_detectors"];
    assert_region_eq(
        &detect_region_variance(&[&f0, &f1], h, w, VAR_THRESHOLD, MIN_REGION_AREA_FRAC),
        &gd["inset_variance"],
        "inset_variance",
    );
    assert_region_eq(
        &detect_region_blackout_overlap(&[&f0, &f1], h, w, OVERLAP_BRIGHT, OVERLAP_DARK, MIN_REGION_AREA_FRAC),
        &gd["inset_overlap"],
        "inset_overlap",
    );

    let full_b = vec![180u8; h * w];
    let full_d = vec![5u8; h * w];
    assert_region_eq(
        &detect_region_variance(&[&full_b, &full_d], h, w, VAR_THRESHOLD, MIN_REGION_AREA_FRAC),
        &gd["full_variance"],
        "full_variance",
    );
    assert_region_eq(
        &detect_region_blackout_overlap(&[&full_b, &full_d], h, w, OVERLAP_BRIGHT, OVERLAP_DARK, MIN_REGION_AREA_FRAC),
        &gd["full_overlap"],
        "full_overlap",
    );

    let mut m0 = vec![160u8; h * w];
    let mut m1 = vec![5u8; h * w];
    for y in 0..h {
        for x in 75..w {
            m0[y * w + x] = 220;
            m1[y * w + x] = 220;
        }
    }
    assert_region_eq(
        &detect_mask_free_region(&[&m0, &m1], h, w, OVERLAP_BRIGHT, OVERLAP_DARK, MIN_REGION_AREA_FRAC),
        &gd["mask_free"],
        "mask_free",
    );

    // 2. maximal_ones_rectangle
    for case in fx["maximal_ones_rectangle"].as_array().unwrap() {
        let grid = case["grid"].as_array().unwrap();
        let gh = grid.len();
        let gw = grid[0].as_array().unwrap().len();
        let mut flat = Vec::with_capacity(gh * gw);
        for row in grid {
            for cell in row.as_array().unwrap() {
                flat.push(cell.as_u64().unwrap() as u8);
            }
        }
        let got = maximal_ones_rectangle(&flat, gh, gw).map(|(x0, y0, x1, y1)| vec![x0, y0, x1, y1]);
        let exp = case["expected"].as_array().map(|a| {
            a.iter().map(|v| v.as_u64().unwrap() as usize).collect::<Vec<_>>()
        });
        assert_eq!(got, exp, "rect case={}", case["name"]);
    }

    // 3. scorebar_saturated_runs + emblem_and_margin + localize_scorebar + at_anchor
    let mut band = vec![40u8; 45 * 1920 * 3];
    for y in 0..45 {
        for x in (0..=300).chain(700..=1300) {
            let idx = (y * 1920 + x) * 3;
            band[idx..idx + 3].copy_from_slice(&[50, 50, 200]);
        }
    }
    let got_runs: Vec<Vec<usize>> = scorebar_saturated_runs(&band, 45, 1920)
        .into_iter()
        .map(|(a, b)| vec![a, b])
        .collect();
    let exp_runs: Vec<Vec<usize>> = fx["scorebar_saturated_runs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r.as_array().unwrap().iter().map(|v| v.as_u64().unwrap() as usize).collect())
        .collect();
    assert_eq!(got_runs, exp_runs);

    let mut ef = vec![40u8; 1080 * 1920 * 3];
    for y in 2..40 {
        for (col, x) in (600..665).enumerate() {
            let rgb = if (col / 2) % 2 == 0 { [200, 30, 30] } else { [0, 0, 0] };
            let idx = (y * 1920 + x) * 3;
            ef[idx..idx + 3].copy_from_slice(&rgb);
        }
    }
    let margin = emblem_and_margin(&ef, 1080, 1920, &[("e", 600, 2, 665, 40)]).unwrap();
    assert!((margin - fx["emblem_and_margin"].as_f64().unwrap()).abs() < 1e-9);

    let loc_fx = &fx["localize"];
    let centered = synth_hires_scorebar(120, 500, 1400);
    assert_loc_eq(
        localize_scorebar(&centered, 1080, 1920, BAND_SCAN_STRIDE, LOCALIZE_TARGET_RATIO).unwrap(),
        &loc_fx["centered"],
        "centered",
    );
    let off_center = synth_hires_scorebar(180, 100, 820);
    assert_loc_eq(
        localize_scorebar(&off_center, 1080, 1920, BAND_SCAN_STRIDE, LOCALIZE_TARGET_RATIO).unwrap(),
        &loc_fx["off_center"],
        "off_center",
    );
    let mut two_bars = synth_hires_scorebar(18, 614, 1305);
    draw_bar(&mut two_bars, 300, 614, 1305, [60, 60, 220], [255, 10, 10]);
    let anchor = ScorebarLocalization { x_left: 614, x_right: 1305, y_top: 12, y_bottom: 57, confidence: 1.0 };
    assert_loc_eq(
        localize_scorebar(&two_bars, 1080, 1920, BAND_SCAN_STRIDE, LOCALIZE_TARGET_RATIO).unwrap(),
        &loc_fx["two_bars_full"],
        "two_bars_full",
    );
    assert_loc_eq(
        localize_scorebar_at_anchor(&two_bars, 1080, 1920, &anchor, BAND_SCAN_STRIDE, LOCALIZE_TARGET_RATIO).unwrap(),
        &loc_fx["two_bars_at_anchor"],
        "two_bars_at_anchor",
    );
    let far_bar = synth_hires_scorebar(500, 614, 1305);
    assert_loc_eq(
        localize_scorebar_at_anchor(&far_bar, 1080, 1920, &anchor, BAND_SCAN_STRIDE, LOCALIZE_TARGET_RATIO).unwrap(),
        &loc_fx["far_y_at_anchor"],
        "far_y_at_anchor",
    );
    let low_iou = synth_hires_scorebar(18, 100, 700);
    assert_loc_eq(
        localize_scorebar_at_anchor(&low_iou, 1080, 1920, &anchor, BAND_SCAN_STRIDE, LOCALIZE_TARGET_RATIO).unwrap(),
        &loc_fx["low_iou_at_anchor"],
        "low_iou_at_anchor",
    );

    // 4. consensus & detect_scorebar_band_region
    let noise_samples = [
        LocalizationSample::Hit(ScorebarLocalization { x_left: 600, x_right: 1300, y_top: 12, y_bottom: 57, confidence: 0.9 }),
        LocalizationSample::Hit(ScorebarLocalization { x_left: 610, x_right: 1310, y_top: 18, y_bottom: 63, confidence: 0.8 }),
        LocalizationSample::Hit(ScorebarLocalization { x_left: 604, x_right: 1304, y_top: 15, y_bottom: 60, confidence: 0.85 }),
        LocalizationSample::Hit(ScorebarLocalization { x_left: 200, x_right: 900, y_top: 540, y_bottom: 585, confidence: 0.95 }),
        LocalizationSample::Unknown,
        LocalizationSample::Miss,
    ];
    let mut i = 0usize;
    let cons_noise = consensus_scorebar_localization(600.0, noise_samples.len(), 2, |_| {
        let s = noise_samples[i].clone();
        i += 1;
        s
    });
    assert_loc_eq(cons_noise, &fx["consensus"]["noise_loc"], "noise_loc");
    let mut j = 0usize;
    let band_noise = detect_scorebar_band_region(600.0, 1920, 1080, noise_samples.len(), 2, |_| {
        let s = noise_samples[j].clone();
        j += 1;
        s
    });
    assert_region_eq(&band_noise, &fx["consensus"]["noise_band"], "noise_band");

    let tie_samples = [
        LocalizationSample::Hit(ScorebarLocalization { x_left: 500, x_right: 1200, y_top: 10, y_bottom: 55, confidence: 0.7 }),
        LocalizationSample::Hit(ScorebarLocalization { x_left: 510, x_right: 1210, y_top: 20, y_bottom: 65, confidence: 0.9 }),
        LocalizationSample::Hit(ScorebarLocalization { x_left: 400, x_right: 1100, y_top: 300, y_bottom: 345, confidence: 0.8 }),
        LocalizationSample::Hit(ScorebarLocalization { x_left: 410, x_right: 1110, y_top: 310, y_bottom: 355, confidence: 0.8 }),
    ];
    let mut k = 0usize;
    let cons_tie = consensus_scorebar_localization(400.0, 4, 2, |_| {
        let s = tie_samples[k].clone();
        k += 1;
        s
    });
    assert_loc_eq(cons_tie, &fx["consensus"]["tie_loc"], "tie_loc");
}
