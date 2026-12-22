//! Layer 1 Golden Oracle verification for PR 3-5d2 (`video::indicators::matcher`).

use std::path::Path;

use allaganeye_core::video::frames::GrayFrame;
use allaganeye_core::video::indicators::{
    bundled_templates, calibrate_layout, classify_text, high_pass, match_text, prefilter_threshold,
    HIGH_PASS_KERNEL, MIN_CONFIDENCE, MIN_SUPPORT,
};
use serde_json::Value;

fn decode_b64(s: &str) -> Vec<u8> {
    let val = |c: u8| -> u8 {
        match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => 0,
        }
    };
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity((bytes.len() / 4) * 3);
    for chunk in bytes.as_chunks::<4>().0 {
        let n = (u32::from(val(chunk[0])) << 18)
            | (u32::from(val(chunk[1])) << 12)
            | (u32::from(val(chunk[2])) << 6)
            | u32::from(val(chunk[3]));
        out.push((n >> 16) as u8);
        if chunk[2] != b'=' {
            out.push((n >> 8) as u8);
        }
        if chunk[3] != b'=' {
            out.push(n as u8);
        }
    }
    out
}

fn load_fixture() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/oracle/indicators_vision_3_5d2.json");
    let raw = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
    serde_json::from_str(&raw).expect("valid oracle JSON")
}

#[test]
fn oracle_prefilter_threshold_and_high_pass_match_python() {
    let fx = load_fixture();
    assert!(
        (prefilter_threshold() - fx["prefilter_threshold"].as_f64().unwrap()).abs() < 1e-6
    );

    let tpls = bundled_templates();
    let mut sub = Vec::with_capacity(12 * 16);
    for y in 0..12 {
        for x in 0..16 {
            sub.push(tpls.anchor.data[y * tpls.anchor.width + x]);
        }
    }
    let hp = high_pass(
        &GrayFrame {
            width: 16,
            height: 12,
            data: sub,
        },
        HIGH_PASS_KERNEL,
    );
    let exp = fx["high_pass_anchor_12x16"].as_array().unwrap();
    assert_eq!(hp.len(), exp.len());
    for (a, e) in hp.iter().zip(exp.iter()) {
        assert!(
            (f64::from(*a) - e.as_f64().unwrap()).abs() < 1e-2,
            "high_pass mismatch: {a} vs {e}"
        );
    }
}

#[test]
fn oracle_classify_and_match_text_match_python() {
    let fx = load_fixture();
    for case in fx["classify_cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let patch = GrayFrame {
            width: case["width"].as_u64().unwrap() as usize,
            height: case["height"].as_u64().unwrap() as usize,
            data: decode_b64(case["patch_b64"].as_str().unwrap()),
        };
        let factors: Vec<f64> = case["scale_factors"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap())
            .collect();

        let (kind, score) = classify_text(&patch, None, 1.0, &factors);
        assert_eq!(
            kind,
            case["expected_kind"].as_str().unwrap(),
            "kind mismatch case={name}"
        );
        assert!(
            (score - case["expected_score"].as_f64().unwrap()).abs() < 0.02,
            "score mismatch case={name}: actual={score} expected={}",
            case["expected_score"]
        );

        let matches = match_text(&patch, None, 1.0, &factors, true);
        for k in ["ko", "assist"] {
            let m = matches.get(k).unwrap();
            let exp_m = &case["matches"][k];
            assert!(
                (m.score - exp_m["score"].as_f64().unwrap()).abs() < 0.02,
                "match[{k}].score mismatch case={name}: {} vs {}",
                m.score,
                exp_m["score"]
            );
            assert!(
                (m.bright_fraction - exp_m["bright_fraction"].as_f64().unwrap()).abs() < 0.02,
                "match[{k}].bright_fraction mismatch case={name}: {} vs {}",
                m.bright_fraction,
                exp_m["bright_fraction"]
            );
        }
    }
}

#[test]
fn oracle_calibrate_layout_matches_python() {
    let fx = load_fixture();
    let cal = &fx["calibration_case"];
    let w = cal["width"].as_u64().unwrap() as usize;
    let h = cal["height"].as_u64().unwrap() as usize;
    let scales: Vec<f64> = cal["scales"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect();
    let frames: Vec<GrayFrame> = cal["frames_b64"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| GrayFrame {
            width: w,
            height: h,
            data: decode_b64(s.as_str().unwrap()),
        })
        .collect();
    let refs: Vec<Option<&GrayFrame>> = frames.iter().map(Some).collect();
    let actual = calibrate_layout(&refs, None, &scales, MIN_SUPPORT, MIN_CONFIDENCE)
        .expect("calibration must succeed");
    let exp = &cal["expected"];
    assert_eq!(actual.support, exp["support"].as_u64().unwrap() as usize);
    assert_eq!(actual.source, exp["source"].as_str().unwrap());
    assert!((actual.scale - exp["scale"].as_f64().unwrap()).abs() < 1e-4);
    assert!((actual.x - exp["x"].as_f64().unwrap()).abs() < 1.0);
    assert!((actual.y - exp["y"].as_f64().unwrap()).abs() < 1.0);
    assert!((actual.confidence - exp["confidence"].as_f64().unwrap()).abs() < 0.02);
}
