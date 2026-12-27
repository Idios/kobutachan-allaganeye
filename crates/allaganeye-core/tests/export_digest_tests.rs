//! Unit tests for `digest` pure helpers and `ffmpeg_runner` partial / `current_dir` helpers (`#1228`).

use std::ffi::{OsStr, OsString};
use std::fs;
use std::sync::atomic::AtomicBool;
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use allaganeye_core::export::clips::Clip;
use allaganeye_core::export::digest::{
    format_concat_list, format_digest_name_with_date, order_clips_for_digest,
    resolve_digest_path_for, DigestOrder, DEFAULT_DIGEST_NAME,
};
use allaganeye_core::export::encoder::H264Encoder;
use allaganeye_core::export::ffmpeg_runner::{
    cleanup_stale_partials_at, run_export_into_partial_with, run_single_attempt_in_dir,
    AttemptOutcome, ExportAttemptRequest,
};
use allaganeye_core::export::schema::ExportError;
use allaganeye_core::highlights::scoring::Highlight;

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
    let mut fallbacks = Vec::new();
    let mut fb = |from: H264Encoder, to: H264Encoder, _msg: &str| fallbacks.push((from, to));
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
    assert_eq!(fallbacks, vec![(H264Encoder::Nvenc, H264Encoder::Libx264)]);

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
    assert!(err_t3.message.contains("libx264 retry exited with 1"));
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
