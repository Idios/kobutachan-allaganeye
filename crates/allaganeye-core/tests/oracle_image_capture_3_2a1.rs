use std::fs;
use std::path::PathBuf;

use allaganeye_core::video::capture_region::{
    band_region_from_localization, iou, region_mean, top_edge_error_px, CaptureRegion,
    RegionTimeline, ScorebarLocalization,
};
use allaganeye_core::video::image_ops::{
    cvt_rgb_to_gray_u8, cvt_rgb_to_hsv_sv_u8, sobel_3x3_f64,
};
use serde_json::Value;

fn load_fixture() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/oracle/image_capture_3_2a1.json");
    let text = fs::read_to_string(&path).expect("oracle fixture must exist");
    serde_json::from_str(&text).expect("valid oracle JSON")
}

fn u8_vec(v: &Value) -> Vec<u8> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|n| n.as_u64().unwrap() as u8)
        .collect()
}

fn f64_vec(v: &Value) -> Vec<f64> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|n| n.as_f64().unwrap())
        .collect()
}

#[test]
fn oracle_image_ops_match_opencv_exactly() {
    let fx = load_fixture();
    let img = &fx["image_ops"];
    let h = img["h"].as_u64().unwrap() as usize;
    let w = img["w"].as_u64().unwrap() as usize;
    let rgb = u8_vec(&img["rgb"]);

    let gray = cvt_rgb_to_gray_u8(&rgb);
    assert_eq!(gray, u8_vec(&img["gray"]), "RGB2GRAY must match cv2 bit-for-bit");

    let (sat, val) = cvt_rgb_to_hsv_sv_u8(&rgb);
    assert_eq!(sat, u8_vec(&img["hsv_s"]), "HSV S must match cv2 bit-for-bit");
    assert_eq!(val, u8_vec(&img["hsv_v"]), "HSV V must match cv2 bit-for-bit");

    let (sx, sy) = sobel_3x3_f64(&gray, h, w);
    let exp_sx = f64_vec(&img["sobel_x"]);
    let exp_sy = f64_vec(&img["sobel_y"]);
    assert_eq!(sx.len(), h * w);
    assert_eq!(sy.len(), h * w);
    assert_eq!(sx.len(), exp_sx.len());
    assert_eq!(sy.len(), exp_sy.len());
    for (got, exp) in sx.iter().zip(exp_sx) {
        assert!((got - exp).abs() <= 1e-12, "sobel_x mismatch: {got} vs {exp}");
    }
    for (got, exp) in sy.iter().zip(exp_sy) {
        assert!((got - exp).abs() <= 1e-12, "sobel_y mismatch: {got} vs {exp}");
    }
}

#[test]
fn oracle_capture_region_contracts() {
    let fx = load_fixture();
    let cr = &fx["capture_region"];
    let gh = cr["grad_h"].as_u64().unwrap() as usize;
    let gw = cr["grad_w"].as_u64().unwrap() as usize;
    let grad = u8_vec(&cr["grad"]);

    for c in cr["region_means"].as_array().unwrap() {
        let reg: CaptureRegion = serde_json::from_value(c["region"].clone()).unwrap();
        assert_eq!(reg.is_full_frame(), c["is_full"].as_bool().unwrap());
        let got = region_mean(&grad, gh, gw, &reg);
        let exp = c["expected"].as_f64().unwrap();
        assert!((got - exp).abs() <= 1e-12, "region_mean mismatch for {}", c["name"]);
    }

    for c in cr["clamped"].as_array().unwrap() {
        let input: CaptureRegion = serde_json::from_value(c["input"].clone()).unwrap();
        let exp: CaptureRegion = serde_json::from_value(c["expected"].clone()).unwrap();
        let got = input.clamp();
        assert_eq!(got.source, exp.source);
        assert!((got.x - exp.x).abs() <= 1e-12);
        assert!((got.y - exp.y).abs() <= 1e-12);
        assert!((got.w - exp.w).abs() <= 1e-12);
        assert!((got.h - exp.h).abs() <= 1e-12);
    }

    let loc_v = &cr["band_from_loc"]["loc"];
    let loc = ScorebarLocalization {
        x_left: loc_v["x_left"].as_u64().unwrap() as usize,
        x_right: loc_v["x_right"].as_u64().unwrap() as usize,
        y_top: loc_v["y_top"].as_u64().unwrap() as usize,
        y_bottom: loc_v["y_bottom"].as_u64().unwrap() as usize,
        confidence: loc_v["confidence"].as_f64().unwrap(),
    };
    let got_band = band_region_from_localization(&loc, 1920, 1080);
    let exp_band: CaptureRegion =
        serde_json::from_value(cr["band_from_loc"]["expected"].clone()).unwrap();
    assert_eq!(got_band.source, exp_band.source);
    assert!((got_band.x - exp_band.x).abs() <= 1e-12);
    assert!((got_band.w - exp_band.w).abs() <= 1e-12);
    assert!((got_band.y - exp_band.y).abs() <= 1e-12);
    assert!((got_band.h - exp_band.h).abs() <= 1e-12);

    let a = CaptureRegion {
        x: 0.1,
        y: 0.2,
        w: 0.4,
        h: 0.5,
        confidence: 1.0,
        source: "fallback".into(),
    };
    let b = CaptureRegion {
        x: 0.3,
        y: 0.3,
        w: 0.4,
        h: 0.5,
        confidence: 1.0,
        source: "fallback".into(),
    };
    assert!((iou(&a, &b) - cr["iou"].as_f64().unwrap()).abs() <= 1e-12);

    let b2 = CaptureRegion { y: 0.35, ..b };
    assert!(
        (top_edge_error_px(&a, &b2, 1080) - cr["top_edge_error_px"].as_f64().unwrap()).abs()
            <= 1e-12
    );

    let timeline: RegionTimeline = serde_json::from_value(cr["timeline"].clone()).unwrap();
    let roundtrip = serde_json::to_value(&timeline).unwrap();
    assert_eq!(roundtrip, cr["timeline"]);
}
