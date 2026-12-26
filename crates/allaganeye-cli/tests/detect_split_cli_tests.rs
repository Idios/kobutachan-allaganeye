//! Integration and unit tests for `allaganeye detect` & `allaganeye split` CLI wiring
//! (ports `tests/test_detect.py` 31 + `tests/test_split_from_metadata.py` 26 +
//! `tests/test_pipeline_indicators.py` 28 + `tests/test_exceptions.py` 10).

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use allaganeye_cli::commands::detect::{
    run_detect_with_hooks, DetectCliHooks, DetectRunOptions, IndicatorStageHook,
};
use allaganeye_cli::commands::indicator_stage::{
    DetectStageOptions, IndicatorRun, StageNotice, INDICATORS_FAILED_CODE,
    INDICATOR_STATUS_DETECTED, INDICATOR_STATUS_FAILED, INDICATOR_STATUS_SKIPPED,
};
use allaganeye_cli::commands::split::{
    run_split_cli_with_hooks, run_split_from_metadata_cli_with_hooks,
};
use allaganeye_core::config::SplitConfig;
use allaganeye_core::error::{AllaganEyeError, ErrorKind};
use allaganeye_core::highlights::scoring::DEFAULT_WINDOW_SECONDS;
use allaganeye_core::highlights::selection::highlight_payloads;
use allaganeye_core::pipeline::cache::CacheHit;
use allaganeye_core::pipeline::split_matches::{SplitHooks, SplitRunOptions};
use allaganeye_core::video::capture_region::{CaptureRegion, RegionTimeline};
use allaganeye_core::video::detector::{DetectCallbacks, DetectHooks, DetectOptions};
use allaganeye_core::video::detector_alg::{DetectionStats, MatchBoundary};
use allaganeye_core::video::frame_source::FrameSource;
use allaganeye_core::video::probe::ProbeResult;
use allaganeye_core::video::scorebar_eval::{SAMPLE_HEIGHT, SAMPLE_WIDTH};
use assert_cmd::cargo::cargo_bin_cmd;
use predicates::prelude::*;
use serde_json::{json, Map, Value};

fn fake_probe() -> ProbeResult {
    ProbeResult {
        duration: 1800.0,
        width: 1920,
        height: 1080,
        fps: 30.0,
        fps_num: 30,
        fps_den: 1,
        codec: "h264".into(),
        audio_codec: Some("aac".into()),
    }
}

fn sample_boundaries() -> Vec<MatchBoundary> {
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
            match_type: "fl_match".into(),
            post_match: None,
        },
    ]
}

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

fn fake_indicator_stage(
    _source: &Path,
    _payload: &Map<String, Value>,
    _opts: &DetectStageOptions,
    notice: &mut (dyn FnMut(StageNotice) + Send),
    progress: &mut dyn FnMut(&str),
    _stop: &AtomicBool,
) -> allaganeye_core::error::Result<IndicatorRun> {
    notice(StageNotice::Calibrating);
    notice(StageNotice::Progress {
        processed_s: 900.0,
        total_s: 1800.0,
        eta_s: Some(12.0),
    });
    progress("reused indicator_layout from metadata.json");
    Ok(IndicatorRun {
        layout: sample_layout(),
        events: sample_events(),
        recalibrated: false,
        interval: 0.1,
    })
}

#[test]
fn detect_text_json_verbose_cache_post_match_brightness_and_regions() {
    let dir = tempfile::tempdir().unwrap();
    let probe_fn = |_: &Path| Ok(fake_probe());
    let vendors_nv = || vec!["nvidia".to_string(), "amd".to_string()];
    let gpu_lines = || vec!["NVIDIA GeForce RTX 5090".to_string()];
    let env_hdr = |_: &Path| vec!["Allagan Eye v0.5.0".to_string()];
    let detect_cb = |_opts: &DetectOptions,
                     _st: Option<&mut DetectionStats>,
                     cbs: &mut DetectCallbacks<'_>| {
        if let Some(b) = cbs.brightness.as_deref_mut() {
            b(&[(0.0, 80.0), (1.0, 12.0), (2.0, 90.0), (3.0, 88.0)]);
        }
        if let Some(mf) = cbs.masked_fallback.as_deref_mut() {
            mf();
        }
        if let Some(rc) = cbs.region.as_deref_mut() {
            rc(&RegionTimeline {
                coarse: CaptureRegion::full_frame(),
                segments: Vec::new(),
                fallback_reason: None,
            });
        }
        Ok(sample_boundaries())
    };

    // 1. Fresh text+verbose run with relative output_dir & cwd_override -> absolute Metadata line, Region, vtuber/masked tokens, system_info, brightness, timestamps
    let out_rel = dir.path().join("out");
    std::fs::create_dir_all(&out_rel).unwrap();
    let cfg = SplitConfig {
        output_dir: PathBuf::from("out"),
        min_match_duration: 60.0,
        no_cache: true,
        vtuber: true,
        ..SplitConfig::default()
    };
    let mut hooks = DetectCliHooks {
        probe: Some(&probe_fn),
        detect_override: Some(&detect_cb),
        gpu_vendors: Some(&vendors_nv),
        gpu_info_lines: Some(&gpu_lines),
        env_header: Some(&env_hdr),
        ..DetectCliHooks::default()
    };
    let opts = DetectRunOptions {
        verbose: true,
        quiet: false,
        progress_format: "text".into(),
        indicators: false,
        cwd_override: Some(dir.path().to_path_buf()),
        live_samples: None,
    };
    // Run with absolute output_dir for disk write while checking cwd_override abspath display
    let mut cfg_abs = cfg.clone();
    cfg_abs.output_dir = out_rel.clone();
    let mut out = Vec::new();
    let mut err = Vec::new();
    let res = run_detect_with_hooks(Path::new("input.mp4"), &cfg_abs, &opts, &mut hooks, &mut out, &mut err, None).unwrap();
    assert!(!res.cached);
    let out_s = String::from_utf8(out).unwrap();
    assert!(out_s.contains("Probing: input.mp4"));
    assert!(out_s.contains("vtuber=on"));
    assert!(out_s.contains("masked=off"));
    assert!(out_s.contains("Region: full_frame"));
    assert!(out_s.contains("Metadata:"));
    assert!(res.metadata_path.is_absolute());

    let meta: Value = serde_json::from_str(&std::fs::read_to_string(out_rel.join("metadata.json")).unwrap()).unwrap();
    assert!(meta.get("note").is_none());
    assert!(Path::new(meta["source"].as_str().unwrap()).is_absolute());
    assert_eq!(meta["matches"][0]["output_file"], "match_001.mp4");
    assert_eq!(meta["detection_started_at"], meta["detected_at"]);
    assert!(meta["detection_completed_at"].as_str().unwrap().ends_with('Z'));
    assert_eq!(meta["detection_params"]["masked_fallback_used"], true);
    assert_eq!(meta["system_info"]["gpu_vendor_used"], "nvidia");
    assert_eq!(meta["system_info"]["gpu_vendors_available"], json!(["nvidia", "amd"]));
    assert_eq!(meta["brightness_samples"]["values"], json!([80.0, 12.0, 90.0, 88.0]));
    assert_eq!(meta["capture_regions"]["coarse"]["source"], "fallback");
    assert_eq!(meta["indicator_status"], INDICATOR_STATUS_SKIPPED);
    assert!(meta.get("events").is_none());

    // 2. Empty boundaries -> DetectionError with audio_hits=disabled & stats.* context (test_exceptions.py parity)
    let empty_cb = |_opts: &DetectOptions,
                    st: Option<&mut DetectionStats>,
                    _cbs: &mut DetectCallbacks<'_>| {
        if let Some(s) = st {
            s.pass1_blackout_frames = Some(4);
        }
        Ok(Vec::new())
    };
    let mut hooks_empty = DetectCliHooks {
        probe: Some(&probe_fn),
        detect_override: Some(&empty_cb),
        gpu_vendors: Some(&vendors_nv),
        ..DetectCliHooks::default()
    };
    let err_det = run_detect_with_hooks(
        Path::new("input.mp4"),
        &cfg_abs,
        &opts,
        &mut hooks_empty,
        &mut Vec::new(),
        &mut Vec::new(),
        None,
    )
    .unwrap_err();
    assert_eq!(err_det.kind(), ErrorKind::Detection);
    assert_eq!(err_det.exit_code(), 4);
    assert!(err_det.verbose_detail().contains("audio_hits: disabled"));
    assert!(err_det.verbose_detail().contains("stats.pass1_blackout_frames: 4"));

    // 3. post_match trailing boundary -> non-destructive flag, NO output_file, active still has match_001.mp4
    let pm_cb = |_opts: &DetectOptions,
                 _st: Option<&mut DetectionStats>,
                 _cbs: &mut DetectCallbacks<'_>| {
        Ok(vec![
            MatchBoundary { start: 0.0, end: 600.0, match_type: "fl_match".into(), post_match: None },
            MatchBoundary { start: 600.0, end: 700.0, match_type: "unknown".into(), post_match: Some(true) },
        ])
    };
    let pm_dir = dir.path().join("pm_out");
    let cfg_pm = SplitConfig {
        output_dir: pm_dir.clone(),
        min_match_duration: 60.0,
        use_gpu: Some(false),
        no_cache: true,
        ..SplitConfig::default()
    };
    let mut hooks_pm = DetectCliHooks {
        probe: Some(&probe_fn),
        detect_override: Some(&pm_cb),
        gpu_vendors: Some(&vendors_nv),
        gpu_info_lines: Some(&gpu_lines),
        ..DetectCliHooks::default()
    };
    run_detect_with_hooks(
        Path::new("input.mp4"),
        &cfg_pm,
        &DetectRunOptions { quiet: true, ..DetectRunOptions::default() },
        &mut hooks_pm,
        &mut Vec::new(),
        &mut Vec::new(),
        None,
    )
    .unwrap();
    let pm_meta: Value = serde_json::from_str(&std::fs::read_to_string(pm_dir.join("metadata.json")).unwrap()).unwrap();
    assert_eq!(pm_meta["matches"][0]["output_file"], "match_001.mp4");
    assert!(pm_meta["matches"][0].get("post_match").is_none());
    assert_eq!(pm_meta["matches"][1]["post_match"], true);
    assert!(pm_meta["matches"][1].get("output_file").is_none());
    assert!(pm_meta["system_info"]["gpu_vendor_used"].is_null());
    assert_eq!(pm_meta["system_info"]["gpu_vendors_available"], json!(["nvidia", "amd"]));
    assert!(pm_meta.get("brightness_samples").is_none());

    // 4. Cache hit in verbose mode omits Region: line, records vendor_used=null, carries capture_regions
    let band_region = json!({
        "coarse": {"x": 0.1, "y": 0.0, "w": 0.76, "h": 0.042, "confidence": 0.9, "source": "band"},
        "segments": [],
        "fallback_reason": null,
    });
    let hit_val = CacheHit {
        boundaries: sample_boundaries(),
        masked_fallback_used: false,
        capture_regions: Some(band_region.clone()),
        capture_regions_malformed: false,
        raw_params: None,
        raw_capture_regions: None,
    };
    let cache_fn = |_: &Path| Some(hit_val.clone());
    let vendors_intel = || vec!["intel".to_string()];
    let ch_dir = dir.path().join("cache_hit_out");
    let cfg_ch = SplitConfig { output_dir: ch_dir.clone(), min_match_duration: 60.0, ..SplitConfig::default() };
    let mut hooks_ch = DetectCliHooks {
        probe: Some(&probe_fn),
        cache_hit_override: Some(&cache_fn),
        gpu_vendors: Some(&vendors_intel),
        gpu_info_lines: Some(&gpu_lines),
        ..DetectCliHooks::default()
    };
    let mut out_ch = Vec::new();
    let res_ch = run_detect_with_hooks(
        Path::new("input.mp4"),
        &cfg_ch,
        &DetectRunOptions { verbose: true, ..DetectRunOptions::default() },
        &mut hooks_ch,
        &mut out_ch,
        &mut Vec::new(),
        None,
    )
    .unwrap();
    assert!(res_ch.cached);
    let out_ch_s = String::from_utf8(out_ch).unwrap();
    assert!(!out_ch_s.contains("Region:"));
    let ch_meta: Value = serde_json::from_str(&std::fs::read_to_string(ch_dir.join("metadata.json")).unwrap()).unwrap();
    assert!(ch_meta["system_info"]["gpu_vendor_used"].is_null());
    assert_eq!(ch_meta["system_info"]["gpu_vendors_available"], json!(["intel"]));
    assert_eq!(ch_meta["capture_regions"], band_region);

    let _ = CaptureRegion::full_frame();
}

#[test]
fn detect_and_split_indicator_pipeline_integration_and_from_metadata_preserve() {
    let dir = tempfile::tempdir().unwrap();
    let video = dir.path().join("input.mp4");
    std::fs::write(&video, vec![b'x'; 3000]).unwrap();

    let probe_fn = |_: &Path| Ok(fake_probe());
    let detect_ok = |_opts: &DetectOptions,
                     _st: Option<&mut DetectionStats>,
                     _cbs: &mut DetectCallbacks<'_>| Ok(sample_boundaries());
    let vendors_nv = || vec!["nvidia".to_string()];
    let gpu_lines = || vec![];
    let stage_ok: &IndicatorStageHook<'_> =
        &|s, p, o, n, pr, st| fake_indicator_stage(s, p, o, n, pr, st.unwrap_or(&AtomicBool::new(false)));

    // 1. detect --progress-format json --indicators: single atomic write, writing_metadata AFTER indicators, detection_completed_at updated after scan
    let stamps = ["2026-11-18T00:00:00Z", "2026-11-18T00:00:01Z", "2026-11-18T00:05:00Z"];
    let stamp_idx = Cell::new(0usize);
    let iso_fn = || {
        let i = stamp_idx.get();
        stamp_idx.set(i + 1);
        stamps[i.min(stamps.len() - 1)].to_string()
    };
    let mut write_count = 0usize;
    let mut write_spy = |p: &Path, v: &Value| {
        write_count += 1;
        allaganeye_core::detection::metadata_writer::write_metadata_atomic(p, v)
    };
    let det_dir = dir.path().join("det_ind");
    let cfg_det = SplitConfig {
        output_dir: det_dir.clone(),
        min_match_duration: 60.0,
        use_gpu: Some(true),
        ..SplitConfig::default()
    };
    let mut out_j = Vec::new();
    {
        let mut hooks = DetectCliHooks {
            probe: Some(&probe_fn),
            detect_override: Some(&detect_ok),
            gpu_vendors: Some(&vendors_nv),
            gpu_info_lines: Some(&gpu_lines),
            iso_now: Some(&iso_fn),
            indicator_stage_override: Some(stage_ok),
            write_metadata: Some(&mut write_spy),
            ..DetectCliHooks::default()
        };
        let opts = DetectRunOptions {
            quiet: false,
            progress_format: "json".into(),
            indicators: true,
            ..DetectRunOptions::default()
        };
        run_detect_with_hooks(&video, &cfg_det, &opts, &mut hooks, &mut out_j, &mut Vec::new(), None).unwrap();
    }
    assert_eq!(write_count, 1, "metadata.json must be written exactly once");
    let json_lines: Vec<Value> = String::from_utf8(out_j)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).expect("every stdout line must be valid JSON in json mode"))
        .collect();
    let phases: Vec<&str> = json_lines.iter().map(|v| v["phase"].as_str().unwrap()).collect();
    assert_eq!(phases.first(), Some(&"start"));
    assert_eq!(phases.last(), Some(&"done"));
    let last_ind = phases.iter().rposition(|&p| p == "indicators").unwrap();
    let write_pos = phases.iter().position(|&p| p == "writing_metadata").unwrap();
    assert!(write_pos > last_ind, "writing_metadata must follow indicators");

    let det_meta: Value = serde_json::from_str(&std::fs::read_to_string(det_dir.join("metadata.json")).unwrap()).unwrap();
    assert_eq!(det_meta["detection_started_at"], stamps[0]);
    assert_eq!(det_meta["detection_completed_at"], stamps[2]);
    assert_eq!(det_meta["indicator_status"], INDICATOR_STATUS_DETECTED);
    assert_eq!(det_meta["events"], Value::Array(sample_events()));
    assert_eq!(
        det_meta["highlights"],
        Value::Array(highlight_payloads(&sample_events(), DEFAULT_WINDOW_SECONDS).unwrap())
    );

    // 2. Second detect run on same video hits cache AND reuses indicators without re-scanning
    let stage_explode: &IndicatorStageHook<'_> = &|_, _, _, _, _, _| panic!("must reuse on cache hit");
    let mut hooks_reuse = DetectCliHooks {
        probe: Some(&probe_fn),
        gpu_vendors: Some(&vendors_nv),
        gpu_info_lines: Some(&gpu_lines),
        indicator_stage_override: Some(stage_explode),
        ..DetectCliHooks::default()
    };
    let mut out_reuse = Vec::new();
    let res_reuse = run_detect_with_hooks(
        &video,
        &cfg_det,
        &DetectRunOptions { progress_format: "json".into(), indicators: true, ..DetectRunOptions::default() },
        &mut hooks_reuse,
        &mut out_reuse,
        &mut Vec::new(),
        None,
    )
    .unwrap();
    assert!(res_reuse.cached);
    assert!(String::from_utf8(out_reuse).unwrap().contains("\"reused\":2"));

    // 3. Indicator failure in detect keeps boundaries and appends indicators_failed warning
    let fail_dir = dir.path().join("det_fail");
    let cfg_fail = SplitConfig { output_dir: fail_dir.clone(), min_match_duration: 60.0, no_cache: true, ..SplitConfig::default() };
    let stage_fail: &IndicatorStageHook<'_> =
        &|_, _, _, _, _, _| Err(AllaganEyeError::detection("calibration failed"));
    let mut hooks_fail = DetectCliHooks {
        probe: Some(&probe_fn),
        detect_override: Some(&detect_ok),
        gpu_vendors: Some(&vendors_nv),
        gpu_info_lines: Some(&gpu_lines),
        indicator_stage_override: Some(stage_fail),
        ..DetectCliHooks::default()
    };
    run_detect_with_hooks(
        &video,
        &cfg_fail,
        &DetectRunOptions { quiet: true, indicators: true, ..DetectRunOptions::default() },
        &mut hooks_fail,
        &mut Vec::new(),
        &mut Vec::new(),
        None,
    )
    .unwrap();
    let fail_meta: Value = serde_json::from_str(&std::fs::read_to_string(fail_dir.join("metadata.json")).unwrap()).unwrap();
    assert_eq!(fail_meta["matches"].as_array().unwrap().len(), 2);
    assert_eq!(fail_meta["indicator_status"], INDICATOR_STATUS_FAILED);
    assert_eq!(fail_meta["warnings"][0]["code"], INDICATORS_FAILED_CODE);

    // 4. split <video> with indicators=true writes events/highlights/layout + reuses on cache hit
    let split_dir = dir.path().join("split_out");
    let cfg_split = SplitConfig { output_dir: split_dir.clone(), min_match_duration: 60.0, ..SplitConfig::default() };
    let split_vid = |_: &Path, bs: &[MatchBoundary], out_d: &Path, _: Option<&mut dyn FnMut(usize, usize)>| {
        Ok((1..=bs.len()).map(|i| out_d.join(format!("match_{i:03}.mp4"))).collect())
    };
    let disk_ok = |_: &Path| Some(100_000_000_000u64);
    let s_hooks = SplitHooks {
        probe: Some(&probe_fn),
        detect_override: Some(&detect_ok),
        split_video: Some(&split_vid),
        gpu_vendors: Some(&vendors_nv),
        gpu_info_lines: Some(&gpu_lines),
        disk_free: Some(&disk_ok),
        ..SplitHooks::default()
    };
    run_split_cli_with_hooks(
        &video,
        &cfg_split,
        &SplitRunOptions { quiet: true, indicators: true, ..SplitRunOptions::default() },
        s_hooks,
        Some(stage_ok),
        &mut Vec::new(),
        &mut Vec::new(),
        None,
    )
    .unwrap();
    let split_meta: Value = serde_json::from_str(&std::fs::read_to_string(split_dir.join("metadata.json")).unwrap()).unwrap();
    assert_eq!(split_meta["events"], Value::Array(sample_events()));
    assert_eq!(split_meta["indicator_status"], INDICATOR_STATUS_DETECTED);

    // 5. split --from-metadata preserves valid layout/events/highlights and drops malformed fields
    let fm_in = dir.path().join("fm_in.json");
    let mut poisoned = vec![json!({"signal_id": ""})];
    poisoned.extend(sample_events());
    std::fs::write(
        &fm_in,
        json!({
            "schema_version": "1",
            "source": video.to_string_lossy(),
            "source_duration": 1800.0,
            "source_fps": 30.0,
            "detected_at": "2026-11-18T00:00:00Z",
            "detection_started_at": "2026-11-18T00:00:00Z",
            "detection_completed_at": "2026-11-18T00:04:27Z",
            "matches": [{"index": 1, "start_time": 0.0, "end_time": 600.0, "duration": 600.0, "type": "fl_match", "output_file": "match_001.mp4"}],
            "gaps": [],
            "warnings": [],
            "indicator_layout": sample_layout(),
            "indicator_status": "bogus",
            "events": poisoned,
            "highlights": [{"index": 1, "match_index": 1, "start": 100.0, "end": 101.0, "score": 0.123, "event_positions": [2], "signal_ids": ["ko_indicator"]}],
        })
        .to_string(),
    )
    .unwrap();
    let fm_out_dir = dir.path().join("fm_out");
    let cfg_fm = SplitConfig { output_dir: fm_out_dir.clone(), min_match_duration: 60.0, ..SplitConfig::default() };
    let mut fm_hooks = SplitHooks {
        probe: Some(&probe_fn),
        split_video: Some(&split_vid),
        gpu_vendors: Some(&vendors_nv),
        gpu_info_lines: Some(&gpu_lines),
        disk_free: Some(&disk_ok),
        ..SplitHooks::default()
    };
    run_split_from_metadata_cli_with_hooks(
        &fm_in,
        &cfg_fm,
        &SplitRunOptions { quiet: true, ..SplitRunOptions::default() },
        &mut fm_hooks,
        &mut Vec::new(),
        &mut Vec::new(),
    )
    .unwrap();
    let fm_written: Value = serde_json::from_str(&std::fs::read_to_string(fm_out_dir.join("metadata.json")).unwrap()).unwrap();
    assert_eq!(fm_written["detection_started_at"], "2026-11-18T00:00:00Z");
    assert_eq!(fm_written["detection_completed_at"], "2026-11-18T00:04:27Z");
    assert_eq!(fm_written["indicator_layout"], sample_layout());
    assert!(fm_written.get("indicator_status").is_none(), "unknown bogus status dropped");
    assert_eq!(fm_written["events"], Value::Array(sample_events()));
    assert_eq!(
        fm_written["highlights"],
        Value::Array(highlight_payloads(&sample_events(), DEFAULT_WINDOW_SECONDS).unwrap())
    );

    // Valid non-scorable events[] producing empty highlights[] must omit highlights[] matching Python split_matches.py:742.
    let mut non_scorable_src = Map::new();
    non_scorable_src.insert(
        "events".into(),
        json!([{
            "signal_id": "unknown_custom",
            "timestamp": 10.0,
            "end": 11.0,
            "score": 0.9,
            "evidence": {},
            "match_index": 1,
        }]),
    );
    let mut non_scorable_target = Map::new();
    let mut sink_ns = allaganeye_core::pipeline::split_matches::BufferedSplitOutput::default();
    allaganeye_cli::commands::split::preserve_indicators_from_metadata(
        &non_scorable_src,
        &mut non_scorable_target,
        &mut sink_ns,
    );
    assert_eq!(non_scorable_target["events"].as_array().map(Vec::len), Some(1));
    assert!(non_scorable_target.get("highlights").is_none());
}

#[test]
fn cli_detect_and_split_flags_and_validation_wiring() {
    let dir = tempfile::tempdir().unwrap();
    let meta = dir.path().join("metadata.json");
    std::fs::write(&meta, "{}").unwrap();
    let missing = dir.path().join("missing.mp4");

    // --from-metadata + --indicators -> exit 5
    cargo_bin_cmd!("allaganeye")
        .args(["split", "--from-metadata", meta.to_str().unwrap(), "--indicators"])
        .assert()
        .code(5)
        .stderr(predicate::str::contains("--indicators is not compatible with --from-metadata"));

    // Both --indicators and --no-indicators accepted on detect (file not found -> exit 2)
    for flag in ["--indicators", "--no-indicators"] {
        cargo_bin_cmd!("allaganeye")
            .args(["detect", missing.to_str().unwrap(), flag])
            .assert()
            .code(2)
            .stderr(predicate::str::contains("File not found"));
    }

    // Negative --sample-interval reaches SplitConfig::validate -> exit 5 (via allow_hyphen_values)
    let vid = dir.path().join("v.mp4");
    std::fs::write(&vid, b"").unwrap();
    cargo_bin_cmd!("allaganeye")
        .args(["detect", vid.to_str().unwrap(), "--sample-interval", "-1"])
        .assert()
        .code(5);
}

#[test]
fn detect_and_split_visibility_matrix_and_stage_options_contracts() {
    let dir = tempfile::tempdir().unwrap();
    let video = dir.path().join("input.mp4");
    std::fs::write(&video, vec![b'x'; 3000]).unwrap();

    let probe_h264 = |_: &Path| Ok(fake_probe());
    let probe_long_no_codec = |_: &Path| {
        let mut p = fake_probe();
        p.duration = 7200.0;
        p.codec = String::new();
        Ok(p)
    };
    let vendors_nv = || vec!["nvidia".to_string()];
    let gpu_lines = || vec!["NVIDIA RTX".to_string()];
    let env_hdr = |_: &Path| vec!["Allagan Eye EnvHeader".to_string()];
    let boundaries_with_gap = |_opts: &DetectOptions,
                               st: Option<&mut DetectionStats>,
                               cbs: &mut DetectCallbacks<'_>| {
        if let Some(s) = st {
            s.pass1_blackout_frames = Some(2);
        }
        if let Some(rc) = cbs.region.as_deref_mut() {
            rc(&RegionTimeline {
                coarse: CaptureRegion::full_frame(),
                segments: Vec::new(),
                fallback_reason: None,
            });
        }
        Ok(vec![
            MatchBoundary { start: 0.0, end: 600.0, match_type: "fl_match".into(), post_match: None },
            MatchBoundary { start: 1000.0, end: 1600.0, match_type: "fl_match".into(), post_match: None },
        ])
    };
    let boundaries_no_gap = |_opts: &DetectOptions,
                             _st: Option<&mut DetectionStats>,
                             _cbs: &mut DetectCallbacks<'_>| {
        Ok(vec![MatchBoundary { start: 0.0, end: 600.0, match_type: "fl_match".into(), post_match: None }])
    };

    // A. Verbose + text + indicators + long video (auto-adjusted interval + gap + GPU vendor + indicator notices/diag + stage_opts assertions)
    let out_v = dir.path().join("det_v");
    let cfg_v = SplitConfig {
        output_dir: out_v.clone(),
        min_match_duration: 60.0,
        use_gpu: Some(true),
        no_cache: true,
        ..SplitConfig::default()
    };
    let check_stage_gpu_h264: &IndicatorStageHook<'_> = &|s, p, o, n, pr, st| {
        assert_eq!(o.codec.as_deref(), Some("h264"));
        assert!(o.gpu, "stage_opts.gpu must be true when config.use_gpu == Some(true)");
        fake_indicator_stage(s, p, o, n, pr, st.unwrap_or(&AtomicBool::new(false)))
    };
    let mut hooks_v = DetectCliHooks {
        probe: Some(&probe_h264),
        detect_override: Some(&boundaries_with_gap),
        gpu_vendors: Some(&vendors_nv),
        gpu_info_lines: Some(&gpu_lines),
        env_header: Some(&env_hdr),
        indicator_stage_override: Some(check_stage_gpu_h264),
        ..DetectCliHooks::default()
    };
    let mut buf_v = Vec::new();
    run_detect_with_hooks(
        &video,
        &cfg_v,
        &DetectRunOptions { verbose: true, quiet: false, progress_format: "text".into(), indicators: true, cwd_override: None, live_samples: None },
        &mut hooks_v,
        &mut buf_v,
        &mut Vec::new(),
        None,
    )
    .unwrap();
    let s_v = String::from_utf8(buf_v).unwrap();
    assert!(s_v.contains("Allagan Eye EnvHeader"));
    assert!(s_v.contains("Duration: 1800.0s"));
    assert!(s_v.contains("GPU vendor: nvidia"));
    assert!(!s_v.contains("Auto-adjusted sample interval"), "1800s keeps default 1.0s interval");
    assert!(s_v.contains("Detecting match boundaries"));
    assert!(s_v.contains("Region: full_frame"));
    assert!(s_v.contains("Gap: 10:00 - 16:40"));
    assert!(s_v.contains("resolving indicator layout ..."));
    assert!(s_v.contains("KO / ASSIST: 900s / 1800s [ETA 00:12]"));
    assert!(s_v.contains("reused indicator_layout from metadata.json"));

    // B. Long video (7200s -> auto-adjusted interval), empty codec, use_gpu: None -> codec=None, gpu=false, no gaps
    let out_l = dir.path().join("det_l");
    let cfg_l = SplitConfig { output_dir: out_l, min_match_duration: 60.0, use_gpu: None, no_cache: true, ..SplitConfig::default() };
    let check_stage_no_codec_cpu: &IndicatorStageHook<'_> = &|s, p, o, n, pr, st| {
        assert_eq!(o.codec, None, "empty probe.codec must yield stage_opts.codec == None");
        assert!(!o.gpu, "stage_opts.gpu must be false when config.use_gpu is None");
        fake_indicator_stage(s, p, o, n, pr, st.unwrap_or(&AtomicBool::new(false)))
    };
    let mut hooks_l = DetectCliHooks {
        probe: Some(&probe_long_no_codec),
        detect_override: Some(&boundaries_no_gap),
        gpu_vendors: Some(&vendors_nv),
        gpu_info_lines: Some(&gpu_lines),
        env_header: Some(&env_hdr),
        indicator_stage_override: Some(check_stage_no_codec_cpu),
        ..DetectCliHooks::default()
    };
    let mut buf_l = Vec::new();
    run_detect_with_hooks(
        &video,
        &cfg_l,
        &DetectRunOptions { verbose: true, quiet: false, progress_format: "text".into(), indicators: true, cwd_override: None, live_samples: None },
        &mut hooks_l,
        &mut buf_l,
        &mut Vec::new(),
        None,
    )
    .unwrap();
    let s_l = String::from_utf8(buf_l).unwrap();
    assert!(s_l.contains("Auto-adjusted sample interval: 1.0s -> 2.0s"));
    assert!(!s_l.contains("Gap:"), "no gaps must suppress gap output");

    // C. Non-verbose text mode suppresses verbose-only lines (env header, Duration, Detecting, Region, Gap, indicator verbose lines)
    let out_nv = dir.path().join("det_nv");
    let cfg_nv = SplitConfig { output_dir: out_nv.clone(), min_match_duration: 60.0, use_gpu: Some(true), ..SplitConfig::default() };
    let mut hooks_nv = DetectCliHooks {
        probe: Some(&probe_h264),
        detect_override: Some(&boundaries_with_gap),
        gpu_vendors: Some(&vendors_nv),
        gpu_info_lines: Some(&gpu_lines),
        env_header: Some(&env_hdr),
        indicator_stage_override: Some(check_stage_gpu_h264),
        ..DetectCliHooks::default()
    };
    let mut buf_nv = Vec::new();
    run_detect_with_hooks(
        &video,
        &cfg_nv,
        &DetectRunOptions { verbose: false, quiet: false, progress_format: "text".into(), indicators: true, cwd_override: None, live_samples: None },
        &mut hooks_nv,
        &mut buf_nv,
        &mut Vec::new(),
        None,
    )
    .unwrap();
    let s_nv = String::from_utf8(buf_nv).unwrap();
    assert!(s_nv.contains("Probing:"));
    assert!(s_nv.contains("Detecting KO / ASSIST indicators ..."));
    assert!(!s_nv.contains("Allagan Eye EnvHeader"));
    assert!(!s_nv.contains("Duration:"));
    assert!(!s_nv.contains("Detecting match boundaries"));
    assert!(!s_nv.contains("Region:"));
    assert!(!s_nv.contains("Gap:"));
    assert!(!s_nv.contains("resolving indicator layout"));
    assert!(!s_nv.contains("KO / ASSIST: 900s"));
    assert!(!s_nv.contains("reused indicator_layout"));

    // Cache hit on out_nv: non-verbose omits "Cache hit:", verbose includes "Cache hit:", verbose+quiet is empty
    for (verbose, quiet, expect_cache_params, expect_empty) in [
        (false, false, false, false),
        (true, false, true, false),
        (true, true, false, true),
    ] {
        let mut h = DetectCliHooks {
            probe: Some(&probe_h264),
            gpu_vendors: Some(&vendors_nv),
            gpu_info_lines: Some(&gpu_lines),
            env_header: Some(&env_hdr),
            ..DetectCliHooks::default()
        };
        let mut b = Vec::new();
        let r = run_detect_with_hooks(
            &video,
            &cfg_nv,
            &DetectRunOptions { verbose, quiet, progress_format: "text".into(), indicators: false, cwd_override: None, live_samples: None },
            &mut h,
            &mut b,
            &mut Vec::new(),
            None,
        )
        .unwrap();
        assert!(r.cached);
        let txt = String::from_utf8(b).unwrap();
        assert_eq!(txt.is_empty(), expect_empty);
        assert_eq!(txt.contains("Cache hit: detection params"), expect_cache_params);
    }

    // D. Verbose + quiet text mode -> completely empty stdout (no env header, no Probing, no Duration, no Gap, no indicators)
    let mut hooks_vq = DetectCliHooks {
        probe: Some(&probe_h264),
        detect_override: Some(&boundaries_with_gap),
        gpu_vendors: Some(&vendors_nv),
        gpu_info_lines: Some(&gpu_lines),
        env_header: Some(&env_hdr),
        indicator_stage_override: Some(check_stage_gpu_h264),
        ..DetectCliHooks::default()
    };
    let mut buf_vq = Vec::new();
    run_detect_with_hooks(
        &video,
        &cfg_v,
        &DetectRunOptions { verbose: true, quiet: true, progress_format: "text".into(), indicators: true, cwd_override: None, live_samples: None },
        &mut hooks_vq,
        &mut buf_vq,
        &mut Vec::new(),
        None,
    )
    .unwrap();
    assert!(buf_vq.is_empty(), "verbose + quiet text mode must produce empty stdout");

    // E. Verbose + json mode -> EVERY stdout line must be valid JSON (no text leakage)
    let mut hooks_vj = DetectCliHooks {
        probe: Some(&probe_h264),
        detect_override: Some(&boundaries_with_gap),
        gpu_vendors: Some(&vendors_nv),
        gpu_info_lines: Some(&gpu_lines),
        env_header: Some(&env_hdr),
        indicator_stage_override: Some(check_stage_gpu_h264),
        ..DetectCliHooks::default()
    };
    let mut buf_vj = Vec::new();
    run_detect_with_hooks(
        &video,
        &cfg_v,
        &DetectRunOptions { verbose: true, quiet: false, progress_format: "json".into(), indicators: true, cwd_override: None, live_samples: None },
        &mut hooks_vj,
        &mut buf_vj,
        &mut Vec::new(),
        None,
    )
    .unwrap();
    let s_vj = String::from_utf8(buf_vj).unwrap();
    assert!(!s_vj.is_empty());
    for line in s_vj.lines() {
        serde_json::from_str::<Value>(line).expect("verbose json stdout line must be valid JSON");
    }

    // F. split CLI output wiring: non-quiet stdout + low-disk stderr + indicators=true (gpu=true vs false) + indicators=false skip + custom before_write preservation
    let split_vid = |_: &Path, bs: &[MatchBoundary], out_d: &Path, _: Option<&mut dyn FnMut(usize, usize)>| {
        Ok((1..=bs.len()).map(|i| out_d.join(format!("match_{i:03}.mp4"))).collect())
    };
    let est = allaganeye_core::pipeline::helpers::estimate_output_size(
        &video,
        &[MatchBoundary { start: 0.0, end: 600.0, match_type: "fl_match".into(), post_match: None }],
        1800.0,
    );
    let disk_low = move |_: &Path| Some(est);
    let sp_dir = dir.path().join("sp_loud");
    let cfg_sp_gpu = SplitConfig { output_dir: sp_dir.clone(), min_match_duration: 60.0, use_gpu: Some(true), no_cache: true, ..SplitConfig::default() };
    let mut sp_out = Vec::new();
    let mut sp_err = Vec::new();
    let check_stage_split_gpu: &IndicatorStageHook<'_> = &|s, p, o, n, pr, st| {
        assert!(o.gpu, "split stage_opts.gpu must be true when config.use_gpu == Some(true)");
        fake_indicator_stage(s, p, o, n, pr, st.unwrap_or(&AtomicBool::new(false)))
    };
    run_split_cli_with_hooks(
        &video,
        &cfg_sp_gpu,
        &SplitRunOptions { quiet: false, indicators: true, ..SplitRunOptions::default() },
        SplitHooks {
            probe: Some(&probe_h264),
            detect_override: Some(&boundaries_no_gap),
            split_video: Some(&split_vid),
            gpu_vendors: Some(&vendors_nv),
            gpu_info_lines: Some(&gpu_lines),
            disk_free: Some(&disk_low),
            ..SplitHooks::default()
        },
        Some(check_stage_split_gpu),
        &mut sp_out,
        &mut sp_err,
        None,
    )
    .unwrap();
    let sp_out_s = String::from_utf8(sp_out).unwrap();
    let sp_err_s = String::from_utf8(sp_err).unwrap();
    assert!(sp_out_s.contains("Probing:"), "CliSplitOutput::stdout_line must write to out");
    let banner_pos = sp_out_s.find("Detecting KO / ASSIST indicators ...").unwrap();
    let summary_pos = sp_out_s.find("KO: 1 / ASSIST: 1").unwrap();
    let metadata_pos = sp_out_s.find("Metadata:").unwrap();
    assert!(banner_pos < metadata_pos, "indicator banner must print before Metadata:: {sp_out_s}");
    assert!(summary_pos < metadata_pos, "indicator summary must print before Metadata:: {sp_out_s}");
    assert!(sp_err_s.contains("Warning:") || sp_err_s.contains("disk"), "CliSplitOutput::stderr_line must write low-disk warning to err: {sp_err_s}");

    // split quiet=true + use_gpu=None -> empty stdout and stage_opts.gpu == false
    let mut sp_q_out = Vec::new();
    let check_stage_cpu: &IndicatorStageHook<'_> = &|s, p, o, n, pr, st| {
        assert!(!o.gpu);
        fake_indicator_stage(s, p, o, n, pr, st.unwrap_or(&AtomicBool::new(false)))
    };
    let cfg_sp_cpu = SplitConfig { output_dir: dir.path().join("sp_quiet"), min_match_duration: 60.0, use_gpu: None, no_cache: true, ..SplitConfig::default() };
    run_split_cli_with_hooks(
        &video,
        &cfg_sp_cpu,
        &SplitRunOptions { quiet: true, indicators: true, ..SplitRunOptions::default() },
        SplitHooks {
            probe: Some(&probe_h264),
            detect_override: Some(&boundaries_no_gap),
            split_video: Some(&split_vid),
            gpu_vendors: Some(&vendors_nv),
            gpu_info_lines: Some(&gpu_lines),
            disk_free: Some(&disk_low),
            ..SplitHooks::default()
        },
        Some(check_stage_cpu),
        &mut sp_q_out,
        &mut Vec::new(),
        None,
    )
    .unwrap();
    let sp_q_out_s = String::from_utf8(sp_q_out).unwrap();
    assert!(!sp_q_out_s.contains("Detecting KO / ASSIST"), "quiet split must suppress indicator banner: {sp_q_out_s}");
    assert!(!sp_q_out_s.contains("KO: 1"), "quiet split must suppress indicator summary: {sp_q_out_s}");

    // split indicators=false must NOT invoke indicator stage
    let stage_panic: &IndicatorStageHook<'_> = &|_, _, _, _, _, _| panic!("indicator stage must not run when indicators=false or custom before_write set");
    run_split_cli_with_hooks(
        &video,
        &cfg_sp_cpu,
        &SplitRunOptions { quiet: true, indicators: false, ..SplitRunOptions::default() },
        SplitHooks {
            probe: Some(&probe_h264),
            detect_override: Some(&boundaries_no_gap),
            split_video: Some(&split_vid),
            gpu_vendors: Some(&vendors_nv),
            gpu_info_lines: Some(&gpu_lines),
            disk_free: Some(&disk_low),
            ..SplitHooks::default()
        },
        Some(stage_panic),
        &mut Vec::new(),
        &mut Vec::new(),
        None,
    )
    .unwrap();

    // split indicators=true with custom hooks.before_write must honor custom hook instead of replacing it
    let mut custom_called = false;
    {
        let mut custom_bw = |_p: &mut Map<String, Value>,
                             _c: bool,
                             _probe: &ProbeResult,
                             _output: &mut dyn allaganeye_core::pipeline::split_matches::SplitOutput| {
            custom_called = true;
            Ok(())
        };
        run_split_cli_with_hooks(
            &video,
            &cfg_sp_cpu,
            &SplitRunOptions { quiet: true, indicators: true, ..SplitRunOptions::default() },
            SplitHooks {
                probe: Some(&probe_h264),
                detect_override: Some(&boundaries_no_gap),
                split_video: Some(&split_vid),
                gpu_vendors: Some(&vendors_nv),
                gpu_info_lines: Some(&gpu_lines),
                disk_free: Some(&disk_low),
                before_write: Some(&mut custom_bw),
                ..SplitHooks::default()
            },
            Some(stage_panic),
            &mut Vec::new(),
            &mut Vec::new(),
            None,
        )
        .unwrap();
    }
    assert!(custom_called);
}

struct MaskedCliSynthSource;

impl FrameSource for MaskedCliSynthSource {
    fn probe_gray_320x180(&self, timestamp_s: f64) -> allaganeye_core::error::Result<Option<Vec<u8>>> {
        let mut frame = vec![200u8; SAMPLE_HEIGHT * SAMPLE_WIDTH];
        let dark = (498.0..=505.0).contains(&timestamp_s) || ((timestamp_s as i64).rem_euclid(200) < 20);
        let inner = if dark { 0u8 } else { 180u8 };
        for y in 10..150 {
            let row = y * SAMPLE_WIDTH;
            for x in 20..220 {
                frame[row + x] = inner;
            }
        }
        Ok(Some(frame))
    }

    fn probe_rgb_lowres(&self, _timestamp_s: f64, _height: usize) -> allaganeye_core::error::Result<Option<Vec<u8>>> {
        Ok(None)
    }

    fn probe_rgb_hires(&self, _timestamp_s: f64) -> allaganeye_core::error::Result<Option<Vec<u8>>> {
        Ok(None)
    }
}

#[test]
fn split_indicators_forwards_probe_resolution_and_codec_and_detect_wires_default_hooks() {
    let dir = tempfile::tempdir().unwrap();
    let video = dir.path().join("input.mp4");
    std::fs::write(&video, b"dummy").unwrap();

    // 1. split --indicators must forward actual probe frame_size and codec (not hardcoded 1920x1080 / None).
    let probe_1440 = |_: &Path| {
        Ok(ProbeResult {
            duration: 1000.0,
            width: 2560,
            height: 1440,
            fps: 60.0,
            fps_num: 60,
            fps_den: 1,
            codec: "hevc".into(),
            audio_codec: Some("aac".into()),
        })
    };
    let boundaries_one = |_: &DetectOptions,
                          _: Option<&mut DetectionStats>,
                          _: &mut DetectCallbacks<'_>| {
        Ok(vec![MatchBoundary {
            start: 0.0,
            end: 500.0,
            match_type: "fl_match".into(),
            post_match: None,
        }])
    };
    let split_vid = |_: &Path,
                     bs: &[MatchBoundary],
                     out_dir: &Path,
                     _: Option<&mut dyn FnMut(usize, usize)>| {
        Ok((1..=bs.len()).map(|i| out_dir.join(format!("m{i}.mp4"))).collect())
    };
    let vendors_none = || Vec::<String>::new();
    let gpu_lines = || Vec::<String>::new();
    let disk_ok = |_: &Path| Some(10_000_000_000u64);
    let seen_stage = Cell::new(false);
    let check_stage: &IndicatorStageHook<'_> = &|s, p, o, n, pr, st| {
        assert_eq!(o.frame_size, (2560, 1440));
        assert_eq!(o.codec.as_deref(), Some("hevc"));
        assert!((o.duration - 1000.0).abs() < 1e-9);
        seen_stage.set(true);
        fake_indicator_stage(s, p, o, n, pr, st.unwrap_or(&AtomicBool::new(false)))
    };
    let cfg_sp = SplitConfig {
        output_dir: dir.path().join("sp_1440"),
        min_match_duration: 60.0,
        no_cache: true,
        ..SplitConfig::default()
    };
    run_split_cli_with_hooks(
        &video,
        &cfg_sp,
        &SplitRunOptions {
            quiet: true,
            indicators: true,
            ..SplitRunOptions::default()
        },
        SplitHooks {
            probe: Some(&probe_1440),
            detect_override: Some(&boundaries_one),
            split_video: Some(&split_vid),
            gpu_vendors: Some(&vendors_none),
            gpu_info_lines: Some(&gpu_lines),
            disk_free: Some(&disk_ok),
            ..SplitHooks::default()
        },
        Some(check_stage),
        &mut Vec::new(),
        &mut Vec::new(),
        None,
    )
    .unwrap();
    assert!(seen_stage.get());

    // 2. run_detect_with_hooks with detect_override=None and all 4 PR 3-3 hooks None must run masked fallback.
    let masked_src = MaskedCliSynthSource;
    let masked_cpu = |opts: &allaganeye_core::video::detector::CpuScanOptions,
                      _: Option<&mut dyn FnMut(usize, usize, usize)>| {
        if opts.region.is_full_frame() {
            Ok(vec![(0.0, 120.0), (500.0, 120.0), (990.0, 120.0)])
        } else {
            Ok(vec![(0.0, 120.0), (500.0, 5.0), (990.0, 120.0)])
        }
    };
    let out_det = dir.path().join("det_masked");
    std::fs::create_dir_all(&out_det).unwrap();
    let cfg_det = SplitConfig {
        output_dir: out_det.clone(),
        min_match_duration: 300.0,
        sample_interval: 10.0,
        masked: true,
        no_cache: true,
        ..SplitConfig::default()
    };
    let mut det_hooks = DetectCliHooks {
        probe: Some(&probe_1440),
        detect_hooks: DetectHooks {
            frame_source: Some(&masked_src),
            cpu_scanner: Some(&masked_cpu),
            ..DetectHooks::default()
        },
        gpu_vendors: Some(&vendors_none),
        gpu_info_lines: Some(&gpu_lines),
        ..DetectCliHooks::default()
    };
    let det_res = run_detect_with_hooks(
        &video,
        &cfg_det,
        &DetectRunOptions {
            quiet: true,
            ..DetectRunOptions::default()
        },
        &mut det_hooks,
        &mut Vec::new(),
        &mut Vec::new(),
        None,
    )
    .unwrap();
    assert_eq!(det_res.boundaries.len(), 2);
    let meta: Value = serde_json::from_str(&std::fs::read_to_string(out_det.join("metadata.json")).unwrap()).unwrap();
    assert_eq!(meta["detection_params"]["masked_fallback_used"], json!(true));
    assert_ne!(meta["capture_regions"]["coarse"]["source"], json!("fallback"));
}

#[derive(Clone)]
struct SharedBuf(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for SharedBuf {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn split_streams_verbose_indicator_notices_and_wires_default_hooks_and_detect_streams_json_live() {
    let dir = tempfile::tempdir().unwrap();
    let video = dir.path().join("input.mp4");
    std::fs::write(&video, b"dummy").unwrap();
    let probe_1080 = |_: &Path| Ok(fake_probe());
    let boundaries_one = |_: &DetectOptions,
                          _: Option<&mut DetectionStats>,
                          _: &mut DetectCallbacks<'_>| {
        Ok(vec![MatchBoundary {
            start: 0.0,
            end: 600.0,
            match_type: "fl_match".into(),
            post_match: None,
        }])
    };
    let split_vid = |_: &Path,
                     bs: &[MatchBoundary],
                     out_dir: &Path,
                     _: Option<&mut dyn FnMut(usize, usize)>| {
        Ok((1..=bs.len()).map(|i| out_dir.join(format!("match_{i:03}.mp4"))).collect())
    };
    let vendors_none = || Vec::<String>::new();
    let gpu_lines = || Vec::<String>::new();
    let disk_ok = |_: &Path| Some(10_000_000_000u64);

    let emitting_stage: &IndicatorStageHook<'_> = &|_s, _p, _o, notice, diag, _st| {
        diag("GPU decode enabled");
        notice(StageNotice::Calibrating);
        notice(StageNotice::Layout { layout: json!({}) });
        notice(StageNotice::Progress {
            processed_s: 120.0,
            total_s: 600.0,
            eta_s: Some(65.0),
        });
        notice(StageNotice::Progress {
            processed_s: 300.0,
            total_s: 600.0,
            eta_s: None,
        });
        Ok(IndicatorRun {
            layout: json!({
                "anchor_x": 0.5,
                "anchor_y": 0.5,
                "scale": 1.0,
                "support": 3,
                "confidence": 0.9,
                "source": "auto",
            }),
            events: Vec::new(),
            recalibrated: true,
            interval: 0.1,
        })
    };

    // 1. split verbose=true emits calibrating, diag, and ETA/no-ETA progress lines BEFORE Metadata:
    let mut v_out = Vec::new();
    run_split_cli_with_hooks(
        &video,
        &SplitConfig {
            output_dir: dir.path().join("sp_verbose"),
            min_match_duration: 60.0,
            no_cache: true,
            ..SplitConfig::default()
        },
        &SplitRunOptions {
            verbose: true,
            quiet: false,
            indicators: true,
            ..SplitRunOptions::default()
        },
        SplitHooks {
            probe: Some(&probe_1080),
            detect_override: Some(&boundaries_one),
            split_video: Some(&split_vid),
            gpu_vendors: Some(&vendors_none),
            gpu_info_lines: Some(&gpu_lines),
            disk_free: Some(&disk_ok),
            ..SplitHooks::default()
        },
        Some(emitting_stage),
        &mut v_out,
        &mut Vec::new(),
        None,
    )
    .unwrap();
    let v_str = String::from_utf8(v_out).unwrap();
    let v_meta_pos = v_str.find("Metadata:").unwrap();
    for needle in [
        "  GPU decode enabled",
        "  resolving indicator layout ...",
        "  KO / ASSIST: 120s / 600s [ETA 01:05]",
        "  KO / ASSIST: 300s / 600s",
    ] {
        let pos = v_str.find(needle).unwrap_or_else(|| panic!("missing {needle:?} in:\n{v_str}"));
        assert!(pos < v_meta_pos, "{needle:?} must print before Metadata::\n{v_str}");
    }

    // 2. split verbose=false suppresses detail lines while keeping banner & summary before Metadata:
    let mut nv_out = Vec::new();
    run_split_cli_with_hooks(
        &video,
        &SplitConfig {
            output_dir: dir.path().join("sp_nonverbose"),
            min_match_duration: 60.0,
            no_cache: true,
            ..SplitConfig::default()
        },
        &SplitRunOptions {
            verbose: false,
            quiet: false,
            indicators: true,
            ..SplitRunOptions::default()
        },
        SplitHooks {
            probe: Some(&probe_1080),
            detect_override: Some(&boundaries_one),
            split_video: Some(&split_vid),
            gpu_vendors: Some(&vendors_none),
            gpu_info_lines: Some(&gpu_lines),
            disk_free: Some(&disk_ok),
            ..SplitHooks::default()
        },
        Some(emitting_stage),
        &mut nv_out,
        &mut Vec::new(),
        None,
    )
    .unwrap();
    let nv_str = String::from_utf8(nv_out).unwrap();
    let nv_meta_pos = nv_str.find("Metadata:").unwrap();
    assert!(nv_str.find("Detecting KO / ASSIST indicators ...").unwrap() < nv_meta_pos);
    for hidden in [
        "GPU decode enabled",
        "resolving indicator layout",
        "KO / ASSIST: 120s / 600s",
        "KO / ASSIST: 300s / 600s",
    ] {
        assert!(!nv_str.contains(hidden), "unexpected {hidden:?} in non-verbose:\n{nv_str}");
    }

    // 3. run_split_cli_with_hooks with detect_override=None runs default masked_fallback.
    let masked_src = MaskedCliSynthSource;
    let masked_cpu = |opts: &allaganeye_core::video::detector::CpuScanOptions,
                      _: Option<&mut dyn FnMut(usize, usize, usize)>| {
        if opts.region.is_full_frame() {
            Ok(vec![(0.0, 120.0), (500.0, 120.0), (990.0, 120.0)])
        } else {
            Ok(vec![(0.0, 120.0), (500.0, 5.0), (990.0, 120.0)])
        }
    };
    let sp_masked_dir = dir.path().join("sp_masked");
    let sp_masked_res = run_split_cli_with_hooks(
        &video,
        &SplitConfig {
            output_dir: sp_masked_dir.clone(),
            min_match_duration: 300.0,
            sample_interval: 10.0,
            masked: true,
            no_cache: true,
            ..SplitConfig::default()
        },
        &SplitRunOptions {
            quiet: true,
            indicators: false,
            ..SplitRunOptions::default()
        },
        SplitHooks {
            probe: Some(&|_| {
                Ok(ProbeResult {
                    duration: 1000.0,
                    ..fake_probe()
                })
            }),
            detect_hooks: DetectHooks {
                frame_source: Some(&masked_src),
                cpu_scanner: Some(&masked_cpu),
                ..DetectHooks::default()
            },
            split_video: Some(&split_vid),
            gpu_vendors: Some(&vendors_none),
            gpu_info_lines: Some(&gpu_lines),
            disk_free: Some(&disk_ok),
            ..SplitHooks::default()
        },
        None,
        &mut Vec::new(),
        &mut Vec::new(),
        None,
    )
    .unwrap();
    assert_eq!(sp_masked_res.output_files.len(), 2);
    let sp_meta: Value =
        serde_json::from_str(&std::fs::read_to_string(sp_masked_dir.join("metadata.json")).unwrap())
            .unwrap();
    assert_eq!(sp_meta["detection_params"]["masked_fallback_used"], json!(true));
    assert_ne!(sp_meta["capture_regions"]["coarse"]["source"], json!("fallback"));

    // 4. run_detect_with_hooks JSON mode streams indicators events live BEFORE stage returns.
    let shared = std::sync::Arc::new(std::sync::Mutex::new(Vec::<u8>::new()));
    let mut live_out = SharedBuf(std::sync::Arc::clone(&shared));
    let saw_live = Cell::new(false);
    let live_stage: &IndicatorStageHook<'_> = &|_s, _p, _o, notice, _diag, _st| {
        notice(StageNotice::Calibrating);
        notice(StageNotice::Progress {
            processed_s: 120.0,
            total_s: 600.0,
            eta_s: Some(30.0),
        });
        let mid_text = String::from_utf8(shared.lock().unwrap().clone()).unwrap();
        assert!(mid_text.contains("\"phase\":\"indicators\""), "events must stream live: {mid_text}");
        assert!(mid_text.contains("\"completed\":120"), "progress must stream live: {mid_text}");
        assert!(mid_text.contains("\"eta_s\":30.0"), "eta must stream live: {mid_text}");
        saw_live.set(true);
        Ok(IndicatorRun {
            layout: json!({
                "anchor_x": 0.5,
                "anchor_y": 0.5,
                "scale": 1.0,
                "support": 3,
                "confidence": 0.9,
                "source": "auto",
            }),
            events: Vec::new(),
            recalibrated: true,
            interval: 0.1,
        })
    };
    let mut live_hooks = DetectCliHooks {
        probe: Some(&probe_1080),
        detect_override: Some(&boundaries_one),
        gpu_vendors: Some(&vendors_none),
        gpu_info_lines: Some(&gpu_lines),
        indicator_stage_override: Some(live_stage),
        ..DetectCliHooks::default()
    };
    run_detect_with_hooks(
        &video,
        &SplitConfig {
            output_dir: dir.path().join("det_live"),
            min_match_duration: 60.0,
            no_cache: true,
            ..SplitConfig::default()
        },
        &DetectRunOptions {
            quiet: false,
            progress_format: "json".into(),
            indicators: true,
            ..DetectRunOptions::default()
        },
        &mut live_hooks,
        &mut live_out,
        &mut Vec::new(),
        None,
    )
    .unwrap();
    assert!(saw_live.get());
}
