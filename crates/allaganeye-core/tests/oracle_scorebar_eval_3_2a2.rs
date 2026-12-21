use std::fs;
use std::path::PathBuf;

use allaganeye_core::video::capture_region::CaptureRegion;
use allaganeye_core::video::probe_state::PresenceState;
use allaganeye_core::video::scorebar_eval::{
    band_mad_min, emblem_and_check, emblem_metrics, find_scorebar_horizontal_range,
    has_scorebar_v1, has_scorebar_v2, is_static_from_frames, majority_presence, majority_scorebar,
    scaled_height, EMBLEM_POSITIONS, SCOREBAR_V2_PROBE_HEIGHT, SCOREBAR_V2_PROBE_WIDTH,
};
use serde_json::Value;

fn load_fixture() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/oracle/scorebar_eval_3_2a2.json");
    let text = fs::read_to_string(&path).expect("oracle fixture must exist");
    serde_json::from_str(&text).expect("valid oracle JSON")
}

fn render_recipe(recipe: &Value) -> Vec<u8> {
    let h = recipe["h"].as_u64().unwrap() as usize;
    let w = recipe["w"].as_u64().unwrap() as usize;
    let bg = recipe["bg"].as_array().unwrap();
    let bg_rgb = [
        bg[0].as_u64().unwrap() as u8,
        bg[1].as_u64().unwrap() as u8,
        bg[2].as_u64().unwrap() as u8,
    ];
    let mut frame = vec![0u8; h * w * 3];
    for px in frame.as_chunks_mut::<3>().0 {
        px.copy_from_slice(&bg_rgb);
    }
    for rect in recipe["rects"].as_array().unwrap() {
        let x1 = rect["x1"].as_u64().unwrap() as usize;
        let y1 = rect["y1"].as_u64().unwrap() as usize;
        let x2 = rect["x2"].as_u64().unwrap() as usize;
        let y2 = rect["y2"].as_u64().unwrap() as usize;
        match rect["kind"].as_str().unwrap() {
            "fill" => {
                let c = rect["rgb"].as_array().unwrap();
                let rgb = [
                    c[0].as_u64().unwrap() as u8,
                    c[1].as_u64().unwrap() as u8,
                    c[2].as_u64().unwrap() as u8,
                ];
                for y in y1..y2 {
                    for x in x1..x2 {
                        let i = (y * w + x) * 3;
                        frame[i..i + 3].copy_from_slice(&rgb);
                    }
                }
            }
            "checker" => {
                let cell = rect["cell"].as_u64().unwrap() as usize;
                let a = rect["a"].as_array().unwrap();
                let b = rect["b"].as_array().unwrap();
                let a_rgb = [
                    a[0].as_u64().unwrap() as u8,
                    a[1].as_u64().unwrap() as u8,
                    a[2].as_u64().unwrap() as u8,
                ];
                let b_rgb = [
                    b[0].as_u64().unwrap() as u8,
                    b[1].as_u64().unwrap() as u8,
                    b[2].as_u64().unwrap() as u8,
                ];
                for y in y1..y2 {
                    for x in x1..x2 {
                        let rgb = if ((x / cell) + (y / cell)).is_multiple_of(2) {
                            &a_rgb
                        } else {
                            &b_rgb
                        };
                        let i = (y * w + x) * 3;
                        frame[i..i + 3].copy_from_slice(rgb);
                    }
                }
            }
            "hgrad" => {
                let st = rect["start"].as_array().unwrap();
                let sp = rect["step"].as_array().unwrap();
                let start = [
                    st[0].as_i64().unwrap(),
                    st[1].as_i64().unwrap(),
                    st[2].as_i64().unwrap(),
                ];
                let step = [
                    sp[0].as_i64().unwrap(),
                    sp[1].as_i64().unwrap(),
                    sp[2].as_i64().unwrap(),
                ];
                for y in y1..y2 {
                    for x in x1..x2 {
                        let dx = (x - x1) as i64;
                        let i = (y * w + x) * 3;
                        for c in 0..3 {
                            frame[i + c] = (start[c] + dx * step[c]).clamp(0, 255) as u8;
                        }
                    }
                }
            }
            other => panic!("unknown rect kind: {other}"),
        }
    }
    frame
}

#[test]
fn oracle_scorebar_v1_v2_emblems_majority_and_mad() {
    let fx = load_fixture();
    for c in fx["scaled_height_cases"].as_array().unwrap() {
        let sw = c["w"].as_u64().unwrap() as u32;
        let sh = c["h"].as_u64().unwrap() as u32;
        assert_eq!(scaled_height(sw, sh), c["expected"].as_u64().unwrap() as usize);
    }

    for c in fx["scorebar_v1_cases"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let h = c["height"].as_u64().unwrap() as usize;
        let buf = (!c["recipe"].is_null()).then(|| render_recipe(&c["recipe"]));
        assert_eq!(
            has_scorebar_v1(buf.as_deref(), h),
            c["expected"].as_bool(),
            "scorebar_v1 mismatch for {name}"
        );
    }

    for c in fx["scorebar_v2_cases"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let buf = (!c["recipe"].is_null()).then(|| render_recipe(&c["recipe"]));
        if let Some(raw) = buf.as_deref() {
            let got_span = find_scorebar_horizontal_range(raw).map(|(s, e)| vec![s, e]);
            let exp_span = c["span"]
                .as_array()
                .map(|a| a.iter().map(|n| n.as_u64().unwrap() as usize).collect::<Vec<_>>());
            assert_eq!(got_span, exp_span, "span mismatch for {name}");
            if name == "dynamic_dvr_rescue" {
                assert!(
                    !emblem_and_check(
                        raw,
                        SCOREBAR_V2_PROBE_HEIGHT,
                        SCOREBAR_V2_PROBE_WIDTH,
                        &EMBLEM_POSITIONS
                    ),
                    "dynamic_dvr_rescue must miss Path 1 so Path 2 is exercised"
                );
            }
        }
        assert_eq!(has_scorebar_v2(buf.as_deref()), c["v2"].as_bool(), "v2 mismatch for {name}");
    }

    for c in fx["emblem_metrics_cases"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let h = c["recipe"]["h"].as_u64().unwrap() as usize;
        let w = c["recipe"]["w"].as_u64().unwrap() as usize;
        let rgb = render_recipe(&c["recipe"]);
        let (sat, edge) = emblem_metrics(&rgb, h, w);
        assert!((sat - c["mean_sat"].as_f64().unwrap()).abs() <= 1e-5, "sat mismatch for {name}");
        assert!(
            (edge - c["edge_density"].as_f64().unwrap()).abs() <= 1e-9,
            "edge mismatch for {name}"
        );
    }

    for c in fx["majority_scorebar_cases"].as_array().unwrap() {
        let vals: Vec<Option<bool>> =
            c["input"].as_array().unwrap().iter().map(Value::as_bool).collect();
        assert_eq!(majority_scorebar(&vals), c["expected"].as_bool());
    }

    for c in fx["majority_presence_cases"].as_array().unwrap() {
        let vals: Vec<Option<PresenceState>> = c["input"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| match v.as_str() {
                Some("present") => Some(PresenceState::Present),
                Some("absent") => Some(PresenceState::Absent),
                Some("unknown") => Some(PresenceState::Unknown),
                _ => None,
            })
            .collect();
        assert_eq!(majority_presence(&vals), c["expected"].as_bool());
    }

    let f0 = render_recipe(&serde_json::json!({"h": 180, "w": 320, "bg": [100, 100, 100], "rects": []}));
    let f1 = render_recipe(&serde_json::json!({
        "h": 180, "w": 320, "bg": [100, 100, 100],
        "rects": [{"kind": "fill", "x1": 112, "y1": 0, "x2": 208, "y2": 7, "rgb": [102, 102, 102]}]
    }));
    let pool = [f0, f1];
    for c in fx["band_mad_cases"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let frames: Vec<Option<&[u8]>> = c["frame_indices"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_u64().map(|i| pool[i as usize].as_slice()))
            .collect();
        let reg: Option<CaptureRegion> =
            (!c["region"].is_null()).then(|| serde_json::from_value(c["region"].clone()).unwrap());
        let got_mad = band_mad_min(&frames, 180, reg.as_ref());
        match (got_mad, c["mad_min"].as_f64()) {
            (Some(g), Some(e)) => assert!((g - e).abs() <= 1e-9, "mad mismatch for {name}"),
            (None, None) => {}
            other => panic!("mad None/Some mismatch for {name}: {other:?}"),
        }
        assert_eq!(
            is_static_from_frames(&frames, 180, reg.as_ref()),
            c["is_static"].as_bool().unwrap(),
            "is_static mismatch for {name}"
        );
    }
}
