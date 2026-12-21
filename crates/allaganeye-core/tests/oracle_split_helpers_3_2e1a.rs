use allaganeye_core::error::ErrorKind;
use allaganeye_core::pipeline::helpers::{
    auto_sample_interval, estimate_output_size_bytes, find_gaps, format_bytes, format_eta,
    format_region_token, parse_ffmpeg_version_line, partition_post_match,
    resolve_gpu_mode_with_available, Gap,
};
use allaganeye_core::video::detector_alg::MatchBoundary;
use serde_json::Value;

fn fixture() -> Value {
    let raw = include_str!("../../../tests/fixtures/oracle/split_helpers_3_2e1a.json");
    serde_json::from_str(raw).expect("valid oracle JSON")
}

fn parse_boundaries(val: &Value) -> Vec<MatchBoundary> {
    serde_json::from_value(val.clone()).expect("boundaries")
}

#[test]
fn oracle_split_helpers_3_2e1a_matches_python() {
    let fx = fixture();

    for case in fx["auto_sample_interval"].as_array().unwrap() {
        let d = case["duration"].as_f64().unwrap();
        let c = case["configured"].as_f64().unwrap();
        let exp = case["expected"].as_f64().unwrap();
        assert_eq!(auto_sample_interval(d, c), exp, "case={case}");
    }

    let fg = &fx["find_gaps"];
    let fg_bounds = parse_boundaries(&fg["boundaries"]);
    let fg_exp: Vec<Gap> = serde_json::from_value(fg["expected"].clone()).unwrap();
    assert_eq!(find_gaps(&fg_bounds, fg["min_gap"].as_f64().unwrap()), fg_exp);

    let pm = &fx["partition_post_match"];
    let (active, post) = partition_post_match(&parse_boundaries(&pm["input"]));
    assert_eq!(active, parse_boundaries(&pm["active"]));
    assert_eq!(post, parse_boundaries(&pm["post_match"]));

    for case in fx["format_eta"].as_array().unwrap() {
        let s = case["seconds"].as_f64().unwrap();
        assert_eq!(format_eta(s), case["expected"].as_str().unwrap(), "case={case}");
    }

    for case in fx["format_bytes"].as_array().unwrap() {
        let n = case["n"].as_u64().unwrap();
        assert_eq!(format_bytes(n), case["expected"].as_str().unwrap(), "case={case}");
    }

    for case in fx["estimate_output_size"].as_array().unwrap() {
        let size = case["size"].as_u64().unwrap();
        let bounds = parse_boundaries(&case["boundaries"]);
        let dur = case["duration"].as_f64().unwrap();
        assert_eq!(
            estimate_output_size_bytes(size, &bounds, dur),
            case["expected"].as_u64().unwrap(),
            "case={case}"
        );
    }

    for case in fx["format_region_token"].as_array().unwrap() {
        let input = match &case["input"] {
            Value::Null => None,
            other => Some(other),
        };
        assert_eq!(
            format_region_token(input),
            case["expected"].as_str().unwrap(),
            "case={case}"
        );
    }

    for case in fx["parse_ffmpeg_version"].as_array().unwrap() {
        let line = case["line"].as_str().unwrap();
        assert_eq!(
            parse_ffmpeg_version_line(line),
            case["expected"].as_str().unwrap(),
            "case={case}"
        );
    }

    for case in fx["resolve_gpu_mode"].as_array().unwrap() {
        let use_gpu = case["use_gpu"].as_bool();
        let vendor = case["vendor"].as_str();
        let codec = case["codec"].as_str();
        let available: Vec<String> = case["available"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        let exp = &case["expected"];
        if exp["ok"].as_bool().unwrap() {
            let got = resolve_gpu_mode_with_available(use_gpu, vendor, codec, available)
                .expect("expected Ok");
            assert_eq!(got.use_gpu, exp["use_gpu"].as_bool().unwrap(), "case={case}");
            assert_eq!(got.vendor.as_deref(), exp["vendor"].as_str(), "case={case}");
            let exp_av: Vec<String> = exp["available"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_string())
                .collect();
            assert_eq!(got.available_vendors, exp_av, "case={case}");
        } else {
            let err = resolve_gpu_mode_with_available(use_gpu, vendor, codec, available)
                .expect_err("expected ConfigValidation");
            assert_eq!(err.kind(), ErrorKind::ConfigValidation, "case={case}");
        }
    }
}
