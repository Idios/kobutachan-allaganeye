//! Unit and integration tests for shared KO / ASSIST detection stage
//! (`crates/allaganeye-cli::commands::indicator_stage`, partial port of `tests/test_pipeline_indicators.py`).

use std::path::Path;

use allaganeye_cli::commands::indicator_stage::{
    attach_indicators_with, calibration_timestamps, compute_eta, detect_indicator_events_with,
    resolve_indicator_layout_with, reuse_indicators, sanitize_highlight_events,
    sanitize_indicator_layout, sanitize_indicator_status, DetectStageOptions, IndicatorRun,
    StageNotice, CALIBRATION_SAMPLES, CLI_DEFAULT_INDICATORS, INDICATORS_FAILED_CODE,
    INDICATOR_STATUS_DETECTED, INDICATOR_STATUS_FAILED, INDICATOR_STATUS_SKIPPED,
};
use allaganeye_core::error::{AllaganEyeError, ErrorKind};
use allaganeye_core::highlights::scoring::DEFAULT_WINDOW_SECONDS;
use allaganeye_core::highlights::selection::highlight_payloads;
use allaganeye_core::video::frames::{GrayFrame, HwaccelSpec};
use allaganeye_core::video::indicators::layout::IndicatorLayout;
use serde_json::{json, Map, Value};

fn sample_layout() -> Value {
    json!({
        "anchor_x": 0.32,
        "anchor_y": 0.57,
        "scale": 1.0,
        "support": 6,
        "confidence": 0.95,
        "source": "anchor",
    })
}

fn sample_events() -> Vec<Value> {
    vec![
        json!({
            "signal_id": "ko_indicator",
            "timestamp": 100.0,
            "end": 101.0,
            "score": 0.91,
            "evidence": {"samples": 3},
            "match_index": 1,
        }),
        json!({
            "signal_id": "assist_indicator",
            "timestamp": 200.0,
            "end": 201.0,
            "score": 0.88,
            "evidence": {"samples": 4},
            "match_index": 1,
        }),
    ]
}

#[test]
fn calibration_timestamps_covers_empty_single_multi_and_short_matches() {
    const { assert!(CLI_DEFAULT_INDICATORS) };
    assert!(calibration_timestamps(&[], 0.0, CALIBRATION_SAMPLES).is_empty());
    assert!(calibration_timestamps(&[], 100.0, 0).is_empty());

    // No usable matches (including zero-length start==end) -> uniform across duration
    let no_m = calibration_timestamps(&[json!({"start_time": 10.0, "end_time": 10.0})], 70.0, 6);
    assert_eq!(no_m, vec![10.0, 20.0, 30.0, 40.0, 50.0, 60.0]);

    // Two matches (len < samples) -> distributed proportionally across total matched time (40 + 20 = 60s)
    // Targets: 5, 15, 25, 35 (in match 1: 15, 25, 35, 45) and 45, 55 (in match 2: 105, 115)
    let two = calibration_timestamps(
        &[
            json!({"start_time": 10.0, "end_time": 50.0}),
            json!({"start_time": 100.0, "end_time": 120.0}),
        ],
        200.0,
        6,
    );
    assert_eq!(two, vec![15.0, 25.0, 35.0, 45.0, 105.0, 115.0]);

    // Short (<1s) match -> inset clamps margin to len/4 = 0.2 so [10.0, 10.8] clamps to [10.2, 10.6]
    let short = calibration_timestamps(&[json!({"start_time": 10.0, "end_time": 10.8})], 20.0, 4);
    assert_eq!(short, vec![10.2, 10.3, 10.5, 10.6]);

    // >= samples matches -> strided midpoints (exact indices 0,1,3,4,6,7)
    let eight: Vec<Value> = (0..8)
        .map(|i| json!({"start_time": (i * 100) as f64, "end_time": (i * 100 + 80) as f64}))
        .collect();
    let strided = calibration_timestamps(&eight, 1000.0, 6);
    assert_eq!(strided, vec![40.0, 140.0, 340.0, 440.0, 640.0, 740.0]);

    // samples == 1 with >= 1 match
    let one_s = calibration_timestamps(&eight, 1000.0, 1);
    assert_eq!(one_s, vec![40.0]);

    // Exact ETA boundaries
    assert_eq!(compute_eta(10.0, 0.0, 120.0), None);
    assert_eq!(compute_eta(10.0, 120.0, 120.0), None);
    assert_eq!(compute_eta(10.0, 150.0, 120.0), None);
    assert_eq!(compute_eta(10.0, 30.0, 120.0), Some(30.0));
}

#[test]
fn resolve_indicator_layout_fails_with_detection_error_on_blank_frames() {
    let mut payload = Map::new();
    payload.insert(
        "matches".into(),
        json!([{"index": 1, "start_time": 0.0, "end_time": 60.0}]),
    );
    let blank = GrayFrame {
        width: 128,
        height: 128,
        data: vec![0u8; 128 * 128],
    };
    let err = resolve_indicator_layout_with(&payload, (1920, 1080), 60.0, |_| {
        Ok(Some(blank.clone()))
    })
    .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Detection);
    assert_eq!(err.exit_code(), 4);
}

#[test]
fn detect_stage_supports_region_cache_recalibrate_gpu_fallback_and_grouping() {
    let mut payload = Map::new();
    payload.insert(
        "matches".into(),
        json!([{"index": 1, "start_time": 10.0, "end_time": 100.0}]),
    );
    payload.insert("indicator_layout".into(), sample_layout());

    // 1. Cached layout reused when recalibrate=false; groups detections & assigns match_index
    let mut opts = DetectStageOptions::new((1920, 1080), 120.0);
    opts.interval = 0.1;
    let mut notices = Vec::new();
    let mut logs = Vec::new();
    let run = detect_indicator_events_with(
        &payload,
        &opts,
        &mut |n| notices.push(n),
        &mut |m| logs.push(m.to_string()),
        || unreachable!("cached layout should not calibrate"),
        |_| unreachable!("gpu=false should not probe hwaccel"),
        |_lay, _crop, hw, on_prog| {
            assert!(hw.is_none());
            on_prog(30.0);
            Ok(vec![
                (5.0, Some("assist".into()), 0.8),
                (5.1, Some("assist".into()), 0.85),
                (20.0, Some("ko".into()), 0.8),
                (20.1, Some("ko".into()), 0.92),
                (25.0, Some("assist".into()), 0.75), // single-frame blip -> dropped
                (25.15, Some("assist".into()), 0.75), // gap 0.15 > 0.1*1.2=0.12 -> NOT merged
            ])
        },
    )
    .unwrap();
    assert!(!run.recalibrated);
    assert!(logs.iter().any(|l| l.contains("reused indicator_layout")));
    assert!(matches!(notices[0], StageNotice::Layout { .. }));
    assert!(notices.iter().any(|n| matches!(n, StageNotice::Progress { processed_s, total_s, .. } if *processed_s == 30.0 && *total_s == 120.0)));
    assert_eq!(run.events.len(), 2);
    assert_eq!(run.events[0]["signal_id"], "assist_indicator");
    assert!(run.events[0]["match_index"].is_null());
    assert_eq!(run.events[1]["signal_id"], "ko_indicator");
    assert_eq!(run.events[1]["match_index"], 1);

    // 2. recalibrate=true + gpu=true -> GPU VideoProcessingError falls back to CPU once
    let mut opts_gpu = DetectStageOptions::new((1920, 1080), 120.0);
    opts_gpu.recalibrate = true;
    opts_gpu.gpu = true;
    opts_gpu.codec = Some("h264".into());
    let mut notices = Vec::new();
    let mut logs = Vec::new();
    let mut attempts: Vec<Option<String>> = Vec::new();
    let run_gpu = detect_indicator_events_with(
        &payload,
        &opts_gpu,
        &mut |n| notices.push(n),
        &mut |m| logs.push(m.to_string()),
        || Ok(IndicatorLayout::new(1.0, 618.0, 614.0)),
        |_| {
            Some(HwaccelSpec {
                vendor: "nvidia".into(),
                args: vec!["-hwaccel".into(), "cuda".into()],
                filter_prefix: String::new(),
            })
        },
        |_lay, _crop, hw, _prog| {
            attempts.push(hw.map(|h| h.vendor.clone()));
            if hw.is_some() {
                return Err(AllaganEyeError::video_processing("cuvid boom"));
            }
            Ok(vec![])
        },
    )
    .unwrap();
    assert!(run_gpu.recalibrated);
    assert_eq!(attempts, vec![Some("nvidia".into()), None]);
    assert!(matches!(notices[0], StageNotice::Calibrating));
    assert!(logs.iter().any(|l| l.contains("GPU decode enabled (vendor=nvidia)")));
    assert!(logs.iter().any(|l| l.contains("falling back to CPU")));

    // 3. GPU unavailable logs notice & runs CPU; non-VideoProcessing error on GPU does NOT retry
    let mut opts_nogpu = DetectStageOptions::new((1920, 1080), 120.0);
    opts_nogpu.gpu = true;
    let mut logs = Vec::new();
    let err = detect_indicator_events_with(
        &payload,
        &opts_nogpu,
        &mut |_| {},
        &mut |m| logs.push(m.to_string()),
        || unreachable!(),
        |_| None,
        |_, _, hw, _| {
            assert!(hw.is_none());
            Err(AllaganEyeError::video_processing("cpu fail"))
        },
    )
    .unwrap_err();
    assert_eq!(err.exit_code(), 3);
    assert!(logs.iter().any(|l| l.contains("GPU decode unavailable")));

    let mut non_vp_attempts = 0usize;
    let err_non_vp = detect_indicator_events_with(
        &payload,
        &opts_nogpu,
        &mut |_| {},
        &mut |_| {},
        || unreachable!(),
        |_| {
            Some(HwaccelSpec {
                vendor: "nvidia".into(),
                args: vec!["-hwaccel".into(), "cuda".into()],
                filter_prefix: String::new(),
            })
        },
        |_, _, _, _| {
            non_vp_attempts += 1;
            Err(AllaganEyeError::detection("non-vp"))
        },
    )
    .unwrap_err();
    assert_eq!(err_non_vp.exit_code(), 4);
    assert_eq!(non_vp_attempts, 1);

    // 4. Manual --region skips auto calibration & validates bar geometry
    let mut opts_reg = DetectStageOptions::new((1920, 1080), 120.0);
    opts_reg.region = Some((626.0, 618.0, 153.0, 13.0));
    let mut logs = Vec::new();
    let run_reg = detect_indicator_events_with(
        &payload,
        &opts_reg,
        &mut |_| {},
        &mut |m| logs.push(m.to_string()),
        || unreachable!(),
        |_| unreachable!(),
        |_, _, _, _| Ok(vec![]),
    )
    .unwrap();
    assert!(!run_reg.recalibrated);
    assert!(logs.iter().any(|l| l.contains("using --region")));

    let mut opts_bad_reg = DetectStageOptions::new((1920, 1080), 120.0);
    opts_bad_reg.region = Some((0.0, 0.0, 5.0, 5.0));
    let err_reg = detect_indicator_events_with(
        &payload,
        &opts_bad_reg,
        &mut |_| {},
        &mut |_| {},
        || unreachable!(),
        |_| unreachable!(),
        |_, _, _, _| unreachable!(),
    )
    .unwrap_err();
    assert_eq!(err_reg.exit_code(), 5);
}

#[test]
fn preserve_sanitizers_match_metadata_schema_contracts() {
    // indicator_status
    assert_eq!(sanitize_indicator_status(Some(&json!("detected"))), Some(INDICATOR_STATUS_DETECTED));
    assert_eq!(sanitize_indicator_status(Some(&json!("skipped"))), Some(INDICATOR_STATUS_SKIPPED));
    assert_eq!(sanitize_indicator_status(Some(&json!("failed"))), Some(INDICATOR_STATUS_FAILED));
    assert_eq!(sanitize_indicator_status(Some(&json!("bogus"))), None);
    assert_eq!(sanitize_indicator_status(None), None);

    // indicator_layout
    let valid_layout = sample_layout();
    assert_eq!(sanitize_indicator_layout(Some(&valid_layout)), Some(valid_layout.clone()));
    let mut float_support = valid_layout.clone();
    float_support["support"] = json!(6.0);
    assert_eq!(sanitize_indicator_layout(Some(&float_support)).unwrap()["support"], json!(6));

    let mut min_support = valid_layout.clone();
    min_support["support"] = json!(1);
    assert_eq!(sanitize_indicator_layout(Some(&min_support)).unwrap()["support"], json!(1));
    let mut huge_support = valid_layout.clone();
    huge_support["support"] = json!(1e20);
    assert!(sanitize_indicator_layout(Some(&huge_support)).is_none());

    for bad in [
        json!({}),
        json!({"anchor_x": 1.5, "anchor_y": 0.5, "scale": 1.0, "support": 6, "confidence": 0.9, "source": "anchor"}),
        json!({"anchor_x": -0.1, "anchor_y": 0.5, "scale": 1.0, "support": 6, "confidence": 0.9, "source": "anchor"}),
        json!({"anchor_x": 0.3, "anchor_y": 0.5, "scale": 0.0, "support": 6, "confidence": 0.9, "source": "anchor"}),
        json!({"anchor_x": 0.3, "anchor_y": 0.5, "scale": 1.0, "support": 0, "confidence": 0.9, "source": "anchor"}),
        json!({"anchor_x": 0.3, "anchor_y": 0.5, "scale": 1.0, "support": 6.5, "confidence": 0.9, "source": "anchor"}),
        json!({"anchor_x": 0.3, "anchor_y": 0.5, "scale": 1.0, "support": true, "confidence": 0.9, "source": "anchor"}),
        json!({"anchor_x": 0.3, "anchor_y": 0.5, "scale": 1.0, "support": 6, "confidence": 0.9, "source": ""}),
        json!({"anchor_x": 0.3, "anchor_y": 0.5, "scale": 1.0, "support": 6, "confidence": 0.9, "source": "anchor", "junk": 1}),
    ] {
        assert!(sanitize_indicator_layout(Some(&bad)).is_none(), "expected reject: {bad}");
    }

    // events[]
    let base = json!({
        "signal_id": "ko_indicator",
        "timestamp": 1,
        "end": 2,
        "score": 0.9,
        "evidence": {},
        "match_index": 1,
    });
    assert!(sanitize_highlight_events(Some(&json!([base]))).is_some());
    let mut null_midx = base.clone();
    null_midx["match_index"] = Value::Null;
    assert!(sanitize_highlight_events(Some(&json!([null_midx]))).is_some());
    let mut float_midx = base.clone();
    float_midx["match_index"] = json!(1.0);
    assert_eq!(sanitize_highlight_events(Some(&json!([float_midx]))).unwrap()[0]["match_index"], json!(1));
    let mut valid_clip = base.clone();
    valid_clip["timestamp"] = json!(0.0);
    valid_clip["end"] = json!(0.0);
    valid_clip["clip_start"] = json!(0.0);
    valid_clip["clip_end"] = json!(0.0);
    assert!(sanitize_highlight_events(Some(&json!([valid_clip]))).is_some());

    // Exact recursion depth boundary (32 allowed, 33 rejected) for both Object and Array
    fn nest_obj(depth: usize) -> Value {
        let mut v = json!(1);
        for _ in 0..depth {
            v = json!({"a": v});
        }
        v
    }
    fn nest_arr(depth: usize) -> Value {
        let mut v = json!(1);
        for _ in 0..depth {
            v = json!([v]);
        }
        v
    }
    // entry is depth 0, evidence is depth 1, so nest_obj(30) puts leaf at depth 32 (ok) and 31 at 33 (reject).
    let mut ok_depth = base.clone();
    ok_depth["evidence"] = json!({"o": nest_obj(29), "a": nest_arr(29)});
    assert!(sanitize_highlight_events(Some(&json!([ok_depth]))).is_some());
    let mut bad_obj_depth = base.clone();
    bad_obj_depth["evidence"] = json!({"o": nest_obj(31)});
    assert!(sanitize_highlight_events(Some(&json!([bad_obj_depth]))).is_none());
    let mut bad_arr_depth = base.clone();
    bad_arr_depth["evidence"] = json!({"a": nest_arr(31)});
    assert!(sanitize_highlight_events(Some(&json!([bad_arr_depth]))).is_none());

    let mut no_midx = base.as_object().unwrap().clone();
    no_midx.remove("match_index");
    let mut min_support = valid_layout.clone();
    min_support["support"] = json!(1);
    assert_eq!(sanitize_indicator_layout(Some(&min_support)).unwrap()["support"], json!(1));
    let mut huge_support = valid_layout.clone();
    huge_support["support"] = json!(1e20);
    assert!(sanitize_indicator_layout(Some(&huge_support)).is_none());
    let mut exact_2p63_support = valid_layout.clone();
    exact_2p63_support["support"] = json!(9_223_372_036_854_775_808.0_f64);
    assert!(sanitize_indicator_layout(Some(&exact_2p63_support)).is_none());

    for bad in [
        Value::Object(no_midx),
        json!({ "signal_id": "", "timestamp": 1, "end": 2, "score": 0.9, "evidence": {}, "match_index": 1 }),
        json!({ "signal_id": "ko", "timestamp": -1, "end": 2, "score": 0.9, "evidence": {}, "match_index": 1 }),
        json!({ "signal_id": "ko", "timestamp": 1, "end": -1, "score": 0.9, "evidence": {}, "match_index": 1 }),
        json!({ "signal_id": "ko", "timestamp": 1, "end": 2, "score": 1.5, "evidence": {}, "match_index": 1 }),
        json!({ "signal_id": "ko", "timestamp": 1, "end": 2, "score": 0.9, "evidence": "x", "match_index": 1 }),
        json!({ "signal_id": "ko", "timestamp": 1, "end": 2, "score": 0.9, "evidence": {}, "match_index": 0 }),
        json!({ "signal_id": "ko", "timestamp": 1, "end": 2, "score": 0.9, "evidence": {}, "match_index": 9_223_372_036_854_775_808.0_f64 }),
        json!({ "signal_id": "ko", "timestamp": 1, "end": 2, "score": 0.9, "evidence": {}, "match_index": 1, "clip_start": null }),
        json!({ "signal_id": "ko", "timestamp": 1, "end": 2, "score": 0.9, "evidence": {}, "match_index": 1, "clip_end": -1 }),
        json!({}),
        json!("not-an-object"),
    ] {
        assert!(sanitize_highlight_events(Some(&json!([bad]))).is_none(), "expected reject: {bad}");
    }
}

#[test]
fn reuse_indicators_and_attach_indicators_cover_all_cache_and_warning_paths() {
    let dir = tempfile::tempdir().unwrap();
    let video = dir.path().join("input.mp4");
    let other = dir.path().join("other.mp4");
    std::fs::write(&video, b"x").unwrap();
    std::fs::write(&other, b"y").unwrap();
    let meta_path = dir.path().join("metadata.json");

    // 1. Missing metadata -> None
    let mut fresh = Map::new();
    assert_eq!(reuse_indicators(&mut fresh, &video, &meta_path), None);

    // 2. Different source -> None
    std::fs::write(
        &meta_path,
        json!({
            "schema_version": "1",
            "source": other.to_string_lossy(),
            "indicator_layout": sample_layout(),
            "events": sample_events(),
        })
        .to_string(),
    )
    .unwrap();
    assert_eq!(reuse_indicators(&mut fresh, &video, &meta_path), None);

    // 3. Same source with previous status="skipped"/"failed" -> promotes to "detected" & preserves valid highlights
    let stored_hl = vec![
        json!({"index": 1, "match_index": 1, "start": 100.0, "end": 101.0, "score": 0.123, "event_positions": [1], "signal_ids": ["ko_indicator"]}),
        json!({"index": 2, "match_index": 1, "start": 200.0, "end": 201.0, "score": 0.456, "event_positions": [2], "signal_ids": ["assist_indicator"]}),
    ];
    for prev_status in [INDICATOR_STATUS_SKIPPED, INDICATOR_STATUS_FAILED] {
        std::fs::write(
            &meta_path,
            json!({
                "schema_version": "1",
                "source": video.to_string_lossy(),
                "indicator_status": prev_status,
                "indicator_layout": sample_layout(),
                "events": sample_events(),
                "highlights": stored_hl,
            })
            .to_string(),
        )
        .unwrap();
        let mut p = Map::new();
        assert_eq!(reuse_indicators(&mut p, &video, &meta_path), Some(2));
        assert_eq!(p["indicator_status"], INDICATOR_STATUS_DETECTED);
        assert_eq!(p["events"], Value::Array(sample_events()));
        assert_eq!(p["highlights"], Value::Array(stored_hl.clone()));
    }

    // 4. Filtered malformed event drops stale highlights & recomputes from clean events
    let mut poisoned_events = vec![json!({"signal_id": ""})];
    poisoned_events.extend(sample_events());
    std::fs::write(
        &meta_path,
        json!({
            "schema_version": "1",
            "source": video.to_string_lossy(),
            "indicator_layout": sample_layout(),
            "events": poisoned_events,
            "highlights": [{"index": 1, "match_index": 1, "start": 100.0, "end": 101.0, "score": 0.123, "event_positions": [2], "signal_ids": ["ko_indicator"]}],
        })
        .to_string(),
    )
    .unwrap();
    let mut p_filt = Map::new();
    assert_eq!(reuse_indicators(&mut p_filt, &video, &meta_path), Some(2));
    assert_eq!(p_filt["events"], Value::Array(sample_events()));
    assert_eq!(
        p_filt["highlights"],
        Value::Array(highlight_payloads(&sample_events(), DEFAULT_WINDOW_SECONDS).unwrap())
    );

    // 5. attach_indicators_with: success writes all 4 fields; error records warnings[] without losing matches
    let mut p_ok = Map::new();
    p_ok.insert("matches".into(), json!([{"index": 1}]));
    let w_none = attach_indicators_with(&mut p_ok, |_| {
        Ok(IndicatorRun {
            layout: sample_layout(),
            events: sample_events(),
            recalibrated: true,
            interval: 0.1,
        })
    });
    assert!(w_none.is_none());
    assert_eq!(p_ok["indicator_status"], INDICATOR_STATUS_DETECTED);
    assert_eq!(p_ok["events"], Value::Array(sample_events()));
    assert_eq!(
        p_ok["highlights"],
        Value::Array(highlight_payloads(&sample_events(), DEFAULT_WINDOW_SECONDS).unwrap())
    );

    let mut p_err = Map::new();
    p_err.insert("matches".into(), json!([{"index": 1}]));
    let warn = attach_indicators_with(&mut p_err, |_| {
        Err(AllaganEyeError::detection("calibration failed"))
    })
    .unwrap();
    assert_eq!(warn["code"], INDICATORS_FAILED_CODE);
    assert_eq!(warn["severity"], "warn");
    assert_eq!(p_err["indicator_status"], INDICATOR_STATUS_FAILED);
    assert_eq!(p_err["matches"].as_array().unwrap().len(), 1);
    assert!(!p_err.contains_key("events"));
    assert_eq!(p_err["warnings"].as_array().unwrap().len(), 1);

    // Existing warnings array is appended to (not replaced)
    let _ = attach_indicators_with(&mut p_err, |_| {
        Err(AllaganEyeError::video_processing("second fail"))
    });
    assert_eq!(p_err["warnings"].as_array().unwrap().len(), 2);

    let _ = Path::new("unused");
}
