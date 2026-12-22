use allaganeye_core::pipeline::cache::{
    capture_regions_from_cache_data, masked_fallback_from_cache_data,
};
use allaganeye_core::pipeline::display::{
    format_cache_hit_params_from_value, format_detection_stats_lines, format_gaps_lines,
    format_results_lines, CacheReadError,
};
use allaganeye_core::pipeline::helpers::Gap;
use allaganeye_core::video::detector_alg::{DetectionStats, MatchBoundary};
use serde_json::Value;

fn fixture() -> Value {
    let raw = include_str!("../../../tests/fixtures/oracle/split_cache_display_3_2e2a.json");
    serde_json::from_str(raw).expect("valid oracle JSON")
}

fn str_vec(val: &Value) -> Vec<String> {
    val.as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect()
}

#[test]
fn oracle_split_cache_display_3_2e2a_matches_python() {
    let fx = fixture();

    for case in fx["masked_fallback_from_cache_data"].as_array().unwrap() {
        let data = case["data"].as_object().unwrap();
        assert_eq!(
            masked_fallback_from_cache_data(data),
            case["expected"].as_bool().unwrap(),
            "case={case}"
        );
    }

    for case in fx["capture_regions_from_cache_data"].as_array().unwrap() {
        let data = case["data"].as_object().unwrap();
        let (got, _) = capture_regions_from_cache_data(data);
        let exp = match &case["expected"] {
            Value::Null => None,
            other => Some(other.clone()),
        };
        assert_eq!(got, exp, "case={case}");
    }

    for case in fx["format_results_lines"].as_array().unwrap() {
        let bounds: Vec<MatchBoundary> =
            serde_json::from_value(case["boundaries"].clone()).unwrap();
        let dur = case["duration"].as_f64().unwrap();
        let name = case["name"].as_str().unwrap();
        let cached = case["cached"].as_bool().unwrap();
        assert_eq!(
            format_results_lines(&bounds, dur, name, cached),
            str_vec(&case["lines"]),
            "case={case}"
        );
    }

    let fg = &fx["format_gaps_lines"];
    let gaps: Vec<Gap> = serde_json::from_value(fg["gaps"].clone()).unwrap();
    assert_eq!(format_gaps_lines(&gaps), str_vec(&fg["lines"]));

    for case in fx["format_cache_hit_params"].as_array().unwrap() {
        let raw = case["raw"].as_str().unwrap();
        let got = match serde_json::from_str::<Value>(raw) {
            Ok(v) => format_cache_hit_params_from_value(".detection_cache.json", Ok(&v)),
            Err(_) => format_cache_hit_params_from_value(
                ".detection_cache.json",
                Err(CacheReadError::InvalidJson),
            ),
        };
        assert_eq!(got, str_vec(&case["lines"]), "case={case}");
    }

    for case in fx["format_detection_stats_lines"].as_array().unwrap() {
        let stats: DetectionStats = serde_json::from_value(case["stats"].clone()).unwrap();
        assert_eq!(
            format_detection_stats_lines(&stats),
            str_vec(&case["lines"]),
            "case={case}"
        );
    }
}
