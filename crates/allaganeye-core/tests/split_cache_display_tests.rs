use std::fs;
use std::path::Path;

use allaganeye_core::config::SplitConfig;
use allaganeye_core::pipeline::cache::{
    capture_regions_from_cache_data, json_truthy, load_cache_hit, parse_algo_version, save_cache,
    validate_cache_data, CacheKeyContext, SaveCacheInput, DETECTION_CACHE_VERSION,
    MASKED_ALGO_VERSION, VTUBER_ALGO_VERSION,
};
use allaganeye_core::pipeline::display::{
    format_cache_hit_params_from_value, format_cache_hit_params_lines,
    format_detection_stats_lines, format_environment_header_lines, format_gaps_lines,
    format_results_lines, CacheReadError, EnvHeaderInput,
};
use allaganeye_core::video::detector_alg::{DetectionStats, MatchBoundary};
use allaganeye_core::video::probe::ProbeResult;
use proptest::prelude::*;
use serde_json::{json, Value};
use tempfile::TempDir;

fn probe_fixture() -> ProbeResult {
    ProbeResult {
        duration: 1800.0,
        width: 1920,
        height: 1080,
        fps: 60.0,
        fps_num: 60,
        fps_den: 1,
        codec: "h264".into(),
        audio_codec: Some("aac".into()),
    }
}

fn bounds_fixture() -> Vec<MatchBoundary> {
    vec![
        MatchBoundary {
            start: 0.0,
            end: 600.0,
            match_type: "fl_match".into(),
            post_match: None,
        },
        MatchBoundary {
            start: 610.0,
            end: 1200.0,
            match_type: "unknown".into(),
            post_match: Some(true),
        },
    ]
}

fn valid_band() -> Value {
    json!({
        "coarse": {"x": 0.1, "y": 0.0, "w": 0.76, "h": 0.042, "confidence": 0.9, "source": "band"},
        "segments": [],
        "fallback_reason": null
    })
}

fn save_default(cache_path: &Path, video: &Path, cfg: &SplitConfig, fb: bool, cr: Option<&Value>) {
    save_cache(&SaveCacheInput {
        cache_path,
        video_path: video,
        probe: &probe_fixture(),
        effective_interval: 1.0,
        config: cfg,
        boundaries: &bounds_fixture(),
        masked_fallback_used: fb,
        capture_regions: cr,
    });
}

fn edit_cache(cache_path: &Path, f: impl FnOnce(&mut serde_json::Map<String, Value>)) {
    let mut val: Value = serde_json::from_str(&fs::read_to_string(cache_path).unwrap()).unwrap();
    f(val.as_object_mut().unwrap());
    fs::write(cache_path, serde_json::to_string_pretty(&val).unwrap()).unwrap();
}

#[test]
fn cache_round_trip_versions_and_key_validation() {
    assert_eq!(DETECTION_CACHE_VERSION, 6);
    assert_eq!(MASKED_ALGO_VERSION, 3);
    assert_eq!(VTUBER_ALGO_VERSION, 7);

    let dir = TempDir::new().unwrap();
    let video = dir.path().join("v.mp4");
    fs::write(&video, vec![1u8; 1024]).unwrap();
    let cache = dir.path().join("out").join(".detection_cache.json");
    let cfg = SplitConfig {
        output_dir: dir.path().join("out"),
        ..SplitConfig::default()
    };

    // Missing video path silently skips save.
    let missing_cache = dir.path().join("none.json");
    save_default(&missing_cache, &dir.path().join("absent.mp4"), &cfg, false, None);
    assert!(!missing_cache.exists());

    // Save without capture_regions omits the key; load synthesizes FULL_FRAME.
    save_default(&cache, &video, &cfg, false, None);
    let raw: Value = serde_json::from_str(&fs::read_to_string(&cache).unwrap()).unwrap();
    assert_eq!(raw["cache_version"], 6);
    assert_eq!(raw["params"]["masked_algo"], 3);
    assert_eq!(raw["params"]["vtuber_algo"], 7);
    assert!(raw["params"].get("no_audio").is_none());
    assert!(raw.get("capture_regions").is_none());
    let hit = load_cache_hit(&cache, &video, 1.0, &cfg).expect("hit");
    assert_eq!(hit.boundaries, bounds_fixture());
    assert!(!hit.masked_fallback_used);
    assert!(!hit.capture_regions_malformed);
    assert_eq!(hit.capture_regions.unwrap()["coarse"]["source"], "fallback");

    // Legacy v5 cache carrying retired `no_audio` boolean still hits cleanly.
    for legacy_no_audio in [false, true] {
        edit_cache(&cache, |m| {
            m["params"]
                .as_object_mut()
                .unwrap()
                .insert("no_audio".into(), json!(legacy_no_audio));
        });
        assert!(
            load_cache_hit(&cache, &video, 1.0, &cfg).is_some(),
            "legacy v5 cache with no_audio={legacy_no_audio} should still hit"
        );
    }
    edit_cache(&cache, |m| {
        m["params"].as_object_mut().unwrap().remove("no_audio");
    });

    // Pre-0.5.0 Python v4 cache is rejected.
    edit_cache(&cache, |m| {
        m.insert("cache_version".into(), json!(4));
    });
    assert!(load_cache_hit(&cache, &video, 1.0, &cfg).is_none());

    // Restore valid cache and check every scalar/bool mismatch.
    let cr = valid_band();
    save_default(&cache, &video, &cfg, false, Some(&cr));
    let hit_cr = load_cache_hit(&cache, &video, 1.0, &cfg).expect("hit with cr");
    assert_eq!(hit_cr.capture_regions, Some(cr));
    assert!(load_cache_hit(&cache, &video, 2.0, &cfg).is_none());
    for bad_cfg in [
        SplitConfig { blackout_threshold: 20.0, ..cfg.clone() },
        SplitConfig { min_match_duration: 120.0, ..cfg.clone() },
        SplitConfig { min_blackout_duration: 5.0, ..cfg.clone() },
        SplitConfig { vtuber: true, ..cfg.clone() },
        SplitConfig { masked: true, ..cfg.clone() },
        SplitConfig { keep_trailing: true, ..cfg.clone() },
    ] {
        assert!(load_cache_hit(&cache, &video, 1.0, &bad_cfg).is_none());
    }

    // Legacy cache without vtuber/masked/keep_trailing hits for default config, misses when enabled.
    edit_cache(&cache, |m| {
        let p = m["params"].as_object_mut().unwrap();
        p.remove("vtuber");
        p.remove("masked");
        p.remove("keep_trailing");
        p.remove("masked_algo");
        p.remove("vtuber_algo");
    });
    assert!(load_cache_hit(&cache, &video, 1.0, &cfg).is_some());
    assert!(load_cache_hit(&cache, &video, 1.0, &SplitConfig { vtuber: true, ..cfg.clone() }).is_none());
    assert!(load_cache_hit(&cache, &video, 1.0, &SplitConfig { masked: true, ..cfg.clone() }).is_none());
    assert!(load_cache_hit(&cache, &video, 1.0, &SplitConfig { keep_trailing: true, ..cfg.clone() }).is_none());

    // Source / size / mtime mismatches.
    save_default(&cache, &video, &cfg, false, None);
    edit_cache(&cache, |m| { m.insert("source".into(), json!("/other/v.mp4")); });
    assert!(load_cache_hit(&cache, &video, 1.0, &cfg).is_none());
    save_default(&cache, &video, &cfg, false, None);
    edit_cache(&cache, |m| { m.insert("source_mtime".into(), json!(0.0)); });
    assert!(load_cache_hit(&cache, &video, 1.0, &cfg).is_none());
    save_default(&cache, &video, &cfg, false, None);
    fs::write(&video, vec![1u8; 2048]).unwrap();
    assert!(load_cache_hit(&cache, &video, 1.0, &cfg).is_none());

    // Masked / vtuber algo invalidation (including auto-fallback with masked=false).
    let masked_cfg = SplitConfig { masked: true, ..cfg.clone() };
    save_default(&cache, &video, &masked_cfg, false, None);
    edit_cache(&cache, |m| { m["params"].as_object_mut().unwrap().remove("masked_algo"); });
    assert!(load_cache_hit(&cache, &video, 1.0, &masked_cfg).is_none());

    save_default(&cache, &video, &cfg, true, None);
    edit_cache(&cache, |m| { m["params"].as_object_mut().unwrap().remove("masked_algo"); });
    assert!(load_cache_hit(&cache, &video, 1.0, &cfg).is_none());

    let vt_cfg = SplitConfig { vtuber: true, ..cfg.clone() };
    save_default(&cache, &video, &vt_cfg, false, None);
    assert!(load_cache_hit(&cache, &video, 1.0, &cfg).is_none());
    edit_cache(&cache, |m| { m["params"].as_object_mut().unwrap().insert("vtuber_algo".into(), json!("x")); });
    assert!(load_cache_hit(&cache, &video, 1.0, &vt_cfg).is_none());

    // Present-but-malformed capture_regions sets malformed flag and does NOT synthesize FULL_FRAME.
    save_default(&cache, &video, &cfg, false, None);
    edit_cache(&cache, |m| { m.insert("capture_regions".into(), json!({"bad": true})); });
    let hit_bad = load_cache_hit(&cache, &video, 1.0, &cfg).expect("hit despite bad cr");
    assert_eq!(hit_bad.capture_regions, None);
    assert!(hit_bad.capture_regions_malformed);

    // Invalid boundary entries, missing type default, invalid JSON, non-object JSON, missing cache file.
    save_default(&cache, &video, &cfg, false, None);
    edit_cache(&cache, |m| { m.insert("boundaries".into(), json!([{"start": 0.0, "end": 10.0}])); });
    let hit_notype = load_cache_hit(&cache, &video, 1.0, &cfg).expect("default type");
    assert_eq!(hit_notype.boundaries[0].match_type, "unknown");
    edit_cache(&cache, |m| { m.insert("boundaries".into(), json!([{"start": 0.0, "end": 10.0, "type": 1}])); });
    assert!(load_cache_hit(&cache, &video, 1.0, &cfg).is_none());
    edit_cache(&cache, |m| { m.insert("boundaries".into(), json!([{"start": 0.0, "end": 10.0, "post_match": "yes"}])); });
    assert!(load_cache_hit(&cache, &video, 1.0, &cfg).is_none());
    edit_cache(&cache, |m| { m.insert("boundaries".into(), json!("nope")); });
    assert!(load_cache_hit(&cache, &video, 1.0, &cfg).is_none());
    fs::write(&cache, "[]").unwrap();
    assert!(load_cache_hit(&cache, &video, 1.0, &cfg).is_none());
    fs::write(&cache, "{bad").unwrap();
    assert!(load_cache_hit(&cache, &video, 1.0, &cfg).is_none());
    assert!(load_cache_hit(&dir.path().join("missing.json"), &video, 1.0, &cfg).is_none());
}

#[test]
fn cache_helpers_and_display_edge_cases() {
    assert!(!json_truthy(None));
    assert!(!json_truthy(Some(&json!(null))));
    assert!(!json_truthy(Some(&json!(false))));
    assert!(json_truthy(Some(&json!(true))));
    assert!(!json_truthy(Some(&json!(0))));
    assert!(json_truthy(Some(&json!(1))));
    assert!(!json_truthy(Some(&json!(""))));
    assert!(json_truthy(Some(&json!("a"))));
    assert!(!json_truthy(Some(&json!([]))));
    assert!(json_truthy(Some(&json!([1]))));
    assert!(!json_truthy(Some(&json!({}))));
    assert!(json_truthy(Some(&json!({"a": 1}))));

    assert_eq!(parse_algo_version(None), Some(1));
    assert_eq!(parse_algo_version(Some(&json!(true))), Some(1));
    assert_eq!(parse_algo_version(Some(&json!(false))), Some(0));
    assert_eq!(parse_algo_version(Some(&json!(3))), Some(3));
    assert_eq!(parse_algo_version(Some(&json!(3.9))), Some(3));
    assert_eq!(parse_algo_version(Some(&json!(" 7 "))), Some(7));
    assert_eq!(parse_algo_version(Some(&json!("x"))), None);
    assert_eq!(parse_algo_version(Some(&json!(null))), None);
    assert_eq!(parse_algo_version(Some(&json!([]))), None);

    let (cr_vt, mal_vt) = capture_regions_from_cache_data(json!({"params": {"vtuber": true}}).as_object().unwrap());
    assert!(cr_vt.is_none() && !mal_vt);

    // format_cache_hit_params_lines on missing file, invalid JSON, valid JSON, non-object JSON.
    let dir = TempDir::new().unwrap();
    let missing_lines = format_cache_hit_params_lines(&dir.path().join("nope.json"));
    assert!(missing_lines[1].contains("unreadable"));
    let io_lines = format_cache_hit_params_from_value("c.json", Err(CacheReadError::Io("NotFound".into())));
    assert_eq!(io_lines[1], "  (unavailable: cache file unreadable - NotFound)");
    let non_obj = format_cache_hit_params_from_value("c.json", Ok(&json!([])));
    assert_eq!(non_obj[1], "  (unavailable: cache file has no params section)");
    let bad_json = dir.path().join("bad.json");
    fs::write(&bad_json, "{nope").unwrap();
    assert_eq!(format_cache_hit_params_lines(&bad_json)[1], "  (unavailable: cache file is not valid JSON)");
    let ok_json = dir.path().join("ok.json");
    fs::write(&ok_json, r#"{"params":{"sample_interval":1.0,"vtuber":null,"masked":true,"keep_trailing":false,"masked_algo":null}}"#).unwrap();
    let ok_lines = format_cache_hit_params_lines(&ok_json);
    assert!(ok_lines[1].contains("vtuber=off") && ok_lines[1].contains("masked_algo=?"));

    assert!(format_gaps_lines(&[]).is_empty());

    // Pass 1 zero samples avoids division by zero.
    let zero_st = DetectionStats { mode: Some("CPU".into()), pass1_samples: Some(0), pass1_blackout_frames: Some(0), ..DetectionStats::default() };
    assert!(format_detection_stats_lines(&zero_st)[0].contains("(0.0%)"));

    // Scorebar line triggers when any single scorebar_* field is Some.
    for sb_st in [
        DetectionStats { scorebar_match_boundary: Some(0), ..DetectionStats::default() },
        DetectionStats { scorebar_in_match: Some(0), ..DetectionStats::default() },
        DetectionStats { scorebar_non_fl: Some(0), ..DetectionStats::default() },
        DetectionStats { scorebar_unknown: Some(0), ..DetectionStats::default() },
    ] {
        assert_eq!(format_detection_stats_lines(&sb_st).len(), 1);
    }

    // Filter emits when candidates > 0 with empty drops, and hides zero rows for other/masked/unknown.
    let mut zero_drops = std::collections::BTreeMap::new();
    zero_drops.insert("below_min_match_duration".to_string(), 0);
    zero_drops.insert("other".to_string(), 0);
    let filt_st = DetectionStats {
        filter_candidates: Some(2),
        filter_drops: Some(zero_drops),
        masked_segments_dropped: Some(0),
        masked_l2_zero_gap_merges: Some(0),
        filter_unknown: Some(0),
        ..DetectionStats::default()
    };
    let filt_lines = format_detection_stats_lines(&filt_st);
    assert_eq!(filt_lines, vec!["  Filter: 2 candidates -> 2 matches"]);

    let mut one_other = std::collections::BTreeMap::new();
    one_other.insert("other".to_string(), 1);
    let zero_cand_drop = DetectionStats {
        filter_candidates: Some(0),
        filter_drops: Some(one_other),
        ..DetectionStats::default()
    };
    assert_eq!(
        format_detection_stats_lines(&zero_cand_drop),
        vec!["  Filter: 0 candidates -> -1 matches", "    1 dropped (other)"]
    );

    let mut one_lead = std::collections::BTreeMap::new();
    one_lead.insert("pre_match_leading".to_string(), 1);
    let lead_drop = DetectionStats {
        filter_candidates: Some(7),
        filter_drops: Some(one_lead),
        ..DetectionStats::default()
    };
    assert_eq!(
        format_detection_stats_lines(&lead_drop),
        vec![
            "  Filter: 7 candidates -> 6 matches",
            "    1 dropped (pre_match_leading)"
        ]
    );

    // Environment header: 0, 1, 2 GPUs + warning.
    let h0 = format_environment_header_lines(&EnvHeaderInput {
        version: "0.5.0", ffmpeg_version: "8.1", runtime_label: "Rust", os_label: "Linux",
        cpu_info: "CPU", gpus: &[], gpu_warning: Some("no gpu"), memory_info: "16 GB", disk_info: "100 GB",
    });
    assert!(h0.contains(&"  GPU: (unavailable)".to_string()));
    assert!(h0.contains(&"  ! no gpu".to_string()));
    let one = vec!["RTX 4090".into()];
    let h1 = format_environment_header_lines(&EnvHeaderInput {
        version: "0.5.0", ffmpeg_version: "8.1", runtime_label: "Rust", os_label: "Linux",
        cpu_info: "CPU", gpus: &one, gpu_warning: None, memory_info: "16 GB", disk_info: "100 GB",
    });
    assert!(h1.contains(&"  GPU: RTX 4090".to_string()));
    let two = vec!["RTX 4090".into(), "iGPU".into()];
    let h2 = format_environment_header_lines(&EnvHeaderInput {
        version: "0.5.0", ffmpeg_version: "8.1", runtime_label: "Rust", os_label: "Linux",
        cpu_info: "CPU", gpus: &two, gpu_warning: None, memory_info: "16 GB", disk_info: "100 GB",
    });
    assert!(h2.contains(&"  GPU:".to_string()) && h2.contains(&"    - iGPU".to_string()));
}

proptest! {
    #[test]
    fn prop_format_results_line_count(n in 0usize..20) {
        let bounds: Vec<MatchBoundary> = (0..n)
            .map(|i| MatchBoundary {
                start: (i * 100) as f64,
                end: (i * 100 + 60) as f64,
                match_type: if i % 2 == 0 { "fl_match" } else { "unknown" }.into(),
                post_match: None,
            })
            .collect();
        let lines = format_results_lines(&bounds, 2000.0, "v.mp4", false);
        prop_assert_eq!(lines.len(), n + 2);
    }

    #[test]
    fn prop_validate_cache_rejects_wrong_version(ver in 0u32..50) {
        prop_assume!(ver != DETECTION_CACHE_VERSION);
        let data = json!({
            "cache_version": ver,
            "source": "/v.mp4",
            "source_size": 100,
            "source_mtime": 1.0,
            "params": {
                "sample_interval": 1.0,
                "blackout_threshold": 15.0,
                "min_match_duration": 300.0,
                "min_blackout_duration": 3.0,
            },
            "boundaries": [],
        });
        let ctx = CacheKeyContext {
            expected_version: DETECTION_CACHE_VERSION,
            resolved_source: "/v.mp4",
            source_size: 100,
            source_mtime: 1.0,
            effective_interval: 1.0,
        };
        prop_assert!(validate_cache_data(data.as_object().unwrap(), &ctx, &SplitConfig::default()).is_none());
    }
}
