//! Unit and property tests for `export::pool`
//! (port of `tests/test_export_pool.py`, 31 test behaviors + mutation boundaries).

use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use allaganeye_core::error::ErrorKind;
use allaganeye_core::export::encoder::{EncoderSlot, H264Encoder};
use allaganeye_core::export::ffmpeg_runner::{ExportAttemptRequest, FallbackCb, ProgressCb};
use allaganeye_core::export::pool::{
    export_matches, export_matches_with, export_matches_with_hooks, export_matches_with_platform,
    format_filename, format_filename_with_date, format_start_for_filename, identity_key,
    identity_key_for, is_reserved_partial_filename, resolve_output_path, resolve_output_paths,
    resolve_output_paths_for, verify_written_identity, ExportMatch, ExportPoolConfig,
};
use allaganeye_core::export::schema::{ExportError, ExportResult, ProgressEvent};
use proptest::prelude::*;
use tempfile::TempDir;

fn make_matches(n: usize) -> Vec<ExportMatch> {
    (0..n)
        .map(|i| ExportMatch {
            index: i,
            start: (i * 10) as f64,
            end: ((i + 1) * 10) as f64,
            type_label: "match".to_string(),
            video_filter: None,
        })
        .collect()
}

fn make_pair(a: &str, b: &str) -> Vec<ExportMatch> {
    vec![
        ExportMatch {
            index: 0,
            start: 0.0,
            end: 10.0,
            type_label: a.to_string(),
            video_filter: None,
        },
        ExportMatch {
            index: 1,
            start: 10.0,
            end: 20.0,
            type_label: b.to_string(),
            video_filter: None,
        },
    ]
}

fn make_slots(n: usize) -> Vec<EncoderSlot> {
    (0..n)
        .map(|i| EncoderSlot {
            slot_index: i,
            encoder_kind: H264Encoder::Libx264,
            display_label: format!("libx264#{i}"),
        })
        .collect()
}

fn ok_result(req: &ExportAttemptRequest<'_>) -> Result<ExportResult, ExportError> {
    Ok(ExportResult {
        match_index: 0,
        output_path: req.output.to_path_buf(),
        duration_ms: 10,
        encoder_used: "libx264".to_string(),
        fallback_from: None,
    })
}

fn explode(
    _req: &ExportAttemptRequest<'_>,
    _p: &mut ProgressCb<'_>,
    _fb: Option<&mut FallbackCb<'_>>,
    _cancel: &AtomicBool,
) -> Result<ExportResult, ExportError> {
    panic!("attempt runner must not be reached for a rejected pattern");
}

// --- Filename & timestamp formatting ---

#[test]
fn format_start_and_filename_tokens_match_gui() {
    for (secs, expected) in [
        (0.0, "00-00"),
        (5.0, "00-05"),
        (65.0, "01-05"),
        (915.5, "15-15"),
        (3599.0, "59-59"),
        (3600.0, "1-00-00"),
        (5021.5, "1-23-41"),
        (-10.0, "00-00"),
        (f64::NAN, "00-00"),
        (f64::INFINITY, "00-00"),
    ] {
        assert_eq!(format_start_for_filename(secs), expected);
    }

    let m = ExportMatch {
        index: 3,
        start: 5021.5,
        end: 5100.0,
        type_label: "fl".to_string(),
        video_filter: None,
    };
    assert_eq!(
        format_filename_with_date(&m, "{date}_{idx:03}_{idx}_{type}_{start}.mp4", "2026-12-22"),
        "2026-12-22_003_3_fl_1-23-41.mp4"
    );
    let rendered_live = format_filename(&m, "{date}_{idx:03}.mp4");
    assert_eq!(rendered_live.len(), "YYYY-MM-DD_003.mp4".len());
    assert!(rendered_live.ends_with("_003.mp4"));
}

// --- Concurrency, cancel, partial failure, empty queue/slots ---

#[test]
fn runs_n_workers_in_parallel_and_emits_events() {
    let tmp = TempDir::new().unwrap();
    let cfg = ExportPoolConfig {
        source_video: &tmp.path().join("in.mp4"),
        output_dir: tmp.path(),
        codec: "h264",
        name_pattern: "{idx:03}.mp4",
    };

    let in_flight = AtomicUsize::new(0);
    let max_in_flight = AtomicUsize::new(0);
    let events: Mutex<Vec<ProgressEvent>> = Mutex::new(Vec::new());
    let cancel = AtomicBool::new(false);

    let summary = export_matches_with(
        &make_matches(10),
        &make_slots(3),
        &cfg,
        |ev| events.lock().unwrap().push(ev),
        &cancel,
        |req, progress, fallback, _| {
            let cur = in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            max_in_flight.fetch_max(cur, Ordering::SeqCst);
            progress(50.0, "encoding");
            if req.start == 0.0 {
                if let Some(fb) = fallback {
                    fb(H264Encoder::Nvenc, H264Encoder::Libx264, "nvenc failed");
                }
            }
            std::thread::sleep(Duration::from_millis(40));
            in_flight.fetch_sub(1, Ordering::SeqCst);
            ok_result(req)
        },
    )
    .unwrap();

    assert_eq!(summary.success, 10);
    assert_eq!(summary.failure, 0);
    assert!(!summary.cancelled);
    assert!(max_in_flight.load(Ordering::SeqCst) <= 3);
    assert!(max_in_flight.load(Ordering::SeqCst) >= 2);
    let evs = events.into_inner().unwrap();
    assert!(evs.iter().any(|e| e.payload()["type"] == "progress"));
    assert!(evs.iter().any(|e| e.payload()["type"] == "fallback"));
    assert_eq!(
        evs.iter()
            .filter(|e| e.payload()["type"] == "result")
            .count(),
        10
    );
}

#[test]
fn cancel_stops_remaining_and_marks_true_even_when_queue_empty() {
    let tmp = TempDir::new().unwrap();
    let cfg = ExportPoolConfig {
        source_video: &tmp.path().join("in.mp4"),
        output_dir: tmp.path(),
        codec: "h264",
        name_pattern: "{idx:03}.mp4",
    };

    // Cancel mid-run stops remaining items
    let started = AtomicUsize::new(0);
    let cancel = AtomicBool::new(false);
    let summary = export_matches_with(
        &make_matches(20),
        &make_slots(2),
        &cfg,
        |_| {},
        &cancel,
        |req, _, _, c| {
            let n = started.fetch_add(1, Ordering::SeqCst) + 1;
            if n == 2 {
                c.store(true, Ordering::Release);
            }
            std::thread::sleep(Duration::from_millis(20));
            if c.load(Ordering::Acquire) {
                return Err(ExportError::new("cancelled", "user", None::<&str>));
            }
            ok_result(req)
        },
    )
    .unwrap();
    assert!(summary.cancelled);
    assert!(summary.success + summary.failure < 20);

    // Codex review #3: cancel set after last item dequeued still reports cancelled=true
    let done = AtomicUsize::new(0);
    let cancel2 = AtomicBool::new(false);
    let summary2 = export_matches_with(
        &make_matches(3),
        &make_slots(1),
        &cfg,
        |_| {},
        &cancel2,
        |req, _, _, c| {
            if done.fetch_add(1, Ordering::SeqCst) + 1 == 3 {
                c.store(true, Ordering::Release);
            }
            ok_result(req)
        },
    )
    .unwrap();
    assert_eq!(summary2.success, 3);
    assert!(summary2.cancelled);

    // Worker returning ExportError(kind="cancelled") without cancel_flag also sets summary.cancelled
    let cancel3 = AtomicBool::new(false);
    let summary3 = export_matches_with(
        &make_matches(1),
        &make_slots(1),
        &cfg,
        |_| {},
        &cancel3,
        |_, _, _, _| Err(ExportError::new("cancelled", "worker cancelled", None::<&str>)),
    )
    .unwrap();
    assert_eq!(summary3.failure, 1);
    assert!(summary3.cancelled);
}

#[test]
fn partial_failure_continues_and_empty_queue_or_slots_handled() {
    let tmp = TempDir::new().unwrap();
    let cfg = ExportPoolConfig {
        source_video: &tmp.path().join("in.mp4"),
        output_dir: tmp.path(),
        codec: "h264",
        name_pattern: "{idx:03}.mp4",
    };
    let cancel = AtomicBool::new(false);

    // Partial failure
    let summary = export_matches_with(
        &make_matches(5),
        &make_slots(2),
        &cfg,
        |_| {},
        &cancel,
        |req, _, _, _| {
            if req.start == 10.0 {
                Err(ExportError::new("ffmpeg.exit_failed", "boom", None::<&str>))
            } else {
                ok_result(req)
            }
        },
    )
    .unwrap();
    assert_eq!(summary.success, 4);
    assert_eq!(summary.failure, 1);
    assert!(!summary.cancelled);

    // Empty queue -> zero summary
    let empty_summary =
        export_matches_with(&[], &make_slots(3), &cfg, |_| {}, &cancel, explode).unwrap();
    assert_eq!(empty_summary.success, 0);
    assert_eq!(empty_summary.failure, 0);
    assert!(!empty_summary.cancelled);

    // Empty slots -> exit 5 ConfigValidationError
    let err = export_matches_with(&make_matches(1), &[], &cfg, |_| {}, &cancel, explode)
        .unwrap_err();
    assert_eq!(err.exit_code(), ErrorKind::ConfigValidation.exit_code());
}

// --- B1 Sandbox, Windows name rules, reserved names, identity folding ---

#[test]
fn sandbox_rejects_traversal_absolute_type_escape_source_and_reserved_partials() {
    let tmp = TempDir::new().unwrap();
    let out_dir = tmp.path().join("out");
    fs::create_dir(&out_dir).unwrap();
    let source = tmp.path().join("in.mp4");
    fs::write(&source, b"SOURCE").unwrap();
    let cancel = AtomicBool::new(false);

    // Parent traversals & output_dir itself
    for pat in [
        "../victim.mp4",
        "../../victim.mp4",
        "sub/../../victim.mp4",
        "{idx:03}/../../victim.mp4",
        ".",
    ] {
        let cfg = ExportPoolConfig {
            source_video: &source,
            output_dir: &out_dir,
            codec: "h264",
            name_pattern: pat,
        };
        let err = export_matches_with(&make_matches(1), &make_slots(1), &cfg, |_| {}, &cancel, explode)
            .unwrap_err();
        assert_eq!(err.exit_code(), ErrorKind::ConfigValidation.exit_code(), "pat={pat}");
    }

    // Absolute pattern
    let abs_pat = tmp.path().join("victim.mp4").to_string_lossy().into_owned();
    let cfg_abs = ExportPoolConfig {
        source_video: &source,
        output_dir: &out_dir,
        codec: "h264",
        name_pattern: &abs_pat,
    };
    assert_eq!(
        export_matches_with(&make_matches(1), &make_slots(1), &cfg_abs, |_| {}, &cancel, explode)
            .unwrap_err()
            .exit_code(),
        ErrorKind::ConfigValidation.exit_code()
    );

    // Escape via {type} token
    let evil = vec![ExportMatch {
        index: 1,
        start: 0.0,
        end: 10.0,
        type_label: "../../../victim".to_string(),
        video_filter: None,
    }];
    let cfg_type = ExportPoolConfig {
        source_video: &source,
        output_dir: &out_dir,
        codec: "h264",
        name_pattern: "{idx:03}_{type}.mp4",
    };
    assert_eq!(
        export_matches_with(&evil, &make_slots(1), &cfg_type, |_| {}, &cancel, explode)
            .unwrap_err()
            .exit_code(),
        ErrorKind::ConfigValidation.exit_code()
    );

    // Overwrite source video (exact and Windows case-insensitive)
    let cfg_src = ExportPoolConfig {
        source_video: &source,
        output_dir: tmp.path(),
        codec: "h264",
        name_pattern: "in.mp4",
    };
    assert_eq!(
        export_matches_with(&make_matches(1), &make_slots(1), &cfg_src, |_| {}, &cancel, explode)
            .unwrap_err()
            .exit_code(),
        ErrorKind::ConfigValidation.exit_code()
    );
    let cfg_src_ci = ExportPoolConfig {
        source_video: &source,
        output_dir: tmp.path(),
        codec: "h264",
        name_pattern: "IN.MP4",
    };
    assert_eq!(
        export_matches_with_platform(
            &make_matches(1),
            &make_slots(1),
            &cfg_src_ci,
            |_| {},
            &cancel,
            true,
            explode
        )
        .unwrap_err()
        .exit_code(),
        ErrorKind::ConfigValidation.exit_code()
    );

    // Reserved partial temp filename namespace (ae-eval7)
    assert!(is_reserved_partial_filename(
        ".allaganeye-part.clip.012345abcdef.part.mp4"
    ));
    assert!(is_reserved_partial_filename(
        ".allaganeye-part.my.part.012345abcdef.part"
    ));
    assert!(!is_reserved_partial_filename(
        ".allaganeye-part.clip.012345abcdef.partx"
    ));
    assert!(!is_reserved_partial_filename(
        ".allaganeye-part..012345abcdef.part.mp4"
    ));
    let cfg_res_part = ExportPoolConfig {
        source_video: &source,
        output_dir: &out_dir,
        codec: "h264",
        name_pattern: ".allaganeye-part.clip.012345abcdef.part.mp4",
    };
    assert_eq!(
        export_matches_with(
            &make_matches(1),
            &make_slots(1),
            &cfg_res_part,
            |_| {},
            &cancel,
            explode
        )
        .unwrap_err()
        .exit_code(),
        ErrorKind::ConfigValidation.exit_code()
    );

    // NUL byte rejected
    let cfg_nul = ExportPoolConfig {
        source_video: &source,
        output_dir: &out_dir,
        codec: "h264",
        name_pattern: "bad\0name.mp4",
    };
    assert_eq!(
        export_matches_with(&make_matches(1), &make_slots(1), &cfg_nul, |_| {}, &cancel, explode)
            .unwrap_err()
            .exit_code(),
        ErrorKind::ConfigValidation.exit_code()
    );

    // Reverse pins: plain & subdirectory patterns accepted
    let cfg_ok = ExportPoolConfig {
        source_video: &source,
        output_dir: &out_dir,
        codec: "h264",
        name_pattern: "sub/{idx:03}_{type}_{start}.mp4",
    };
    let s = export_matches_with(
        &make_matches(2),
        &make_slots(1),
        &cfg_ok,
        |_| {},
        &cancel,
        |req, _, _, _| ok_result(req),
    )
    .unwrap();
    assert_eq!(s.success, 2);
    let p = resolve_output_path(&make_matches(1)[0], "{idx:03}.mp4", &out_dir, &source).unwrap();
    assert_eq!(p, out_dir.join("000.mp4"));
}

#[test]
fn windows_rules_collisions_ads_trailing_and_reserved_devices_cross_platform() {
    let tmp = TempDir::new().unwrap();
    let out_dir = tmp.path().join("out");
    fs::create_dir(&out_dir).unwrap();
    let source = tmp.path().join("in.mp4");
    let cancel = AtomicBool::new(false);

    // Duplicate exact string
    assert_eq!(
        resolve_output_paths_for(&make_matches(2), "same.mp4", &out_dir, &source, false)
            .unwrap_err()
            .exit_code(),
        ErrorKind::ConfigValidation.exit_code()
    );

    // Dot-dot identity collision on every platform
    assert_eq!(
        resolve_output_paths_for(
            &make_pair("sub/../clip", "clip"),
            "{type}.mp4",
            &out_dir,
            &source,
            false
        )
        .unwrap_err()
        .exit_code(),
        ErrorKind::ConfigValidation.exit_code()
    );

    // Case-only collision rejected on Windows, allowed on POSIX
    assert_eq!(
        resolve_output_paths_for(
            &make_pair("Clip", "clip"),
            "{type}.mp4",
            &out_dir,
            &source,
            true
        )
        .unwrap_err()
        .exit_code(),
        ErrorKind::ConfigValidation.exit_code()
    );
    assert!(resolve_output_paths_for(
        &make_pair("Clip", "clip"),
        "{type}.mp4",
        &out_dir,
        &source,
        false
    )
    .is_ok());

    // NTFS ADS `:` rejected on Windows
    assert_eq!(
        resolve_output_paths_for(
            &make_pair("clip.mp4", "clip.mp4::$DATA"),
            "{type}",
            &out_dir,
            &source,
            true
        )
        .unwrap_err()
        .exit_code(),
        ErrorKind::ConfigValidation.exit_code()
    );

    // Trailing dot / space rejected on Windows, allowed on POSIX
    for bad in ["clip.mp4.", "clip.mp4 ", "sub./clip.mp4", "sub /clip.mp4"] {
        assert_eq!(
            resolve_output_paths_for(&make_matches(1), bad, &out_dir, &source, true)
                .unwrap_err()
                .exit_code(),
            ErrorKind::ConfigValidation.exit_code(),
            "bad={bad}"
        );
    }
    assert!(resolve_output_paths_for(&make_matches(1), "clip.mp4.", &out_dir, &source, false).is_ok());

    // Win32 reserved device names rejected on Windows (including subdirs), accepted with extension or on POSIX
    for reserved in ["NUL", "CON", "PRN", "AUX", "COM1", "COM9", "LPT1", "LPT9", "com3", "nul"] {
        let cfg = ExportPoolConfig {
            source_video: &source,
            output_dir: &out_dir,
            codec: "h264",
            name_pattern: "{type}",
        };
        assert_eq!(
            export_matches_with_platform(
                &make_pair(reserved, "ordinary"),
                &make_slots(1),
                &cfg,
                |_| {},
                &cancel,
                true,
                explode
            )
            .unwrap_err()
            .exit_code(),
            ErrorKind::ConfigValidation.exit_code(),
            "reserved={reserved}"
        );
    }
    let cfg_sub_dev = ExportPoolConfig {
        source_video: &source,
        output_dir: &out_dir,
        codec: "h264",
        name_pattern: "{type}/{idx:03}.mp4",
    };
    assert_eq!(
        export_matches_with_platform(
            &make_pair("AUX", "ordinary"),
            &make_slots(1),
            &cfg_sub_dev,
            |_| {},
            &cancel,
            true,
            explode
        )
        .unwrap_err()
        .exit_code(),
        ErrorKind::ConfigValidation.exit_code()
    );
    for legal in ["NUL.mp4", "nulll.mp4", "ordinary", "COM10.mp4"] {
        assert!(resolve_output_paths_for(
            &make_pair(legal, "pair_b"),
            "{type}",
            &out_dir,
            &source,
            true
        )
        .is_ok());
    }
    // POSIX allows bare NUL
    assert!(resolve_output_paths_for(
        &make_pair("NUL", "pair_b"),
        "{type}",
        &out_dir,
        &source,
        false
    )
    .is_ok());

    // Identity key folding preserves dot-only components and folds interior dirs
    assert_eq!(
        identity_key_for(&out_dir.join("sub.").join("a.mp4."), true),
        out_dir.join("sub").join("a.mp4")
    );
    assert_eq!(
        identity_key_for(&out_dir.join("..."), true),
        out_dir.join("...")
    );
    assert_eq!(
        identity_key_for(&out_dir.join("clip.mp4."), false),
        out_dir.join("clip.mp4.")
    );
}

// --- Pre-write source hardlink guard & post-write duplicate identity check (#937 b) ---

#[test]
fn hardlink_source_guard_and_post_write_alias_detection() {
    let tmp = TempDir::new().unwrap();
    let out_dir = tmp.path().join("out");
    fs::create_dir(&out_dir).unwrap();
    let source = tmp.path().join("in.mp4");
    fs::write(&source, b"SOURCE CONTENT").unwrap();
    let cancel = AtomicBool::new(false);

    // Pre-write source hardlink alias refused before runner runs
    let src_alias = out_dir.join("000.mp4");
    if fs::hard_link(&source, &src_alias).is_ok() {
        let cfg = ExportPoolConfig {
            source_video: &source,
            output_dir: &out_dir,
            codec: "h264",
            name_pattern: "{idx:03}.mp4",
        };
        let err = export_matches_with(
            &make_matches(1),
            &make_slots(1),
            &cfg,
            |_| {},
            &cancel,
            explode,
        )
        .unwrap_err();
        assert_eq!(err.exit_code(), ErrorKind::ConfigValidation.exit_code());
        assert!(cancel.load(Ordering::Acquire));
        fs::remove_file(&src_alias).unwrap();
    }

    // Post-write hardlink pair detected
    let a = out_dir.join("clip_a.mp4");
    let b = out_dir.join("clip_b.mp4");
    fs::write(&a, b"shared").unwrap();
    if fs::hard_link(&a, &b).is_ok() {
        let cancel2 = AtomicBool::new(false);
        let cfg = ExportPoolConfig {
            source_video: &source,
            output_dir: &out_dir,
            codec: "h264",
            name_pattern: "{type}.mp4",
        };
        let err = export_matches_with(
            &make_pair("clip_a", "clip_b"),
            &make_slots(1),
            &cfg,
            |_| {},
            &cancel2,
            |req, _, _, _| ok_result(req),
        )
        .unwrap_err();
        assert_eq!(err.exit_code(), ErrorKind::ConfigValidation.exit_code());
        fs::remove_file(&b).unwrap();
    }

    // Distinct ordinary files pass post-write identity check
    let c = out_dir.join("clip_c.mp4");
    let d = out_dir.join("clip_d.mp4");
    fs::write(&c, b"c").unwrap();
    fs::write(&d, b"d").unwrap();
    verify_written_identity(&[c.clone(), d.clone()]).unwrap();
    // Same path listed twice is not flagged as alias; missing path is skipped
    verify_written_identity(&[c.clone(), c, out_dir.join("missing.mp4")]).unwrap();
}

#[test]
fn pool_mutation_hardening_wrappers_and_messages() {
    let tmp = TempDir::new().unwrap();
    let out_dir = tmp.path().join("out");
    fs::create_dir(&out_dir).unwrap();
    let source = tmp.path().join("in.mp4");
    let cancel = AtomicBool::new(false);

    // Wrapper delegation pins: identity_key, resolve_output_paths, export_matches
    assert_eq!(
        identity_key(&out_dir.join("clip.mp4")),
        out_dir.join("clip.mp4")
    );
    let paths = resolve_output_paths(&make_matches(2), "{idx:03}.mp4", &out_dir, &source).unwrap();
    assert_eq!(paths, vec![out_dir.join("000.mp4"), out_dir.join("001.mp4")]);

    let cfg = ExportPoolConfig {
        source_video: &source,
        output_dir: &out_dir,
        codec: "h264",
        name_pattern: "{idx:03}.mp4",
    };
    assert_eq!(
        export_matches(&make_matches(1), &[], &cfg, |_| {}, &cancel)
            .unwrap_err()
            .exit_code(),
        ErrorKind::ConfigValidation.exit_code()
    );

    // Distinct error wording for identical rendered string vs distinct-string identity collision
    let dup_same =
        resolve_output_paths_for(&make_matches(2), "same.mp4", &out_dir, &source, false)
            .unwrap_err();
    assert!(dup_same.to_string().contains("duplicate output filenames"));

    let dup_alias = resolve_output_paths_for(
        &make_pair("Clip", "clip"),
        "{type}.mp4",
        &out_dir,
        &source,
        true,
    )
    .unwrap_err();
    assert!(dup_alias
        .to_string()
        .contains("maps two matches onto the same output file"));

    // Windows dot-only component ("./clip.mp4") and empty segment ("sub//clip.mp4") pass trailing dot/space guard
    assert!(resolve_output_paths_for(&make_matches(1), "./clip.mp4", &out_dir, &source, true).is_ok());
    assert!(
        resolve_output_paths_for(&make_matches(1), "sub//clip.mp4", &out_dir, &source, true)
            .is_ok()
    );

    // runner-06 (ae-eval6): dots/spaces-only components fail preflight on Windows, allowed on POSIX
    for bad in [
        "sub/.../x{idx:03}.mp4",
        "sub/ /x{idx:03}.mp4",
        "sub/. ./x{idx:03}.mp4",
        "sub/ .. /x{idx:03}.mp4",
        "sub/ .../x{idx:03}.mp4",
        "sub/...",
        "sub/. .",
    ] {
        let err = resolve_output_paths_for(&make_matches(1), bad, &out_dir, &source, true)
            .unwrap_err();
        assert_eq!(err.exit_code(), ErrorKind::ConfigValidation.exit_code(), "bad={bad}");
        assert!(err.to_string().contains("dots or spaces"), "err={err}");
        assert!(
            resolve_output_paths_for(&make_matches(1), bad, &out_dir, &source, false).is_ok(),
            "POSIX allows {bad}"
        );
    }
    assert!(
        resolve_output_paths_for(&make_matches(1), "sub/../clip.mp4", &out_dir, &source, true)
            .is_ok()
    );
    assert!(
        resolve_output_paths_for(&make_matches(1), "sub/./x{idx:03}.mp4", &out_dir, &source, true)
            .is_ok()
    );
    assert!(
        resolve_output_paths_for(&make_matches(1), ".hidden.mp4", &out_dir, &source, true).is_ok()
    );
}

#[test]
fn export_matches_with_hooks_emits_partial_before_result() {
    let tmp = TempDir::new().unwrap();
    let cfg = ExportPoolConfig {
        source_video: &tmp.path().join("in.mp4"),
        output_dir: tmp.path(),
        codec: "copy",
        name_pattern: "{idx:03}.mp4",
    };
    let events: Mutex<Vec<ProgressEvent>> = Mutex::new(Vec::new());
    let cancel = AtomicBool::new(false);
    let summary = export_matches_with_hooks(
        &make_matches(1),
        &make_slots(1),
        &cfg,
        |ev| events.lock().unwrap().push(ev),
        &cancel,
        cfg!(windows),
        |req, _, _, partial_cb, _| {
            let fake_partial = tmp
                .path()
                .join(".allaganeye-part.000.012345abcdef.part.mp4");
            if let Some(cb) = partial_cb {
                cb(&fake_partial);
            }
            ok_result(req)
        },
    )
    .unwrap();
    assert_eq!(summary.success, 1);
    let evs = events.into_inner().unwrap();
    let types: Vec<&str> = evs
        .iter()
        .map(|e| e.payload()["type"].as_str().unwrap())
        .collect();
    assert_eq!(types, vec!["partial", "result"]);
    assert_eq!(evs[0].payload()["match_index"], 0);
    assert!(evs[0].payload()["path"]
        .as_str()
        .unwrap()
        .ends_with(".allaganeye-part.000.012345abcdef.part.mp4"));
}

proptest! {
    #[test]
    fn format_start_never_contains_colon_and_is_two_or_three_dash_parts(secs in -1000.0f64..200_000.0f64) {
        let out = format_start_for_filename(secs);
        prop_assert!(!out.contains(':'));
        let parts: Vec<&str> = out.split('-').collect();
        prop_assert!(parts.len() == 2 || parts.len() == 3);
        if secs < 3600.0 {
            prop_assert_eq!(parts.len(), 2);
        } else {
            prop_assert_eq!(parts.len(), 3);
        }
    }

    #[test]
    fn identity_key_idempotent_under_windows_folding(
        dir in "[a-zA-Z0-9_-]{1,12}",
        file in "[a-zA-Z0-9_-]{1,12}",
        trail in "[. ]{0,4}"
    ) {
        let p = Path::new("/root").join(format!("{dir}{trail}")).join(format!("{file}{trail}"));
        let once = identity_key_for(&p, true);
        let twice = identity_key_for(&once, true);
        prop_assert_eq!(once, twice);
    }
}
