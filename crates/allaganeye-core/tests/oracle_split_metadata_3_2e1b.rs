use std::path::{Path, PathBuf};

use allaganeye_core::config::SplitConfig;
use allaganeye_core::detection::warnings::{MetadataWarning, Severity};
use allaganeye_core::pipeline::helpers::Gap;
use allaganeye_core::pipeline::metadata::{
    build_brightness_samples, build_metadata_payload, output_file_field_with_cwd,
    sanitize_brightness_samples, sanitize_capture_regions, BrightnessSamples, MetadataBuildInput,
    SystemInfoPayload,
};
use allaganeye_core::video::detector_alg::MatchBoundary;
use serde_json::Value;

fn fixture() -> Value {
    let raw = include_str!("../../../tests/fixtures/oracle/split_metadata_3_2e1b.json");
    serde_json::from_str(raw).expect("valid oracle JSON")
}

#[test]
fn oracle_split_metadata_3_2e1b_matches_python() {
    let fx = fixture();

    for case in fx["build_brightness_samples"].as_array().unwrap() {
        let raw: Vec<(f64, f64)> = case["raw"]
            .as_array()
            .unwrap()
            .iter()
            .map(|pair| {
                let arr = pair.as_array().unwrap();
                (arr[0].as_f64().unwrap(), arr[1].as_f64().unwrap())
            })
            .collect();
        let target = case["target"].as_u64().unwrap() as usize;
        let exp: Option<BrightnessSamples> = serde_json::from_value(case["expected"].clone()).unwrap();
        assert_eq!(build_brightness_samples(&raw, target), exp, "case={case}");
    }

    for case in fx["sanitize_brightness_samples"].as_array().unwrap() {
        let valid = sanitize_brightness_samples(&case["input"]).is_some();
        assert_eq!(valid, case["valid"].as_bool().unwrap(), "case={case}");
    }

    for case in fx["sanitize_capture_regions"].as_array().unwrap() {
        let valid = sanitize_capture_regions(&case["input"]).is_some();
        assert_eq!(valid, case["valid"].as_bool().unwrap(), "case={case}");
    }

    let cwd = Path::new("/oracle_work");
    for case in fx["output_file_field"].as_array().unwrap() {
        let p = case["path"].as_str().unwrap();
        let o = case["output_dir"].as_str().unwrap();
        if cfg!(windows) && p.starts_with('/') {
            continue;
        }
        assert_eq!(
            output_file_field_with_cwd(Path::new(p), Path::new(o), cwd),
            case["expected"].as_str().unwrap(),
            "case={case}"
        );
    }

    if !cfg!(windows) {
        let cfg_full = SplitConfig {
            output_dir: PathBuf::from("/oracle_work/out"),
            sample_interval: 1.5,
            blackout_threshold: 20.0,
            min_match_duration: 120.0,
            min_blackout_duration: 4.0,
            dry_run: false,
            use_gpu: Some(true),
            gpu_vendor: None,
            workers: Some(8),
            no_cache: false,
            vtuber: true,
            masked: false,
            keep_trailing: false,
        };
        let sys_info = SystemInfoPayload {
            gpu_vendors_available: vec!["nvidia".into(), "intel".into()],
            gpu_vendor_used: Some("nvidia".into()),
            vendor_preference: vec!["nvidia".into(), "amd".into(), "intel".into()],
            gpu: vec!["RTX 4090 (24564 MiB)".into()],
        };
        let bs = build_brightness_samples(
            &[(0.0, 10.1234), (10.0, 20.5678), (20.0, 30.0)],
            512,
        )
        .unwrap();
        let warn = [MetadataWarning {
            code: "indicators_failed".into(),
            message_en: None,
            severity: Some(Severity::Warn),
            context: None,
        }];
        let cr = serde_json::json!({
            "coarse": {"x": 0.1, "y": 0.0, "w": 0.76, "h": 0.042, "confidence": 0.9, "source": "band"},
            "segments": [{"time_range": [0.0, 100.0], "region": {"x": 0.1, "y": 0.0, "w": 0.76, "h": 0.042, "confidence": 0.9, "source": "band"}}],
            "fallback_reason": "consensus_miss"
        });
        let bounds_active = vec![
            MatchBoundary { start: 0.0, end: 400.0, match_type: "fl_match".into(), post_match: None },
            MatchBoundary { start: 900.0, end: 1200.5, match_type: "other".into(), post_match: None },
        ];
        let bounds_pm = vec![MatchBoundary {
            start: 1500.0,
            end: 1800.0,
            match_type: "unknown".into(),
            post_match: Some(true),
        }];
        let out_files = vec![
            PathBuf::from("/oracle_work/out/match_001.mp4"),
            PathBuf::from("/oracle_work/out/match_002.mp4"),
        ];
        let gaps = vec![Gap { start: 400.0, end: 900.0, duration: 500.0 }];
        let full_got = Value::Object(
            build_metadata_payload(&MetadataBuildInput {
                video_path: Path::new("/oracle_work/input.mp4"),
                source_duration: 1800.0,
                source_fps: 60.0,
                detected_at: "2026-12-22T00:00:00Z",
                detection_started_at: "2026-12-22T00:00:00Z",
                detection_completed_at: "2026-12-22T00:00:05Z",
                effective_interval: 1.5,
                config: &cfg_full,
                boundaries: &bounds_active,
                post_match_boundaries: &bounds_pm,
                output_files: &out_files,
                gaps: &gaps,
                system_info: &sys_info,
                brightness_samples: Some(&bs),
                masked_fallback_used: true,
                warnings: Some(&warn),
                capture_regions: Some(&cr),
                cwd_override: Some(cwd),
            })
            .expect("full payload"),
        );
        let strip_retired_no_audio = |expected: &Value| {
            let mut v = expected.clone();
            if let Some(dp) = v.get_mut("detection_params").and_then(Value::as_object_mut) {
                dp.remove("no_audio");
            }
            v
        };
        assert!(full_got["detection_params"].get("no_audio").is_none());
        assert_eq!(full_got, strip_retired_no_audio(&fx["metadata_payload_full"]));

        let cfg_null = SplitConfig {
            output_dir: PathBuf::from("/oracle_work/out"),
            min_match_duration: 60.0,
            use_gpu: None,
            workers: None,
            ..SplitConfig::default()
        };
        let null_got = Value::Object(
            build_metadata_payload(&MetadataBuildInput {
                video_path: Path::new("/oracle_work/raw.mp4"),
                source_duration: 600.0,
                source_fps: 30.0,
                detected_at: "2026-12-22T00:00:00Z",
                detection_started_at: "2026-12-22T00:00:00Z",
                detection_completed_at: "2026-12-22T00:00:01Z",
                effective_interval: 1.0,
                config: &cfg_null,
                boundaries: &[MatchBoundary {
                    start: 0.0,
                    end: 600.0,
                    match_type: "unknown".into(),
                    post_match: None,
                }],
                post_match_boundaries: &[],
                output_files: &[PathBuf::from("match_001.mp4")],
                gaps: &[],
                system_info: &sys_info,
                brightness_samples: None,
                masked_fallback_used: false,
                warnings: None,
                capture_regions: None,
                cwd_override: Some(cwd),
            })
            .expect("null payload"),
        );
        assert!(null_got["detection_params"].get("no_audio").is_none());
        assert_eq!(null_got, strip_retired_no_audio(&fx["metadata_payload_null"]));
    }
}
