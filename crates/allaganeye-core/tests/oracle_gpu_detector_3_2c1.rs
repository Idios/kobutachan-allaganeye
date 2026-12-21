use std::ffi::OsString;
use std::path::Path;

use allaganeye_core::video::capture_region::CaptureRegion;
use allaganeye_core::video::gpu_detector::{
    build_gpu_chunk_args, chunk_decode_deadline_secs, classify_gpu_usage, plan_gpu_chunks,
    select_gpu_vendor, GpuChunkDecodeParams,
};
use serde_json::Value;

fn load_fixture() -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/oracle/gpu_detector_3_2c1.json"
    );
    let raw = std::fs::read_to_string(path).expect("read gpu_detector_3_2c1.json");
    serde_json::from_str(&raw).expect("parse gpu_detector_3_2c1.json")
}

fn as_str_vec(v: &Value) -> Vec<String> {
    v.as_array()
        .expect("array")
        .iter()
        .map(|x| x.as_str().expect("string").to_string())
        .collect()
}

fn assert_argv_matches(actual: &[OsString], expected: &[String], numeric_flags: &[&str]) {
    assert_eq!(
        actual.len(),
        expected.len(),
        "argv len mismatch: {actual:?} vs {expected:?}"
    );
    for i in 0..actual.len() {
        let act = actual[i].to_str().expect("utf-8 arg");
        let exp = &expected[i];
        let is_num = i > 0 && numeric_flags.contains(&expected[i - 1].as_str());
        if is_num {
            let a: f64 = act.parse().expect("actual float");
            let e: f64 = exp.parse().expect("expected float");
            assert!((a - e).abs() < 1e-9, "numeric mismatch at {i}: {a} vs {e}");
        } else {
            assert_eq!(act, exp, "arg mismatch at {i}");
        }
    }
}

#[test]
fn oracle_select_vendor_and_usage_match_python() {
    let fixture = load_fixture();
    assert_eq!(fixture["schema_version"].as_u64(), Some(1));
    assert_eq!(fixture["domain"].as_str(), Some("gpu_detector_3_2c1"));

    for case in fixture["select_vendor_cases"]
        .as_array()
        .expect("select_vendor_cases")
    {
        let req = case["requested"].as_str();
        let avail = as_str_vec(&case["available"]);
        let expected = case["expected"].as_str().map(ToOwned::to_owned);
        assert_eq!(
            select_gpu_vendor(req, &avail),
            expected,
            "select_gpu_vendor({req:?}, {avail:?})"
        );
    }

    for case in fixture["gpu_usage_cases"]
        .as_array()
        .expect("gpu_usage_cases")
    {
        let stderr = case["stderr"].as_str().expect("stderr");
        let codec = case["codec"].as_str();
        let dec = case["expected_decoder"].as_str();
        let expected_msg = case["message"].as_str().expect("message");
        let status = classify_gpu_usage(stderr, dec);
        assert_eq!(status.format_log_message(codec), expected_msg);
    }
}

#[test]
fn oracle_decode_cmd_and_chunk_plans_match_python() {
    let fixture = load_fixture();

    for case in fixture["decode_cmd_cases"]
        .as_array()
        .expect("decode_cmd_cases")
    {
        let start = case["chunk_start"].as_f64().expect("chunk_start");
        let end = case["chunk_end"].as_f64().expect("chunk_end");
        let interval = case["sample_interval"].as_f64().expect("sample_interval");
        let fps_num = case["fps_num"].as_u64().expect("fps_num");
        let fps_den = case["fps_den"].as_u64().expect("fps_den");
        let grid = [start, start + interval];
        let params = GpuChunkDecodeParams {
            video_path: Path::new("test.mp4"),
            chunk_start: start,
            chunk_end: end,
            sample_interval: interval,
            codec: case["codec"].as_str(),
            chunk_timestamps: &grid,
            vendor: case["vendor"].as_str(),
            source_fps_num: Some(fps_num),
            source_fps_den: Some(fps_den),
            source_fps: None,
            is_tail_chunk: false,
            region: CaptureRegion::full_frame(),
        };
        let actual_args = build_gpu_chunk_args(&params, fps_num, fps_den);
        assert_argv_matches(&actual_args, &as_str_vec(&case["args"]), &["-ss", "-t"]);
        assert_eq!(
            chunk_decode_deadline_secs(end - start),
            case["deadline"].as_u64().expect("deadline")
        );
    }

    for case in fixture["chunk_plan_cases"]
        .as_array()
        .expect("chunk_plan_cases")
    {
        let duration = case["duration"].as_f64().expect("duration");
        let interval = case["sample_interval"].as_f64().expect("sample_interval");
        let cpu_count = case["cpu_count"].as_u64().expect("cpu_count") as usize;
        let plan = plan_gpu_chunks(duration, interval, cpu_count).expect("plan");
        assert_eq!(
            plan.reported_num_chunks,
            case["reported_num_chunks"].as_u64().expect("reported") as usize
        );
        let expected_chunks = case["chunks"].as_array().expect("chunks");
        assert_eq!(plan.chunks.len(), expected_chunks.len());
        for (act, exp) in plan.chunks.iter().zip(expected_chunks) {
            assert!((act.chunk_start - exp["chunk_start"].as_f64().unwrap()).abs() < 1e-12);
            assert!((act.chunk_end - exp["chunk_end"].as_f64().unwrap()).abs() < 1e-12);
            assert_eq!(act.is_tail, exp["is_tail"].as_bool().unwrap());
            let exp_ts: Vec<f64> = exp["chunk_timestamps"]
                .as_array()
                .unwrap()
                .iter()
                .map(|x| x.as_f64().unwrap())
                .collect();
            assert_eq!(act.chunk_timestamps.len(), exp_ts.len());
            for (at, et) in act.chunk_timestamps.iter().zip(exp_ts) {
                assert!((at - et).abs() < 1e-12);
            }
        }
    }
}
