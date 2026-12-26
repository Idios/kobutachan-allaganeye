//! G6 real-video `clips` encoding gate (port of `tests/test_clips_slow.py`, `#135`).
//!
//! Marked `#[ignore = "real video: G6 clips"]` for Windows execution with `obs-20260116_1.mp4`.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use allaganeye_core::ffmpeg_path::find_ffmpeg;
use assert_cmd::cargo::cargo_bin_cmd;
use serde_json::json;

const EVENT_TIMESTAMP: f64 = 493.4;
const PRE: f64 = 2.0;
const POST: f64 = 2.0;
const EXPECTED_LENGTH: f64 = PRE + POST + 1.5;
const COPY_TOLERANCE: f64 = 2.5;
const H264_TOLERANCE: f64 = 0.6;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

fn sample_video() -> PathBuf {
    let base = match env::var("ALLAGANEYE_SAMPLE_VIDEO_DIR") {
        Ok(v) if !v.trim().is_empty() => PathBuf::from(v),
        _ => repo_root().join("test-data"),
    };
    let video = base.join("obs-20260116_1.mp4");
    assert!(video.is_file(), "sample video not found: {}", video.display());
    video
}

fn probe_duration(path: &Path) -> f64 {
    let ffmpeg = find_ffmpeg().expect("ffmpeg not found");
    let ffprobe_name = if cfg!(windows) { "ffprobe.exe" } else { "ffprobe" };
    let sibling = ffmpeg.with_file_name(ffprobe_name);
    let ffprobe = if sibling.is_file() {
        sibling
    } else {
        PathBuf::from(ffprobe_name)
    };
    let out = Command::new(ffprobe)
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "default=noprint_wrappers=1:nokey=1",
        ])
        .arg(path)
        .output()
        .expect("ffprobe failed to spawn");
    assert!(out.status.success(), "ffprobe failed: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse::<f64>()
        .expect("ffprobe duration float")
}

fn run_clips_case(codec: &str, tolerance: f64) {
    let video = sample_video();
    let tmp = tempfile::tempdir().unwrap();
    let metadata_path = tmp.path().join("metadata.json");
    let payload = json!({
        "schema_version": "1",
        "source": video.to_string_lossy(),
        "source_duration": 944.0,
        "source_duration_display": "15:44",
        "detected_at": "2026-11-16T00:00:00Z",
        "detection_params": { "sample_interval": 2.0 },
        "matches": [{ "index": 1, "start_time": 0.0, "end_time": 944.0 }],
        "gaps": [],
        "events": [{
            "signal_id": "ko_indicator",
            "timestamp": EVENT_TIMESTAMP,
            "end": EVENT_TIMESTAMP + 1.5,
            "score": 0.93,
            "evidence": { "samples": 15 },
            "match_index": 1
        }]
    });
    fs::write(&metadata_path, serde_json::to_string(&payload).unwrap()).unwrap();
    let out_dir = tmp.path().join("out");

    cargo_bin_cmd!("allaganeye")
        .args([
            "clips",
            metadata_path.to_str().unwrap(),
            "--pre",
            &PRE.to_string(),
            "--post",
            &POST.to_string(),
            "--codec",
            codec,
            "-o",
            out_dir.to_str().unwrap(),
        ])
        .assert()
        .success();

    let outputs: Vec<PathBuf> = fs::read_dir(&out_dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("mp4"))
        .collect();
    assert_eq!(outputs.len(), 1, "expected 1 clip, got {outputs:?}");
    assert!(fs::metadata(&outputs[0]).unwrap().len() > 0);
    let duration = probe_duration(&outputs[0]);
    assert!(
        (duration - EXPECTED_LENGTH).abs() <= tolerance,
        "codec={codec}: duration {duration:.3}s vs expected {EXPECTED_LENGTH:.3}s (tol ±{tolerance}s)"
    );
}

#[test]
#[ignore = "real video: G6 clips"]
fn g6_clips_real_video_copy() {
    run_clips_case("copy", COPY_TOLERANCE);
}

#[test]
#[ignore = "real video: G6 clips"]
fn g6_clips_real_video_h264() {
    run_clips_case("h264", H264_TOLERANCE);
}
