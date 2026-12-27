//! Integration and unit tests for `allaganeye clips` CLI
//! (port of `tests/test_clips_cli.py`, 53 tests).

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use allaganeye_cli::commands::clips::{
    event_missing_reason, guard_read_mtime_i64, run_clips_with_runner, run_clips_with_runners,
    ClipsOptions, DEFAULT_NAME_PATTERN,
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

#[test]
fn clips_digest_and_video_options_validation_output_locked_and_binary_e2e() {
    let dir = tempfile::tempdir().unwrap();
    let (md, _src) = write_meta(dir.path(), "digest_meta.json", default_events());
    let cancel = AtomicBool::new(false);

    // 1. Validation failures (all exit 5 before creating output dir or spawning FFmpeg)
    let bad_cases: Vec<fn(&mut ClipsOptions)> = vec![
        |o| { o.codec = "copy".into(); o.resolution = "720p".into(); },
        |o| { o.codec = "copy".into(); o.fps = "30".into(); },
        |o| { o.codec = "h264".into(); o.resolution = "4k".into(); },
        |o| { o.codec = "h264".into(); o.fps = "120".into(); },
        |o| { o.digest = false; o.digest_name = Some("digest.mp4".into()); },
        |o| { o.digest = false; o.digest_order = Some("chronological".into()); },
        |o| { o.digest = false; o.keep_clips = true; },
        |o| { o.digest = true; o.digest_order = Some("random".into()); },
        |o| { o.digest = true; o.digest_name = Some("sub/digest.mp4".into()); },
        |o| { o.digest = true; o.digest_name = Some("digest.mkv".into()); },
        |o| { o.digest = true; o.digest_name = Some("bad\nname.mp4".into()); },
        |o| { o.digest = true; o.digest_name = Some("bad\rname.mp4".into()); },
        |o| { o.digest = true; o.keep_clips = true; o.name_pattern = "bad\n_{idx:03}.mp4".into(); },
        |o| { o.digest = true; o.keep_clips = true; o.name_pattern = "a/../clip_{idx:03}.mp4".into(); },
        |o| { o.digest = true; o.keep_clips = true; o.name_pattern = "clip_{idx:03}.mp4".into(); o.digest_name = Some("clip_001.mp4".into()); },
    ];
    for (idx, mutate) in bad_cases.iter().enumerate() {
        let mut o = opts_for(md.clone());
        o.output_dir = Some(dir.path().join(format!("should_not_exist_{idx}")));
        mutate(&mut o);
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = run_clips_with_runners(
            &o, &mut out, &mut err, &cancel,
            |_, _, _, _, _| panic!("pool runner must not run on case {idx}"),
            |_, _, _, _, _| panic!("digest runner must not run on case {idx}"),
        );
        assert_eq!(code, 5, "case {idx}: stderr={}", String::from_utf8_lossy(&err));
        assert!(!o.output_dir.as_ref().unwrap().exists(), "case {idx}: output_dir must not be created");
    }

    // 2. Existing digest without --overwrite returns exit 5 with verbatim ALREADY_EXISTS_MARKER string
    let out_dir = dir.path().join("d_out");
    std::fs::create_dir_all(&out_dir).unwrap();
    let digest_file = out_dir.join("digest.mp4");
    std::fs::write(&digest_file, b"existing").unwrap();
    let mut o_exist = opts_for(md.clone());
    o_exist.output_dir = Some(out_dir.clone());
    o_exist.digest = true;
    let mut err_exist = Vec::new();
    let code = run_clips_with_runners(
        &o_exist, &mut Vec::new(), &mut err_exist, &cancel,
        |_, _, _, _, _| panic!("unexpected"),
        |_, _, _, _, _| panic!("unexpected"),
    );
    assert_eq!(code, 5);
    let err_s = String::from_utf8(err_exist).unwrap();
    assert!(err_s.contains("1 clip output(s) already exist (e.g. "));
    assert!(err_s.contains("); pass --overwrite to replace them, or choose another --output-dir."));

    // 3. --overwrite with directory at digest path emits output.locked WireEvent::Error + summary -> exit 1
    let locked_dir = dir.path().join("locked_out");
    std::fs::create_dir_all(locked_dir.join("digest.mp4")).unwrap();
    let mut o_lock = opts_for(md.clone());
    o_lock.output_dir = Some(locked_dir);
    o_lock.digest = true;
    o_lock.overwrite = true;
    o_lock.json_mode = true;
    let mut out_lock = Vec::new();
    let code = run_clips_with_runners(
        &o_lock, &mut out_lock, &mut Vec::new(), &cancel,
        |_, _, _, _, _| panic!("unexpected"),
        |matches, slots, cfg, cb, flag| {
            allaganeye_core::export::digest::export_digest_with_hooks(
                matches, slots, cfg, std::ffi::OsStr::new("ffmpeg"), cb, flag,
                |_, _, _, _, _| panic!("Stage 1 must not run"),
                |_, _, _, _, _| panic!("Stage 2 must not run"),
            )
        },
    );
    assert_eq!(code, 1);
    let lines: Vec<Value> = String::from_utf8(out_lock)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines[0]["type"], "error");
    assert_eq!(lines[0]["match_index"], 0);
    assert_eq!(lines[0]["error_kind"], "output.locked");
    assert_eq!(lines[1]["type"], "summary");
    assert_eq!(lines[1]["failure"], 1);

    // 4. Digest score ordering without --rank uses resolve_highlights & preserves clip.index
    //    (clip 2 has higher score than clip 1, so score order [2, 1] differs from chronological [1, 2])
    let score_events = json!([
        {"signal_id": "assist_indicator", "timestamp": 200.0, "end": 201.0, "score": 0.5, "evidence": {"samples": 15}, "match_index": 1},
        {"signal_id": "ko_indicator", "timestamp": 700.0, "end": 701.5, "score": 0.95, "evidence": {"samples": 15}, "match_index": 2},
        {"signal_id": "ko_indicator", "timestamp": 703.0, "end": 704.5, "score": 0.95, "evidence": {"samples": 15}, "match_index": 2},
    ]);
    let (md_score, _) = write_meta(dir.path(), "score_meta.json", score_events);
    let mut o_ok = opts_for(md_score);
    o_ok.output_dir = Some(dir.path().join("fmt_out"));
    o_ok.codec = "h264".into();
    o_ok.resolution = "720p".into();
    o_ok.fps = "30".into();
    o_ok.digest = true;
    o_ok.digest_order = Some("score".into());
    o_ok.digest_name = Some("hi_{codec}_{resolution}.mp4".into());
    let mut out_ok = Vec::new();
    let mut err_ok = Vec::new();
    let code_ok = run_clips_with_runners(
        &o_ok, &mut out_ok, &mut err_ok, &cancel,
        |_, _, _, _, _| panic!("unexpected"),
        |matches, _slots, cfg, cb, _| {
            assert_eq!(matches.iter().map(|m| m.index).collect::<Vec<_>>(), vec![2, 1]);
            assert!(matches[0].video_filter.as_deref().unwrap().starts_with("fps=30,scale='min(1280,iw)'"));
            assert!(cfg.digest_path.ends_with("hi_h264_720p.mp4"));
            cb(ProgressEvent::result(0, cfg.digest_path, 42, "concat_copy"));
            Ok(ExportSummary { success: 1, failure: 0, skipped: 0, cancelled: false })
        },
    );
    assert_eq!(code_ok, 0);
    let out_ok_s = String::from_utf8(out_ok).unwrap();
    assert!(out_ok_s.contains("[OK] digest 45.5s -> "), "got: {out_ok_s}");
    assert!(out_ok_s.contains("(h264, 720p, 30fps)"), "got: {out_ok_s}");

    let mut err_fail = Vec::new();
    let code_fail = run_clips_with_runners(
        &o_ok, &mut Vec::new(), &mut err_fail, &cancel,
        |_, _, _, _, _| panic!("unexpected"),
        |_m, _s, _cfg, cb, _| {
            cb(ProgressEvent::error(0, &ExportError::new("ffmpeg.exit_failed", "boom", None::<&str>)));
            Ok(ExportSummary { success: 0, failure: 1, skipped: 0, cancelled: false })
        },
    );
    assert_eq!(code_fail, 1);
    let err_fail_s = String::from_utf8(err_fail).unwrap();
    assert!(err_fail_s.contains("[FAIL] digest -> ") && err_fail_s.contains("hi_h264_720p.mp4: boom"));

    // 5. 0-clip --digest exits 0 with summary and creates no file; invalid --digest-name still exits 5
    let mut o_zero_bad = opts_for(md.clone());
    o_zero_bad.output_dir = Some(dir.path().join("zero_bad"));
    o_zero_bad.digest = true;
    o_zero_bad.digest_name = Some("bad.mkv".into());
    o_zero_bad.event_indexes = vec![99];
    assert_eq!(
        run_clips_with_runners(
            &o_zero_bad, &mut Vec::new(), &mut Vec::new(), &cancel,
            |_, _, _, _, _| panic!("unexpected"),
            |_, _, _, _, _| panic!("unexpected"),
        ),
        5
    );
    let mut o_zero = opts_for(md.clone());
    o_zero.output_dir = Some(dir.path().join("zero_out"));
    o_zero.digest = true;
    o_zero.event_indexes = vec![99];
    o_zero.json_mode = true;
    let mut out_zero = Vec::new();
    assert_eq!(
        run_clips_with_runners(
            &o_zero, &mut out_zero, &mut Vec::new(), &cancel,
            |_, _, _, _, _| panic!("unexpected"),
            |_, _, _, _, _| panic!("unexpected"),
        ),
        0
    );
    assert!(String::from_utf8(out_zero).unwrap().contains("\"type\":\"summary\""));
    assert!(!o_zero.output_dir.unwrap().exists());

    // 6. Real binary E2E: synthetic video -> `allaganeye clips --digest --codec h264 --resolution 720p --fps 30 --json`
    let Ok(ffmpeg) = allaganeye_core::ffmpeg_path::find_ffmpeg() else {
        return;
    };
    let has_x264 = std::process::Command::new(&ffmpeg)
        .args(["-hide_banner", "-encoders"])
        .output()
        .is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).contains("libx264"));
    if !has_x264 {
        return;
    }
    let real_src = dir.path().join("real_src.mp4");
    let st = std::process::Command::new(&ffmpeg)
        .args([
            "-hide_banner", "-loglevel", "error", "-y",
            "-f", "lavfi", "-i", "testsrc2=size=1280x720:rate=60:duration=4",
            "-f", "lavfi", "-i", "anullsrc=r=48000:cl=stereo",
            "-t", "4", "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p", "-c:a", "aac",
        ])
        .arg(&real_src)
        .status()
        .unwrap();
    assert!(st.success());
    let real_meta = dir.path().join("real_meta.json");
    let payload = json!({
        "schema_version": "1",
        "source": real_src.to_string_lossy(),
        "source_duration": 4.0,
        "source_fps": 60.0,
        "matches": [{"index": 1, "start_time": 0.0, "end_time": 4.0}],
        "events": [
            {"signal_id": "ko_indicator", "timestamp": 0.5, "end": 0.8, "score": 0.9, "evidence": {"samples": 15}, "match_index": 1},
            {"signal_id": "ko_indicator", "timestamp": 3.0, "end": 3.3, "score": 0.95, "evidence": {"samples": 15}, "match_index": 1},
        ],
    });
    std::fs::write(&real_meta, serde_json::to_string(&payload).unwrap()).unwrap();
    let real_out = dir.path().join("real_digest_out");
    let assert = cargo_bin_cmd!("allaganeye")
        .args([
            "clips",
            real_meta.to_str().unwrap(),
            "-o", real_out.to_str().unwrap(),
            "--pre", "0.2", "--post", "0.2",
            "--codec", "h264", "--resolution", "720p", "--fps", "30",
            "--digest", "--digest-name", "bin_{codec}_{resolution}.mp4",
            "--digest-order", "chronological",
            "--json",
        ])
        .assert()
        .success();
    let stdout = String::from_utf8(assert.get_output().stdout.clone()).unwrap();
    assert!(stdout.contains("\"encoder_used\":\"concat_copy\""));
    assert!(stdout.contains("\"match_index\":0"));
    assert!(stdout.contains("\"stage\":\"concat\""));
    let digest_out = real_out.join("bin_h264_720p.mp4");
    assert!(digest_out.exists());
    let leftovers: Vec<_> = std::fs::read_dir(&real_out)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().starts_with(".allaganeye-part."))
        .collect();
    assert!(leftovers.is_empty(), "leftover partials: {leftovers:?}");
    if let Ok(ffprobe) = allaganeye_core::ffmpeg_path::find_ffprobe() {
        let p = std::process::Command::new(ffprobe)
            .args(["-v", "error", "-show_entries", "stream=codec_type,width,height,avg_frame_rate", "-of", "json"])
            .arg(&digest_out)
            .output()
            .unwrap();
        assert!(p.status.success());
        let pv: Value = serde_json::from_slice(&p.stdout).unwrap();
        let streams = pv["streams"].as_array().unwrap();
        assert!(streams.iter().any(|s| s["codec_type"] == "audio"));
        let vs = streams.iter().find(|s| s["codec_type"] == "video").unwrap();
        assert_eq!(vs["width"], 1280);
        assert_eq!(vs["height"], 720);
        let rate = vs["avg_frame_rate"].as_str().unwrap();
        let fps = match rate.split_once('/') {
            Some((n, d)) => n.parse::<f64>().unwrap() / d.parse::<f64>().unwrap(),
            None => rate.parse::<f64>().unwrap(),
        };
        assert!((fps - 30.0).abs() < 0.5, "expected ~30fps, got {fps} ({rate})");
    }
}
