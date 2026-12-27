//! Tier 2 integration tests for `PR 4-2b1`: plugin integrity exit 7 and Y800/FFmpeg parity.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use allaganeye_core::error::ErrorKind;
use allaganeye_core::ffmpeg_path::find_ffmpeg;
use allaganeye_core::integrity::check_cli;
use allaganeye_obs_core::detector::compute_mean_brightness_y800;

fn find_built_cli() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let target_dir = exe.parent()?.parent()?;
    let name = if cfg!(windows) {
        "allaganeye.exe"
    } else {
        "allaganeye"
    };
    let cand = target_dir.join(name);
    cand.is_file().then_some(cand)
}

fn detect_encoder(ffmpeg: &Path) -> &'static str {
    let out = Command::new(ffmpeg)
        .args(["-hide_banner", "-encoders"])
        .output()
        .ok();
    let txt = out
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    for enc in ["libx264", "libopenh264", "mpeg4"] {
        if txt.contains(&format!(" {enc} ")) {
            return enc;
        }
    }
    "mpeg4"
}

fn synthesize_mp4(ffmpeg: &Path, path: &Path) {
    let enc = detect_encoder(ffmpeg);
    let filter = "color=c=#80a080:s=320x180:r=10:d=4[m1];color=c=black:s=320x180:r=10:d=4[b1];[m1][b1]concat=n=2:v=1:a=0[v]";
    let status = Command::new(ffmpeg)
        .args([
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-filter_complex",
            filter,
            "-map",
            "[v]",
            "-c:v",
            enc,
            "-pix_fmt",
            "yuv420p",
            "-g",
            "10",
        ])
        .arg(path)
        .status()
        .expect("spawn ffmpeg");
    assert!(status.success(), "ffmpeg synthesize failed");
}

#[test]
fn plugin_integrity_manifest_rejects_missing_dll_with_exit7_kind() {
    let dir = tempfile::tempdir().unwrap();
    let dll = dir.path().join("allaganeye-obs.dll");
    fs::write(&dll, b"dll-bytes-123").unwrap();
    let manifest = dir.path().join("integrity-manifest.json");
    fs::write(
        &manifest,
        r#"{"version":1,"files":[{"path":"allaganeye-obs.dll","size":13}]}"#,
    )
    .unwrap();
    assert!(check_cli(&manifest, dir.path(), None).is_ok());

    fs::remove_file(&dll).unwrap();
    let err = check_cli(&manifest, dir.path(), None).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Integrity);
    assert_eq!(err.exit_code(), 7);
}

#[test]
fn y800_brightness_matches_ffmpeg_gray_within_one_level() {
    let Ok(ffmpeg) = find_ffmpeg() else { return };
    let dir = tempfile::tempdir().unwrap();
    let video = dir.path().join("parity.mp4");
    synthesize_mp4(&ffmpeg, &video);

    for ts in ["1.0", "6.0"] {
        // Matches Pass 1 ffmpeg filter in crates/allaganeye-core/src/video/detector.rs.
        let gray = Command::new(&ffmpeg)
            .args([
                "-v",
                "error",
                "-ss",
                ts,
                "-i",
                video.to_str().unwrap(),
                "-frames:v",
                "1",
                "-vf",
                "scale=320:180,format=gray",
                "-f",
                "rawvideo",
                "-pix_fmt",
                "gray",
                "pipe:1",
            ])
            .output()
            .unwrap();
        assert!(gray.status.success());
        // Full-range Y-plane matches OBS VIDEO_FORMAT_Y800 + VIDEO_RANGE_FULL.
        let yuv = Command::new(&ffmpeg)
            .args([
                "-v",
                "error",
                "-ss",
                ts,
                "-i",
                video.to_str().unwrap(),
                "-frames:v",
                "1",
                "-vf",
                "scale=320:180:out_range=pc",
                "-f",
                "rawvideo",
                "-pix_fmt",
                "yuvj420p",
                "pipe:1",
            ])
            .output()
            .unwrap();
        assert!(yuv.status.success());
        let b_gray = compute_mean_brightness_y800(&gray.stdout, 320, 180, 320).unwrap();
        let b_y = compute_mean_brightness_y800(&yuv.stdout[..320 * 180], 320, 180, 320).unwrap();
        assert!(
            (b_gray - b_y).abs() <= 1.0,
            "ts={ts}: gray={b_gray}, y={b_y}"
        );
        if ts == "6.0" {
            assert!(
                b_y < 15.0,
                "full-range black must stay below blackout_threshold=15.0, got {b_y}"
            );
        }
    }
}

#[test]
fn cli_version_checks_plugin_manifest_exit7() {
    let Some(cli_bin) = find_built_cli() else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let staged_cli = dir.path().join(if cfg!(windows) {
        "allaganeye.exe"
    } else {
        "allaganeye"
    });
    fs::copy(&cli_bin, &staged_cli).unwrap();
    let dll = dir.path().join("allaganeye-obs.dll");
    fs::write(&dll, b"dummy-dll").unwrap();
    let manifest = dir.path().join("integrity-manifest.json");
    fs::write(
        &manifest,
        r#"{"version":1,"files":[{"path":"allaganeye-obs.dll","size":9}]}"#,
    )
    .unwrap();
    let ok = Command::new(&staged_cli)
        .arg("--version")
        .env_remove("ALLAGANEYE_INTEGRITY_SKIP")
        .status()
        .unwrap();
    assert!(ok.success());
    fs::remove_file(&dll).unwrap();
    let bad = Command::new(&staged_cli)
        .arg("--version")
        .env_remove("ALLAGANEYE_INTEGRITY_SKIP")
        .status()
        .unwrap();
    assert_eq!(bad.code(), Some(7));
}
