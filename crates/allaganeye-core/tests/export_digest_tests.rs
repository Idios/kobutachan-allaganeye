//! Unit, mock-orchestration, and FFmpeg E2E tests for `digest` and `ffmpeg_runner` helpers (`#1228`).

use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use allaganeye_core::export::clips::Clip;
use allaganeye_core::export::digest::{
    export_digest, export_digest_with_hooks, format_concat_list, format_digest_name_with_date,
    order_clips_for_digest, resolve_digest_path_for, DigestConfig, DigestOrder,
    DEFAULT_DIGEST_NAME,
};
use allaganeye_core::export::encoder::{EncoderSlot, H264Encoder};
use allaganeye_core::export::ffmpeg_runner::{
    cleanup_stale_partials_at, run_export_into_partial_with, run_single_attempt_in_dir,
    AttemptOutcome, ExportAttemptRequest,
};
use allaganeye_core::export::pool::ExportMatch;
use allaganeye_core::export::schema::{ExportError, ExportResult, ProgressEvent};
use allaganeye_core::ffmpeg_path::{find_ffmpeg, find_ffprobe};
use allaganeye_core::highlights::scoring::Highlight;
use serde_json::Value;

fn slot(slot_index: usize, encoder_kind: H264Encoder) -> EncoderSlot {
    EncoderSlot {
        slot_index,
        encoder_kind,
        display_label: format!("slot-{slot_index}"),
    }
}

fn match_entry(index: usize, start: f64, end: f64, vf: Option<&str>) -> ExportMatch {
    ExportMatch {
        index,
        start,
        end,
        type_label: "ko".into(),
        video_filter: vf.map(ToString::to_string),
    }
}

fn top_level_mp4_atoms(bytes: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos + 8 <= bytes.len() {
        let size = u32::from_be_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]])
            as usize;
        let kind = String::from_utf8_lossy(&bytes[pos + 4..pos + 8]).into_owned();
        out.push(kind);
        if size < 8 {
            break;
        }
        pos = pos.saturating_add(size);
    }
    out
}

fn assert_no_partials(dir: &Path) {
    let leftovers: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(".allaganeye-part."))
        .collect();
    assert!(leftovers.is_empty(), "leftover temp files: {leftovers:?}");
}

fn has_libx264(ffmpeg: &Path) -> bool {
    Command::new(ffmpeg)
        .args(["-hide_banner", "-encoders"])
        .output()
        .is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).contains("libx264"))
}

fn clip(index: usize, match_index: i64, start: f64, end: f64, event_indexes: Vec<usize>) -> Clip {
    Clip {
        index,
        match_index,
        start,
        end,
        signal_ids: vec!["ko_indicator".into()],
        event_indexes,
        excluded_events: Vec::new(),
        score: None,
        rank: None,
    }
}

#[test]
fn digest_name_sandbox_concat_list_and_ordering() {
    assert_eq!(DEFAULT_DIGEST_NAME, "digest.mp4");
    assert_eq!(
        format_digest_name_with_date(
            "{date}_{codec}_{resolution}_{unknown}.mp4",
            "h264",
            "1080x1920",
            "2026-12-27"
        ),
        "2026-12-27_h264_1080x1920_{unknown}.mp4"
    );
    // Single-pass prevents double expansion of tokens injected via values
    assert_eq!(
        format_digest_name_with_date("{date}_{codec}.mp4", "h264", "720p", "{codec}"),
        "{codec}_h264.mp4"
    );
    assert_eq!(
        DigestOrder::parse("chronological").unwrap().as_str(),
        "chronological"
    );
    assert_eq!(DigestOrder::parse("score").unwrap().as_str(), "score");
    assert_eq!(DigestOrder::parse("random").unwrap_err().exit_code(), 5);

    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("source.mp4");
    fs::write(&src, b"src").unwrap();
    let kept = vec![dir.path().join("clip_001.mp4")];

    assert_eq!(
        resolve_digest_path_for(
            "out_{codec}_{resolution}.mp4",
            "h264",
            "720p",
            dir.path(),
            &src,
            &kept,
            true,
            "2026-12-27",
        )
        .unwrap(),
        dir.path().join("out_h264_720p.mp4")
    );
    assert_eq!(
        resolve_digest_path_for(
            "DIGEST.MP4",
            "h264",
            "original",
            dir.path(),
            &src,
            &kept,
            true,
            "2026-12-27",
        )
        .unwrap(),
        dir.path().join("DIGEST.MP4")
    );

    let too_long = format!("{}.mp4", "a".repeat(252));
    for bad in [
        "",
        "   ",
        "a\0b.mp4",
        "a\nb.mp4",
        "a\rb.mp4",
        "a\tb.mp4",
        "a<b.mp4",
        "a>b.mp4",
        "a\"b.mp4",
        "a|b.mp4",
        "a?b.mp4",
        "a*b.mp4",
        "sub/digest.mp4",
        "sub\\digest.mp4",
        "..",
        ".",
        "digest.mkv",
        ".mp4",
        " .mp4",
        "...mp4",
        ".allaganeye-part.foo.0123456789ab.part.mp4",
        ".ALLAGANEYE-PART.foo.0123456789AB.part.mp4",
        "bad:name.mp4",
        "digest.mp4.",
        "digest.mp4 ",
        "CON.mp4",
        "CON .mp4",
        "COM1.foo.mp4",
        "nul.mp4",
        "clip_001.mp4",
        "CLIP_001.MP4",
        too_long.as_str(),
    ] {
        let err = resolve_digest_path_for(
            bad,
            "h264",
            "original",
            dir.path(),
            &src,
            &kept,
            true,
            "2026-12-27",
        )
        .unwrap_err();
        assert_eq!(
            err.exit_code(),
            5,
            "expected exit 5 for {bad:?}, got {}",
            err.message()
        );
    }
    // Token-expansion path escape rejected
    assert_eq!(
        resolve_digest_path_for(
            "{codec}.mp4",
            "../x",
            "original",
            dir.path(),
            &src,
            &kept,
            true,
            "2026-12-27"
        )
        .unwrap_err()
        .exit_code(),
        5
    );

    // Non-Windows allows ':' and case-sensitive distinct name while still rejecting source/exact collision
    assert!(resolve_digest_path_for(
        "clip:one.mp4",
        "h264",
        "original",
        dir.path(),
        &src,
        &kept,
        false,
        "2026-12-27"
    )
    .is_ok());
    assert!(resolve_digest_path_for(
        "CLIP_001.MP4",
        "h264",
        "original",
        dir.path(),
        &src,
        &kept,
        false,
        "2026-12-27"
    )
    .is_ok());
    let src_in = dir.path().join("digest.mp4");
    fs::write(&src_in, b"src").unwrap();
    assert_eq!(
        resolve_digest_path_for(
            "digest.mp4",
            "copy",
            "original",
            dir.path(),
            &src_in,
            &[],
            false,
            "2026-12-27"
        )
        .unwrap_err()
        .exit_code(),
        5
    );
    assert_eq!(
        resolve_digest_path_for(
            "clip_001.mp4",
            "copy",
            "original",
            dir.path(),
            &src_in,
            &kept,
            false,
            "2026-12-27"
        )
        .unwrap_err()
        .exit_code(),
        5
    );

    // Concat list escaping, backslash normalization, POSIX ':' safety, control-char & traversal rejection
    let list = format_concat_list(&["a'b:c.mp4".into(), "./sub\\d.mp4".into()]).unwrap();
    assert_eq!(list, "file './a'\\''b:c.mp4'\nfile './sub/d.mp4'\n");
    for bad_rel in [
        "",
        "./",
        "../escape.mp4",
        "bad\nname.mp4",
        "bad\rname.mp4",
        "bad\0name.mp4",
    ] {
        assert_eq!(
            format_concat_list(&[bad_rel.into()])
                .unwrap_err()
                .exit_code(),
            5,
            "concat list must reject {bad_rel:?}"
        );
    }

    // Ordering preserves clip.index, rank, score; multi-event max aggregation
    let mut c1 = clip(1, 2, 100.0, 120.0, vec![1, 4]);
    c1.rank = Some(7);
    c1.score = Some(0.123);
    let c2 = clip(2, 1, 50.0, 70.0, vec![2]);
    let c3 = clip(3, 1, 20.0, 40.0, vec![3]);
    let c4 = clip(4, 3, 10.0, 20.0, vec![99]);
    let chrono = order_clips_for_digest(
        &[c1.clone(), c2.clone(), c3.clone()],
        DigestOrder::Chronological,
        true,
        None,
    );
    assert_eq!(
        chrono.iter().map(|c| c.index).collect::<Vec<_>>(),
        vec![3, 2, 1]
    );
    assert_eq!(chrono[2].rank, Some(7));
    assert_eq!(chrono[2].score, Some(0.123));

    let hls = vec![
        Highlight {
            index: 1,
            score: 0.4,
            event_positions: vec![1],
            signal_ids: vec!["ko".into()],
            match_index: Some(2),
            start: 100.0,
            end: 120.0,
        },
        Highlight {
            index: 2,
            score: 0.95,
            event_positions: vec![4],
            signal_ids: vec!["ko".into()],
            match_index: Some(2),
            start: 100.0,
            end: 120.0,
        },
        Highlight {
            index: 3,
            score: 0.9,
            event_positions: vec![2],
            signal_ids: vec!["ko".into()],
            match_index: Some(1),
            start: 50.0,
            end: 70.0,
        },
        Highlight {
            index: 4,
            score: 0.9,
            event_positions: vec![3],
            signal_ids: vec!["ko".into()],
            match_index: Some(1),
            start: 20.0,
            end: 40.0,
        },
    ];
    let by_score = order_clips_for_digest(
        &[c4, c1.clone(), c2.clone(), c3.clone()],
        DigestOrder::Score,
        false,
        Some(&hls),
    );
    assert_eq!(
        by_score.iter().map(|c| c.index).collect::<Vec<_>>(),
        vec![1, 3, 2, 4]
    );
    let no_hl = order_clips_for_digest(
        &[c1.clone(), c2.clone(), c3.clone()],
        DigestOrder::Score,
        false,
        None,
    );
    assert_eq!(
        no_hl.iter().map(|c| c.index).collect::<Vec<_>>(),
        vec![3, 2, 1]
    );
    let ranked_kept = order_clips_for_digest(&[c1, c2, c3], DigestOrder::Score, true, None);
    assert_eq!(
        ranked_kept.iter().map(|c| c.index).collect::<Vec<_>>(),
        vec![1, 2, 3]
    );
}

#[test]
fn stale_part_txt_cleanup_removes_orphans_older_than_one_hour() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src.mp4");
    fs::write(&src, b"src").unwrap();
    let stale_txt = dir
        .path()
        .join(".allaganeye-part.digest-list.0123456789ab.part.txt");
    fs::write(&stale_txt, b"stale").unwrap();
    let future = SystemTime::now() + Duration::from_secs(7200);
    cleanup_stale_partials_at(&dir.path().join("digest-list.txt"), Some(&src), future);
    assert!(!stale_txt.exists());
}

#[test]
fn run_export_into_partial_covers_tier2_tier3_cancel_and_unlink() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src.mp4");
    fs::write(&src, b"src").unwrap();
    let final_out = dir.path().join("final.mp4");
    let partial = dir
        .path()
        .join(".allaganeye-part.seg001.0123456789ab.part.mp4");
    let cancel = AtomicBool::new(false);
    let req = ExportAttemptRequest {
        video: &src,
        start: 0.0,
        end: 5.0,
        output: &final_out,
        codec: "h264",
        encoder: H264Encoder::Nvenc,
        video_filter: Some("scale=1280:720"),
    };
    let mut progress = |_p: f64, _s: &str| {};

    // Tier 2 (NVDEC decode-stage failure) -> sw decode + NVENC retry; no double-wrap or publish
    let calls = Mutex::new(Vec::<Vec<String>>::new());
    let res = run_export_into_partial_with(
        &req,
        &partial,
        OsStr::new("ffmpeg"),
        &mut progress,
        None,
        &cancel,
        &mut |args, _d, _cb, _c| {
            let s: Vec<String> = args
                .iter()
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
            let attempt = {
                let mut g = calls.lock().unwrap();
                g.push(s.clone());
                g.len()
            };
            assert_eq!(s.last().unwrap(), &partial.to_string_lossy().into_owned());
            if attempt == 1 {
                Ok(AttemptOutcome {
                    returncode: 1,
                    stderr_tail: "cuvidCreateDecoder failed".into(),
                })
            } else {
                fs::write(&partial, b"encoded").unwrap();
                Ok(AttemptOutcome {
                    returncode: 0,
                    stderr_tail: String::new(),
                })
            }
        },
    )
    .unwrap();
    let recorded = calls.lock().unwrap();
    assert!(recorded[0].windows(2).any(|w| w == ["-hwaccel", "cuda"]));
    assert!(!recorded[1].iter().any(|a| a == "-hwaccel"));
    assert_eq!(res.output_path, partial);
    assert_eq!(res.encoder_used, "h264_nvenc");
    assert!(!final_out.exists(), "must not publish final output");
    assert!(partial.exists());

    // Direct Tier 3 (encode-stage failure) -> libx264 retry with fallback callback
    let mut fallbacks: Vec<(String, String)> = Vec::new();
    let mut fb = |from: &str, to: &str, _msg: &str| fallbacks.push((from.to_string(), to.to_string()));
    let mut n = 0usize;
    let res3 = run_export_into_partial_with(
        &req,
        &partial,
        OsStr::new("ffmpeg"),
        &mut progress,
        Some(&mut fb),
        &cancel,
        &mut |_args, _d, _cb, _c| {
            n += 1;
            if n == 1 {
                Ok(AttemptOutcome {
                    returncode: 1,
                    stderr_tail: "No NVENC capable devices found".into(),
                })
            } else {
                Ok(AttemptOutcome {
                    returncode: 0,
                    stderr_tail: String::new(),
                })
            }
        },
    )
    .unwrap();
    assert_eq!(n, 2);
    assert_eq!(res3.encoder_used, "libx264");
    assert_eq!(res3.fallback_from.as_deref(), Some("h264_nvenc"));
    assert_eq!(fallbacks, vec![("h264_nvenc".to_string(), "libx264".to_string())]);

    // Tier 2 -> Tier 3 escalation on persistent decode failure
    let mut n_esc = 0usize;
    let res_esc = run_export_into_partial_with(
        &req,
        &partial,
        OsStr::new("ffmpeg"),
        &mut progress,
        None,
        &cancel,
        &mut |_args, _d, _cb, _c| {
            n_esc += 1;
            if n_esc <= 2 {
                Ok(AttemptOutcome {
                    returncode: 1,
                    stderr_tail: "hwaccel transfer data failed".into(),
                })
            } else {
                Ok(AttemptOutcome {
                    returncode: 0,
                    stderr_tail: String::new(),
                })
            }
        },
    )
    .unwrap();
    assert_eq!(n_esc, 3);
    assert_eq!(res_esc.encoder_used, "libx264");

    // Tier 3 retry failure unlinks partial
    fs::write(&partial, b"tmp").unwrap();
    let mut n_t3f = 0usize;
    let err_t3 = run_export_into_partial_with(
        &req,
        &partial,
        OsStr::new("ffmpeg"),
        &mut progress,
        None,
        &cancel,
        &mut |_args, _d, _cb, _c| {
            n_t3f += 1;
            Ok(AttemptOutcome {
                returncode: 1,
                stderr_tail: if n_t3f == 1 {
                    "No NVENC capable devices found".into()
                } else {
                    "Unknown encoder 'libx264'".into()
                },
            })
        },
    )
    .unwrap_err();
    assert!(err_t3
        .message
        .contains("libopenh264 retry after unavailable libx264 exited with 1"));
    assert!(err_t3.message.contains("Unknown encoder 'libx264'"));
    assert!(!partial.exists());

    // Tier 3 non-availability libx264 failure does not retry libopenh264
    fs::write(&partial, b"tmp").unwrap();
    let mut n_t3_other = 0usize;
    let err_t3_other = run_export_into_partial_with(
        &req,
        &partial,
        OsStr::new("ffmpeg"),
        &mut progress,
        None,
        &cancel,
        &mut |_args, _d, _cb, _c| {
            n_t3_other += 1;
            Ok(AttemptOutcome {
                returncode: 1,
                stderr_tail: if n_t3_other == 1 {
                    "No NVENC capable devices found".into()
                } else {
                    "generic libx264 failure".into()
                },
            })
        },
    )
    .unwrap_err();
    assert_eq!(n_t3_other, 2);
    assert!(err_t3_other.message.contains("libx264 retry exited with 1"));
    assert!(!partial.exists());

    // Runner Err unlinks partial
    fs::write(&partial, b"tmp").unwrap();
    let err_sp = run_export_into_partial_with(
        &req,
        &partial,
        OsStr::new("ffmpeg"),
        &mut progress,
        None,
        &cancel,
        &mut |_args, _d, _cb, _c| {
            Err(ExportError::new(
                "ffmpeg.spawn_failed",
                "nope",
                None::<&str>,
            ))
        },
    )
    .unwrap_err();
    assert_eq!(err_sp.kind, "ffmpeg.spawn_failed");
    assert!(!partial.exists());

    // validate_request failure (copy + filter) unlinks partial
    fs::write(&partial, b"tmp").unwrap();
    let bad_req = ExportAttemptRequest {
        codec: "copy",
        ..req
    };
    let err_v = run_export_into_partial_with(
        &bad_req,
        &partial,
        OsStr::new("ffmpeg"),
        &mut progress,
        None,
        &cancel,
        &mut |_a, _d, _cb, _c| panic!("runner must not execute"),
    )
    .unwrap_err();
    assert_eq!(err_v.kind, "config.invalid");
    assert!(!partial.exists());

    // Cancel unlinks partial
    fs::write(&partial, b"tmp").unwrap();
    let cancel_now = AtomicBool::new(true);
    let err_c = run_export_into_partial_with(
        &req,
        &partial,
        OsStr::new("ffmpeg"),
        &mut progress,
        None,
        &cancel_now,
        &mut |_args, _d, _cb, _c| {
            Ok(AttemptOutcome {
                returncode: 0,
                stderr_tail: String::new(),
            })
        },
    )
    .unwrap_err();
    assert_eq!(err_c.kind, "cancelled");
    assert!(!partial.exists());
}

#[cfg(unix)]
#[test]
fn run_single_attempt_in_dir_runs_inside_current_dir() {
    let dir = tempfile::tempdir().unwrap();
    let cancel = AtomicBool::new(false);
    let mut cb = |_p: f64, _s: &str| {};
    let progress: &mut allaganeye_core::export::ffmpeg_runner::ProgressCb<'_> = &mut cb;
    let args: Vec<OsString> = vec![
        "sh".into(),
        "-c".into(),
        "printf ok > relative_marker.txt".into(),
    ];
    let outcome =
        run_single_attempt_in_dir(&args, Some(dir.path()), 1.0, progress, &cancel).unwrap();
    assert_eq!(outcome.returncode, 0);
    assert_eq!(
        fs::read_to_string(dir.path().join("relative_marker.txt")).unwrap(),
        "ok"
    );
}

#[test]
fn digest_stage1_abort_returns_exit1_vs_user_cancel_returns_cancelled() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src.mp4");
    fs::write(&src, b"src").unwrap();
    let digest = dir.path().join("digest.mp4");
    let matches = vec![
        match_entry(1, 0.0, 10.0, None),
        match_entry(2, 20.0, 30.0, None),
    ];
    let slots = vec![slot(0, H264Encoder::Libx264), slot(1, H264Encoder::Libx264)];
    let cfg = DigestConfig {
        source_video: &src,
        output_dir: dir.path(),
        digest_path: &digest,
        codec: "h264",
        keep_clips: false,
        keep_clip_paths: &[],
    };

    // Internal Stage 1 FFmpeg failure -> cancelled: false (exit 1), Stage 2 never runs, no temp leftovers
    let cancel = AtomicBool::new(false);
    let concat_calls = AtomicUsize::new(0);
    let events = Mutex::new(Vec::new());
    let summary = export_digest_with_hooks(
        &matches,
        &slots,
        &cfg,
        OsStr::new("ffmpeg"),
        |ev| events.lock().unwrap().push(ev),
        &cancel,
        |req, partial, _p, _fb, stop| {
            fs::write(partial, b"tmp").unwrap();
            if req.start == 0.0 {
                return Err(ExportError::new("ffmpeg.exit_failed", "boom", None::<&str>));
            }
            for _ in 0..50 {
                if stop.load(Ordering::Acquire) {
                    return Err(ExportError::new("cancelled", "stopped", None::<&str>));
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Ok(ExportResult {
                match_index: 0,
                output_path: partial.to_path_buf(),
                duration_ms: 5,
                encoder_used: "libx264".into(),
                fallback_from: None,
            })
        },
        |_args, _cwd, _dur, _p, _c| {
            concat_calls.fetch_add(1, Ordering::SeqCst);
            Ok(AttemptOutcome {
                returncode: 0,
                stderr_tail: String::new(),
            })
        },
    )
    .unwrap();
    assert_eq!(summary.success, 0);
    assert_eq!(summary.failure, 1);
    assert!(!summary.cancelled);
    assert_eq!(concat_calls.load(Ordering::SeqCst), 0);
    assert!(!digest.exists());
    assert_no_partials(dir.path());
    assert!(events
        .lock()
        .unwrap()
        .iter()
        .all(|e| e.payload()["type"] != "result"));

    // User cancel -> cancelled: true (exit 130)
    let user_cancel = AtomicBool::new(true);
    let summary2 = export_digest_with_hooks(
        &matches,
        &slots,
        &cfg,
        OsStr::new("ffmpeg"),
        |_| {},
        &user_cancel,
        |_req, partial, _p, _fb, _stop| {
            fs::write(partial, b"tmp").unwrap();
            Ok(ExportResult {
                match_index: 0,
                output_path: partial.to_path_buf(),
                duration_ms: 1,
                encoder_used: "libx264".into(),
                fallback_from: None,
            })
        },
        |_args, _cwd, _dur, _p, _c| {
            Ok(AttemptOutcome {
                returncode: 0,
                stderr_tail: String::new(),
            })
        },
    )
    .unwrap();
    assert!(summary2.cancelled);
    assert_eq!(summary2.success, 0);
    assert_no_partials(dir.path());
}

#[test]
fn digest_mid_stage1_user_cancel_propagates_via_monitor_thread() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src.mp4");
    fs::write(&src, b"src").unwrap();
    let digest = dir.path().join("digest.mp4");
    let matches = vec![match_entry(1, 0.0, 10.0, None)];
    let slots = vec![slot(0, H264Encoder::Libx264)];
    let cfg = DigestConfig {
        source_video: &src,
        output_dir: dir.path(),
        digest_path: &digest,
        codec: "h264",
        keep_clips: false,
        keep_clip_paths: &[],
    };

    let user_cancel = std::sync::Arc::new(AtomicBool::new(false));
    let flipper_flag = std::sync::Arc::clone(&user_cancel);
    let concat_calls = AtomicUsize::new(0);
    let flipper = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(30));
        flipper_flag.store(true, Ordering::Release);
    });

    let started = std::time::Instant::now();
    let summary = export_digest_with_hooks(
        &matches,
        &slots,
        &cfg,
        OsStr::new("ffmpeg"),
        |_| {},
        &user_cancel,
        |_req, partial, _p, _fb, stop| {
            fs::write(partial, b"tmp").unwrap();
            for _ in 0..400 {
                if stop.load(Ordering::Acquire) {
                    return Err(ExportError::new("cancelled", "stopped", None::<&str>));
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Ok(ExportResult {
                match_index: 0,
                output_path: partial.to_path_buf(),
                duration_ms: 1,
                encoder_used: "libx264".into(),
                fallback_from: None,
            })
        },
        |_args, _cwd, _dur, _p, _c| {
            concat_calls.fetch_add(1, Ordering::SeqCst);
            Ok(AttemptOutcome {
                returncode: 0,
                stderr_tail: String::new(),
            })
        },
    )
    .unwrap();
    flipper.join().unwrap();

    assert!(
        started.elapsed() < Duration::from_secs(1),
        "monitor must wake worker promptly"
    );
    assert!(summary.cancelled);
    assert_eq!(summary.success, 0);
    assert_eq!(concat_calls.load(Ordering::SeqCst), 0);
    assert!(!digest.exists());
    assert_no_partials(dir.path());
}

#[test]
fn digest_mixed_encoders_reencodes_and_keep_clips_defers_publish_and_cleans_before_result() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src.mp4");
    fs::write(&src, b"src").unwrap();
    let digest = dir.path().join("digest.mp4");
    let kept = vec![dir.path().join("c1.mp4"), dir.path().join("c2.mp4")];
    let matches = vec![
        match_entry(1, 0.0, 5.0, None),
        match_entry(2, 10.0, 15.0, None),
    ];
    let slots = vec![slot(0, H264Encoder::Nvenc)];
    let cfg = DigestConfig {
        source_video: &src,
        output_dir: dir.path(),
        digest_path: &digest,
        codec: "h264",
        keep_clips: true,
        keep_clip_paths: &kept,
    };

    let cancel = AtomicBool::new(false);
    let calls = AtomicUsize::new(0);
    let events: Mutex<Vec<(ProgressEvent, usize)>> = Mutex::new(Vec::new());
    let out_dir = dir.path().to_path_buf();
    let count_partials = || {
        fs::read_dir(&out_dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with(".allaganeye-part.")
            })
            .count()
    };

    let summary = export_digest_with_hooks(
        &matches,
        &slots,
        &cfg,
        OsStr::new("ffmpeg"),
        |ev| events.lock().unwrap().push((ev, count_partials())),
        &cancel,
        |req, partial, _p, _fb, _stop| {
            let n = calls.fetch_add(1, Ordering::SeqCst);
            fs::write(partial, format!("seg-{n}").as_bytes()).unwrap();
            let enc = if req.encoder == H264Encoder::Libx264 || n == 0 {
                "libx264"
            } else {
                "h264_nvenc"
            };
            Ok(ExportResult {
                match_index: 0,
                output_path: partial.to_path_buf(),
                duration_ms: 10,
                encoder_used: enc.into(),
                fallback_from: None,
            })
        },
        |args, cwd, _dur, progress, _c| {
            assert_eq!(cwd, dir.path());
            let idx = args.iter().position(|a| a == "-i").unwrap();
            let list_name = args[idx + 1].to_string_lossy();
            assert!(list_name.starts_with(".allaganeye-part.digest-list."));
            let digest_rel = args.last().unwrap().to_string_lossy();
            fs::write(cwd.join(digest_rel.as_ref()), b"digest-bytes").unwrap();
            progress(50.0, "encoding");
            Ok(AttemptOutcome {
                returncode: 0,
                stderr_tail: String::new(),
            })
        },
    )
    .unwrap();

    assert_eq!(
        (summary.success, summary.failure, summary.cancelled),
        (3, 0, false)
    );
    assert_eq!(calls.load(Ordering::SeqCst), 3); // 2 initial + 1 libx264 re-encode
    assert!(kept[0].exists() && kept[1].exists() && digest.exists());
    assert_no_partials(dir.path());

    let evs = events.lock().unwrap();
    let results: Vec<_> = evs
        .iter()
        .filter(|(e, _)| e.payload()["type"] == "result")
        .collect();
    assert_eq!(results.len(), 3);
    assert_eq!(results[0].0.payload()["encoder_used"], "libx264");
    assert_eq!(results[1].0.payload()["encoder_used"], "libx264");
    assert_eq!(results[2].0.payload()["match_index"], 0);
    assert_eq!(results[2].0.payload()["encoder_used"], "concat_copy");
    assert_eq!(
        results[2].1, 0,
        "all temp files must be deleted before final digest result event"
    );
    assert!(evs
        .iter()
        .any(|(e, _)| e.payload()["type"] == "fallback"
            && e.payload()["fallback_from"] == "h264_nvenc"));
    assert!(evs
        .iter()
        .any(|(e, _)| e.payload()["type"] == "progress" && e.payload()["stage"] == "concat"));
}

#[test]
fn digest_mixed_encoder_reencode_failure_cleans_up_and_locked_target_emits_error() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src.mp4");
    fs::write(&src, b"src").unwrap();
    let digest = dir.path().join("digest.mp4");
    let matches = vec![
        match_entry(1, 0.0, 5.0, None),
        match_entry(2, 10.0, 15.0, None),
    ];
    let slots = vec![slot(0, H264Encoder::Nvenc)];
    let cfg = DigestConfig {
        source_video: &src,
        output_dir: dir.path(),
        digest_path: &digest,
        codec: "h264",
        keep_clips: false,
        keep_clip_paths: &[],
    };

    let cancel = AtomicBool::new(false);
    let calls = AtomicUsize::new(0);
    let summary = export_digest_with_hooks(
        &matches,
        &slots,
        &cfg,
        OsStr::new("ffmpeg"),
        |_| {},
        &cancel,
        |req, partial, _p, _fb, _stop| {
            let n = calls.fetch_add(1, Ordering::SeqCst);
            if req.encoder == H264Encoder::Libx264 {
                return Err(ExportError::new(
                    "ffmpeg.exit_failed",
                    "Unknown encoder 'libx264'",
                    None::<&str>,
                ));
            }
            fs::write(partial, b"seg").unwrap();
            let enc = if n == 0 { "libx264" } else { "h264_nvenc" };
            Ok(ExportResult {
                match_index: 0,
                output_path: partial.to_path_buf(),
                duration_ms: 1,
                encoder_used: enc.into(),
                fallback_from: None,
            })
        },
        |_a, _c, _d, _p, _k| panic!("concat must not run"),
    )
    .unwrap();
    assert_eq!(
        (summary.success, summary.failure, summary.cancelled),
        (0, 1, false)
    );
    assert!(!digest.exists());
    assert_no_partials(dir.path());

    // Locked/unwritable digest target (directory at target path) emits output.locked at match_index 0
    fs::create_dir(&digest).unwrap();
    let events = Mutex::new(Vec::new());
    let locked_summary = export_digest_with_hooks(
        &matches,
        &slots,
        &cfg,
        OsStr::new("ffmpeg"),
        |ev| events.lock().unwrap().push(ev),
        &cancel,
        |_r, _p, _pr, _f, _s| panic!("Stage 1 must not start"),
        |_a, _c, _d, _p, _k| panic!("Stage 2 must not start"),
    )
    .unwrap();
    assert_eq!(
        (
            locked_summary.success,
            locked_summary.failure,
            locked_summary.cancelled
        ),
        (0, 1, false)
    );
    assert!(events
        .lock()
        .unwrap()
        .iter()
        .any(|e| e.payload()["match_index"] == 0 && e.payload()["error_kind"] == "output.locked"));

    // Stale .part.txt cleanup (> 1 hour)
    let stale_txt = dir
        .path()
        .join(".allaganeye-part.digest-list.0123456789ab.part.txt");
    fs::write(&stale_txt, b"stale").unwrap();
    let future = SystemTime::now() + Duration::from_secs(7200);
    cleanup_stale_partials_at(&dir.path().join("digest-list.txt"), Some(&src), future);
    assert!(!stale_txt.exists());
}

#[test]
fn digest_ffmpeg_e2e_faststart_quote_longpath_audioless_and_vertical() {
    let (Ok(ffmpeg), Ok(ffprobe)) = (find_ffmpeg(), find_ffprobe()) else {
        return;
    };
    if !has_libx264(&ffmpeg) {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let deep_out = dir
        .path()
        .join("nested_alpha_segment_0123456789")
        .join("nested_beta_segment_0123456789")
        .join("nested_gamma_segment_0123456789");
    fs::create_dir_all(&deep_out).unwrap();
    let src = dir.path().join("source.mp4");
    let st = Command::new(&ffmpeg)
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=640x360:rate=60:duration=4",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
        ])
        .arg(&src)
        .status()
        .unwrap();
    assert!(st.success());

    let kept = vec![
        deep_out.join("clip's_one.mp4"),
        deep_out.join(if cfg!(windows) {
            "clip_two.mp4"
        } else {
            "clip:two.mp4"
        }),
    ];
    let digest = deep_out.join("final_digest.mp4");
    let vf = "fps=30,split[bg][fg];[bg]scale=270:480:force_original_aspect_ratio=increase,crop=270:480,gblur=sigma=6,scale=1080:1920,setsar=1[b];[fg]scale='min(1080,iw)':'min(1920,ih)':force_original_aspect_ratio=decrease:force_divisible_by=2,setsar=1[f];[b][f]overlay=(W-w)/2:(H-h)/2,format=yuv420p";
    let matches = vec![
        match_entry(1, 0.0, 1.0, Some(vf)),
        match_entry(2, 2.0, 3.0, Some(vf)),
    ];
    let slots = vec![slot(0, H264Encoder::Libx264)];
    let cfg = DigestConfig {
        source_video: &src,
        output_dir: &deep_out,
        digest_path: &digest,
        codec: "h264",
        keep_clips: true,
        keep_clip_paths: &kept,
    };
    let cancel = AtomicBool::new(false);
    let summary = export_digest(&matches, &slots, &cfg, |_| {}, &cancel).unwrap();
    assert_eq!(
        (summary.success, summary.failure, summary.cancelled),
        (3, 0, false)
    );
    assert!(kept[0].exists() && kept[1].exists() && digest.exists());
    assert_no_partials(&deep_out);

    let atoms = top_level_mp4_atoms(&fs::read(&digest).unwrap());
    let moov = atoms.iter().position(|a| a == "moov").expect("moov atom");
    let mdat = atoms.iter().position(|a| a == "mdat").expect("mdat atom");
    assert!(
        moov < mdat,
        "expected +faststart (moov before mdat), got {atoms:?}"
    );

    let probe = Command::new(&ffprobe)
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration:stream=width,height,avg_frame_rate",
            "-of",
            "json",
        ])
        .arg(&digest)
        .output()
        .unwrap();
    assert!(probe.status.success());
    let val: Value = serde_json::from_slice(&probe.stdout).unwrap();
    let dur: f64 = val["format"]["duration"].as_str().unwrap().parse().unwrap();
    assert!((dur - 2.0).abs() < 0.35, "unexpected digest duration {dur}");
    assert_eq!(val["streams"][0]["width"], 1080);
    assert_eq!(val["streams"][0]["height"], 1920);
    let rate = val["streams"][0]["avg_frame_rate"].as_str().unwrap();
    let fps = match rate.split_once('/') {
        Some((n, d)) => n.parse::<f64>().unwrap() / d.parse::<f64>().unwrap(),
        None => rate.parse::<f64>().unwrap(),
    };
    assert!((fps - 30.0).abs() < 0.5, "expected ~30fps, got {fps}");
}

#[test]
fn runner_falls_back_to_libopenh264_direct_and_tier3_and_digest_unifies() {
    let dir = tempfile::tempdir().unwrap();
    let partial = dir.path().join("p.part.mp4");
    let cancel = AtomicBool::new(false);
    let mut progress = |_p: f64, _s: &str| {};

    // 1. Direct Libx264 -> Unknown encoder 'libx264' -> libopenh264 succeeds
    let req_sw = ExportAttemptRequest {
        video: Path::new("in.mp4"),
        start: 0.0,
        end: 2.0,
        output: Path::new("out.mp4"),
        codec: "h264",
        encoder: H264Encoder::Libx264,
        video_filter: None,
    };
    let mut seen_codecs = Vec::new();
    let mut direct_fbs: Vec<(String, String)> = Vec::new();
    let mut direct_fb_cb = |from: &str, to: &str, _msg: &str| {
        direct_fbs.push((from.to_string(), to.to_string()));
    };
    let res = run_export_into_partial_with(
        &req_sw,
        &partial,
        OsStr::new("ffmpeg"),
        &mut progress,
        Some(&mut direct_fb_cb),
        &cancel,
        &mut |args, _d, _cb, _c| {
            let s: Vec<String> = args.iter().map(|a| a.to_string_lossy().into_owned()).collect();
            let cv = s.windows(2).find(|w| w[0] == "-c:v").unwrap()[1].clone();
            seen_codecs.push(cv);
            if seen_codecs.len() == 1 {
                Ok(AttemptOutcome {
                    returncode: 1,
                    stderr_tail: "Unknown encoder 'libx264'".into(),
                })
            } else {
                Ok(AttemptOutcome {
                    returncode: 0,
                    stderr_tail: String::new(),
                })
            }
        },
    )
    .unwrap();
    assert_eq!(seen_codecs, vec!["libx264", "libopenh264"]);
    assert_eq!(res.encoder_used, "libopenh264");
    assert_eq!(res.fallback_from.as_deref(), Some("libx264"));
    assert_eq!(direct_fbs, vec![("libx264".to_string(), "libopenh264".to_string())]);

    // 2. Direct Libx264 -> libopenh264 also fails -> unlinks partial & preserves original stderr
    fs::write(&partial, b"tmp").unwrap();
    let mut n = 0;
    let err = run_export_into_partial_with(
        &req_sw,
        &partial,
        OsStr::new("ffmpeg"),
        &mut progress,
        None,
        &cancel,
        &mut |_args, _d, _cb, _c| {
            n += 1;
            let msg = if n == 1 {
                "Unknown encoder 'libx264'"
            } else {
                "Unknown encoder 'libopenh264'"
            };
            Ok(AttemptOutcome {
                returncode: 1,
                stderr_tail: msg.into(),
            })
        },
    )
    .unwrap_err();
    assert_eq!(err.kind, "ffmpeg.exit_failed");
    assert!(err.message.contains("libopenh264"));
    assert!(err.message.contains("Unknown encoder 'libx264'"));
    assert!(!partial.exists());

    // 3. Tier 3 Nvenc -> libx264 unavailable -> libopenh264 succeeds
    let req_gpu = ExportAttemptRequest {
        encoder: H264Encoder::Nvenc,
        ..req_sw
    };
    let mut tier_codecs = Vec::new();
    let mut tier_fbs: Vec<(String, String)> = Vec::new();
    let mut tier_fb_cb = |from: &str, to: &str, _msg: &str| {
        tier_fbs.push((from.to_string(), to.to_string()));
    };
    let res_t3 = run_export_into_partial_with(
        &req_gpu,
        &partial,
        OsStr::new("ffmpeg"),
        &mut progress,
        Some(&mut tier_fb_cb),
        &cancel,
        &mut |args, _d, _cb, _c| {
            let s: Vec<String> = args.iter().map(|a| a.to_string_lossy().into_owned()).collect();
            tier_codecs.push(s.windows(2).find(|w| w[0] == "-c:v").unwrap()[1].clone());
            match tier_codecs.len() {
                1 => Ok(AttemptOutcome {
                    returncode: 1,
                    stderr_tail: "No NVENC capable devices found".into(),
                }),
                2 => Ok(AttemptOutcome {
                    returncode: 1,
                    stderr_tail: "Unknown encoder 'libx264'".into(),
                }),
                _ => Ok(AttemptOutcome {
                    returncode: 0,
                    stderr_tail: String::new(),
                }),
            }
        },
    )
    .unwrap();
    assert_eq!(tier_codecs, vec!["h264_nvenc", "libx264", "libopenh264"]);
    assert_eq!(res_t3.encoder_used, "libopenh264");
    assert_eq!(res_t3.fallback_from.as_deref(), Some("h264_nvenc"));
    assert_eq!(
        tier_fbs,
        vec![
            ("h264_nvenc".to_string(), "libx264".to_string()),
            ("h264_nvenc".to_string(), "libopenh264".to_string()),
        ]
    );

    // 4. Digest Stage 1 mixed h264_nvenc + libopenh264 unifies to libopenh264
    let src = dir.path().join("src.mp4");
    fs::write(&src, b"src").unwrap();
    let digest = dir.path().join("digest.mp4");
    let matches = vec![
        match_entry(1, 0.0, 5.0, None),
        match_entry(2, 10.0, 15.0, None),
    ];
    let slots = vec![slot(0, H264Encoder::Nvenc), slot(1, H264Encoder::Nvenc)];
    let cfg = DigestConfig {
        source_video: &src,
        output_dir: dir.path(),
        digest_path: &digest,
        codec: "h264",
        keep_clips: false,
        keep_clip_paths: &[],
    };
    let events = Mutex::new(Vec::new());
    let reencoded = Mutex::new(Vec::new());
    let summary = export_digest_with_hooks(
        &matches,
        &slots,
        &cfg,
        OsStr::new("ffmpeg"),
        |ev| events.lock().unwrap().push(ev),
        &cancel,
        |req, p, _prog, _fb, _c| {
            fs::write(p, b"seg").unwrap();
            let enc = if req.encoder == H264Encoder::Libx264 {
                reencoded.lock().unwrap().push(req.start);
                "libopenh264"
            } else if req.start == 0.0 {
                "h264_nvenc"
            } else {
                "libopenh264"
            };
            Ok(ExportResult {
                match_index: 0,
                output_path: p.to_path_buf(),
                duration_ms: 5,
                encoder_used: enc.into(),
                fallback_from: None,
            })
        },
        |_args, _cwd, _dur, _p, _c| {
            Ok(AttemptOutcome {
                returncode: 0,
                stderr_tail: String::new(),
            })
        },
    )
    .unwrap();
    assert_eq!((summary.success, summary.failure), (1, 0));
    assert_eq!(*reencoded.lock().unwrap(), vec![0.0]);
    let evs = events.lock().unwrap();
    assert!(evs.iter().any(|e| {
        e.payload()["type"] == "fallback" && e.payload()["fallback_to"] == "libopenh264"
    }));

    // 5. Digest Stage 1 re-encode returning mismatched encoder fails cleanly instead of mixing codecs
    let events_bad = Mutex::new(Vec::new());
    let bad_dir = tempfile::tempdir().unwrap();
    let bad_digest = bad_dir.path().join("digest_bad.mp4");
    let bad_cfg = DigestConfig {
        source_video: &src,
        output_dir: bad_dir.path(),
        digest_path: &bad_digest,
        codec: "h264",
        keep_clips: false,
        keep_clip_paths: &[],
    };
    let concat_called = AtomicBool::new(false);
    let bad_summary = export_digest_with_hooks(
        &matches,
        &slots,
        &bad_cfg,
        OsStr::new("ffmpeg"),
        |ev| events_bad.lock().unwrap().push(ev),
        &cancel,
        |req, p, _prog, _fb, _c| {
            fs::write(p, b"seg").unwrap();
            // Also return "h264_nvenc" on the Libx264 re-encode (mismatched from target "libopenh264").
            let enc = if req.encoder == H264Encoder::Libx264 || req.start == 0.0 {
                "h264_nvenc"
            } else {
                "libopenh264"
            };
            Ok(ExportResult {
                match_index: 0,
                output_path: p.to_path_buf(),
                duration_ms: 5,
                encoder_used: enc.into(),
                fallback_from: None,
            })
        },
        |_args, _cwd, _dur, _p, _c| {
            concat_called.store(true, Ordering::Release);
            Ok(AttemptOutcome {
                returncode: 0,
                stderr_tail: String::new(),
            })
        },
    )
    .unwrap();
    assert_eq!((bad_summary.success, bad_summary.failure), (0, 1));
    assert!(!concat_called.load(Ordering::Acquire), "must not concat mismatched codecs");
    assert!(events_bad.lock().unwrap().iter().any(|e| {
        e.payload()["type"] == "error"
            && e.payload()["error_message"]
                .as_str()
                .is_some_and(|m| m.contains("instead of expected 'libopenh264'"))
    }));
}
