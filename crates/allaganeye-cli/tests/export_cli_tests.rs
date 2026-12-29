//! Integration and unit tests for `allaganeye export` CLI and wire protocol
//! (port of `tests/test_export_cli.py` 40 + `tests/test_export_wire_protocol.py` 1).

use std::collections::BTreeMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::AtomicBool;

use allaganeye_cli::commands::export::{
    load_metadata_json, parse_indexes_csv, resolve_encoder_slots_from_metadata_with,
    run_export_with_runner, ExportOptions,
};
use allaganeye_core::error::AllaganEyeError;
use allaganeye_core::export::encoder::H264Encoder;
use allaganeye_core::export::pool::ExportMatch;
use allaganeye_core::export::schema::{ExportError, ExportSummary, ProgressEvent};
use allaganeye_core::ffmpeg_path::find_ffmpeg;
use assert_cmd::cargo::cargo_bin_cmd;
use predicates::prelude::*;
use serde_json::{json, Value};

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

fn write_meta(dir: &Path, payload: &Value) -> PathBuf {
    write_meta_named(dir, "metadata.json", payload)
}

fn default_meta(src: &Path) -> Value {
    json!({
        "schema_version": "1",
        "source": src.to_string_lossy(),
        "matches": [
            {"index": 0, "start_time": 0.0, "end_time": 10.0, "type": "match"},
            {"index": 1, "start_time": 10.0, "end_time": 20.0, "type": "match"},
        ],
        "system_info": {
            "gpu_vendors_available": ["nvidia"],
            "vendor_preference": ["nvidia", "amd", "intel"],
            "gpu": ["NVIDIA GeForce RTX 5090"],
        },
    })
}

fn base_opts(meta: Option<PathBuf>, out_dir: PathBuf) -> ExportOptions {
    ExportOptions {
        metadata_path: meta,
        stdin: false,
        output_dir: out_dir,
        codec: "h264".into(),
        concurrency: None,
        name_pattern: "{idx:03}_{type}_{start}.mp4".into(),
        quiet: true,
        json_mode: false,
        include: None,
        exclude: None,
    }
}

#[test]
fn export_positional_stdin_json_filters_slots_and_edited_zero_start() {
    let dir = tempfile::tempdir().unwrap();
    let src = make_source(dir.path());
    let meta_path = write_meta(dir.path(), &default_meta(&src));
    let cancel = AtomicBool::new(false);

    // 1. Positional metadata path + copy truncates to 1 slot + creates missing output dir
    let nested_out = dir.path().join("nested").join("out");
    let mut opts = base_opts(Some(meta_path.clone()), nested_out.clone());
    opts.codec = "copy".into();
    let mut out = Vec::new();
    let mut err = Vec::new();
    let mut saw_slots = 0usize;
    let mut dir_existed = false;
    let code = run_export_with_runner(
        &opts,
        &mut Cursor::new(Vec::<u8>::new()),
        &mut out,
        &mut err,
        &cancel,
        |matches, slots, cfg, _cb, _flag| {
            saw_slots = slots.len();
            dir_existed = cfg.output_dir.exists();
            assert_eq!(matches.len(), 2);
            Ok(ExportSummary { success: 2, failure: 0, skipped: 0, cancelled: false })
        },
    );
    assert_eq!(code, 0);
    assert_eq!(saw_slots, 1);
    assert!(dir_existed);

    // 2. --concurrency 2 caps h264 slots (RTX 5090 yields 3 NVENC slots -> capped to 2)
    let mut opts_c = base_opts(Some(meta_path.clone()), dir.path().to_path_buf());
    opts_c.concurrency = Some(2);
    let mut out = Vec::new();
    let mut err = Vec::new();
    let mut saw_slots = 0usize;
    let code = run_export_with_runner(
        &opts_c,
        &mut Cursor::new(Vec::<u8>::new()),
        &mut out,
        &mut err,
        &cancel,
        |_m, slots, _cfg, _cb, _flag| {
            saw_slots = slots.len();
            Ok(ExportSummary { success: 2, failure: 0, skipped: 0, cancelled: false })
        },
    );
    assert_eq!(code, 0);
    assert_eq!(saw_slots, 2);

    // 3. --stdin with non-ASCII UTF-8 source path round-trips cleanly
    let jp_dir = dir.path().join("録画");
    std::fs::create_dir_all(&jp_dir).unwrap();
    let jp_src = jp_dir.join("試合.mp4");
    std::fs::write(&jp_src, b"").unwrap();
    let stdin_payload = json!({
        "source": jp_src.to_string_lossy(),
        "matches": [{"index": 0, "start_time": 5.0, "end_time": 10.0, "type": "match", "edited": {"start_time": 0.0, "end_time": 7.5}}],
        "system_info": {"gpu_vendors_available": [], "vendor_preference": ["nvidia"], "gpu": []},
    })
    .to_string();
    let mut opts_stdin = base_opts(None, dir.path().to_path_buf());
    opts_stdin.stdin = true;
    opts_stdin.codec = "copy".into();
    let mut captured_src = PathBuf::new();
    let mut captured_matches: Vec<ExportMatch> = Vec::new();
    let code = run_export_with_runner(
        &opts_stdin,
        &mut Cursor::new(stdin_payload.into_bytes()),
        &mut Vec::new(),
        &mut Vec::new(),
        &cancel,
        |matches, _slots, cfg, _cb, _flag| {
            captured_src = cfg.source_video.to_path_buf();
            captured_matches = matches.to_vec();
            Ok(ExportSummary { success: 1, failure: 0, skipped: 0, cancelled: false })
        },
    );
    assert_eq!(code, 0);
    assert_eq!(captured_src, jp_src);
    assert_eq!(captured_matches[0].start, 0.0);
    assert_eq!(captured_matches[0].end, 7.5);

    // 4. --include / --exclude / type_override=skip / post_match unconditional exclusion + warnings + summary.skipped
    let filter_meta = write_meta(
        dir.path(),
        &json!({
            "schema_version": "1",
            "source": src.to_string_lossy(),
            "matches": [
                {"index": 1, "start_time": 0.0, "end_time": 10.0, "type": "match"},
                {"index": 2, "start_time": 10.0, "end_time": 20.0, "type": "match"},
                {"index": 3, "start_time": 20.0, "end_time": 30.0, "type": "match", "type_override": "skip"},
                {"index": 4, "start_time": 30.0, "end_time": 40.0, "type": "unknown", "post_match": true},
                {"index": 5, "start_time": 40.0, "end_time": 50.0, "type": "match"},
            ],
            "system_info": {"gpu_vendors_available": [], "vendor_preference": ["nvidia"], "gpu": []},
        }),
    );
    let mut opts_f = base_opts(Some(filter_meta), dir.path().to_path_buf());
    opts_f.quiet = false;
    opts_f.json_mode = true;
    opts_f.include = Some("1,2,3,4,99".into());
    opts_f.exclude = Some("2,88".into());
    let mut out = Vec::new();
    let mut err = Vec::new();
    let mut passed_idx = Vec::new();
    let code = run_export_with_runner(
        &opts_f,
        &mut Cursor::new(Vec::<u8>::new()),
        &mut out,
        &mut err,
        &cancel,
        |matches, _slots, _cfg, _cb, _flag| {
            passed_idx = matches.iter().map(|m| m.index).collect();
            Ok(ExportSummary { success: 1, failure: 0, skipped: 0, cancelled: false })
        },
    );
    assert_eq!(code, 0);
    assert_eq!(passed_idx, vec![1]);
    let stderr_s = String::from_utf8(err).unwrap();
    assert!(stderr_s.contains("warning: --include index 4 is a post-match trailing segment"));
    assert!(stderr_s.contains("warning: --include index(es) not found in matches: 99"));
    assert!(stderr_s.contains("warning: --exclude index(es) not found in matches: 88"));
    let out_lines: Vec<Value> = String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let last = out_lines.last().unwrap();
    assert_eq!(last["type"], "summary");
    assert_eq!(last["skipped"], 4);
}

#[test]
fn export_errors_exit_codes_text_progress_and_sandbox_preflight() {
    let dir = tempfile::tempdir().unwrap();
    let src = make_source(dir.path());
    let meta_path = write_meta(dir.path(), &default_meta(&src));
    let cancel = AtomicBool::new(false);

    // 1. Failure summary -> exit 1; Cancelled summary -> exit 130
    for (summary, expected_code) in [
        (ExportSummary { success: 0, failure: 2, skipped: 0, cancelled: false }, 1),
        (ExportSummary { success: 1, failure: 0, skipped: 0, cancelled: true }, 130),
    ] {
        let opts = base_opts(Some(meta_path.clone()), dir.path().to_path_buf());
        let code = run_export_with_runner(
            &opts,
            &mut Cursor::new(Vec::<u8>::new()),
            &mut Vec::new(),
            &mut Vec::new(),
            &cancel,
            |_, _, _, _, _| Ok(summary),
        );
        assert_eq!(code, expected_code);
    }

    // 2. Hard AllaganEyeError -> exit 3, clean stderr, NO summary in --json mode
    let mut opts_err = base_opts(Some(meta_path.clone()), dir.path().to_path_buf());
    opts_err.quiet = false;
    opts_err.json_mode = true;
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = run_export_with_runner(
        &opts_err,
        &mut Cursor::new(Vec::<u8>::new()),
        &mut out,
        &mut err,
        &cancel,
        |_, _, _, _, _| Err(AllaganEyeError::video_processing("ffmpeg boom")),
    );
    assert_eq!(code, 3);
    assert!(String::from_utf8(err).unwrap().contains("Error: ffmpeg boom"));
    let out_s = String::from_utf8(out).unwrap();
    assert!(!out_s.contains("\"summary\""));
    assert!(out_s.contains("\"type\":\"error\""));

    // 3. Text progress mode renders [OK], [FAIL], and [fallback]
    let mut opts_txt = base_opts(Some(meta_path.clone()), dir.path().to_path_buf());
    opts_txt.quiet = false;
    opts_txt.codec = "copy".into();
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = run_export_with_runner(
        &opts_txt,
        &mut Cursor::new(Vec::<u8>::new()),
        &mut out,
        &mut err,
        &cancel,
        |_, _, _, cb, _| {
            cb(ProgressEvent::fallback(0, "nvenc", "libx264", "init"));
            cb(ProgressEvent::result(0, Path::new("000_match.mp4"), 120, "libx264"));
            cb(ProgressEvent::error(
                1,
                &ExportError::new("encode_failed", "bad frame", Some("retry")),
            ));
            Ok(ExportSummary { success: 1, failure: 1, skipped: 0, cancelled: false })
        },
    );
    assert_eq!(code, 1);
    let out_txt = String::from_utf8(out).unwrap();
    assert!(out_txt.contains("[OK] match 000 -> "));
    assert!(out_txt.contains("000_match.mp4 (copy)"));
    let err_s = String::from_utf8(err).unwrap();
    assert!(err_s.contains("[fallback] match 000: nvenc -> libx264"));
    assert!(err_s.contains("[FAIL] match 001: bad frame"));

    // 4. Preflight sandbox & collision guards reject BEFORE mkdir/runner -> exit 5, NO summary
    let victim = dir.path().join("victim.mp4");
    std::fs::write(&victim, b"VICTIM").unwrap();
    for bad_pattern in [
        "../victim.mp4",
        "../../victim.mp4",
        "sub/../../victim.mp4",
        victim.to_str().unwrap(),
        "{type}.mp4",
    ] {
        let out_dir = dir.path().join("untouched_out");
        let mut opts_bad = base_opts(Some(meta_path.clone()), out_dir.clone());
        opts_bad.codec = "copy".into();
        opts_bad.name_pattern = bad_pattern.into();
        opts_bad.quiet = false;
        opts_bad.json_mode = true;
        let mut runner_called = false;
        let mut out = Vec::new();
        let code = run_export_with_runner(
            &opts_bad,
            &mut Cursor::new(Vec::<u8>::new()),
            &mut out,
            &mut Vec::new(),
            &cancel,
            |_, _, _, _, _| {
                runner_called = true;
                Ok(ExportSummary { success: 2, failure: 0, skipped: 0, cancelled: false })
            },
        );
        assert_eq!(code, 5, "pattern={bad_pattern}");
        assert!(!runner_called, "runner must not execute for pattern={bad_pattern}");
        assert!(!out_dir.exists(), "mkdir must not execute before sandbox for pattern={bad_pattern}");
        assert!(!String::from_utf8(out).unwrap().contains("\"summary\""));
    }

    // Escape via metadata {type} token + hitting source video + dotdot identity collision -> exit 5
    let escape_meta = write_meta_named(
        dir.path(),
        "escape.json",
        &json!({
            "source": src.to_string_lossy(),
            "matches": [{"index": 1, "start_time": 0.0, "end_time": 10.0, "type": "../../../victim"}],
            "system_info": {},
        }),
    );
    let mut opts_esc = base_opts(Some(escape_meta), dir.path().join("esc_out"));
    opts_esc.codec = "copy".into();
    assert_eq!(
        run_export_with_runner(
            &opts_esc,
            &mut Cursor::new(Vec::<u8>::new()),
            &mut Vec::new(),
            &mut Vec::new(),
            &cancel,
            |_, _, _, _, _| unreachable!("must reject before runner"),
        ),
        5
    );

    let mut opts_src = base_opts(Some(meta_path.clone()), dir.path().to_path_buf());
    opts_src.name_pattern = "in.mp4".into();
    opts_src.include = Some("0".into());
    assert_eq!(
        run_export_with_runner(
            &opts_src,
            &mut Cursor::new(Vec::<u8>::new()),
            &mut Vec::new(),
            &mut Vec::new(),
            &cancel,
            |_, _, _, _, _| unreachable!("must reject overwriting source"),
        ),
        5
    );

    let dotdot_meta = write_meta_named(
        dir.path(),
        "dotdot.json",
        &json!({
            "source": src.to_string_lossy(),
            "matches": [
                {"index": 0, "start_time": 0.0, "end_time": 10.0, "type": "sub/../clip"},
                {"index": 1, "start_time": 10.0, "end_time": 20.0, "type": "clip"},
            ],
            "system_info": {},
        }),
    );
    let mut opts_dd = base_opts(Some(dotdot_meta), dir.path().join("dd_out"));
    opts_dd.name_pattern = "{type}.mp4".into();
    assert_eq!(
        run_export_with_runner(
            &opts_dd,
            &mut Cursor::new(Vec::<u8>::new()),
            &mut Vec::new(),
            &mut Vec::new(),
            &cancel,
            |_, _, _, _, _| unreachable!("dotdot collision must fail preflight"),
        ),
        5
    );

    // 5. Validation errors -> exit 2 (bad codec, json+quiet, concurrency <= 0, invalid CSV, bad UTF-8 stdin, missing index, non-numeric start_time, missing source)
    assert!(parse_indexes_csv(Some("abc")).is_err());
    assert!(load_metadata_json(None, true, &mut Cursor::new(b"\xff\xfe\x00\x80not utf-8")).is_err());
    for mut bad_opts in [
        { let mut o = base_opts(Some(meta_path.clone()), dir.path().to_path_buf()); o.codec = "vp9".into(); o },
        { let mut o = base_opts(Some(meta_path.clone()), dir.path().to_path_buf()); o.json_mode = true; o.quiet = true; o },
        { let mut o = base_opts(Some(meta_path.clone()), dir.path().to_path_buf()); o.concurrency = Some(0); o },
        { let mut o = base_opts(Some(meta_path.clone()), dir.path().to_path_buf()); o.concurrency = Some(-1); o },
        { let mut o = base_opts(Some(meta_path.clone()), dir.path().to_path_buf()); o.include = Some("bad".into()); o },
        { let mut o = base_opts(None, dir.path().to_path_buf()); o.stdin = false; o },
        { let mut o = base_opts(Some(meta_path.clone()), dir.path().to_path_buf()); o.stdin = true; o },
    ] {
        let _ = &mut bad_opts;
        assert_eq!(
            run_export_with_runner(
                &bad_opts,
                &mut Cursor::new(Vec::<u8>::new()),
                &mut Vec::new(),
                &mut Vec::new(),
                &cancel,
                |_, _, _, _, _| unreachable!(),
            ),
            2
        );
    }

    // Invalid UTF-8 on --stdin -> exit 2
    let mut opts_utf8 = base_opts(None, dir.path().to_path_buf());
    opts_utf8.stdin = true;
    assert_eq!(
        run_export_with_runner(
            &opts_utf8,
            &mut Cursor::new(b"\xff\xfe\x00\x80not utf-8"),
            &mut Vec::new(),
            &mut Vec::new(),
            &cancel,
            |_, _, _, _, _| unreachable!(),
        ),
        2
    );

    // Missing index / non-numeric start_time -> exit 2
    for bad_payload in [
        json!({"source": src.to_string_lossy(), "matches": [{"start_time": 0.0, "end_time": 10.0}]}),
        json!({"source": src.to_string_lossy(), "matches": [{"index": 0, "start_time": "not-a-number", "end_time": 10.0}]}),
    ] {
        let p = write_meta(dir.path(), &bad_payload);
        let o = base_opts(Some(p), dir.path().to_path_buf());
        assert_eq!(
            run_export_with_runner(
                &o,
                &mut Cursor::new(Vec::<u8>::new()),
                &mut Vec::new(),
                &mut Vec::new(),
                &cancel,
                |_, _, _, _, _| unreachable!(),
            ),
            2
        );
    }
}

#[test]
fn export_help_mentions_1_based_indexes() {
    cargo_bin_cmd!("allaganeye")
        .args(["export", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("1-based"));

    // Fast CLI-level wiring checks for run_export (exit 0 empty plan + exit 2 validation).
    let dir = tempfile::tempdir().unwrap();
    let src = make_source(dir.path());
    let empty_meta = json!({"source": src.to_string_lossy(), "matches": []}).to_string();
    cargo_bin_cmd!("allaganeye")
        .args(["export", "--stdin", "--json", "-o", dir.path().to_str().unwrap()])
        .write_stdin(empty_meta.clone())
        .assert()
        .success()
        .stdout(predicate::str::contains("\"type\":\"summary\""));

    cargo_bin_cmd!("allaganeye")
        .args([
            "export",
            "--stdin",
            "-o",
            dir.path().to_str().unwrap(),
            "--concurrency",
            "-1",
        ])
        .write_stdin(empty_meta)
        .assert()
        .code(2)
        .stderr(predicate::str::contains("--concurrency must be >= 1, got -1"));
}

#[test]
fn export_wire_protocol_end_to_end_with_real_ffmpeg() {
    // Port of tests/test_export_wire_protocol.py (real subprocess + real ffmpeg mpeg4 -g 1 + --codec copy).
    let Ok(ffmpeg) = find_ffmpeg() else {
        return; // skip cleanly when ffmpeg is unavailable
    };
    let dir = tempfile::tempdir().unwrap();
    let video = dir.path().join("in.mp4");
    let gen_status = Command::new(&ffmpeg)
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=6:size=640x360:rate=30",
            "-pix_fmt",
            "yuv420p",
            "-c:v",
            "mpeg4",
            "-g",
            "1",
            video.to_str().unwrap(),
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("spawn ffmpeg for test video");
    assert!(gen_status.success(), "ffmpeg failed generating 6s test video");

    let out_dir = dir.path().join("out");
    std::fs::create_dir_all(&out_dir).unwrap();
    let metadata = json!({
        "source": video.to_string_lossy(),
        "matches": [
            {"index": 0, "start_time": 0.0, "end_time": 2.0, "type": "match"},
            {"index": 1, "start_time": 2.0, "end_time": 4.0, "type": "match"},
        ],
        "system_info": {
            "gpu_vendors_available": [],
            "vendor_preference": ["nvidia"],
            "gpu": [],
        },
    });

    let output = cargo_bin_cmd!("allaganeye")
        .args([
            "export",
            "--stdin",
            "--json",
            "--output-dir",
            out_dir.to_str().unwrap(),
            "--codec",
            "copy",
            "--name-pattern",
            "{idx:03}.mp4",
        ])
        .write_stdin(metadata.to_string())
        .assert()
        .success()
        .get_output()
        .clone();

    let stdout = String::from_utf8(output.stdout).unwrap();
    let events: Vec<Value> = stdout
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).expect("valid NDJSON line"))
        .collect();
    assert!(!events.is_empty());

    // Summary is the LAST line
    let summary = events.last().unwrap();
    assert_eq!(summary["type"], "summary");
    assert_eq!(summary["success"], 2);
    assert_eq!(summary["failure"], 0);
    assert_eq!(summary["skipped"], 0);
    assert_eq!(summary["cancelled"], false);

    // Every match_index has exactly 1 terminal result event and >= 1 preceding progress event
    let mut terminals: BTreeMap<u64, usize> = BTreeMap::new();
    for ev in &events {
        if matches!(ev["type"].as_str(), Some("result" | "error")) {
            let idx = ev["match_index"].as_u64().unwrap();
            *terminals.entry(idx).or_default() += 1;
        }
    }
    assert_eq!(terminals.get(&0), Some(&1));
    assert_eq!(terminals.get(&1), Some(&1));

    for idx in [0u64, 1u64] {
        let seq: Vec<&str> = events
            .iter()
            .filter(|e| e.get("match_index").and_then(Value::as_u64) == Some(idx))
            .map(|e| e["type"].as_str().unwrap())
            .collect();
        assert_eq!(seq.first(), Some(&"partial"), "partial must precede progress/result for match {idx}: {seq:?}");
        assert!(seq.contains(&"progress"), "missing progress for match {idx}: {seq:?}");
        let term = seq.iter().position(|&t| t == "result").unwrap();
        assert!(seq[1..term].iter().all(|&t| t == "progress"));
    }

    // Partial payload shape (announced before encoding starts)
    let partial_evs: Vec<&Value> = events.iter().filter(|e| e["type"] == "partial").collect();
    assert_eq!(partial_evs.len(), 2);
    for ev in partial_evs {
        let p = ev["path"].as_str().unwrap();
        assert!(p.contains(".allaganeye-part."), "unexpected partial path: {p}");
    }

    // Progress payload shape
    let progress_evs: Vec<&Value> = events.iter().filter(|e| e["type"] == "progress").collect();
    assert!(!progress_evs.is_empty());
    for ev in progress_evs {
        let pct = ev["percent"].as_f64().unwrap();
        assert!((0.0..=100.0).contains(&pct));
        assert!(!ev["stage"].as_str().unwrap().is_empty());
    }

    // Result payload shape + actual non-empty MP4 output files on disk
    let result_evs: Vec<&Value> = events.iter().filter(|e| e["type"] == "result").collect();
    assert_eq!(result_evs.len(), 2);
    for ev in result_evs {
        let out_path = PathBuf::from(ev["output_path"].as_str().unwrap());
        assert!(out_path.exists(), "missing output file {}", out_path.display());
        assert!(std::fs::metadata(&out_path).unwrap().len() > 0);
        assert!(ev["duration_ms"].as_u64().is_some());
        assert!(!ev["encoder_used"].as_str().unwrap().is_empty());
    }
}

#[test]
fn resolve_encoder_slots_probes_only_when_system_info_absent_and_h264() {
    use std::cell::Cell;
    use serde_json::Map;

    let absent = Map::new();
    let vendor_calls = Cell::new(0usize);
    let gpu_calls = Cell::new(0usize);
    let slots = resolve_encoder_slots_from_metadata_with(
        &absent,
        "h264",
        None,
        || {
            vendor_calls.set(vendor_calls.get() + 1);
            vec!["nvidia".into()]
        },
        || {
            gpu_calls.set(gpu_calls.get() + 1);
            vec!["NVIDIA GeForce RTX 4090".into()]
        },
    );
    assert_eq!((vendor_calls.get(), gpu_calls.get()), (1, 1));
    assert!(!slots.is_empty());
    assert_eq!(slots[0].encoder_kind, H264Encoder::Nvenc);

    // null system_info also probes, and skips GPU model probe when vendors are empty.
    let mut null_sys = Map::new();
    null_sys.insert("system_info".into(), Value::Null);
    let v_null = Cell::new(0usize);
    let g_null = Cell::new(0usize);
    let sw_slots = resolve_encoder_slots_from_metadata_with(
        &null_sys,
        "h264",
        None,
        || {
            v_null.set(v_null.get() + 1);
            vec![]
        },
        || {
            g_null.set(g_null.get() + 1);
            vec!["unused".into()]
        },
    );
    assert_eq!((v_null.get(), g_null.get()), (1, 0));
    assert_eq!(sw_slots.len(), 1);
    assert_eq!(sw_slots[0].encoder_kind, H264Encoder::Libx264);

    // Explicit empty, empty-object, and non-object system_info do NOT probe (CPU-only fallback).
    for sys_val in [
        json!({"gpu_vendors_available": [], "vendor_preference": ["nvidia"], "gpu": []}),
        json!({}),
        json!("junk"),
    ] {
        let mut present = Map::new();
        present.insert("system_info".into(), sys_val);
        let cpu_slots = resolve_encoder_slots_from_metadata_with(
            &present,
            "h264",
            None,
            || panic!("must not probe when system_info is present"),
            || panic!("must not probe when system_info is present"),
        );
        assert_eq!(cpu_slots.len(), 1);
        assert_eq!(cpu_slots[0].encoder_kind, H264Encoder::Libx264);
    }

    // codec=copy never probes even when system_info is absent.
    let copy_slots = resolve_encoder_slots_from_metadata_with(
        &absent,
        "copy",
        None,
        || panic!("must not probe for codec=copy"),
        || panic!("must not probe for codec=copy"),
    );
    assert_eq!(copy_slots.len(), 1);
}
