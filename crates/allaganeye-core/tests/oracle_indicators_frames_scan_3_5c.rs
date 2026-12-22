//! Layer 1 Golden Oracle verification for PR 3-5c (`video::frames` + `video::indicator_scan`).

use std::path::Path;

use allaganeye_core::video::frames::{
    build_frame_command_with_ffmpeg, resolve_hwaccel_with_vendors, HwaccelSpec,
};
use allaganeye_core::video::indicator_scan::{
    merge_detections, plan_chunks, Detection, MAX_SCAN_WORKERS, MIN_CHUNK_SECONDS,
};
use serde_json::Value;

fn load_fixture() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/oracle/indicators_frames_scan_3_5c.json");
    let raw = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
    serde_json::from_str(&raw).expect("valid oracle JSON")
}

fn parse_hwaccel(v: &Value) -> Option<HwaccelSpec> {
    let obj = v.as_object()?;
    Some(HwaccelSpec {
        vendor: obj["vendor"].as_str().unwrap().to_string(),
        args: obj["args"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s.as_str().unwrap().to_string())
            .collect(),
        filter_prefix: obj["filter_prefix"].as_str().unwrap().to_string(),
    })
}

#[test]
fn oracle_constants_match_python() {
    let fx = load_fixture();
    assert_eq!(
        MAX_SCAN_WORKERS as u64,
        fx["constants"]["MAX_SCAN_WORKERS"].as_u64().unwrap()
    );
    assert_eq!(
        MIN_CHUNK_SECONDS,
        fx["constants"]["MIN_CHUNK_SECONDS"].as_f64().unwrap()
    );
}

#[test]
fn oracle_resolve_hwaccel_matches_python() {
    let fx = load_fixture();
    for case in fx["hwaccel_cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let vendors: Vec<String> = case["vendors"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        let codec = case["codec"].as_str();
        let actual = resolve_hwaccel_with_vendors(codec, &vendors);
        let expected = parse_hwaccel(&case["expected"]);
        assert_eq!(actual, expected, "hwaccel case={name}");
    }
}

#[test]
fn oracle_build_frame_command_matches_python() {
    let fx = load_fixture();
    for case in fx["command_cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let video = Path::new(case["video"].as_str().unwrap());
        let fps = case["fps"].as_f64().unwrap();
        let start = case["start"].as_f64().unwrap();
        let duration = case["duration"].as_f64();
        let crop = case["crop"].as_array().map(|arr| {
            (
                arr[0].as_i64().unwrap() as i32,
                arr[1].as_i64().unwrap() as i32,
                arr[2].as_i64().unwrap() as i32,
                arr[3].as_i64().unwrap() as i32,
            )
        });
        let hw = parse_hwaccel(&case["hwaccel"]);
        let actual = build_frame_command_with_ffmpeg(
            "ffmpeg",
            video,
            fps,
            start,
            duration,
            crop,
            hw.as_ref(),
        )
        .unwrap_or_else(|e| panic!("command case={name} failed: {e}"));
        let expected: Vec<String> = case["expected"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        assert_eq!(actual, expected, "command case={name}");
    }
}

#[test]
fn oracle_plan_chunks_matches_python() {
    let fx = load_fixture();
    for case in fx["plan_cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let total = case["total"].as_f64().unwrap();
        let interval = case["interval"].as_f64().unwrap();
        let workers = case["workers"].as_u64().unwrap() as usize;
        let min_chunk = case["min_chunk_seconds"].as_f64().unwrap();
        let actual = plan_chunks(total, interval, workers, min_chunk)
            .unwrap_or_else(|e| panic!("plan case={name} failed: {e}"));
        let expected = case["expected"].as_array().unwrap();
        assert_eq!(actual.len(), expected.len(), "plan len case={name}");
        for (i, (a, e)) in actual.iter().zip(expected.iter()).enumerate() {
            assert!(
                (a.start - e["start"].as_f64().unwrap()).abs() < 1e-9,
                "plan start mismatch case={name} idx={i}: {a:?} vs {e}"
            );
            assert!(
                (a.duration - e["duration"].as_f64().unwrap()).abs() < 1e-9,
                "plan duration mismatch case={name} idx={i}: {a:?} vs {e}"
            );
        }
    }
}

#[test]
fn oracle_merge_detections_matches_python() {
    let fx = load_fixture();
    for case in fx["merge_cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let parts: Vec<Vec<Detection>> = case["parts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|part| {
                part.as_array()
                    .unwrap()
                    .iter()
                    .map(|item| {
                        (
                            item["timestamp"].as_f64().unwrap(),
                            item["kind"].as_str().map(str::to_string),
                            item["score"].as_f64().unwrap(),
                        )
                    })
                    .collect()
            })
            .collect();
        let actual = merge_detections(parts);
        let expected: Vec<Detection> = case["expected"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| {
                (
                    item["timestamp"].as_f64().unwrap(),
                    item["kind"].as_str().map(str::to_string),
                    item["score"].as_f64().unwrap(),
                )
            })
            .collect();
        assert_eq!(actual, expected, "merge case={name}");
    }
}
