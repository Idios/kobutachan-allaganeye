use std::fs;
use std::path::Path;

use allaganeye_core::error::ErrorKind;
use allaganeye_core::ffmpeg_path::Platform;
use allaganeye_core::pipeline::helpers::{
    auto_sample_interval, check_disk_space, check_disk_space_for_estimated,
    check_disk_space_with_free, clean_region_text, estimate_output_size,
    estimate_output_size_bytes, find_gaps, format_bytes, format_eta, format_region_token,
    parse_ffmpeg_version_line, partition_post_match, probe_ffmpeg_version,
    probe_ffmpeg_version_with, resolve_gpu_mode_with_available, workers_summary_str,
    DiskSpaceStatus, REGION_TOKEN_MAX_LEN,
};
use allaganeye_core::system_info::probe_disk_usage_bytes_with;
use allaganeye_core::video::detector_alg::MatchBoundary;
use proptest::prelude::*;
use serde_json::json;
use tempfile::TempDir;

fn seg(start: f64, end: f64, match_type: &str, post_match: Option<bool>) -> MatchBoundary {
    MatchBoundary {
        start,
        end,
        match_type: match_type.into(),
        post_match,
    }
}

#[test]
fn disk_space_checks_and_quoting() {
    let dir = TempDir::new().unwrap();
    let video = dir.path().join("my video.mp4");
    fs::write(&video, vec![0u8; 1_000_000]).unwrap();
    let out_dir = dir.path().join("out");
    let bounds = vec![seg(0.0, 900.0, "unknown", None)];
    // estimated = 1_000_000 * 0.9 * 1.1 = 990_000
    assert_eq!(estimate_output_size(&video, &bounds, 1000.0), 990_000);
    assert_eq!(estimate_output_size(&dir.path().join("missing.mp4"), &bounds, 1000.0), 0);
    assert_eq!(estimate_output_size_bytes(1_000_000, &bounds, f64::NAN), 0);
    assert_eq!(estimate_output_size_bytes(1_000_000, &[], 1000.0), 0);
    assert_eq!(estimate_output_size_bytes(1_000_000, &[seg(10.0, 5.0, "unknown", None)], 1000.0), 0);
    assert_eq!(estimate_output_size_bytes(1_000_000, &[seg(0.0, f64::INFINITY, "unknown", None)], 1000.0), 0);

    // Insufficient space quotes paths containing spaces and includes recovery command.
    let err = check_disk_space_with_free(&video, &bounds, 1000.0, &out_dir, Some(1_000))
        .expect_err("expected insufficient disk space");
    assert_eq!(err.kind(), ErrorKind::General);
    assert!(err.message().contains("Not enough disk space"));
    #[cfg(windows)]
    {
        let drive = out_dir
            .components()
            .next()
            .and_then(|c| match c {
                std::path::Component::Prefix(p) => {
                    Some(p.as_os_str().to_string_lossy().into_owned())
                }
                _ => None,
            })
            .unwrap_or_else(|| out_dir.display().to_string());
        assert!(err.message().contains(&format!("({drive})")), "msg={}", err.message());
    }
    #[cfg(not(windows))]
    assert!(err.message().contains(&format!("({})", out_dir.display())));
    assert!(err.message().contains("allaganeye split \""));

    // No spaces -> unquoted path.
    let plain_video = dir.path().join("video.mp4");
    fs::write(&plain_video, vec![0u8; 1_000_000]).unwrap();
    let err_plain = check_disk_space_for_estimated(&plain_video, 990_000, &out_dir, Some(989_999))
        .expect_err("estimated > free");
    assert!(!err_plain.message().contains("split \""));
    // Boundary: estimated == free is NOT insufficient, triggers tight warning.
    match check_disk_space_for_estimated(&plain_video, 1000, &out_dir, Some(1000)).unwrap() {
        DiskSpaceStatus::TightWarning { estimated, free, .. } => {
            assert_eq!((estimated, free), (1000, 1000));
        }
        other => panic!("expected tight warning, got {other:?}"),
    }
    // Boundary: estimated == 0.8 * free -> Ok (strict >).
    assert_eq!(
        check_disk_space_for_estimated(&plain_video, 800, &out_dir, Some(1000)).unwrap(),
        DiskSpaceStatus::Ok
    );
    // Tight warning: estimated > 0.8 * free.
    match check_disk_space_for_estimated(&plain_video, 801, &out_dir, Some(1000)).unwrap() {
        DiskSpaceStatus::TightWarning { message, .. } => assert!(message.contains("Warning:")),
        other => panic!("expected tight warning, got {other:?}"),
    }
    // Graceful skips: free=None or estimated=0.
    assert_eq!(
        check_disk_space_for_estimated(&plain_video, 999_999, &out_dir, None).unwrap(),
        DiskSpaceStatus::Ok
    );
    assert_eq!(
        check_disk_space_for_estimated(&plain_video, 0, &out_dir, Some(0)).unwrap(),
        DiskSpaceStatus::Ok
    );
    // post_match excluded from budget when caller partitions first.
    let (active, _) = partition_post_match(&[seg(0.0, 500.0, "fl_match", None), seg(500.0, 1000.0, "unknown", Some(true))]);
    assert_eq!(estimate_output_size(&plain_video, &active, 1000.0), 550_000);
    // check_disk_space with estimated=0 does not create output_dir.
    let untouched = dir.path().join("untouched");
    assert_eq!(check_disk_space(&plain_video, &[], 1000.0, &untouched).unwrap(), DiskSpaceStatus::Ok);
    assert!(!untouched.exists());
    // Real path with tiny file succeeds on writable temp dir.
    assert!(check_disk_space(&plain_video, &active, 1000.0, &out_dir).is_ok());
}

#[test]
fn probe_disk_usage_bytes_windows_and_linux() {
    let dir = TempDir::new().unwrap();
    let linux_out = "Filesystem 1024-blocks Used Available Capacity Mounted on\n/dev/sda1 1000 400 600 40% /\n";
    let got_linux = probe_disk_usage_bytes_with(dir.path(), Platform::Linux, &mut |cmd, _| {
        assert_eq!(cmd[0], "df");
        Some(linux_out.to_string())
    });
    assert_eq!(got_linux, Some((600 * 1024, 1000 * 1024)));

    // Windows invalid drive label returns None without running subprocesses.
    let mut called = false;
    assert_eq!(
        probe_disk_usage_bytes_with(Path::new("/tmp"), Platform::Windows, &mut |_, _| {
            called = true;
            None
        }),
        None
    );
    assert!(!called);
}

#[test]
fn region_token_version_workers_and_gpu_edge_cases() {
    // Non-string source and truthy/falsy fallback_reason values.
    let tok_bool = format_region_token(Some(&json!({
        "coarse": {"x": 0.0, "y": 0.0, "w": 1.0, "h": 1.0, "confidence": 1.0, "source": "fallback"},
        "fallback_reason": true
    })));
    assert_eq!(tok_bool, "full_frame, fallback=True");
    let tok_zero = format_region_token(Some(&json!({
        "coarse": {"x": 0.0, "y": 0.0, "w": 1.0, "h": 1.0, "confidence": 1.0, "source": "fallback"},
        "fallback_reason": 0
    })));
    assert_eq!(tok_zero, "full_frame");
    let tok_empty = format_region_token(Some(&json!({
        "coarse": {"x": 0.0, "y": 0.0, "w": 1.0, "h": 1.0, "confidence": 1.0, "source": "fallback"},
        "fallback_reason": ""
    })));
    assert_eq!(tok_empty, "full_frame");
    let tok_missing_src = format_region_token(Some(&json!({
        "coarse": {"x": 0.1, "y": 0.2, "w": 0.3, "h": 0.4}
    })));
    assert_eq!(tok_missing_src, "?(0.10,0.20,0.30,0.40)");
    let tok_num_reason = format_region_token(Some(&json!({
        "coarse": {"x": 0.0, "y": 0.0, "w": 1.0, "h": 1.0, "confidence": 1.0, "source": "fallback"},
        "fallback_reason": 42
    })));
    assert_eq!(tok_num_reason, "full_frame, fallback=42");
    assert_eq!(
        format_region_token(Some(&json!({
            "coarse": {"x": 0.0, "y": 0.0, "w": 1.0, "h": 1.0, "confidence": 1.0, "source": "fallback"},
            "fallback_reason": false
        }))),
        "full_frame"
    );
    assert_eq!(
        format_region_token(Some(&json!({
            "coarse": {"x": 0.0, "y": 0.0, "w": 1.0, "h": 1.0, "confidence": 1.0, "source": "fallback"},
            "fallback_reason": []
        }))),
        "full_frame"
    );
    assert_eq!(
        format_region_token(Some(&json!({
            "coarse": {"x": 0.0, "y": 0.0, "w": 1.0, "h": 1.0, "confidence": 1.0, "source": "fallback"},
            "fallback_reason": ["x"]
        }))),
        "full_frame, fallback=[\"x\"]"
    );
    assert_eq!(
        format_region_token(Some(&json!({
            "coarse": {"x": 0.0, "y": 0.0, "w": 1.0, "h": 1.0, "confidence": 1.0, "source": "fallback"},
            "fallback_reason": {}
        }))),
        "full_frame"
    );
    assert_eq!(
        format_region_token(Some(&json!({
            "coarse": {"x": 0.0, "y": 0.0, "w": 1.0, "h": 1.0, "confidence": 1.0, "source": "fallback"},
            "fallback_reason": {"k": 1}
        }))),
        "full_frame, fallback={\"k\":1}"
    );
    assert_eq!(format_eta(-5.0), "0s");
    assert_eq!(format_eta(f64::NAN), "0s");
    assert_eq!(format_eta(f64::INFINITY), "0s");
    let exact_32 = "a".repeat(REGION_TOKEN_MAX_LEN);
    assert_eq!(clean_region_text(&exact_32), exact_32);
    assert_eq!(clean_region_text(&format!("{exact_32}b")), format!("{exact_32}..."));

    // Non-matching ffmpeg version lines and missing binary.
    assert_eq!(parse_ffmpeg_version_line("ffmpeg version 1.2"), "1.2");
    assert_eq!(parse_ffmpeg_version_line("ffmpeg version 1.2."), "1.2");
    assert_eq!(parse_ffmpeg_version_line("ffmpeg version 12"), "12");
    assert_eq!(parse_ffmpeg_version_line("ffmpeg version .5"), ".5");
    assert_eq!(parse_ffmpeg_version_line("ffmpeg version 12-foo"), "12-foo");
    assert_eq!(parse_ffmpeg_version_line("ffmpeg version 5.0.1"), "5.0.1");
    assert_eq!(parse_ffmpeg_version_line("ffmpeg version 5.0.1."), "5.0.1");
    assert_eq!(parse_ffmpeg_version_line("ffmpeg version"), "(unknown)");
    assert_eq!(parse_ffmpeg_version_line("other version 1.2.3"), "(unknown)");
    assert_eq!(probe_ffmpeg_version_with(Path::new("/nonexistent-pr3-2e1/ffmpeg")), "(unknown)");
    let sys_ver = probe_ffmpeg_version();
    assert!(!sys_ver.is_empty() && sys_ver != "xyzzy");

    // workers_summary_str and GPU auto/explicit edge cases.
    assert_eq!(workers_summary_str(Some(6), 16), "6");
    assert_eq!(workers_summary_str(None, 0), "auto (4)");
    assert_eq!(workers_summary_str(None, 64), "auto (32)");
    let gpu_empty = resolve_gpu_mode_with_available(None, Some(""), Some("av1"), vec![]).unwrap();
    assert!(gpu_empty.use_gpu && gpu_empty.vendor.is_none() && gpu_empty.auto_selected);
    let gpu_exp = resolve_gpu_mode_with_available(Some(true), Some("auto"), Some("mpeg2video"), vec!["nvidia".into()]).unwrap();
    assert!(gpu_exp.use_gpu && gpu_exp.vendor.as_deref() == Some("nvidia") && !gpu_exp.auto_selected);
}

#[cfg(unix)]
#[test]
fn probe_ffmpeg_version_with_mock_script() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new().unwrap();
    let ok_sh = dir.path().join("ffmpeg_ok.sh");
    fs::write(&ok_sh, "#!/bin/sh\necho 'ffmpeg version n7.1.2-test Copyright'\n").unwrap();
    let mut perms = fs::metadata(&ok_sh).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&ok_sh, perms).unwrap();
    assert_eq!(probe_ffmpeg_version_with(&ok_sh), "7.1.2");

    let fail_sh = dir.path().join("ffmpeg_fail.sh");
    fs::write(&fail_sh, "#!/bin/sh\nexit 1\n").unwrap();
    let mut perms = fs::metadata(&fail_sh).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&fail_sh, perms).unwrap();
    assert_eq!(probe_ffmpeg_version_with(&fail_sh), "(unknown)");
}

proptest! {
    #[test]
    fn prop_auto_sample_interval_monotonic_default(dur in 0.0f64..30_000.0) {
        let iv = auto_sample_interval(dur, 1.0);
        prop_assert!(iv == 1.0 || iv == 2.0 || iv == 3.0);
        prop_assert_eq!(auto_sample_interval(dur, 2.5), 2.5);
    }

    #[test]
    fn prop_partition_post_match_preserves_count_and_order(flags in proptest::collection::vec(any::<bool>(), 0..32)) {
        let bounds: Vec<MatchBoundary> = flags
            .iter()
            .enumerate()
            .map(|(i, &pm)| seg(i as f64 * 10.0, i as f64 * 10.0 + 5.0, "unknown", pm.then_some(true)))
            .collect();
        let (active, post) = partition_post_match(&bounds);
        prop_assert_eq!(active.len() + post.len(), bounds.len());
        prop_assert!(active.iter().all(|b| b.post_match != Some(true)));
        prop_assert!(post.iter().all(|b| b.post_match == Some(true)));
    }

    #[test]
    fn prop_find_gaps_respects_min_gap(
        starts in proptest::collection::vec(0.0f64..500.0, 0..10),
        min_gap in 0.0f64..200.0,
    ) {
        let mut cursor = 0.0;
        let bounds: Vec<MatchBoundary> = starts
            .into_iter()
            .map(|d| {
                let s = cursor + d;
                cursor = s + 10.0;
                seg(s, cursor, "unknown", None)
            })
            .collect();
        let gaps = find_gaps(&bounds, min_gap);
        prop_assert!(gaps.iter().all(|g| g.duration >= min_gap && (g.end - g.start - g.duration).abs() < 1e-9));
    }

    #[test]
    fn prop_clean_region_text_strips_controls_and_caps(raw in ".*") {
        let cleaned = clean_region_text(&raw);
        prop_assert!(cleaned.chars().all(|c| c == ' ' || (!c.is_control() && !c.is_whitespace())));
        prop_assert!(cleaned.chars().count() <= REGION_TOKEN_MAX_LEN + 3);
    }

    #[test]
    fn prop_format_eta_and_bytes_nonempty(secs in 0.0f64..50_000.0, bytes in 0u64..100_000_000_000) {
        let eta = format_eta(secs);
        prop_assert!(eta.contains('s') || eta.contains('m') || eta.contains('h'));
        let fb = format_bytes(bytes);
        prop_assert!(fb.ends_with(" KB") || fb.ends_with(" MB") || fb.ends_with(" GB"));
    }
}
