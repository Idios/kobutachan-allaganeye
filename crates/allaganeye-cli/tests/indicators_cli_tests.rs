//! Integration and unit tests for `allaganeye indicators` CLI
//! (port of `tests/test_indicators_cli.py`, 41 tests).

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use allaganeye_cli::commands::indicator_stage::{
    detect_indicator_events_with, DetectStageOptions, IndicatorRun, StageNotice,
    INDICATOR_STATUS_DETECTED,
};
use allaganeye_cli::commands::indicators::{
    guard_mtime, parse_region_f64, run_indicators_with, with_clip_overrides, IndicatorReport,
    IndicatorsOptions,
};
use allaganeye_core::detection::metadata_writer::file_mtime_ms;
use allaganeye_core::error::AllaganEyeError;
use allaganeye_core::video::frames::GrayFrame;
use allaganeye_core::video::indicators::bundled_templates;
use allaganeye_core::video::indicators::layout::{layout_to_payload, IndicatorLayout};
use allaganeye_core::video::indicators::matcher::{detect_indicator_patch, SCAN_SCALE_FACTORS};
use allaganeye_core::video::probe::ProbeResult;
use assert_cmd::cargo::cargo_bin_cmd;
use predicates::prelude::*;
use serde_json::{json, Map, Value};

const FRAME_W: usize = 1920;
const FRAME_H: usize = 1080;
const DURATION: f64 = 3.0;

fn sample_layout() -> IndicatorLayout {
    IndicatorLayout {
        scale: 1.0,
        x: 618.0,
        y: 614.0,
        support: 6,
        confidence: 0.95,
        source: "anchor".into(),
    }
}

fn fake_probe() -> ProbeResult {
    ProbeResult {
        duration: DURATION,
        width: FRAME_W as u32,
        height: FRAME_H as u32,
        fps: 30.0,
        fps_num: 30,
        fps_den: 1,
        codec: "h264".into(),
        audio_codec: None,
    }
}

fn make_metadata(dir: &Path, name: &str, include_layout: bool) -> (PathBuf, PathBuf) {
    let video = dir.join("in.mp4");
    if !video.exists() {
        std::fs::write(&video, b"").unwrap();
    }
    let mut payload = json!({
        "schema_version": "1",
        "source": video.to_string_lossy(),
        "source_duration": DURATION,
        "matches": [{
            "index": 1,
            "start_time": 0.0,
            "end_time": DURATION,
            "type": "frontline",
        }],
    });
    if include_layout {
        payload["indicator_layout"] =
            layout_to_payload(&sample_layout(), FRAME_W, FRAME_H).unwrap();
    }
    let p = dir.join(name);
    std::fs::write(&p, serde_json::to_string_pretty(&payload).unwrap()).unwrap();
    (p, video)
}

/// Build synthetic band patches pasting the real bundled ASSIST template inside `[1.0, 1.4]`.
fn synthetic_assist_stage(
    _source: &Path,
    payload: &Map<String, Value>,
    opts: &DetectStageOptions,
    notice: &mut (dyn FnMut(StageNotice) + Send),
    progress: &mut dyn FnMut(&str),
    _stop: &AtomicBool,
) -> allaganeye_core::error::Result<IndicatorRun> {
    let templates = bundled_templates();
    let assist_tpl = &templates.assist;
    detect_indicator_events_with(
        payload,
        opts,
        notice,
        progress,
        || Ok(sample_layout()),
        |_| None,
        |layout, crop, _hw, on_prog| {
            let bw = crop.2 as usize;
            let bh = crop.3 as usize;
            let mut detections = Vec::new();
            for i in 0..30 {
                let ts = (i as f64 * 0.1 * 100.0).round() / 100.0;
                let mut data = vec![10u8; bw * bh];
                if (1.0..=1.4).contains(&ts) {
                    for r in 0..assist_tpl.height {
                        for c in 0..assist_tpl.width {
                            data[(6 + r) * bw + (60 + c)] =
                                assist_tpl.data[r * assist_tpl.width + c];
                        }
                    }
                }
                let patch = GrayFrame {
                    width: bw,
                    height: bh,
                    data,
                };
                let hit =
                    detect_indicator_patch(&patch, layout, Some(&templates), &SCAN_SCALE_FACTORS);
                detections.push(match hit {
                    Some(h) => (ts, Some(h.kind), h.score),
                    None => (ts, None, 0.0),
                });
            }
            on_prog(1.5);
            Ok(detections)
        },
    )
}

#[test]
fn indicators_reports_writes_replaces_preserves_clips_and_emits_json() {
    let dir = tempfile::tempdir().unwrap();
    let (md, _) = make_metadata(dir.path(), "meta.json", true);
    let cancel = AtomicBool::new(false);

    // 1. Human-readable summary (--no-write leaves metadata untouched)
    let before = std::fs::read_to_string(&md).unwrap();
    let opts = IndicatorsOptions {
        metadata_path: md.clone(),
        write: false,
        ..IndicatorsOptions::default()
    };
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = run_indicators_with(
        &opts,
        &mut out,
        &mut err,
        &cancel,
        |_| Ok(fake_probe()),
        guard_mtime,
        synthetic_assist_stage,
    );
    assert_eq!(code, 0);
    assert_eq!(std::fs::read_to_string(&md).unwrap(), before);
    let out_s = String::from_utf8(out).unwrap();
    assert!(out_s.contains("KO: 0 / ASSIST: 1 (1 intervals)"));
    assert!(out_s.contains("00:00:01 - 00:00:01"));
    assert!(out_s.contains("ASSIST"));
    assert!(out_s.contains("(match 1)"));
    assert!(!out_s.contains("written to"));

    // 2. -o events.json atomic write (no leftover staging files) + exact payload shape
    let report_path = dir.path().join("events.json");
    let opts_o = IndicatorsOptions {
        metadata_path: md.clone(),
        output: Some(report_path.clone()),
        write: false,
        ..IndicatorsOptions::default()
    };
    let mut out = Vec::new();
    let code = run_indicators_with(
        &opts_o,
        &mut out,
        &mut Vec::new(),
        &cancel,
        |_| Ok(fake_probe()),
        guard_mtime,
        synthetic_assist_stage,
    );
    assert_eq!(code, 0);
    assert!(String::from_utf8(out).unwrap().contains("events written to"));
    let rep: Value = serde_json::from_str(&std::fs::read_to_string(&report_path).unwrap()).unwrap();
    assert_eq!(rep["recalibrated"], false);
    assert_eq!(rep["events"][0]["signal_id"], "assist_indicator");
    assert_eq!(rep["events"][0]["match_index"], 1);
    assert!((rep["events"][0]["timestamp"].as_f64().unwrap() - 1.0).abs() < 1e-6);
    assert!(rep["events"][0]["end"].as_f64().unwrap() > 1.0);
    // No leftover temp files
    let leftover: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().starts_with("events.json."))
        .collect();
    assert!(leftover.is_empty());

    // 3. --json mode emits progress + final complete line
    let opts_j = IndicatorsOptions {
        metadata_path: md.clone(),
        json_mode: true,
        write: false,
        ..IndicatorsOptions::default()
    };
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = run_indicators_with(
        &opts_j,
        &mut out,
        &mut err,
        &cancel,
        |_| Ok(fake_probe()),
        guard_mtime,
        synthetic_assist_stage,
    );
    assert_eq!(code, 0);
    assert!(err.is_empty());
    let lines: Vec<Value> = String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert!(lines.iter().any(|l| l.get("phase") == Some(&json!("scanning"))));
    let last = lines.last().unwrap();
    assert_eq!(last["type"], "complete");
    assert_eq!(last["wrote_metadata"], false);
    assert_eq!(last["events"][0]["signal_id"], "assist_indicator");

    // 4. --write replaces previous events while preserving matching clip_start/clip_end (#1139) + writes highlights & indicator_status="detected"
    let mut pre: Value = serde_json::from_str(&std::fs::read_to_string(&md).unwrap()).unwrap();
    pre["events"] = json!([
        {"signal_id": "assist_indicator", "timestamp": 1.0, "end": 1.5, "score": 0.9, "evidence": {"samples": 3}, "match_index": 1, "clip_start": 0.5, "clip_end": 12.0},
        {"signal_id": "ko_indicator", "timestamp": 999.0, "end": 1000.0, "score": 0.5, "evidence": {"samples": 2}, "match_index": 1, "clip_start": 990.0, "clip_end": 1005.0},
    ]);
    std::fs::write(&md, serde_json::to_string(&pre).unwrap()).unwrap();
    let mtime = file_mtime_ms(&md).unwrap() as i64;
    let opts_w = IndicatorsOptions {
        metadata_path: md.clone(),
        write: true,
        expected_mtime: Some(mtime),
        ..IndicatorsOptions::default()
    };
    let mut out = Vec::new();
    let code = run_indicators_with(
        &opts_w,
        &mut out,
        &mut Vec::new(),
        &cancel,
        |_| Ok(fake_probe()),
        guard_mtime,
        synthetic_assist_stage,
    );
    assert_eq!(code, 0);
    assert!(String::from_utf8(out).unwrap().contains("indicator_layout and events written to"));
    let written: Value = serde_json::from_str(&std::fs::read_to_string(&md).unwrap()).unwrap();
    assert_eq!(written["indicator_status"], INDICATOR_STATUS_DETECTED);
    assert_eq!(written["events"].as_array().unwrap().len(), 1);
    assert_eq!(written["events"][0]["signal_id"], "assist_indicator");
    assert_eq!(written["events"][0]["clip_start"], json!(0.5));
    assert_eq!(written["events"][0]["clip_end"], json!(12.0));
    assert_eq!(written["highlights"].as_array().unwrap().len(), 1);

    // 5. --region writes source="user" without auto calibration
    let (md_nolay, _) = make_metadata(dir.path(), "nolay.json", false);
    let opts_reg = IndicatorsOptions {
        metadata_path: md_nolay.clone(),
        region: Some("626,618,153,13".into()),
        write: true,
        ..IndicatorsOptions::default()
    };
    assert_eq!(
        run_indicators_with(
            &opts_reg,
            &mut Vec::new(),
            &mut Vec::new(),
            &cancel,
            |_| Ok(fake_probe()),
            guard_mtime,
            synthetic_assist_stage,
        ),
        0
    );
    let w_reg: Value = serde_json::from_str(&std::fs::read_to_string(&md_nolay).unwrap()).unwrap();
    assert_eq!(w_reg["indicator_layout"]["source"], "user");
    assert!((w_reg["indicator_layout"]["anchor_x"].as_f64().unwrap() - 618.0 / 1920.0).abs() < 1e-6);

    // IndicatorReport::to_payload & with_clip_overrides edge cases (reversed clip_end<=clip_start ignored; round2_key distinguishes timestamps)
    let rep_obj = IndicatorReport {
        layout: json!({"scale": 1.0}),
        events: vec![
            json!({"signal_id": "ko_indicator", "timestamp": 1.004}),
            json!({"signal_id": "ko_indicator", "timestamp": 1.02}),
        ],
        metadata_path: PathBuf::from("metadata.json"),
        recalibrated: true,
    };
    assert_eq!(rep_obj.to_payload()["metadata"], "metadata.json");
    assert_eq!(rep_obj.to_payload()["recalibrated"], true);
    let prev_mixed = json!([
        {"signal_id": "ko_indicator", "timestamp": 1.0, "clip_start": 0.2, "clip_end": 2.5},
        {"signal_id": "ko_indicator", "timestamp": 1.02, "clip_start": 5.0, "clip_end": 5.0},
        {"signal_id": "ko_indicator", "timestamp": true, "clip_start": 1.0, "clip_end": 2.0},
    ]);
    let merged_ov = with_clip_overrides(&rep_obj.events, Some(&prev_mixed));
    assert_eq!(merged_ov[0]["clip_start"], json!(0.2));
    assert_eq!(merged_ov[0]["clip_end"], json!(2.5));
    assert!(merged_ov[1].get("clip_start").is_none());
}

#[test]
fn indicators_guards_cas_aliasing_validation_and_errors() {
    let dir = tempfile::tempdir().unwrap();
    let (md, src) = make_metadata(dir.path(), "meta.json", true);
    let cancel = AtomicBool::new(false);

    // Exact MIN_INTERVAL (0.05) succeeds; guard_mtime on missing file returns exit 6 even for expected_mtime=1
    assert_eq!(guard_mtime(&dir.path().join("missing.json"), Some(1)).unwrap_err().exit_code(), 6);
    let opts_min = IndicatorsOptions {
        metadata_path: md.clone(),
        interval: 0.05,
        write: false,
        ..IndicatorsOptions::default()
    };
    assert_eq!(
        run_indicators_with(&opts_min, &mut Vec::new(), &mut Vec::new(), &cancel, |_| Ok(fake_probe()), guard_mtime, |_, _, _, _, _, _| {
            Ok(IndicatorRun {
                layout: json!({}),
                events: vec![],
                recalibrated: false,
                interval: 0.05,
            })
        }),
        0
    );

    // 1. Invalid interval (below min, NaN, inf, -inf) -> exit 5
    for bad_interval in [0.01, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let opts = IndicatorsOptions {
            metadata_path: md.clone(),
            interval: bad_interval,
            write: false,
            ..IndicatorsOptions::default()
        };
        let mut err = Vec::new();
        assert_eq!(
            run_indicators_with(&opts, &mut Vec::new(), &mut err, &cancel, |_| unreachable!(), guard_mtime, |_, _, _, _, _, _| unreachable!()),
            5
        );
        assert!(String::from_utf8(err).unwrap().contains("--interval"));
    }

    // 2. --region + --recalibrate conflict -> exit 5; malformed --region -> exit 5
    assert!(parse_region_f64(Some("1,2,3")).is_err());
    assert!(parse_region_f64(Some("a,b,c,d")).is_err());
    for bad_reg in ["626,618,153", "a,b,c,d", "0,0,0,0", "626,618,153,200"] {
        let opts = IndicatorsOptions {
            metadata_path: md.clone(),
            region: Some(bad_reg.into()),
            write: false,
            ..IndicatorsOptions::default()
        };
        assert_eq!(
            run_indicators_with(&opts, &mut Vec::new(), &mut Vec::new(), &cancel, |_| Ok(fake_probe()), guard_mtime, synthetic_assist_stage),
            5,
            "bad_reg={bad_reg}"
        );
    }
    let opts_rr = IndicatorsOptions {
        metadata_path: md.clone(),
        region: Some("626,618,153,13".into()),
        recalibrate: true,
        write: false,
        ..IndicatorsOptions::default()
    };
    assert_eq!(
        run_indicators_with(&opts_rr, &mut Vec::new(), &mut Vec::new(), &cancel, |_| Ok(fake_probe()), guard_mtime, |_, _, _, _, _, _| unreachable!()),
        5
    );

    // 3. -o aliasing metadata, source, staging (.tmp), GUI restore backup, or directory -> exit 5
    let staging = dir.path().join("meta.json.tmp");
    let backup = dir.path().join("metadata.original.json");
    let out_is_dir = dir.path().join("a_dir");
    std::fs::create_dir_all(&out_is_dir).unwrap();
    for bad_out in [&md, &src, &staging, &backup, &out_is_dir] {
        let opts = IndicatorsOptions {
            metadata_path: md.clone(),
            output: Some(bad_out.clone()),
            write: false,
            ..IndicatorsOptions::default()
        };
        let mut err = Vec::new();
        assert_eq!(
            run_indicators_with(&opts, &mut Vec::new(), &mut err, &cancel, |_| unreachable!(), guard_mtime, |_, _, _, _, _, _| unreachable!()),
            5,
            "bad_out={}",
            bad_out.display()
        );
        assert!(String::from_utf8(err).unwrap().contains("-o"));
    }

    // 4. Staging hardlink aliasing source or backup -> exit 5 (Unix dev/ino check)
    #[cfg(unix)]
    {
        std::fs::hard_link(&src, &staging).unwrap();
        let opts = IndicatorsOptions {
            metadata_path: md.clone(),
            write: true,
            ..IndicatorsOptions::default()
        };
        let mut err = Vec::new();
        assert_eq!(
            run_indicators_with(&opts, &mut Vec::new(), &mut err, &cancel, |_| unreachable!(), guard_mtime, |_, _, _, _, _, _| unreachable!()),
            5
        );
        assert!(String::from_utf8(err).unwrap().contains("source video"));
        std::fs::remove_file(&staging).unwrap();

        std::fs::write(&backup, r#"{"original":true}"#).unwrap();
        std::fs::hard_link(&backup, &staging).unwrap();
        let mut err = Vec::new();
        assert_eq!(
            run_indicators_with(&opts, &mut Vec::new(), &mut err, &cancel, |_| unreachable!(), guard_mtime, |_, _, _, _, _, _| unreachable!()),
            5
        );
        assert!(String::from_utf8(err).unwrap().contains("restore backup"));
        std::fs::remove_file(&staging).unwrap();
    }

    // 5. 1st CAS conflict -> exit 6 and NO -o file created
    let cas_out = dir.path().join("cas_events.json");
    let opts_cas1 = IndicatorsOptions {
        metadata_path: md.clone(),
        output: Some(cas_out.clone()),
        write: true,
        expected_mtime: Some(1),
        ..IndicatorsOptions::default()
    };
    let mut err = Vec::new();
    assert_eq!(
        run_indicators_with(&opts_cas1, &mut Vec::new(), &mut err, &cancel, |_| Ok(fake_probe()), guard_mtime, synthetic_assist_stage),
        6
    );
    assert!(String::from_utf8(err).unwrap().contains("changed on disk"));
    assert!(!cas_out.exists());

    // 6. 2nd CAS conflict keeps existing -o report intact AND cleans up staging file
    let keep_out = dir.path().join("keep.json");
    std::fs::write(&keep_out, "KEEP\n").unwrap();
    let mut calls = 0usize;
    let opts_cas2 = IndicatorsOptions {
        metadata_path: md.clone(),
        output: Some(keep_out.clone()),
        write: true,
        expected_mtime: Some(1),
        ..IndicatorsOptions::default()
    };
    assert_eq!(
        run_indicators_with(
            &opts_cas2,
            &mut Vec::new(),
            &mut Vec::new(),
            &cancel,
            |_| Ok(fake_probe()),
            |_, _| {
                calls += 1;
                if calls >= 2 {
                    Err(AllaganEyeError::metadata_conflict("changed on disk"))
                } else {
                    Ok(())
                }
            },
            synthetic_assist_stage,
        ),
        6
    );
    assert_eq!(std::fs::read_to_string(&keep_out).unwrap(), "KEEP\n");
    let leftover: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().starts_with("keep.json."))
        .collect();
    assert!(leftover.is_empty());

    // 7. -o parent is a file -> exit 1; calibration failure -> exit 4; cancel -> exit 130; corrupt/out-of-frame layout -> exit 2
    let blocker = dir.path().join("blocker");
    std::fs::write(&blocker, b"x").unwrap();
    let opts_blk = IndicatorsOptions {
        metadata_path: md.clone(),
        output: Some(blocker.join("e.json")),
        write: false,
        ..IndicatorsOptions::default()
    };
    let mut err = Vec::new();
    assert_eq!(
        run_indicators_with(&opts_blk, &mut Vec::new(), &mut err, &cancel, |_| Ok(fake_probe()), guard_mtime, synthetic_assist_stage),
        1
    );
    assert!(String::from_utf8(err).unwrap().contains("Cannot"));

    let opts_fail4 = IndicatorsOptions {
        metadata_path: md.clone(),
        json_mode: true,
        write: false,
        ..IndicatorsOptions::default()
    };
    let mut out = Vec::new();
    assert_eq!(
        run_indicators_with(&opts_fail4, &mut out, &mut Vec::new(), &cancel, |_| Ok(fake_probe()), guard_mtime, |_, _, _, _, _, _| Err(AllaganEyeError::detection("解決できませんでした"))),
        4
    );
    assert!(String::from_utf8(out).unwrap().contains("\"type\":\"error\""));

    let mut out_c = Vec::new();
    assert_eq!(
        run_indicators_with(&opts_fail4, &mut out_c, &mut Vec::new(), &cancel, |_| Ok(fake_probe()), guard_mtime, |_, _, _, _, _, _| Err(AllaganEyeError::cancelled("cancelled"))),
        130
    );
    assert!(String::from_utf8(out_c).unwrap().contains("cancelled"));

    // Corrupt layout (scale=0) and out-of-frame cached layout -> exit 2
    for (fname, patch) in [
        ("corrupt.json", json!({"scale": 0})),
        ("oob.json", json!({"anchor_x": 0.0, "anchor_y": 0.0, "scale": 1.0})),
    ] {
        let (p, _) = make_metadata(dir.path(), fname, true);
        let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        for (k, val) in patch.as_object().unwrap() {
            v["indicator_layout"][k] = val.clone();
        }
        std::fs::write(&p, serde_json::to_string(&v).unwrap()).unwrap();
        let o = IndicatorsOptions {
            metadata_path: p,
            write: false,
            ..IndicatorsOptions::default()
        };
        assert_eq!(
            run_indicators_with(&o, &mut Vec::new(), &mut Vec::new(), &cancel, |_| Ok(fake_probe()), guard_mtime, synthetic_assist_stage),
            2,
            "fname={fname}"
        );
    }
}

#[test]
fn indicators_cli_binary_wiring_checks() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("nope.json");

    cargo_bin_cmd!("allaganeye")
        .args(["indicators", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("--no-write"));

    cargo_bin_cmd!("allaganeye")
        .args(["indicators", missing.to_str().unwrap()])
        .assert()
        .code(2);

    let (md, _) = make_metadata(dir.path(), "cli_meta.json", true);
    cargo_bin_cmd!("allaganeye")
        .args(["indicators", md.to_str().unwrap(), "--interval", "-inf", "--no-write"])
        .assert()
        .code(5)
        .stderr(predicate::str::contains("--interval"));
}
