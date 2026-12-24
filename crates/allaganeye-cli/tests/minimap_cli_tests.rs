//! Integration and unit tests for `allaganeye minimap` CLI
//! (port of `tests/test_minimap_command.py`, 30 tests).

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use allaganeye_cli::commands::minimap::{
    build_crop_filter, merge_minimap_regions, parse_region, run_minimap_with_deps, MinimapOptions,
    MinimapProposal,
};
use allaganeye_core::detection::metadata_writer::file_mtime_ms;
use allaganeye_core::error::AllaganEyeError;
use allaganeye_core::export::pool::ExportMatch;
use allaganeye_core::export::schema::{ExportError, ExportSummary, ProgressEvent};
use allaganeye_core::video::capture_region::CaptureRegion;
use allaganeye_core::video::probe::ProbeResult;
use assert_cmd::cargo::cargo_bin_cmd;
use predicates::prelude::*;
use serde_json::{json, Value};

fn fake_probe() -> ProbeResult {
    ProbeResult {
        duration: 1500.0,
        width: 1920,
        height: 1080,
        fps: 60.0,
        fps_num: 60,
        fps_den: 1,
        codec: "h264".into(),
        audio_codec: None,
    }
}

fn make_source(dir: &Path) -> PathBuf {
    let src = dir.join("in.mp4");
    std::fs::write(&src, b"SOURCE").unwrap();
    src
}

fn write_meta_named(dir: &Path, name: &str, payload: &Value) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, serde_json::to_string(payload).unwrap()).unwrap();
    p
}

fn default_meta(src: &Path, matches: Value) -> Value {
    json!({
        "schema_version": "1",
        "source": src.to_string_lossy(),
        "matches": matches,
        "system_info": {
            "gpu_vendors_available": [],
            "vendor_preference": ["nvidia", "amd", "intel"],
            "gpu": [],
        },
    })
}

fn base_opts(meta: PathBuf, out_dir: Option<PathBuf>) -> MinimapOptions {
    MinimapOptions {
        metadata_path: meta,
        output_dir: out_dir,
        region: None,
        include: None,
        exclude: None,
        name_pattern: "{idx:03}_{type}_{start}_minimap.mp4".into(),
        quiet: false,
        json_mode: false,
        expected_mtime: None,
    }
}

#[test]
fn minimap_proposal_filters_plaintext_json_none_scattered_and_errors() {
    let dir = tempfile::tempdir().unwrap();
    let src = make_source(dir.path());
    let cancel = AtomicBool::new(false);

    // 1. Match filtering mirrors export: post_match > include > exclude > type_override=skip > edited
    let md = write_meta_named(
        dir.path(),
        "filter.json",
        &default_meta(
            &src,
            json!([
                {"index": 1, "start_time": 0.0, "end_time": 300.0, "type": "match", "post_match": true},
                {"index": 2, "start_time": 310.0, "end_time": 600.0, "type": "match", "type_override": "skip"},
                {"index": 3, "start_time": 610.0, "end_time": 900.0, "type": "match"},
                {"index": 4, "start_time": 910.0, "end_time": 1200.0, "type": "match"},
                {"index": 5, "start_time": 1210.0, "end_time": 1500.0, "type": "match"},
                {"index": 6, "start_time": 1510.0, "end_time": 1800.0, "type": "match", "edited": {"start_time": 1520.0, "end_time": 1780.0}},
            ]),
        ),
    );
    let mut opts = base_opts(md.clone(), None);
    opts.include = Some("1,3,4,6".into());
    opts.exclude = Some("4".into());
    let mut out = Vec::new();
    let mut err = Vec::new();
    let mut received = Vec::new();
    let code = run_minimap_with_deps(
        &opts,
        &mut out,
        &mut err,
        &cancel,
        |_| Ok(fake_probe()),
        |_, tuples| {
            received = tuples.to_vec();
            Ok((Vec::new(), vec!["match 3: no seed".into()]))
        },
        |_, _, _, _, _| unreachable!("export must not run in proposal mode"),
    );
    assert_eq!(code, 4);
    assert_eq!(received, vec![(3, 610.0, 900.0), (6, 1520.0, 1780.0)]);
    let err_s = String::from_utf8(err).unwrap();
    assert!(err_s.contains("warning: --include index 1 is a post-match trailing segment"));
    assert!(err_s.contains("match 3: no seed"));
    let out_s = String::from_utf8(out).unwrap();
    assert!(out_s.contains("提案なし"));
    assert!(out_s.contains("--region"));

    // 2. Proposal mode plain-text with detected region (scattered) + None region -> exit 4, metadata unchanged
    let md_before = std::fs::read(&md).unwrap();
    let reg = CaptureRegion {
        x: 24.0 / 1920.0,
        y: 22.0 / 1080.0,
        w: 534.0 / 1920.0,
        h: 392.0 / 1080.0,
        confidence: 0.67,
        source: "auto".into(),
    };
    let mut out = Vec::new();
    let code = run_minimap_with_deps(
        &base_opts(md.clone(), None),
        &mut out,
        &mut Vec::new(),
        &cancel,
        |_| Ok(fake_probe()),
        |_, _| {
            Ok((
                vec![
                    MinimapProposal { match_index: 3, region: Some(reg.clone()), scattered: true },
                    MinimapProposal { match_index: 4, region: None, scattered: false },
                ],
                vec![],
            ))
        },
        |_, _, _, _, _| unreachable!(),
    );
    assert_eq!(code, 4);
    assert_eq!(std::fs::read(&md).unwrap(), md_before);
    let out_s = String::from_utf8(out).unwrap();
    assert!(out_s.contains("match 3: --region 24,22,534,392 (confidence 0.67) [警告: 試合中に領域が揺れています]"));
    assert!(out_s.contains("match 4: 領域を自動検出できませんでした"));
    assert!(out_s.contains("hint: crop の実行には --region X,Y,W,H"));

    // 3. Proposal mode --json with detected region + None region -> pixel ints & null region, exit 4
    let mut opts_j = base_opts(md.clone(), None);
    opts_j.json_mode = true;
    let mut out = Vec::new();
    let code = run_minimap_with_deps(
        &opts_j,
        &mut out,
        &mut Vec::new(),
        &cancel,
        |_| Ok(fake_probe()),
        |_, _| {
            Ok((
                vec![
                    MinimapProposal {
                        match_index: 1,
                        region: Some(CaptureRegion {
                            x: 0.01,
                            y: 0.02,
                            w: 0.15,
                            h: 0.20,
                            confidence: 0.9,
                            source: "auto".into(),
                        }),
                        scattered: false,
                    },
                    MinimapProposal { match_index: 2, region: None, scattered: false },
                ],
                vec![],
            ))
        },
        |_, _, _, _, _| unreachable!(),
    );
    assert_eq!(code, 4);
    let lines: Vec<Value> = String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0]["type"], "proposal");
    assert_eq!(lines[0]["match_index"], 1);
    assert_eq!(lines[0]["region"], json!({"x": 19, "y": 22, "w": 288, "h": 216}));
    assert_eq!(lines[1]["type"], "proposal");
    assert_eq!(lines[1]["match_index"], 2);
    assert!(lines[1]["region"].is_null());
    assert_eq!(lines[1]["confidence"], 0.0);

    // 4. Proposal resolver VideoProcessingError -> exit 3
    let code = run_minimap_with_deps(
        &base_opts(md, None),
        &mut Vec::new(),
        &mut Vec::new(),
        &cancel,
        |_| Ok(fake_probe()),
        |_, _| Err(AllaganEyeError::video_processing("Cannot probe frame")),
        |_, _, _, _, _| unreachable!(),
    );
    assert_eq!(code, 3);
}

#[test]
fn minimap_crop_validation_mod2_writeback_merge_and_exit_codes() {
    let dir = tempfile::tempdir().unwrap();
    let src = make_source(dir.path());
    let cancel = AtomicBool::new(false);

    // Unit checks for parse_region & build_crop_filter (exact boundaries + clamping)
    assert_eq!(parse_region("24,22,534,392", 1920, 1080).unwrap(), (24, 22, 534, 392));
    assert_eq!(parse_region("0,0,16,16", 1920, 1080).unwrap(), (0, 0, 16, 16));
    assert_eq!(parse_region("1904,1064,16,16", 1920, 1080).unwrap(), (1904, 1064, 16, 16));
    for bad in [
        "1,2,3",
        "a,2,300,300",
        "-1,22,534,392",
        "24,-1,534,392",
        "24,22,8,392",
        "24,22,534,15",
        "1900,22,534,392",
        "24,900,534,392",
    ] {
        assert_eq!(parse_region(bad, 1920, 1080).unwrap_err().exit_code(), 5, "bad={bad}");
    }
    for neg_wh in ["0,0,-1,16", "0,0,16,-1"] {
        let err = parse_region(neg_wh, 1920, 1080).unwrap_err();
        assert_eq!(err.exit_code(), 5);
        assert!(err.message().contains("non-negative"), "msg={}", err.message());
    }
    assert_eq!(build_crop_filter(24, 22, 535, 393, 1920, 1080), (534, 392, "crop=534:392:24:22".into()));
    assert_eq!(build_crop_filter(1900, 1060, 100, 100, 1920, 1080), (100, 100, "crop=100:100:1820:980".into()));

    // 1. Write-back preserves existing fields & sorts minimap_regions ascending + mod-2 persisted
    let md = write_meta_named(
        dir.path(),
        "preserve.json",
        &json!({
            "schema_version": "1",
            "source": src.to_string_lossy(),
            "matches": [
                {"index": 2, "start_time": 10.0, "end_time": 400.0, "type": "match"},
                {"index": 1, "start_time": 410.0, "end_time": 800.0, "type": "match"},
            ],
            "system_info": {},
            "capture_regions": [{"match_index": 1, "region": {"x": 0.0, "y": 0.0, "w": 1.0, "h": 1.0, "confidence": 1.0, "source": "fallback"}}],
            "brightness_samples": [1, 2, 3],
            "unknown_future_field": "preserved",
        }),
    );
    let mut opts = base_opts(md.clone(), Some(dir.path().join("minimap_out")));
    opts.region = Some("24,22,535,393".into());
    let mut captured: Vec<ExportMatch> = Vec::new();
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = run_minimap_with_deps(
        &opts,
        &mut out,
        &mut err,
        &cancel,
        |_| Ok(fake_probe()),
        |_, _| unreachable!(),
        |matches, _, cfg, cb, _| {
            assert_eq!(cfg.codec, "h264");
            captured = matches.to_vec();
            cb(ProgressEvent::fallback(1, "nvenc", "libx264", "init"));
            cb(ProgressEvent::result(1, Path::new("001_minimap.mp4"), 100, "libx264"));
            cb(ProgressEvent::error(2, &ExportError::new("encode_failed", "boom", None::<&str>)));
            Ok(ExportSummary { success: 2, failure: 0, skipped: 0, cancelled: false })
        },
    );
    assert_eq!(code, 0);
    assert_eq!(captured[0].video_filter.as_deref(), Some("crop=534:392:24:22"));
    assert!(String::from_utf8(out).unwrap().contains("[OK] match 001 -> "));
    let err_s = String::from_utf8(err).unwrap();
    assert!(err_s.contains("[fallback] match 001: nvenc -> libx264"));
    assert!(err_s.contains("[FAIL] match 002: boom"));

    let after: Value = serde_json::from_str(&std::fs::read_to_string(&md).unwrap()).unwrap();
    assert_eq!(after["unknown_future_field"], "preserved");
    assert!(after["capture_regions"].is_array());
    assert!(after["brightness_samples"].is_array());
    let regs = after["minimap_regions"].as_array().unwrap();
    let idxs: Vec<i64> = regs.iter().map(|e| e["match_index"].as_i64().unwrap()).collect();
    assert_eq!(idxs, vec![1, 2]);
    assert_eq!(regs[0]["region"]["x"].as_f64().unwrap(), 24.0 / 1920.0);
    assert_eq!(regs[0]["region"]["y"].as_f64().unwrap(), 22.0 / 1080.0);
    assert_eq!(regs[0]["region"]["w"].as_f64().unwrap(), 534.0 / 1920.0);
    assert_eq!(regs[0]["region"]["h"].as_f64().unwrap(), 392.0 / 1080.0);
    assert_eq!(regs[0]["region"]["source"], "manual");
    assert_eq!(regs[0]["region"]["confidence"], 1.0);

    // 2. Partial rerun merges existing minimap_regions & preserves malformed entries
    let existing = json!([
        {"match_index": 1, "region": {"x": 0.01, "y": 0.02, "w": 0.277, "h": 0.362, "confidence": 1.0, "source": "manual"}},
        "not_a_dict",
        {"region": {"x": 0.0}},
        {"match_index": 3, "region": {"x": 0.01, "y": 0.02, "w": 0.277, "h": 0.362, "confidence": 1.0, "source": "manual"}},
    ]);
    let norm = CaptureRegion {
        x: 100.0 / 1920.0,
        y: 50.0 / 1080.0,
        w: 400.0 / 1920.0,
        h: 300.0 / 1080.0,
        confidence: 1.0,
        source: "manual".into(),
    };
    let merged = merge_minimap_regions(Some(&existing), &[2], &norm);
    assert!(merged.iter().any(|e| e == "not_a_dict"));
    assert!(merged.iter().any(|e| e.is_object() && e.get("match_index").is_none()));
    let valid_idxs: Vec<i64> = merged
        .iter()
        .filter_map(|e| e.get("match_index").and_then(Value::as_i64))
        .collect();
    assert_eq!(valid_idxs, vec![1, 2, 3]);
    let entry2 = merged.iter().find(|e| e.get("match_index") == Some(&json!(2))).unwrap();
    assert!((entry2["region"]["w"].as_f64().unwrap() - 400.0 / 1920.0).abs() < 1e-6);

    // 3. Encode failure -> exit 1 & cancelled -> exit 130 (write-back survives both) + --json NDJSON summary
    for (summary, expected_code) in [
        (ExportSummary { success: 0, failure: 1, skipped: 0, cancelled: false }, 1),
        (ExportSummary { success: 0, failure: 0, skipped: 0, cancelled: true }, 130),
        (ExportSummary { success: 1, failure: 0, skipped: 0, cancelled: false }, 0),
    ] {
        let md_case = write_meta_named(
            dir.path(),
            &format!("case_{expected_code}.json"),
            &default_meta(&src, json!([{"index": 1, "start_time": 10.0, "end_time": 60.0, "type": "fl_match"}])),
        );
        let mut opts_c = base_opts(md_case.clone(), None); // exercises default <meta_dir>/minimap
        opts_c.region = Some("10,20,300,400".into());
        opts_c.json_mode = true;
        let mut out = Vec::new();
        let code = run_minimap_with_deps(
            &opts_c,
            &mut out,
            &mut Vec::new(),
            &cancel,
            |_| Ok(fake_probe()),
            |_, _| unreachable!(),
            |matches, _, cfg, cb, _| {
                assert_eq!(cfg.output_dir, dir.path().join("minimap"));
                cb(ProgressEvent::result(matches[0].index, Path::new("001.mp4"), 1000, "libx264"));
                Ok(summary)
            },
        );
        assert_eq!(code, expected_code);
        let written: Value = serde_json::from_str(&std::fs::read_to_string(&md_case).unwrap()).unwrap();
        assert!(written["minimap_regions"].is_array());
        let lines: Vec<Value> = String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(lines.first().unwrap()["type"], "result");
        assert_eq!(lines.last().unwrap()["type"], "summary");
    }
}

#[test]
fn minimap_cas_mkdir_order_and_sandbox_preflight() {
    let dir = tempfile::tempdir().unwrap();
    let src = make_source(dir.path());
    let cancel = AtomicBool::new(false);

    // 1. CAS mismatch -> exit 6, NO write-back, NO mkdir, NO export
    let md_cas = write_meta_named(
        dir.path(),
        "cas.json",
        &default_meta(&src, json!([{"index": 1, "start_time": 10.0, "end_time": 60.0, "type": "match"}])),
    );
    let md_before = std::fs::read(&md_cas).unwrap();
    let conflict_dir = dir.path().join("out_conflict");
    let mut opts_cas = base_opts(md_cas.clone(), Some(conflict_dir.clone()));
    opts_cas.region = Some("10,20,300,400".into());
    opts_cas.json_mode = true;
    opts_cas.expected_mtime = Some(0);
    let mut err = Vec::new();
    let code = run_minimap_with_deps(
        &opts_cas,
        &mut Vec::new(),
        &mut err,
        &cancel,
        |_| Ok(fake_probe()),
        |_, _| unreachable!(),
        |_, _, _, _, _| unreachable!("encode must not run on CAS conflict"),
    );
    assert_eq!(code, 6);
    assert_eq!(std::fs::read(&md_cas).unwrap(), md_before);
    assert!(!conflict_dir.exists());
    assert!(String::from_utf8(err).unwrap().contains("conflict:"));

    // 2. R2-2: CAS pass + mkdir OSError (parent is a file) -> exit 5, --json error line, coordinates persisted!
    let blocker = dir.path().join("blocker");
    std::fs::write(&blocker, b"").unwrap();
    let current_ms = file_mtime_ms(&md_cas).unwrap() as i64;
    let mut opts_mk = base_opts(md_cas.clone(), Some(blocker.join("minimap")));
    opts_mk.region = Some("10,20,300,400".into());
    opts_mk.json_mode = true;
    opts_mk.expected_mtime = Some(current_ms);
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = run_minimap_with_deps(
        &opts_mk,
        &mut out,
        &mut err,
        &cancel,
        |_| Ok(fake_probe()),
        |_, _| unreachable!(),
        |_, _, _, _, _| unreachable!("encode must not run when mkdir fails"),
    );
    assert_eq!(code, 5);
    let out_s = String::from_utf8(out).unwrap();
    assert!(out_s.contains("\"type\":\"error\""));
    assert!(String::from_utf8(err).unwrap().contains("Error: cannot create output directory"));
    let md_after: Value = serde_json::from_str(&std::fs::read_to_string(&md_cas).unwrap()).unwrap();
    assert_eq!(md_after["minimap_regions"][0]["match_index"], 1);

    // 3. Preflight sandbox & collision guards fire BEFORE write-back and mkdir -> exit 5
    let md_sb = write_meta_named(
        dir.path(),
        "sandbox.json",
        &default_meta(
            &src,
            json!([
                {"index": 1, "start_time": 10.0, "end_time": 60.0, "type": "sub/../clip"},
                {"index": 2, "start_time": 70.0, "end_time": 120.0, "type": "clip"},
            ]),
        ),
    );
    let sb_before = std::fs::read(&md_sb).unwrap();
    for (pattern, out_dir) in [
        ("../victim.mp4", dir.path().join("sb_out")),
        ("sub/../../victim.mp4", dir.path().join("sb_out")),
        ("minimap_fixed.mp4", dir.path().join("sb_out")),
        ("{type}.mp4", dir.path().join("sb_out")),
        ("in.mp4", dir.path().to_path_buf()),
    ] {
        let mut opts_sb = base_opts(md_sb.clone(), Some(out_dir.clone()));
        opts_sb.region = Some("10,20,300,400".into());
        opts_sb.name_pattern = pattern.into();
        if pattern == "in.mp4" {
            opts_sb.include = Some("1".into());
        }
        let code = run_minimap_with_deps(
            &opts_sb,
            &mut Vec::new(),
            &mut Vec::new(),
            &cancel,
            |_| Ok(fake_probe()),
            |_, _| unreachable!(),
            |_, _, _, _, _| unreachable!("preflight must reject pattern={pattern}"),
        );
        assert_eq!(code, 5, "pattern={pattern}");
        assert_eq!(std::fs::read(&md_sb).unwrap(), sb_before, "metadata mutated for pattern={pattern}");
        if out_dir != dir.path() {
            assert!(!out_dir.exists());
        }
    }

    // Escape via metadata {type} token -> exit 5
    let md_esc = write_meta_named(
        dir.path(),
        "esc_type.json",
        &default_meta(&src, json!([{"index": 1, "start_time": 10.0, "end_time": 60.0, "type": "../../../victim"}])),
    );
    let mut opts_esc = base_opts(md_esc, Some(dir.path().join("esc_out")));
    opts_esc.region = Some("10,20,300,400".into());
    opts_esc.name_pattern = "{idx:03}_{type}.mp4".into();
    assert_eq!(
        run_minimap_with_deps(
            &opts_esc,
            &mut Vec::new(),
            &mut Vec::new(),
            &cancel,
            |_| Ok(fake_probe()),
            |_, _| unreachable!(),
            |_, _, _, _, _| unreachable!(),
        ),
        5
    );

    // 4. --json + --quiet mutually exclusive -> exit 2; missing metadata -> exit 2; zero-width probe -> exit 2; vanished file CAS -> exit 6
    let mut opts_jq = base_opts(md_sb.clone(), None);
    opts_jq.json_mode = true;
    opts_jq.quiet = true;
    assert_eq!(
        run_minimap_with_deps(&opts_jq, &mut Vec::new(), &mut Vec::new(), &cancel, |_| unreachable!(), |_, _| unreachable!(), |_, _, _, _, _| unreachable!()),
        2
    );
    assert_eq!(
        run_minimap_with_deps(&base_opts(dir.path().join("missing.json"), None), &mut Vec::new(), &mut Vec::new(), &cancel, |_| unreachable!(), |_, _| unreachable!(), |_, _, _, _, _| unreachable!()),
        2
    );
    let mut bad_probe = fake_probe();
    bad_probe.width = 0;
    assert_eq!(
        run_minimap_with_deps(&base_opts(md_sb.clone(), None), &mut Vec::new(), &mut Vec::new(), &cancel, |_| Ok(bad_probe), |_, _| unreachable!(), |_, _, _, _, _| unreachable!()),
        2
    );
    let md_vanish = write_meta_named(
        dir.path(),
        "vanish.json",
        &default_meta(&src, json!([{"index": 1, "start_time": 10.0, "end_time": 60.0, "type": "match"}])),
    );
    let mut opts_van = base_opts(md_vanish.clone(), Some(dir.path().join("van_out")));
    opts_van.region = Some("10,20,300,400".into());
    opts_van.expected_mtime = Some(1);
    let md_vanish_rm = md_vanish.clone();
    assert_eq!(
        run_minimap_with_deps(
            &opts_van,
            &mut Vec::new(),
            &mut Vec::new(),
            &cancel,
            move |_| {
                let _ = std::fs::remove_file(&md_vanish_rm);
                Ok(fake_probe())
            },
            |_, _| unreachable!(),
            |_, _, _, _, _| unreachable!(),
        ),
        6
    );
}

#[test]
fn minimap_cli_binary_wiring_checks() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("nope.json");

    cargo_bin_cmd!("allaganeye")
        .args(["minimap", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("{idx:03}_{type}_{start}_minimap.mp4"));

    cargo_bin_cmd!("allaganeye")
        .args(["minimap", missing.to_str().unwrap(), "--json", "--quiet"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("mutually exclusive"));

    // Negative --region and --expected-mtime parse via allow_hyphen_values (not rejected as unknown flags).
    cargo_bin_cmd!("allaganeye")
        .args(["minimap", missing.to_str().unwrap(), "--region", "-1,22,534,392", "--expected-mtime", "-1"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("Error:"));
}
