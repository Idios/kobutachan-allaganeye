use allaganeye_core::video::areamap::{
    detect_areamap_seed, iou_xywh, resolve_match_regions_with, seed_score, AreaMapDetection,
    ResolveMatchRegionsOptions,
};
use allaganeye_core::video::capture_region::CaptureRegion;
use allaganeye_core::video::image_ops::{canny_edges_u8, morph_close_rect, morph_open_rect};
use serde_json::Value;

fn fixture() -> Value {
    let raw = include_str!("../../../tests/fixtures/oracle/areamap_3_3b1.json");
    serde_json::from_str(raw).expect("valid oracle JSON")
}

fn make_areamap_frames(
    box_xywh: (f64, f64, f64, f64),
    h: usize,
    w: usize,
    n: usize,
    extra_ui: Option<(f64, f64, f64, f64)>,
) -> Vec<Vec<u8>> {
    let (bx, by, bw, bh) = box_xywh;
    let (px, py, pw, ph) = (
        (bx * w as f64) as usize,
        (by * h as f64) as usize,
        (bw * w as f64) as usize,
        (bh * h as f64) as usize,
    );
    let bg_colors = [
        [20u8, 30, 40],
        [200, 190, 180],
        [25, 35, 45],
        [195, 185, 175],
        [15, 25, 35],
    ];
    let mut frames = Vec::with_capacity(n);
    for fi in 0..n {
        let bg = bg_colors[fi % bg_colors.len()];
        let mut img = vec![0u8; h * w * 3];
        for px_chunk in img.as_chunks_mut::<3>().0 {
            *px_chunk = bg;
        }
        for iy in 0..ph {
            for ix in 0..pw {
                let val = if ((iy / 6) + (ix / 6)) % 2 == 0 { 155 } else { 105 };
                let idx = ((py + iy) * w + (px + ix)) * 3;
                img[idx..idx + 3].copy_from_slice(&[val, val, val]);
            }
        }
        if let Some((ux, uy, uw, uh)) = extra_ui {
            let (upx, upy, upw, uph) = (
                (ux * w as f64) as usize,
                (uy * h as f64) as usize,
                (uw * w as f64) as usize,
                (uh * h as f64) as usize,
            );
            for iy in 0..uph {
                for ix in 0..upw {
                    let val = if ((iy / 4) + (ix / 4)) % 2 == 0 { 240 } else { 10 };
                    let idx = ((upy + iy) * w + (upx + ix)) * 3;
                    img[idx..idx + 3].copy_from_slice(&[val, val, val]);
                }
            }
        }
        frames.push(img);
    }
    frames
}

fn flatten_u8_rows(val: &Value) -> Vec<u8> {
    let mut out = Vec::new();
    for row in val.as_array().unwrap() {
        for cell in row.as_array().unwrap() {
            out.push(cell.as_u64().unwrap() as u8);
        }
    }
    out
}

#[test]
fn oracle_areamap_3_3b1_matches_python() {
    let fx = fixture();

    let (mh, mw) = (24usize, 32usize);
    let mut mask = vec![0u8; mh * mw];
    for y in 4..18 {
        for x in 6..22 {
            mask[y * mw + x] = 1;
        }
    }
    for y in 10..12 {
        for x in 12..14 {
            mask[y * mw + x] = 0;
        }
    }
    for y in 1..3 {
        for x in 1..3 {
            mask[y * mw + x] = 1;
        }
    }
    let closed = morph_close_rect(&mask, mh, mw, 9);
    let opened = morph_open_rect(&closed, mh, mw, 9);
    assert_eq!(closed.iter().map(|&v| v as u64).sum::<u64>(), fx["image_ops"]["morph_closed_ones"].as_u64().unwrap());
    assert_eq!(opened.iter().map(|&v| v as u64).sum::<u64>(), fx["image_ops"]["morph_opened_ones"].as_u64().unwrap());
    assert_eq!(opened, flatten_u8_rows(&fx["image_ops"]["morph_opened_rows"]));

    let mut gray = vec![0u8; mh * mw];
    for y in 0..mh {
        for x in 0..mw {
            gray[y * mw + x] = if (6..=24).contains(&x) && (4..=18).contains(&y) {
                if (x + y) % 5 != 0 { 200 } else { 40 }
            } else {
                ((x * 3 + y * 5) % 60) as u8
            };
        }
    }
    let canny = canny_edges_u8(&gray, mh, mw, 50.0, 150.0);
    assert_eq!(canny.iter().filter(|&&v| v > 0).count() as u64, fx["image_ops"]["canny_edge_count"].as_u64().unwrap());
    assert_eq!(canny, flatten_u8_rows(&fx["image_ops"]["canny_rows"]));

    let am = &fx["areamap"];
    for row in am["seed_scores"].as_array().unwrap() {
        let got = seed_score(row["mean"].as_f64().unwrap(), row["std"].as_f64().unwrap());
        assert!((got - row["score"].as_f64().unwrap()).abs() < 1e-12);
    }
    assert!((iou_xywh((0.0, 0.0, 0.4, 0.4), (0.2, 0.2, 0.4, 0.4)) - am["iou_partial"].as_f64().unwrap()).abs() < 1e-12);

    let single_frames = make_areamap_frames((0.05, 0.06, 0.25, 0.25), 180, 320, 5, None);
    let single_refs: Vec<&[u8]> = single_frames.iter().map(Vec::as_slice).collect();
    let d1 = detect_areamap_seed(&single_refs, 180, 320).expect("single det");
    let exp1: Vec<f64> = am["det_single"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
    for (g, e) in [d1.x, d1.y, d1.w, d1.h, d1.score].into_iter().zip(exp1) {
        assert!((g - e).abs() < 1e-9, "single: {g} vs {e}");
    }

    let two_frames = make_areamap_frames((0.05, 0.06, 0.25, 0.25), 180, 320, 5, Some((0.60, 0.45, 0.30, 0.35)));
    let two_refs: Vec<&[u8]> = two_frames.iter().map(Vec::as_slice).collect();
    let d2 = detect_areamap_seed(&two_refs, 180, 320).expect("two det");
    let exp2: Vec<f64> = am["det_two"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
    for (g, e) in [d2.x, d2.y, d2.w, d2.h, d2.score].into_iter().zip(exp2) {
        assert!((g - e).abs() < 1e-9, "two: {g} vs {e}");
    }

    let seq = [
        Some(AreaMapDetection { x: 0.01, y: 0.02, w: 0.28, h: 0.35, score: 0.9 }),
        Some(AreaMapDetection { x: 0.01, y: 0.02, w: 0.28, h: 0.35, score: 0.9 }),
        Some(AreaMapDetection { x: 0.50, y: 0.50, w: 0.20, h: 0.20, score: 0.5 }),
    ];
    let mut idx = 0usize;
    let (res_maj, warns_maj) = resolve_match_regions_with(
        &[(1, 100.0, 1100.0)],
        &ResolveMatchRegionsOptions::default(),
        |_| Some(vec![0u8; 1920 * 1080 * 3]),
        |_| {
            let v = seq[idx];
            idx += 1;
            v
        },
    );
    let exp_reg: CaptureRegion = serde_json::from_value(am["consensus_maj"]["region"].clone()).unwrap();
    assert_eq!(res_maj.len(), 1);
    assert_eq!(res_maj[0].scattered, am["consensus_maj"]["scattered"].as_bool().unwrap());
    assert!((res_maj[0].region.confidence - exp_reg.confidence).abs() < 1e-12);
    assert_eq!(warns_maj.len(), am["consensus_maj"]["warnings"].as_array().unwrap().len());
}
