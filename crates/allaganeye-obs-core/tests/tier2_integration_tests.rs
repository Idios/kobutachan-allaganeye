//! Tier 2 integration tests for `PR 4-2b1`: plugin integrity exit 7 and Y800/FFmpeg parity.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use std::sync::Arc;
use std::time::{Duration, Instant};

use allaganeye_core::error::ErrorKind;
use allaganeye_core::ffmpeg_path::{find_ffmpeg, find_ffprobe};
use allaganeye_core::integrity::check_cli;
use allaganeye_obs_core::detector::{compute_mean_brightness_y800, LiveMatchBoundary};
use allaganeye_obs_core::host::{
    resolve_bundled_tools, BundledTools, CliRunSpec, CliStepOutcome, JobCancellation, ObsHost,
    Option3CutMetric, SystemObsHost,
};
use allaganeye_obs_core::session::{JobStatus, SessionManager};
use serde_json::Value;

struct FastDebounceHost {
    inner: SystemObsHost,
}

impl ObsHost for FastDebounceHost {
    fn tools(&self) -> &BundledTools {
        self.inner.tools()
    }
    fn verify_integrity(
        &self,
        plugin_dir: &Path,
        log_root: &Path,
    ) -> Option<allaganeye_core::integrity::IntegrityErrorPayload> {
        self.inner.verify_integrity(plugin_dir, log_root)
    }
    fn run_cli_step(
        &self,
        spec: &CliRunSpec,
        cancel: &JobCancellation,
        on_progress: &mut dyn FnMut(u32),
    ) -> Result<CliStepOutcome, String> {
        self.inner.run_cli_step(spec, cancel, on_progress)
    }
    fn run_option3_cut(
        &self,
        session_id: u64,
        recording_path: &Path,
        out_dir: &Path,
        boundary: &LiveMatchBoundary,
        cancel: &JobCancellation,
    ) -> Option3CutMetric {
        self.inner
            .run_option3_cut(session_id, recording_path, out_dir, boundary, cancel)
    }
    fn debounce_duration(&self) -> Duration {
        Duration::from_millis(200)
    }
}

fn wait_until(timeout: Duration, mut pred: impl FnMut() -> bool) {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if pred() {
            return;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!("condition not met within {timeout:?}");
}

fn synthesize_36s_mp4(ffmpeg: &Path, path: &Path) {
    let enc = detect_encoder(ffmpeg);
    let filter = "color=c=#80a080:s=320x180:r=10:d=16[m1];color=c=black:s=320x180:r=10:d=4[b1];color=c=#6080b0:s=320x180:r=10:d=16[m2];[m1][b1][m2]concat=n=3:v=1:a=0[v]";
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
    assert!(status.success(), "ffmpeg synthesize 36s failed");
}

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

#[test]
fn option3b_live_samples_parity_and_temp_cleanup() {
    let (Ok(ffmpeg), Ok(_), Some(cli_bin)) = (find_ffmpeg(), find_ffprobe(), find_built_cli())
    else {
        return; // skip cleanly when ffmpeg or built CLI binary is absent in CI
    };
    let dir = tempfile::tempdir().unwrap();
    let video = dir.path().join("synth.mp4");
    synthesize_36s_mp4(&ffmpeg, &video);

    let base_out = dir.path().join("baseline");
    let st = Command::new(&cli_bin)
        .args([
            "detect",
            video.to_str().unwrap(),
            "-o",
            base_out.to_str().unwrap(),
            "--min-match-duration",
            "10",
            "--min-blackout-duration",
            "1.5",
            "--no-indicators",
            "--no-cache",
            "--no-gpu",
        ])
        .status()
        .unwrap();
    assert!(st.success());
    let base_meta: Value =
        serde_json::from_str(&fs::read_to_string(base_out.join("metadata.json")).unwrap()).unwrap();

    let tools = resolve_bundled_tools(dir.path()).with_cli_override(cli_bin);
    let host = Arc::new(FastDebounceHost {
        inner: SystemObsHost::new(tools),
    });
    let mgr = SessionManager::new_with_host(dir.path(), None, host);
    mgr.set_config_json(&format!(
        r#"{{"output_dir":{},"min_match_duration_s":10.0,"min_blackout_duration_s":1.5}}"#,
        serde_json::to_string(dir.path().join("obs_out").to_str().unwrap()).unwrap()
    ))
    .unwrap();

    mgr.on_recording_start(video.to_str().unwrap());
    let bright = vec![140u8; 320 * 180];
    let dark = vec![0u8; 320 * 180];
    for s in 0..=36u64 {
        let buf = if (16..20).contains(&s) {
            &dark
        } else {
            &bright
        };
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut pushed = false;
        while Instant::now() < deadline {
            if mgr.push_frame_y800(buf, 320, 180, 320, s * 1_000_000_000) {
                pushed = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(
            pushed,
            "push_frame_y800 timed out waiting for worker channel space at s={s}"
        );
    }
    mgr.on_recording_stop(video.to_str().unwrap(), 0, 37);

    // Immediately verify temp --live-samples JSON exists before debounce expires.
    let temp_live = mgr.snapshot_jobs()[0].live_samples_path.clone().unwrap();
    assert!(
        temp_live.is_file(),
        "expected temp live samples file: {}",
        temp_live.display()
    );

    wait_until(Duration::from_secs(30), || {
        matches!(
            mgr.snapshot_jobs()[0].status,
            JobStatus::Completed | JobStatus::Failed
        )
    });
    let job = &mgr.snapshot_jobs()[0];
    assert_eq!(job.status, JobStatus::Completed, "job={job:?}");

    let obs_meta_path = dir
        .path()
        .join("obs_out")
        .join("synth_allaganeye")
        .join("metadata.json");
    let obs_meta: Value =
        serde_json::from_str(&fs::read_to_string(obs_meta_path).unwrap()).unwrap();
    assert_eq!(obs_meta["matches"], base_meta["matches"]);
    assert!(
        !temp_live.exists(),
        "temp live samples file must be deleted: {}",
        temp_live.display()
    );
}

#[test]
fn process_file_and_cancel_all_stops_job_cleanly() {
    let (Ok(ffmpeg), Ok(_), Some(cli_bin)) = (find_ffmpeg(), find_ffprobe(), find_built_cli())
    else {
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let video = dir.path().join("cancel.mp4");
    synthesize_mp4(&ffmpeg, &video);
    let mgr = SessionManager::new_with_host(
        dir.path(),
        None,
        Arc::new(FastDebounceHost {
            inner: SystemObsHost::new(resolve_bundled_tools(dir.path()).with_cli_override(cli_bin)),
        }),
    );
    let _job_id = mgr.process_file(video.to_str().unwrap()).unwrap();
    mgr.cancel_all();
    wait_until(Duration::from_secs(5), || {
        mgr.snapshot_jobs()[0].status == JobStatus::Cancelled
    });
}
