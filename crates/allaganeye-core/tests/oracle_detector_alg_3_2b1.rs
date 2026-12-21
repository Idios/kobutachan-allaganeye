use std::collections::BTreeMap;
use std::fs;
use std::io::Cursor;
use std::path::PathBuf;

use allaganeye_core::video::capture_region::CaptureRegion;
use allaganeye_core::video::detector_alg::{
    borderline_pseudo_regions, expand_regions_with_transitions, filter_and_extract_segments,
    generate_timestamps, group_blackout_regions, infer_segment_type, merge_regions, padded_end,
    padded_start, resolve_fps_rational, sample_chunk_frames, DetectionStats, MatchBoundary,
};
use allaganeye_core::video::scorebar_eval::FRAME_SIZE;
use serde_json::Value;

fn load_fixture() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/oracle/detector_alg_3_2b1.json");
    let text = fs::read_to_string(&path).expect("oracle fixture must exist");
    serde_json::from_str(&text).expect("valid oracle JSON")
}

fn pairs(v: &Value) -> Vec<(f64, f64)> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|p| (p[0].as_f64().unwrap(), p[1].as_f64().unwrap()))
        .collect()
}

fn assert_pairs_close(got: &[(f64, f64)], exp: &[(f64, f64)], label: &str) {
    assert_eq!(got.len(), exp.len(), "{label} length mismatch: {got:?} vs {exp:?}");
    for (g, e) in got.iter().zip(exp) {
        assert!((g.0 - e.0).abs() <= 1e-12 && (g.1 - e.1).abs() <= 1e-12, "{label}: {g:?} vs {e:?}");
    }
}

#[test]
fn oracle_fps_timestamps_regions_and_padding() {
    let fx = load_fixture();
    for c in fx["fps_rational_cases"].as_array().unwrap() {
        let got = resolve_fps_rational(c["n"].as_u64(), c["d"].as_u64(), c["src"].as_f64());
        if c["err"].as_bool().unwrap() {
            assert!(got.is_err(), "expected err for {c}");
        } else {
            let (gn, gd) = got.unwrap();
            assert_eq!([gn, gd], [c["ok"][0].as_u64().unwrap(), c["ok"][1].as_u64().unwrap()], "fps {c}");
        }
    }

    for c in fx["generate_timestamps_cases"].as_array().unwrap() {
        let got = generate_timestamps(c["dur"].as_f64().unwrap(), c["iv"].as_f64().unwrap());
        if c["err"].as_bool().unwrap() {
            assert!(got.is_err());
        } else {
            let exp: Vec<f64> = c["ok"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
            let gv = got.unwrap();
            assert_eq!(gv.len(), exp.len());
            for (g, e) in gv.iter().zip(exp) {
                assert!((g - e).abs() <= 1e-12);
            }
        }
    }

    for c in fx["group_regions_cases"].as_array().unwrap() {
        let times: Vec<f64> = c["times"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
        let got = group_blackout_regions(&times, c["iv"].as_f64().unwrap());
        assert_pairs_close(&got, &pairs(&c["expected"]), "group");
    }

    for c in fx["merge_regions_cases"].as_array().unwrap() {
        let got = merge_regions(&pairs(&c["regions"]), c["iv"].as_f64().unwrap());
        assert_pairs_close(&got, &pairs(&c["expected"]), "merge");
    }

    for c in fx["expand_transitions_cases"].as_array().unwrap() {
        let got = expand_regions_with_transitions(
            &pairs(&c["regions"]),
            &pairs(&c["samples"]),
            c["iv"].as_f64().unwrap(),
            c["thr"].as_f64().unwrap(),
        );
        assert_pairs_close(&got, &pairs(&c["expected"]), "expand");
    }

    for c in fx["borderline_cases"].as_array().unwrap() {
        let got = borderline_pseudo_regions(
            &pairs(&c["samples"]),
            c["thr"].as_f64().unwrap(),
            c["dur"].as_f64().unwrap(),
        );
        assert_pairs_close(&got, &pairs(&c["expected"]), c["name"].as_str().unwrap());
    }

    for c in fx["padding_cases"].as_array().unwrap() {
        let r = (c["region"][0].as_f64().unwrap(), c["region"][1].as_f64().unwrap());
        assert!((padded_end(r) - c["padded_end"].as_f64().unwrap()).abs() <= 1e-12);
        assert!((padded_start(r) - c["padded_start"].as_f64().unwrap()).abs() <= 1e-12);
    }

    for c in fx["infer_segment_type_cases"].as_array().unwrap() {
        assert_eq!(
            infer_segment_type(c["left"].as_str().unwrap(), c["right"].as_str().unwrap()),
            c["expected"].as_str().unwrap()
        );
    }
}

#[test]
fn oracle_filter_extract_and_sample_chunk() {
    let fx = load_fixture();
    for c in fx["filter_extract_cases"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let cls: Option<Vec<String>> = c["cls"]
            .as_array()
            .map(|a| a.iter().map(|v| v.as_str().unwrap().to_string()).collect());
        let mut stats = DetectionStats::default();
        let got = filter_and_extract_segments(
            &pairs(&c["regions"]),
            c["dur"].as_f64().unwrap(),
            c["min_match"].as_f64().unwrap(),
            c["min_blackout"].as_f64().unwrap(),
            cls.as_deref(),
            Some(&mut stats),
        );
        let exp: Vec<MatchBoundary> = serde_json::from_value(c["expected"].clone()).unwrap();
        assert_eq!(got, exp, "segments mismatch for {name}");
        let est = &c["stats"];
        assert_eq!(stats.filter_candidates, est["filter_candidates"].as_u64().map(|n| n as usize), "{name}");
        assert_eq!(stats.filter_unknown, est["filter_unknown"].as_u64().map(|n| n as usize), "{name}");
        let exp_drops: BTreeMap<String, usize> =
            serde_json::from_value(est["filter_drops"].clone()).unwrap();
        assert_eq!(stats.filter_drops.as_ref(), Some(&exp_drops), "{name}");
    }

    for c in fx["sample_chunk_cases"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let mut raw = Vec::new();
        for fill in c["fills"].as_array().unwrap() {
            raw.extend(std::iter::repeat_n(fill.as_u64().unwrap() as u8, FRAME_SIZE));
        }
        let ts: Vec<f64> = c["timestamps"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
        let reg: CaptureRegion = serde_json::from_value(c["region"].clone()).unwrap();
        let mut cur = Cursor::new(raw);
        let got = sample_chunk_frames(
            &mut cur,
            &ts,
            c["fps_num"].as_u64().unwrap(),
            c["fps_den"].as_u64().unwrap(),
            c["expected_frames"].as_u64().unwrap() as usize,
            c["is_tail"].as_bool().unwrap(),
            &reg,
        );
        if c["ok"].is_null() {
            let err = got.unwrap_err();
            assert!(err.message().contains(c["error_contains"].as_str().unwrap()), "{name}: {err}");
        } else {
            assert_pairs_close(&got.unwrap(), &pairs(&c["ok"]), name);
        }
    }
}
