use allaganeye_core::video::areamap::{
    iou_xywh, resolve_match_regions_with, AreaMapDetection, ResolveMatchRegionsOptions,
};
use allaganeye_core::video::capture_region::CaptureRegion;
use allaganeye_core::video::image_ops::{canny_edges_u8, morph_close_rect, morph_open_rect};
use serde_json::Value;

fn fixture() -> Value {
    let raw = include_str!("../../../tests/fixtures/oracle/areamap_3_3b1.json");
    serde_json::from_str(raw).expect("valid oracle JSON")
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
    assert_eq!(
        closed.iter().map(|&v| v as u64).sum::<u64>(),
        fx["image_ops"]["morph_closed_ones"].as_u64().unwrap()
    );
    assert_eq!(
        opened.iter().map(|&v| v as u64).sum::<u64>(),
        fx["image_ops"]["morph_opened_ones"].as_u64().unwrap()
    );
    assert_eq!(
        opened,
        flatten_u8_rows(&fx["image_ops"]["morph_opened_rows"])
    );

    let mut gray = vec![0u8; mh * mw];
    for y in 0..mh {
        for x in 0..mw {
            gray[y * mw + x] = if (6..=24).contains(&x) && (4..=18).contains(&y) {
                if (x + y) % 5 != 0 {
                    200
                } else {
                    40
                }
            } else {
                ((x * 3 + y * 5) % 60) as u8
            };
        }
    }
    let canny = canny_edges_u8(&gray, mh, mw, 50.0, 150.0);
    assert_eq!(
        canny.iter().filter(|&&v| v > 0).count() as u64,
        fx["image_ops"]["canny_edge_count"].as_u64().unwrap()
    );
    assert_eq!(canny, flatten_u8_rows(&fx["image_ops"]["canny_rows"]));

    // Note: legacy grayscale `seed_score`, `det_single`, and `det_two` assertions were removed
    // when `detect_areamap_seed` was replaced with the appearance-based parchment + bronze-rim
    // detector (covered by `areamap_tests.rs` and `gate_g2_areamap.rs`).
    let am = &fx["areamap"];
    assert!(
        (iou_xywh((0.0, 0.0, 0.4, 0.4), (0.2, 0.2, 0.4, 0.4))
            - am["iou_partial"].as_f64().unwrap())
        .abs()
            < 1e-12
    );

    let seq = [
        Some(AreaMapDetection {
            x: 0.01,
            y: 0.02,
            w: 0.28,
            h: 0.35,
            score: 0.9,
        }),
        Some(AreaMapDetection {
            x: 0.01,
            y: 0.02,
            w: 0.28,
            h: 0.35,
            score: 0.9,
        }),
        Some(AreaMapDetection {
            x: 0.50,
            y: 0.50,
            w: 0.20,
            h: 0.20,
            score: 0.5,
        }),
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
    let exp_reg: CaptureRegion =
        serde_json::from_value(am["consensus_maj"]["region"].clone()).unwrap();
    assert_eq!(res_maj.len(), 1);
    assert_eq!(
        res_maj[0].scattered,
        am["consensus_maj"]["scattered"].as_bool().unwrap()
    );
    assert!((res_maj[0].region.confidence - exp_reg.confidence).abs() < 1e-12);
    assert_eq!(
        warns_maj.len(),
        am["consensus_maj"]["warnings"].as_array().unwrap().len()
    );
}
