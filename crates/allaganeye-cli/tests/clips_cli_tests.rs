//! Integration and unit tests for `allaganeye clips` CLI
//! (port of `tests/test_clips_cli.py`, 53 tests).

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use allaganeye_cli::commands::clips::{
    event_missing_reason, guard_read_mtime_i64, run_clips_with_runner, ClipsOptions,
    DEFAULT_NAME_PATTERN,
};
use allaganeye_core::detection::metadata_writer::file_mtime_ms;
use allaganeye_core::export::pool::ExportMatch;
use allaganeye_core::export::schema::{ExportError, ExportSummary, ProgressEvent};
use assert_cmd::cargo::cargo_bin_cmd;
use predicates::prelude::*;
use serde_json::{json, Value};

fn default_events() -> Value {
    json!([
        {"signal_id": "ko_indicator", "timestamp": 200.0, "end": 201.5, "score": 0.9, "evidence": {"samples": 15}, "match_index": 1},
        {"signal_id": "assist_indicator", "timestamp": 203.0, "end": 204.5, "score": 0.8, "evidence": {"samples": 15}, "match_index": 1},
        {"signal_id": "ko_indicator", "timestamp": 700.0, "end": 701.5, "score": 0.95, "evidence": {"samples": 15}, "match_index": 2},
    ])
}

fn ranked_events() -> Value {
    json!([
        {"signal_id": "ko_indicator", "timestamp": 200.0, "end": 201.5, "score": 0.9, "evidence": {"samples": 15}, "match_index": 1},
        {"signal_id": "ko_indicator", "timestamp": 700.0, "end": 701.5, "score": 0.9, "evidence": {"samples": 15}, "match_index": 2},
        {"signal_id": "ko_indicator", "timestamp": 703.0, "end": 704.5, "score": 0.9, "evidence": {"samples": 15}, "match_index": 2},
    ])
}

fn write_meta(dir: &Path, name: &str, events: Value) -> (PathBuf, PathBuf) {
    let src = dir.join("recording.mp4");
    if !src.exists() {
        std::fs::write(&src, b"not a real video").unwrap();
    }
    let payload = json!({
        "schema_version": "1",
        "source": src.to_string_lossy(),
        "source_duration": 900.0,
        "matches": [
            {"index": 1, "start_time": 100.0, "end_time": 400.0},
            {"index": 2, "start_time": 500.0, "end_time": 800.0},
        ],
        "events": events,
    });
    let p = dir.join(name);
    std::fs::write(&p, serde_json::to_string(&payload).unwrap()).unwrap();
    (p, src)
}

fn opts_for(meta: PathBuf) -> ClipsOptions {
    ClipsOptions {
        metadata_path: meta,
        ..ClipsOptions::default()
    }
}

#[test]
fn clips_basic_copy_h264_margins_overwrite_json_and_exit_codes() {
    let dir = tempfile::tempdir().unwrap();
    let (md, src) = write_meta(dir.path(), "meta.json", default_events());
    let cancel = AtomicBool::new(false);

    // 1. Default copy: merges 200/203 into 1 clip, 700 into 2nd; 1 slot; reports (copy) not h264_nvenc
    let mut captured: Vec<ExportMatch> = Vec::new();
    let mut out_dir_seen = PathBuf::new();
    let mut slots_len = 0usize;
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = run_clips_with_runner(
        &opts_for(md.clone()),
        &mut out,
        &mut err,
        &cancel,
        |matches, slots, cfg, cb, _| {
            captured = matches.to_vec();
            out_dir_seen = cfg.output_dir.to_path_buf();
            slots_len = slots.len();
            assert_eq!(cfg.codec, "copy");
            assert_eq!(cfg.name_pattern, DEFAULT_NAME_PATTERN);
            assert_eq!(cfg.source_video, src);
            for m in matches {
                cb(ProgressEvent::result(
                    m.index,
                    &cfg.output_dir.join(format!("clip_{:03}.mp4", m.index)),
                    12,
                    "h264_nvenc",
                ));
            }
            Ok(ExportSummary { success: matches.len(), failure: 0, skipped: 0, cancelled: false })
        },
    );
    assert_eq!(code, 0);
    assert_eq!(out_dir_seen, dir.path().join("clips"));
    assert_eq!(slots_len, 1);
    assert_eq!(
        captured.iter().map(|m| (m.start, m.end, m.type_label.as_str())).collect::<Vec<_>>(),
        vec![(190.0, 214.5, "assist_ko"), (690.0, 711.5, "ko")]
    );
    let out_s = String::from_utf8(out).unwrap();
    assert!(out_s.contains("[OK] clip 001 00:03:10-00:03:34 assist_ko 24.5s -> "));
    assert!(out_s.contains("(copy)"));
    assert!(!out_s.contains("h264_nvenc"));
    let err_s = String::from_utf8(err).unwrap();
    assert!(err_s.contains("share a clip with other events"));
    assert!(!err_s.contains("outside every match"));

    // 2. Custom --pre/--post/--gap, -o override, --codec h264 --concurrency 2 (caps 3 NVENC slots -> 2), --concurrency 1 allowed, fallback/error lines
    let mut md_nv_val: Value = serde_json::from_str(&std::fs::read_to_string(&md).unwrap()).unwrap();
    md_nv_val["system_info"] = json!({
        "gpu_vendors_available": ["nvidia"],
        "vendor_preference": ["nvidia"],
        "gpu": ["NVIDIA GeForce RTX 5090"],
    });
    let md_nv = dir.path().join("meta_nv.json");
    std::fs::write(&md_nv, serde_json::to_string(&md_nv_val).unwrap()).unwrap();
    let custom_out = dir.path().join("custom");
    let mut opts_c = opts_for(md_nv.clone());
    opts_c.output_dir = Some(custom_out.clone());
    opts_c.pre = 2.0;
    opts_c.post = 3.0;
    opts_c.gap = 100.0;
    opts_c.codec = "h264".into();
    opts_c.concurrency = Some(2);
    let mut out = Vec::new();
    let mut err = Vec::new();
    let mut saw_first = (0.0, 0.0);
    let code = run_clips_with_runner(
        &opts_c,
        &mut out,
        &mut err,
        &cancel,
        |matches, slots, cfg, cb, _| {
            assert_eq!(cfg.output_dir, custom_out);
            assert_eq!(cfg.codec, "h264");
            assert_eq!(slots.len(), 2);
            saw_first = (matches[0].start, matches[0].end);
            cb(ProgressEvent::fallback(1, "nvenc", "libx264", "init"));
            cb(ProgressEvent::result(1, Path::new("clip_001.mp4"), 10, "libx264"));
            cb(ProgressEvent::error(2, &ExportError::new("encode_failed", "boom", None::<&str>)));
            Ok(ExportSummary { success: 1, failure: 1, skipped: 0, cancelled: false })
        },
    );
    assert_eq!(code, 1);
    assert_eq!(saw_first, (198.0, 207.5));
    assert!(String::from_utf8(out).unwrap().contains("(libx264)"));
    let err_s = String::from_utf8(err).unwrap();
    assert!(err_s.contains("[fallback] clip 001: nvenc -> libx264"));
    assert!(err_s.contains("[FAIL] clip 002: boom"));

    let mut opts_c1 = opts_for(md_nv);
    opts_c1.output_dir = Some(dir.path().join("custom1"));
    opts_c1.codec = "h264".into();
    opts_c1.concurrency = Some(1);
    opts_c1.quiet = true;
    let mut err_q = Vec::new();
    assert_eq!(
        run_clips_with_runner(&opts_c1, &mut Vec::new(), &mut err_q, &cancel, |m, slots, _, _, _| {
            assert_eq!(slots.len(), 1);
            Ok(ExportSummary { success: m.len(), failure: 0, skipped: 0, cancelled: false })
        }),
        0
    );
    assert!(err_q.is_empty());

    // 3. Existing clip protection (exit 5 without --overwrite; allowed with --overwrite)
    let existing = dir.path().join("clips").join("clip_001_assist_ko_03-10.mp4");
    std::fs::write(&existing, b"previous run").unwrap();
    let mut err = Vec::new();
    let code = run_clips_with_runner(
        &opts_for(md.clone()),
        &mut Vec::new(),
        &mut err,
        &cancel,
        |_, _, _, _, _| unreachable!("must not overwrite existing clip"),
    );
    assert_eq!(code, 5);
    assert!(String::from_utf8(err).unwrap().contains("--overwrite"));
    assert_eq!(std::fs::read(&existing).unwrap(), b"previous run");

    let mut opts_ow = opts_for(md.clone());
    opts_ow.overwrite = true;
    opts_ow.json_mode = true;
    let mut out = Vec::new();
    let code = run_clips_with_runner(
        &opts_ow,
        &mut out,
        &mut Vec::new(),
        &cancel,
        |matches, _, cfg, cb, _| {
            for m in matches {
                cb(ProgressEvent::result(
                    m.index,
                    &cfg.output_dir.join(format!("clip_{:03}.mp4", m.index)),
                    12,
                    "copy",
                ));
            }
            Ok(ExportSummary { success: matches.len(), failure: 0, skipped: 0, cancelled: false })
        },
    );
    assert_eq!(code, 0);
    let lines: Vec<Value> = String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(
        lines.iter().map(|l| l["type"].as_str().unwrap()).collect::<Vec<_>>(),
        vec!["result", "result", "summary"]
    );
    assert_eq!(lines[0]["match_index"], 1);
    assert_eq!(lines[2]["success"], 2);

    // 4. Cancel -> exit 130
    let mut opts_cancel = opts_for(md);
    opts_cancel.overwrite = true;
    let code = run_clips_with_runner(
        &opts_cancel,
        &mut Vec::new(),
        &mut Vec::new(),
        &cancel,
        |_, _, _, _, _| Ok(ExportSummary { success: 0, failure: 0, skipped: 0, cancelled: true }),
    );
    assert_eq!(code, 130);
}

#[test]
fn clips_validation_cas_sandbox_event_index_and_empty_plan() {
    let dir = tempfile::tempdir().unwrap();
    let (md, _) = write_meta(dir.path(), "meta.json", default_events());
    let cancel = AtomicBool::new(false);

    // 1. Validation failures: --json+--quiet -> 2; missing metadata / empty events / non-list matches -> 2
    let mut o_jq = opts_for(md.clone());
    o_jq.json_mode = true;
    o_jq.quiet = true;
    assert_eq!(run_clips_with_runner(&o_jq, &mut Vec::new(), &mut Vec::new(), &cancel, |_, _, _, _, _| unreachable!()), 2);
    assert_eq!(run_clips_with_runner(&opts_for(dir.path().join("nope.json")), &mut Vec::new(), &mut Vec::new(), &cancel, |_, _, _, _, _| unreachable!()), 2);

    let (md_empty, _) = write_meta(dir.path(), "empty.json", json!([]));
    let mut err = Vec::new();
    assert_eq!(run_clips_with_runner(&opts_for(md_empty), &mut Vec::new(), &mut err, &cancel, |_, _, _, _, _| unreachable!()), 2);
    assert!(String::from_utf8(err).unwrap().contains("has no events"));

    let (md_bad_m, _) = write_meta(dir.path(), "bad_m.json", default_events());
    let mut p: Value = serde_json::from_str(&std::fs::read_to_string(&md_bad_m).unwrap()).unwrap();
    p["matches"] = json!(1);
    std::fs::write(&md_bad_m, serde_json::to_string(&p).unwrap()).unwrap();
    let mut err = Vec::new();
    assert_eq!(run_clips_with_runner(&opts_for(md_bad_m), &mut Vec::new(), &mut err, &cancel, |_, _, _, _, _| unreachable!()), 2);
    assert!(String::from_utf8(err).unwrap().contains("'matches' must be a list, got int"));

    // 2. Malformed system_info tolerated cleanly
    let (md_sys, _) = write_meta(dir.path(), "sys.json", default_events());
    for bad_sys in [json!("junk"), json!({"gpu_vendors_available": 1}), json!({"gpu": [null]}), json!({"vendor_preference": "nvidia"})] {
        let mut payload: Value = serde_json::from_str(&std::fs::read_to_string(&md_sys).unwrap()).unwrap();
        payload["system_info"] = bad_sys;
        std::fs::write(&md_sys, serde_json::to_string(&payload).unwrap()).unwrap();
        let mut o = opts_for(md_sys.clone());
        o.output_dir = Some(dir.path().join("sys_out"));
        o.overwrite = true;
        assert_eq!(
            run_clips_with_runner(&o, &mut Vec::new(), &mut Vec::new(), &cancel, |m, _, _, _, _| {
                assert!(!m.is_empty());
                Ok(ExportSummary { success: m.len(), failure: 0, skipped: 0, cancelled: false })
            }),
            0
        );
    }

    // 3. Config validation errors (exit 5): negative/NaN/inf numbers, bad codec, concurrency < 1, name escape, event-index < 1, top < 1, event-index + window, mkdir blocker
    let blocker = dir.path().join("not-a-dir");
    std::fs::write(&blocker, b"x").unwrap();
    let bad_cases: Vec<ClipsOptions> = vec![
        { let mut o = opts_for(md.clone()); o.pre = -1.0; o },
        { let mut o = opts_for(md.clone()); o.post = f64::NAN; o },
        { let mut o = opts_for(md.clone()); o.gap = f64::INFINITY; o },
        { let mut o = opts_for(md.clone()); o.codec = "av1".into(); o },
        { let mut o = opts_for(md.clone()); o.concurrency = Some(0); o },
        { let mut o = opts_for(md.clone()); o.name_pattern = "../victim.mp4".into(); o },
        { let mut o = opts_for(md.clone()); o.event_indexes = vec![0]; o },
        { let mut o = opts_for(md.clone()); o.event_indexes = vec![-1]; o },
        { let mut o = opts_for(md.clone()); o.top = Some(0); o },
        { let mut o = opts_for(md.clone()); o.top = Some(-1); o },
        { let mut o = opts_for(md.clone()); o.window = Some(-1.0); o },
        { let mut o = opts_for(md.clone()); o.event_indexes = vec![1]; o.window = Some(10.0); o },
        { let mut o = opts_for(md.clone()); o.output_dir = Some(blocker.clone()); o },
    ];
    for case in bad_cases {
        let mut out = Vec::new();
        let mut err = Vec::new();
        let mut case_json = case.clone();
        case_json.json_mode = true;
        assert_eq!(
            run_clips_with_runner(&case, &mut Vec::new(), &mut err, &cancel, |_, _, _, _, _| unreachable!()),
            5
        );
        let mut err_j = Vec::new();
        assert_eq!(
            run_clips_with_runner(&case_json, &mut out, &mut err_j, &cancel, |_, _, _, _, _| unreachable!()),
            5
        );
        assert!(String::from_utf8(out).unwrap().contains("\"type\":\"error\""));
        assert!(err_j.is_empty());
    }

    // 4. --expected-mtime CAS match (exit 0) and mismatch (exit 6)
    let mtime = file_mtime_ms(&md).unwrap() as i64;
    let mut o_cas_ok = opts_for(md.clone());
    o_cas_ok.expected_mtime = Some(mtime);
    o_cas_ok.output_dir = Some(dir.path().join("cas_out"));
    assert_eq!(
        run_clips_with_runner(&o_cas_ok, &mut Vec::new(), &mut Vec::new(), &cancel, |m, _, _, _, _| {
            Ok(ExportSummary { success: m.len(), failure: 0, skipped: 0, cancelled: false })
        }),
        0
    );
    let mut o_cas_bad = opts_for(md.clone());
    o_cas_bad.expected_mtime = Some(1);
    let mut err = Vec::new();
    assert_eq!(
        run_clips_with_runner(&o_cas_bad, &mut Vec::new(), &mut err, &cancel, |_, _, _, _, _| unreachable!()),
        6
    );
    assert!(String::from_utf8(err).unwrap().contains("changed on disk"));
    assert_eq!(guard_read_mtime_i64(Some(10), Some(10), Some(11)).unwrap_err().exit_code(), 6);
    assert!(guard_read_mtime_i64(Some(10), Some(10), Some(10)).is_ok());

    // 5. --event-index single/merged/repeatable preserves original clip index; out-of-range -> 0 clips + summary
    for (req, expected) in [
        (vec![3], vec![(2usize, 690.0, 711.5)]),
        (vec![2], vec![(1usize, 190.0, 214.5)]),
        (vec![1, 3], vec![(1usize, 190.0, 214.5), (2usize, 690.0, 711.5)]),
    ] {
        let mut o = opts_for(md.clone());
        o.event_indexes = req;
        o.output_dir = Some(dir.path().join("ev_out"));
        let mut got = Vec::new();
        assert_eq!(
            run_clips_with_runner(&o, &mut Vec::new(), &mut Vec::new(), &cancel, |m, _, _, _, _| {
                got = m.iter().map(|x| (x.index, x.start, x.end)).collect();
                Ok(ExportSummary { success: m.len(), failure: 0, skipped: 0, cancelled: false })
            }),
            0
        );
        assert_eq!(got, expected);
    }

    // Outside-match event warning + 0-clip empty summary
    let (md_out, _) = write_meta(
        dir.path(),
        "outside.json",
        json!([{"signal_id": "ko_indicator", "timestamp": 50.0, "end": 51.0, "score": 0.9, "evidence": {}, "match_index": null}]),
    );
    let mut o_none = opts_for(md_out);
    let mut err = Vec::new();
    assert_eq!(
        run_clips_with_runner(&o_none, &mut Vec::new(), &mut err, &cancel, |_, _, _, _, _| unreachable!("no clips -> runner not called")),
        0
    );
    let err_s = String::from_utf8(err).unwrap();
    assert!(err_s.contains("outside every match"));
    assert!(err_s.contains("no clips to write (no events inside match intervals)"));
    o_none.json_mode = true;
    let mut out = Vec::new();
    assert_eq!(run_clips_with_runner(&o_none, &mut out, &mut Vec::new(), &cancel, |_, _, _, _, _| unreachable!()), 0);
    assert!(String::from_utf8(out).unwrap().contains("\"type\":\"summary\""));
}

#[test]
fn clips_rank_top_window_manual_range_and_missing_reason_diagnostics() {
    let dir = tempfile::tempdir().unwrap();
    let (md, _) = write_meta(dir.path(), "ranked.json", ranked_events());
    let cancel = AtomicBool::new(false);

    // 1. --rank orders 2-KO streak (700/703) ahead of solo KO (200), prints score=/rank=
    let mut o_rank = opts_for(md.clone());
    o_rank.rank = true;
    o_rank.output_dir = Some(dir.path().join("r_out"));
    let mut out = Vec::new();
    let mut got = Vec::new();
    let code = run_clips_with_runner(&o_rank, &mut out, &mut Vec::new(), &cancel, |m, _, cfg, cb, _| {
        got = m.iter().map(|x| (x.index, x.start)).collect();
        for x in m {
            cb(ProgressEvent::result(x.index, &cfg.output_dir.join(format!("{}.mp4", x.index)), 10, "copy"));
        }
        Ok(ExportSummary { success: m.len(), failure: 0, skipped: 0, cancelled: false })
    });
    assert_eq!(code, 0);
    assert_eq!(got, vec![(1, 690.0), (2, 190.0)]);
    let out_s = String::from_utf8(out).unwrap();
    assert!(out_s.contains("score="));
    assert!(out_s.contains("rank=1"));

    // 2. --top 1 keeps highest; --top 5 reports fewer available; --top 1 --event-index 2 keeps rank 1 highlight
    let mut o_top1 = opts_for(md.clone());
    o_top1.top = Some(1);
    o_top1.output_dir = Some(dir.path().join("t1"));
    let mut got = Vec::new();
    assert_eq!(
        run_clips_with_runner(&o_top1, &mut Vec::new(), &mut Vec::new(), &cancel, |m, _, _, _, _| {
            got = m.iter().map(|x| (x.index, x.start)).collect();
            Ok(ExportSummary { success: m.len(), failure: 0, skipped: 0, cancelled: false })
        }),
        0
    );
    assert_eq!(got, vec![(1, 690.0)]);

    let mut o_top5 = opts_for(md.clone());
    o_top5.rank = true;
    o_top5.top = Some(5);
    o_top5.output_dir = Some(dir.path().join("t5"));
    let mut err = Vec::new();
    assert_eq!(
        run_clips_with_runner(&o_top5, &mut Vec::new(), &mut err, &cancel, |m, _, _, _, _| {
            Ok(ExportSummary { success: m.len(), failure: 0, skipped: 0, cancelled: false })
        }),
        0
    );
    assert!(String::from_utf8(err).unwrap().contains("--top 5 requested, but only 2 clip(s) are available"));

    let mut o_top2 = opts_for(md.clone());
    o_top2.top = Some(2);
    o_top2.output_dir = Some(dir.path().join("t2"));
    let mut err_t2 = Vec::new();
    assert_eq!(
        run_clips_with_runner(&o_top2, &mut Vec::new(), &mut err_t2, &cancel, |m, _, _, _, _| {
            Ok(ExportSummary { success: m.len(), failure: 0, skipped: 0, cancelled: false })
        }),
        0
    );
    assert!(!String::from_utf8(err_t2).unwrap().contains("requested, but only"));

    let mut o_rank_ev = opts_for(md.clone());
    o_rank_ev.rank = true;
    o_rank_ev.top = Some(5);
    o_rank_ev.event_indexes = vec![2];
    o_rank_ev.output_dir = Some(dir.path().join("rev"));
    let mut err_rev = Vec::new();
    let mut got_span = Vec::new();
    assert_eq!(
        run_clips_with_runner(&o_rank_ev, &mut Vec::new(), &mut err_rev, &cancel, |m, _, _, _, _| {
            got_span = m.iter().map(|x| (x.index, x.start, x.end)).collect();
            Ok(ExportSummary { success: m.len(), failure: 0, skipped: 0, cancelled: false })
        }),
        0
    );
    assert_eq!(got_span, vec![(1, 690.0, 714.5)]);
    assert!(!String::from_utf8(err_rev).unwrap().contains("requested, but only"));

    // 3. --window 0 recomputes scores; stored highlights respected when --window omitted
    let mut o_win = opts_for(md.clone());
    o_win.rank = true;
    o_win.window = Some(0.0);
    o_win.pre = 0.0;
    o_win.post = 0.0;
    o_win.output_dir = Some(dir.path().join("win"));
    let mut got = Vec::new();
    assert_eq!(
        run_clips_with_runner(&o_win, &mut Vec::new(), &mut Vec::new(), &cancel, |m, _, _, _, _| {
            got = m.iter().map(|x| (x.index, x.start)).collect();
            Ok(ExportSummary { success: m.len(), failure: 0, skipped: 0, cancelled: false })
        }),
        0
    );
    assert_eq!(got, vec![(1, 200.0), (2, 700.0), (3, 703.0)]);

    let (md_stored, _) = write_meta(dir.path(), "stored_hl.json", ranked_events());
    let mut p: Value = serde_json::from_str(&std::fs::read_to_string(&md_stored).unwrap()).unwrap();
    p["highlights"] = json!([
        {"index": 1, "match_index": 1, "start": 200.0, "end": 201.5, "score": 0.99, "event_positions": [1], "signal_ids": ["ko_indicator"]},
        {"index": 2, "match_index": 2, "start": 700.0, "end": 704.5, "score": 0.10, "event_positions": [2, 3], "signal_ids": ["ko_indicator"]},
    ]);
    std::fs::write(&md_stored, serde_json::to_string(&p).unwrap()).unwrap();
    let mut o_st = opts_for(md_stored);
    o_st.rank = true;
    o_st.output_dir = Some(dir.path().join("st"));
    let mut got = Vec::new();
    assert_eq!(
        run_clips_with_runner(&o_st, &mut Vec::new(), &mut Vec::new(), &cancel, |m, _, _, _, _| {
            got = m.iter().map(|x| (x.index, x.start)).collect();
            Ok(ExportSummary { success: m.len(), failure: 0, skipped: 0, cancelled: false })
        }),
        0
    );
    assert_eq!(got, vec![(1, 190.0), (2, 690.0)]);

    // 4. Event-missing diagnostics: out-of-range, not-in-top, invalid event, zero-width, outside match, manual range excluded
    let mut o_oor = opts_for(md.clone());
    o_oor.event_indexes = vec![99];
    let mut err = Vec::new();
    assert_eq!(run_clips_with_runner(&o_oor, &mut Vec::new(), &mut err, &cancel, |_, _, _, _, _| unreachable!()), 0);
    assert!(String::from_utf8(err).unwrap().contains("--event-index (99) is out of range"));

    let mut o_not_top = opts_for(md.clone());
    o_not_top.rank = false;
    o_not_top.top = Some(1);
    o_not_top.event_indexes = vec![1];
    let mut err = Vec::new();
    assert_eq!(run_clips_with_runner(&o_not_top, &mut Vec::new(), &mut err, &cancel, |_, _, _, _, _| unreachable!()), 0);
    assert!(String::from_utf8(err).unwrap().contains("--event-index (1) is not among the top 1 clips"));

    // Direct event_missing_reason boundary checks (index=0, exact last index outside match, zero-len match, null/bad end, window-only rank)
    let diag_payload = json!({
        "matches": [
            {"index": 1, "start_time": 100.0, "end_time": 400.0},
            {"index": 2, "start_time": 500.0, "end_time": 500.0},
        ],
        "events": [
            {"signal_id": "ko_indicator", "timestamp": 200.0, "end": null, "match_index": 2},
            {"signal_id": "ko_indicator", "timestamp": 200.0, "end": "bad", "match_index": 1},
            {"signal_id": "ko_indicator", "timestamp": 200.0, "end": 201.0, "match_index": null},
            {"signal_id": "ko_indicator", "timestamp": 200.0, "end": 201.0, "match_index": 1, "clip_start": 200.0, "clip_end": 200.004},
        ],
    });
    let diag_map = diag_payload.as_object().unwrap();
    let diag_opts = ClipsOptions::default();
    assert!(event_missing_reason(diag_map, 0, &diag_opts).contains("is out of range"));
    assert!(event_missing_reason(diag_map, 1, &diag_opts).contains("outside any match interval"));
    assert!(event_missing_reason(diag_map, 2, &diag_opts).contains("does not point to a valid event"));
    assert!(event_missing_reason(diag_map, 3, &diag_opts).contains("outside any match interval"));
    let win_only_opts = ClipsOptions {
        window: Some(5.0),
        ..ClipsOptions::default()
    };
    assert!(event_missing_reason(diag_map, 4, &win_only_opts).contains("no positive-width clip"));

    // Invalid event (empty signal_id) -> not misreported as top
    let mut bad_ev = ranked_events();
    bad_ev[0]["signal_id"] = json!("");
    let (md_invev, _) = write_meta(dir.path(), "invev.json", bad_ev);
    let mut o_inv = opts_for(md_invev);
    o_inv.rank = true;
    o_inv.top = Some(1);
    o_inv.event_indexes = vec![1];
    let mut err = Vec::new();
    assert_eq!(run_clips_with_runner(&o_inv, &mut Vec::new(), &mut err, &cancel, |_, _, _, _, _| unreachable!()), 0);
    let err_s = String::from_utf8(err).unwrap();
    assert!(err_s.contains("does not point to a valid event"));
    assert!(!err_s.contains("not among the top"));

    // Zero-width manual range -> not misreported as top
    let mut zw_ev = ranked_events();
    zw_ev[0]["clip_start"] = json!(200.0);
    zw_ev[0]["clip_end"] = json!(200.004);
    let (md_zw, _) = write_meta(dir.path(), "zw.json", zw_ev);
    let mut o_zw = opts_for(md_zw);
    o_zw.rank = true;
    o_zw.top = Some(3);
    o_zw.event_indexes = vec![1];
    let mut err = Vec::new();
    assert_eq!(run_clips_with_runner(&o_zw, &mut Vec::new(), &mut err, &cancel, |_, _, _, _, _| unreachable!()), 0);
    let err_s = String::from_utf8(err).unwrap();
    assert!(err_s.contains("no positive-width clip inside its match interval"));
    assert!(!err_s.contains("not among the top"));

    // Manual range excluding same-highlight events -> notes on excluded events + specific --event-index note
    let (md_man, _) = write_meta(
        dir.path(),
        "manual_excl.json",
        json!([
            {"signal_id": "ko_indicator", "timestamp": 200.0, "end": 201.5, "score": 0.9, "evidence": {"samples": 15}, "match_index": 1, "clip_start": 190.0, "clip_end": 200.0},
            {"signal_id": "ko_indicator", "timestamp": 206.4, "end": 207.9, "score": 0.9, "evidence": {"samples": 15}, "match_index": 1},
        ]),
    );
    let mut pm: Value = serde_json::from_str(&std::fs::read_to_string(&md_man).unwrap()).unwrap();
    pm["highlights"] = json!([{
        "index": 1, "match_index": 1, "start": 190.0, "end": 200.0,
        "score": 0.9, "event_positions": [1, 2], "signal_ids": ["ko_indicator"],
    }]);
    std::fs::write(&md_man, serde_json::to_string(&pm).unwrap()).unwrap();
    let mut o_man = opts_for(md_man);
    o_man.rank = true;
    o_man.event_indexes = vec![1];
    o_man.output_dir = Some(dir.path().join("man_out"));
    let mut err = Vec::new();
    assert_eq!(
        run_clips_with_runner(&o_man, &mut Vec::new(), &mut err, &cancel, |m, _, _, _, _| {
            Ok(ExportSummary { success: m.len(), failure: 0, skipped: 0, cancelled: false })
        }),
        0
    );
    let err_s = String::from_utf8(err).unwrap();
    assert!(err_s.contains("fall outside the manual range"));
    assert!(err_s.contains("00:03:26"));
    assert!(err_s.contains("--event-index (1) is outside the manual range"));
    assert!(!err_s.contains("share a clip"));

    // Event 1 INSIDE manual range [190, 202] while event 2 (206.4) is excluded: no --event-index (1) excluded note!
    let (md_man_in, _) = write_meta(
        dir.path(),
        "manual_in.json",
        json!([
            {"signal_id": "ko_indicator", "timestamp": 200.0, "end": 201.5, "score": 0.9, "evidence": {"samples": 15}, "match_index": 1, "clip_start": 190.0, "clip_end": 202.0},
            {"signal_id": "ko_indicator", "timestamp": 206.4, "end": 207.9, "score": 0.9, "evidence": {"samples": 15}, "match_index": 1},
        ]),
    );
    let mut pmi: Value = serde_json::from_str(&std::fs::read_to_string(&md_man_in).unwrap()).unwrap();
    pmi["highlights"] = json!([{
        "index": 1, "match_index": 1, "start": 190.0, "end": 202.0,
        "score": 0.9, "event_positions": [1, 2], "signal_ids": ["ko_indicator"],
    }]);
    std::fs::write(&md_man_in, serde_json::to_string(&pmi).unwrap()).unwrap();
    let mut o_man_in = opts_for(md_man_in);
    o_man_in.rank = true;
    o_man_in.event_indexes = vec![1];
    o_man_in.output_dir = Some(dir.path().join("man_in_out"));
    let mut err_in = Vec::new();
    assert_eq!(
        run_clips_with_runner(&o_man_in, &mut Vec::new(), &mut err_in, &cancel, |m, _, _, _, _| {
            Ok(ExportSummary { success: m.len(), failure: 0, skipped: 0, cancelled: false })
        }),
        0
    );
    let err_in_s = String::from_utf8(err_in).unwrap();
    assert!(err_in_s.contains("fall outside the manual range"));
    assert!(!err_in_s.contains("--event-index (1) is outside the manual range"));

    // clip-plan-06: single-event highlight whose manual range excludes its own event -> empty signal_ids -> type 'clip' note
    let (md_self, _) = write_meta(
        dir.path(),
        "manual_self_excl.json",
        json!([
            {"signal_id": "ko_indicator", "timestamp": 205.0, "end": 206.5, "score": 0.9, "evidence": {"samples": 15}, "match_index": 1, "clip_start": 190.0, "clip_end": 200.0},
        ]),
    );
    let mut ps: Value = serde_json::from_str(&std::fs::read_to_string(&md_self).unwrap()).unwrap();
    ps["highlights"] = json!([{
        "index": 1, "match_index": 1, "start": 190.0, "end": 200.0,
        "score": 0.9, "event_positions": [1], "signal_ids": ["ko_indicator"],
    }]);
    std::fs::write(&md_self, serde_json::to_string(&ps).unwrap()).unwrap();
    let mut o_self = opts_for(md_self);
    o_self.rank = true;
    o_self.output_dir = Some(dir.path().join("self_excl_out"));
    let mut err_self = Vec::new();
    assert_eq!(
        run_clips_with_runner(&o_self, &mut Vec::new(), &mut err_self, &cancel, |m, _, _, _, _| {
            assert_eq!(m[0].type_label, "clip");
            Ok(ExportSummary { success: m.len(), failure: 0, skipped: 0, cancelled: false })
        }),
        0
    );
    let err_self_s = String::from_utf8(err_self).unwrap();
    assert!(err_self_s.contains("fall outside the manual range"));
    assert!(err_self_s.contains("all 1 event(s)"));
    assert!(err_self_s.contains("using type 'clip'"));
}

#[test]
fn clips_cli_binary_wiring_checks() {
    let dir = tempfile::tempdir().unwrap();
    let (md, _) = write_meta(dir.path(), "bin_meta.json", default_events());

    cargo_bin_cmd!("allaganeye")
        .args(["clips", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("clip_{idx:03}_{type}_{start}.mp4"));

    // Negative --pre, --event-index 0, --top 0, --codec av1 -> exit 5 through clap allow_hyphen_values
    cargo_bin_cmd!("allaganeye")
        .args(["clips", md.to_str().unwrap(), "--pre", "-1"])
        .assert()
        .code(5)
        .stderr(predicate::str::contains("--pre must be a finite number >= 0"));

    cargo_bin_cmd!("allaganeye")
        .args(["clips", md.to_str().unwrap(), "--event-index", "99", "--json"])
        .assert()
        .success()
        .stdout(predicate::str::contains("\"type\":\"summary\""));
}
