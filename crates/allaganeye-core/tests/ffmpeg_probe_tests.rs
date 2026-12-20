use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use allaganeye_core::error::ErrorKind;
use allaganeye_core::ffmpeg_path::{
    check_dir, error_message, find_binary_with, find_ffmpeg, find_ffprobe, find_in_path,
    search_macos_known_paths, search_macos_known_paths_in, search_windows_known_paths,
    FFMPEG_ENV_VAR, Platform,
};
use allaganeye_core::video::probe::{
    parse_ffprobe_json, parse_ffprobe_output, parse_frame_rate, parse_frame_rate_rational,
    probe_video, probe_video_with_bin, vfr_diff_ratio,
};
use allaganeye_core::video::probe_state::{PresenceSample, PresenceState, ProbeFailurePolicy};
use proptest::prelude::*;
use serde_json::json;
use tempfile::TempDir;

#[test]
fn ffmpeg_path_check_dir_and_find_in_path() {
    let dir = TempDir::new().unwrap();
    let other = TempDir::new().unwrap();
    assert!(check_dir(dir.path(), "ffmpeg").is_none());
    assert!(find_in_path("ffmpeg", None).is_none());

    let no_ext = dir.path().join("ffmpeg");
    fs::write(&no_ext, b"x").unwrap();
    assert_eq!(check_dir(dir.path(), "ffmpeg"), Some(no_ext.clone()));

    let exe_bin = other.path().join("ffprobe.exe");
    fs::write(&exe_bin, b"x").unwrap();
    assert_eq!(check_dir(other.path(), "ffprobe"), Some(exe_bin.clone()));

    let joined = std::env::join_paths([dir.path(), other.path()]).unwrap();
    assert_eq!(find_in_path("ffmpeg", Some(&joined)), Some(no_ext));
    assert_eq!(find_in_path("ffprobe", Some(&joined)), Some(exe_bin));
    assert!(find_in_path("absent", Some(&joined)).is_none());
}

#[test]
fn ffmpeg_path_windows_and_macos_known_paths() {
    assert!(search_windows_known_paths(None, "ffmpeg").is_none());
    let local = TempDir::new().unwrap();
    assert!(search_windows_known_paths(Some(local.path()), "ffmpeg").is_none());

    let old_bin = local
        .path()
        .join("Microsoft/WinGet/Packages/Gyan.FFmpeg_1/ffmpeg-7.0/bin/ffmpeg.exe");
    let new_bin = local
        .path()
        .join("Microsoft/WinGet/Packages/Gyan.FFmpeg_2/ffmpeg-8.0/bin/ffmpeg.exe");
    let noise_pkg = local
        .path()
        .join("Microsoft/WinGet/Packages/Other.Pkg/ffmpeg-9.0/bin/ffmpeg.exe");
    let noise_ver = local
        .path()
        .join("Microsoft/WinGet/Packages/Gyan.FFmpeg_3/other-dir/bin/ffmpeg.exe");
    for p in [&old_bin, &new_bin, &noise_pkg, &noise_ver] {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, b"bin").unwrap();
    }
    let earlier = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    let later = SystemTime::UNIX_EPOCH + Duration::from_secs(1_750_000_000);
    fs::OpenOptions::new()
        .write(true)
        .open(&old_bin)
        .unwrap()
        .set_modified(earlier)
        .unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&new_bin)
        .unwrap()
        .set_modified(later)
        .unwrap();
    assert_eq!(
        search_windows_known_paths(Some(local.path()), "ffmpeg"),
        Some(new_bin.clone())
    );

    // Ensure non-matching package/version names alone return None.
    let only_noise = TempDir::new().unwrap();
    let n1 = only_noise
        .path()
        .join("Microsoft/WinGet/Packages/Other.Pkg/ffmpeg-9.0/bin/ffmpeg.exe");
    fs::create_dir_all(n1.parent().unwrap()).unwrap();
    fs::write(&n1, b"x").unwrap();
    assert!(search_windows_known_paths(Some(only_noise.path()), "ffmpeg").is_none());

    let brew = TempDir::new().unwrap();
    let intel = TempDir::new().unwrap();
    assert!(search_macos_known_paths_in(&[brew.path(), intel.path()], "ffmpeg").is_none());
    let brew_bin = brew.path().join("ffmpeg");
    fs::write(&brew_bin, b"x").unwrap();
    assert_eq!(
        search_macos_known_paths_in(&[brew.path(), intel.path()], "ffmpeg"),
        Some(brew_bin)
    );
    assert!(search_macos_known_paths("definitely-nonexistent-allaganeye-bin").is_none());
}

#[test]
fn ffmpeg_path_resolution_precedence_errors_and_cache() {
    let dir = TempDir::new().unwrap();
    let env_bin = dir.path().join("ffmpeg.exe");
    fs::write(&env_bin, b"x").unwrap();
    let path_bin = PathBuf::from("/usr/bin/ffmpeg");

    // PATH beats ALLAGANEYE_FFMPEG.
    assert_eq!(
        find_binary_with(
            "ffmpeg",
            Some(path_bin.clone()),
            Some(dir.path()),
            None,
            Platform::Linux
        )
        .unwrap(),
        path_bin
    );
    // Env var used when PATH misses.
    assert_eq!(
        find_binary_with("ffmpeg", None, Some(dir.path()), None, Platform::Linux).unwrap(),
        env_bin
    );
    // Empty PATH / empty env dir skipped cleanly.
    let empty_dir = TempDir::new().unwrap();
    let err = find_binary_with(
        "ffmpeg",
        Some(PathBuf::new()),
        Some(empty_dir.path()),
        None,
        Platform::Linux,
    )
    .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::VideoProcessing);
    assert_eq!(err.exit_code(), 3);
    assert!(err.message().contains("not found"));
    assert!(err.message().contains(FFMPEG_ENV_VAR));
    assert!(err.message().contains("LGPL"));

    // Windows known path fallback works via find_binary_with.
    let local = TempDir::new().unwrap();
    let wg_bin = local
        .path()
        .join("Microsoft/WinGet/Packages/Gyan.FFmpeg/ffmpeg-8.1/bin/ffmpeg.exe");
    fs::create_dir_all(wg_bin.parent().unwrap()).unwrap();
    fs::write(&wg_bin, b"x").unwrap();
    assert_eq!(
        find_binary_with("ffmpeg", None, None, Some(local.path()), Platform::Windows).unwrap(),
        wg_bin
    );

    let win_msg = error_message("ffmpeg", Platform::Windows);
    assert!(win_msg.contains("BtbN") && win_msg.contains("winget"));
    assert!(error_message("ffmpeg", Platform::MacOs).contains("Homebrew"));
    let _ = Platform::current();

    // Cached lookup returns identical path across repeated calls when ffmpeg/ffprobe are installed.
    if let (Ok(a), Ok(b)) = (find_ffmpeg(), find_ffmpeg()) {
        assert!(!a.as_os_str().is_empty());
        assert!(a.is_file());
        assert_eq!(a, b);
    }
    if let (Ok(a), Ok(b)) = (find_ffprobe(), find_ffprobe()) {
        assert!(!a.as_os_str().is_empty());
        assert!(a.is_file());
        assert_eq!(a, b);
    }
}

#[test]
fn probe_state_contracts() {
    let sample = PresenceSample {
        time: 12.5,
        state: PresenceState::Unknown,
        confidence: 0.0,
    };
    let encoded = serde_json::to_string(&sample).unwrap();
    let decoded: PresenceSample = serde_json::from_str(&encoded).unwrap();
    assert_eq!(decoded, sample);
    assert_ne!(PresenceState::Absent, PresenceState::Unknown);
    assert_eq!(
        serde_json::to_value(PresenceState::Present).unwrap(),
        json!("present")
    );
    assert_eq!(
        serde_json::to_value(ProbeFailurePolicy::Isolate).unwrap(),
        json!("isolate")
    );
    assert_eq!(
        serde_json::to_value(ProbeFailurePolicy::Raise).unwrap(),
        json!("raise")
    );
}

#[test]
fn probe_frame_rates_vfr_and_json_matrix() {
    assert!((parse_frame_rate("30/1") - 30.0).abs() < 1e-12);
    assert!((parse_frame_rate("60000/1001") - 59.94005994).abs() < 1e-4);
    for bad in ["0/0", "0/1", "invalid", "", "30", "abc/def", "-30/1", "30/1/2"] {
        assert_eq!(parse_frame_rate(bad), 0.0);
        assert_eq!(parse_frame_rate_rational(bad), (0, 0));
    }
    assert_eq!(parse_frame_rate_rational("60000/1001"), (60000, 1001));
    assert_eq!(parse_frame_rate_rational("30/1"), (30, 1));

    assert!(vfr_diff_ratio(30.0, 30.0).is_none());
    assert!(vfr_diff_ratio(100.0, 99.0).is_none()); // exactly 1.0% -> not > 1%
    assert!(vfr_diff_ratio(30.0, 25.0).unwrap() > 0.01);
    assert!(vfr_diff_ratio(0.0, 30.0).is_none());
    assert!(vfr_diff_ratio(30.0, 0.0).is_none());
    assert!(vfr_diff_ratio(f64::NAN, 30.0).is_none());
    assert!(vfr_diff_ratio(30.0, f64::NAN).is_none());
    assert!(vfr_diff_ratio(f64::INFINITY, 30.0).is_none());
    assert!(vfr_diff_ratio(30.0, f64::INFINITY).is_none());

    // Multiple video/audio streams: first stream wins.
    let multi = json!({
        "streams": [
            {"codec_type": "video", "codec_name": "h264", "width": 1920, "height": 1080, "r_frame_rate": "30/1"},
            {"codec_type": "video", "codec_name": "av1", "width": 640, "height": 360, "r_frame_rate": "60/1"},
            {"codec_type": "audio", "codec_name": "aac"},
            {"codec_type": "audio", "codec_name": "mp3"}
        ],
        "format": {"duration": "60.0"}
    })
    .to_string();
    let multi_res = parse_ffprobe_output(&multi).unwrap();
    assert_eq!(multi_res.codec, "h264");
    assert_eq!(multi_res.width, 1920);
    assert_eq!(multi_res.audio_codec.as_deref(), Some("aac"));

    // Missing duration -> "Cannot determine video duration" (distinct from unparseable message).
    let no_dur = json!({
        "streams": [{"codec_type": "video", "width": 100, "height": 100, "r_frame_rate": "30/1"}],
        "format": {}
    })
    .to_string();
    assert!(parse_ffprobe_output(&no_dur)
        .unwrap_err()
        .message()
        .contains("Cannot determine video duration"));

    // Numeric duration/dims and VFR warning ratio.
    let vfr_json = json!({
        "streams": [
            {
                "codec_type": "video",
                "codec_name": "hevc",
                "width": "1920",
                "height": "1080",
                "r_frame_rate": "60/1",
                "avg_frame_rate": "30/1"
            },
            {"codec_type": "audio", "codec_name": "opus"}
        ],
        "format": {"duration": 120.5}
    })
    .to_string();
    let (res, ratio) = parse_ffprobe_json(&vfr_json).unwrap();
    assert_eq!(res.width, 1920);
    assert_eq!(res.height, 1080);
    assert_eq!(res.fps, 60.0);
    assert_eq!(res.codec, "hevc");
    assert_eq!(res.audio_codec.as_deref(), Some("opus"));
    assert!(ratio.unwrap() > 0.49);

    // Invalid types -> exit 3; missing video -> exit 2.
    for bad_dur in [json!(true), json!("abc"), json!(0), json!(-1.0)] {
        let s = json!({
            "streams": [{"codec_type": "video", "width": 100, "height": 100, "r_frame_rate": "30/1"}],
            "format": {"duration": bad_dur}
        })
        .to_string();
        assert_eq!(parse_ffprobe_output(&s).unwrap_err().exit_code(), 3);
    }
    for bad_dim in [json!(true), json!("x"), json!(0), json!(-5), json!(12.5)] {
        let s = json!({
            "streams": [{"codec_type": "video", "width": bad_dim, "height": 100, "r_frame_rate": "30/1"}],
            "format": {"duration": "10"}
        })
        .to_string();
        assert_eq!(parse_ffprobe_output(&s).unwrap_err().exit_code(), 3);
    }
    let no_vid = json!({"streams": [{"codec_type": "audio", "codec_name": "aac"}], "format": {"duration": "10"}}).to_string();
    assert_eq!(parse_ffprobe_output(&no_vid).unwrap_err().exit_code(), 2);
}

#[test]
fn probe_real_fixture_and_subprocess_errors() {
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/smoke_3s.mp4");
    if find_ffprobe().is_ok() && fixture.is_file() {
        let res = probe_video(&fixture).expect("smoke_3s.mp4 must probe cleanly");
        assert!(res.duration > 0.0);
        assert!(res.width > 0 && res.height > 0);
        assert!(res.fps > 0.0);

        let err = probe_video(&fixture.with_file_name("missing_video_xyz.mp4")).unwrap_err();
        assert_eq!(err.exit_code(), 3);
        let detail = err.verbose_detail();
        assert!(detail.contains("command:"));
        assert!(detail.contains("return_code:"));
        assert!(detail.contains("stderr_tail:"));
    }

    let missing_bin = Path::new("definitely-missing-allaganeye-ffprobe-xyz");
    let err_nf = probe_video_with_bin(Path::new("x.mp4"), missing_bin).unwrap_err();
    assert_eq!(err_nf.exit_code(), 3);
    assert!(err_nf.message().contains("ffprobe not found"));

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        use allaganeye_core::error::STDERR_TAIL_BYTES;
        use allaganeye_core::video::probe::probe_video_with_bin_and_timeout;
        let dir = TempDir::new().unwrap();

        // Timeout test: kills child and returns exit 3.
        let slow = dir.path().join("slow_ffprobe.sh");
        fs::write(&slow, "#!/bin/sh\nsleep 2\n").unwrap();
        fs::set_permissions(&slow, fs::Permissions::from_mode(0o755)).unwrap();
        let err_to =
            probe_video_with_bin_and_timeout(Path::new("x.mp4"), &slow, Duration::from_millis(80))
                .unwrap_err();
        assert_eq!(err_to.exit_code(), 3);
        assert!(err_to.message().contains("timed out"));

        // Non-zero exit with > STDERR_TAIL_BYTES stderr + invalid UTF-8 bytes decoded lossily.
        let fail = dir.path().join("fail_ffprobe.sh");
        fs::write(
            &fail,
            format!(
                "#!/bin/sh\nprintf '%{}sEND\\377\\n' 'x' >&2\nexit 2\n",
                STDERR_TAIL_BYTES + 200
            ),
        )
        .unwrap();
        fs::set_permissions(&fail, fs::Permissions::from_mode(0o755)).unwrap();
        let err_fail = probe_video_with_bin(Path::new("x.mp4"), &fail).unwrap_err();
        assert_eq!(err_fail.exit_code(), 3);
        let tail = err_fail
            .context()
            .iter()
            .find(|(k, _)| k == "stderr_tail")
            .unwrap()
            .1
            .as_str();
        assert_eq!(tail.chars().count(), STDERR_TAIL_BYTES);
        assert!(tail.contains("END"));

        // Non-executable file -> PermissionDenied (Io), not NotFound.
        let non_exec = dir.path().join("not_exec.sh");
        fs::write(&non_exec, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&non_exec, fs::Permissions::from_mode(0o644)).unwrap();
        let err_io = probe_video_with_bin(Path::new("x.mp4"), &non_exec).unwrap_err();
        assert_eq!(err_io.exit_code(), 3);
        assert!(
            err_io.message().contains("ffprobe execution failed"),
            "unexpected message: {}",
            err_io.message()
        );
    }
    let _ = OsStr::new("keep");
}

proptest! {
    #[test]
    fn frame_rate_parsers_never_panic(s in ".{0,32}") {
        let fps = parse_frame_rate(&s);
        prop_assert!(fps >= 0.0 && fps.is_finite());
        let (n, d) = parse_frame_rate_rational(&s);
        if n > 0 || d > 0 {
            prop_assert!(n > 0 && d > 0);
        }
    }

    #[test]
    fn valid_positive_rationals_roundtrip(n in 1u64..120_000, d in 1u64..10_000) {
        let s = format!("{n}/{d}");
        prop_assert_eq!(parse_frame_rate_rational(&s), (n, d));
        let fps = parse_frame_rate(&s);
        prop_assert!((fps - (n as f64 / d as f64)).abs() < 1e-9);
    }
}
