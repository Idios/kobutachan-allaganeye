//! End-to-end CLI tests for hidden `detect --live-samples` (`#1107`).

use std::path::Path;
use std::process::Command;

use allaganeye_cli::commands::detect::{run_detect_with_hooks, DetectCliHooks, DetectRunOptions};
use allaganeye_core::config::SplitConfig;
use allaganeye_core::ffmpeg_path::{find_ffmpeg, find_ffprobe};
use allaganeye_core::video::detector::{CpuScanOptions, DetectHooks};
use allaganeye_core::video::frame_source::SyntheticFrameSource;
use allaganeye_core::video::probe::ProbeResult;
use allaganeye_core::video::scorebar_eval::FRAME_SIZE;
use assert_cmd::cargo::cargo_bin_cmd;
use serde_json::{json, Value};

fn detect_video_encoder(ffmpeg: &Path) -> &'static str {
    let out = Command::new(ffmpeg)
        .args(["-hide_banner", "-encoders"])
        .output()
        .expect("ffmpeg must be executable for CLI live-samples tests");
    let text = String::from_utf8_lossy(&out.stdout);
    for enc in ["libx264", "libopenh264", "mpeg4"] {
        if text.contains(&format!(" {enc} ")) {
            return enc;
        }
    }
    "mpeg4"
}

fn generate_synthetic_mp4(ffmpeg: &Path, path: &Path) {
    let enc = detect_video_encoder(ffmpeg);
    let filter = [
        "color=c=#80a080:s=320x180:r=10:d=16[m1]",
        "color=c=black:s=320x180:r=10:d=4[b1]",
        "color=c=#6080b0:s=320x180:r=10:d=16[m2]",
        "[m1][b1][m2]concat=n=3:v=1:a=0[v]",
    ]
    .join(";");
    let status = Command::new(ffmpeg)
        .args([
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-filter_complex",
            &filter,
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
        .expect("failed to invoke ffmpeg");
    assert!(status.success(), "ffmpeg failed to synthesize test MP4");
}

fn read_matches(dir: &Path) -> Value {
    let text = std::fs::read_to_string(dir.join("metadata.json")).expect("metadata.json missing");
    let val: Value = serde_json::from_str(&text).expect("invalid metadata.json");
    val["matches"].clone()
}

#[test]
fn list_options_hides_live_samples() {
    let out = cargo_bin_cmd!("allaganeye")
        .arg("--list-options")
        .output()
        .expect("failed to execute allaganeye --list-options");
    assert!(out.status.success());
    let json: Value = serde_json::from_slice(&out.stdout).unwrap();
    let detect_opts = json["commands"]["detect"].as_array().unwrap();
    assert!(
        !detect_opts
            .iter()
            .any(|v| v.as_str() == Some("--live-samples")),
        "--live-samples must stay hidden from --list-options"
    );
}

#[test]
fn detect_live_samples_matches_normal_run_and_falls_back_cleanly() {
    let (Ok(ffmpeg), Ok(_ffprobe)) = (find_ffmpeg(), find_ffprobe()) else {
        return; // skip cleanly when ffmpeg/ffprobe are unavailable (e.g. gui-rust-linux CI)
    };
    let dir = tempfile::tempdir().unwrap();
    let video = dir.path().join("synth.mp4");
    generate_synthetic_mp4(&ffmpeg, &video);

    let normal_out = dir.path().join("normal");
    let res_norm = cargo_bin_cmd!("allaganeye")
        .args([
            "detect",
            video.to_str().unwrap(),
            "-o",
            normal_out.to_str().unwrap(),
            "--min-match-duration",
            "10",
            "--min-blackout-duration",
            "1.5",
            "--no-indicators",
            "--no-cache",
            "--no-gpu",
        ])
        .output()
        .unwrap();
    assert!(
        res_norm.status.success(),
        "normal detect failed: {}",
        String::from_utf8_lossy(&res_norm.stderr)
    );
    let expected_matches = read_matches(&normal_out);
    assert!(
        !expected_matches.as_array().unwrap().is_empty(),
        "expected at least 1 detected match: {expected_matches}"
    );

    // 1. Valid live samples JSON -> skips Pass 1 and produces identical matches.
    let valid_samples: Vec<Value> = (0..=36)
        .map(|s| {
            let b = if (16..20).contains(&s) { 0.0 } else { 140.0 };
            json!([s as f64, b])
        })
        .collect();
    let live_json = dir.path().join("live.json");
    std::fs::write(
        &live_json,
        serde_json::to_string(&json!({
            "schema_version": 1,
            "samples": valid_samples,
        }))
        .unwrap(),
    )
    .unwrap();

    let live_out = dir.path().join("live");
    let res_live = cargo_bin_cmd!("allaganeye")
        .args([
            "detect",
            video.to_str().unwrap(),
            "-o",
            live_out.to_str().unwrap(),
            "--min-match-duration",
            "10",
            "--min-blackout-duration",
            "1.5",
            "--no-indicators",
            "--no-cache",
            "--no-gpu",
            "--verbose",
            "--live-samples",
            live_json.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        res_live.status.success(),
        "live detect failed: {}",
        String::from_utf8_lossy(&res_live.stderr)
    );
    let live_stdout = String::from_utf8_lossy(&res_live.stdout);
    assert!(
        live_stdout.contains("Live (OBS)"),
        "expected Live (OBS) mode in verbose output: {live_stdout}"
    );
    assert_eq!(read_matches(&live_out), expected_matches);

    // 2. Fallback cases: missing file, corrupt JSON, unsupported schema version, sparse samples.
    let corrupt = dir.path().join("corrupt.json");
    std::fs::write(&corrupt, "{oops").unwrap();
    let bad_ver = dir.path().join("bad_ver.json");
    std::fs::write(&bad_ver, r#"{"schema_version":2,"samples":[[0.0,140.0]]}"#).unwrap();
    let sparse = dir.path().join("sparse.json");
    std::fs::write(
        &sparse,
        r#"{"schema_version":1,"samples":[[0.0,140.0],[1.0,140.0]]}"#,
    )
    .unwrap();

    for (name, path) in [
        ("missing", dir.path().join("no_such.json")),
        ("corrupt", corrupt),
        ("bad_ver", bad_ver),
        ("sparse", sparse),
    ] {
        let fb_out = dir.path().join(format!("fb_{name}"));
        let res = cargo_bin_cmd!("allaganeye")
            .args([
                "detect",
                video.to_str().unwrap(),
                "-o",
                fb_out.to_str().unwrap(),
                "--min-match-duration",
                "10",
                "--min-blackout-duration",
                "1.5",
                "--no-indicators",
                "--no-cache",
                "--no-gpu",
                "--verbose",
                "--live-samples",
                path.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert!(
            res.status.success(),
            "fallback ({name}) failed: {}",
            String::from_utf8_lossy(&res.stderr)
        );
        let stdout = String::from_utf8_lossy(&res.stdout);
        assert!(
            stdout.contains("Live samples skipped"),
            "expected fallback verbose notice for {name}: {stdout}"
        );
        assert_eq!(read_matches(&fb_out), expected_matches);
    }

    // 3. --masked / --vtuber ignore live samples and emit verbose notice.
    let masked_out = dir.path().join("ignored_masked");
    let res_masked = cargo_bin_cmd!("allaganeye")
        .args([
            "detect",
            video.to_str().unwrap(),
            "-o",
            masked_out.to_str().unwrap(),
            "--min-match-duration",
            "10",
            "--min-blackout-duration",
            "1.5",
            "--no-indicators",
            "--no-cache",
            "--no-gpu",
            "--masked",
            "--verbose",
            "--live-samples",
            live_json.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    let masked_stdout = String::from_utf8_lossy(&res_masked.stdout);
    assert!(
        masked_stdout.contains("Live samples ignored"),
        "expected ignore verbose notice for --masked: {masked_stdout}"
    );
}

#[test]
fn run_detect_with_hooks_live_samples_wiring_and_fallbacks() {
    let dir = tempfile::tempdir().unwrap();
    let trace: Vec<(f64, f64)> = (0..=36)
        .map(|s| {
            let b = if (16..=19).contains(&s) { 5.0 } else { 140.0 };
            (s as f64, b)
        })
        .collect();
    let src = SyntheticFrameSource::new().with_gray(|t| {
        let px = if (16.0..=19.0).contains(&t) {
            5u8
        } else {
            140u8
        };
        Ok(Some(vec![px; FRAME_SIZE]))
    });
    let probe_fn = |_: &Path| {
        Ok(ProbeResult {
            duration: 36.0,
            width: 1920,
            height: 1080,
            fps: 30.0,
            fps_num: 30,
            fps_den: 1,
            codec: "h264".into(),
            audio_codec: None,
        })
    };
    let no_vendors = || Vec::<String>::new();
    let no_gpu_lines = || Vec::<String>::new();
    let env_hdr = |_: &Path| vec!["Allagan Eye test".to_string()];
    let iso_now = || "2026-12-27T00:00:00Z".to_string();

    let valid_json = dir.path().join("valid.json");
    let valid_samples: Vec<Value> = trace.iter().map(|(t, b)| json!([t, b])).collect();
    std::fs::write(
        &valid_json,
        serde_json::to_string(&json!({
            "schema_version": 1,
            "samples": valid_samples,
        }))
        .unwrap(),
    )
    .unwrap();

    // 1. Valid live samples skip cpu_scanner, write 2 matches, and print "Live (OBS)".
    let live_dir = dir.path().join("live");
    let live_cfg = SplitConfig {
        output_dir: live_dir.clone(),
        min_match_duration: 10.0,
        min_blackout_duration: 1.5,
        use_gpu: Some(false),
        no_cache: true,
        ..SplitConfig::default()
    };
    let panic_cpu = |_: &CpuScanOptions, _: Option<&mut dyn FnMut(usize, usize, usize)>| {
        panic!("cpu_scanner must not run when valid live_samples are provided");
    };
    let mut live_hooks = DetectCliHooks {
        probe: Some(&probe_fn),
        detect_hooks: DetectHooks {
            frame_source: Some(&src),
            cpu_scanner: Some(&panic_cpu),
            ..DetectHooks::default()
        },
        gpu_vendors: Some(&no_vendors),
        gpu_info_lines: Some(&no_gpu_lines),
        env_header: Some(&env_hdr),
        iso_now: Some(&iso_now),
        ..DetectCliHooks::default()
    };
    let live_opts = DetectRunOptions {
        verbose: true,
        quiet: false,
        progress_format: "text".into(),
        indicators: false,
        cwd_override: None,
        live_samples: Some(valid_json.clone()),
    };
    let mut out = Vec::new();
    let mut err = Vec::new();
    run_detect_with_hooks(
        Path::new("synth.mp4"),
        &live_cfg,
        &live_opts,
        &mut live_hooks,
        &mut out,
        &mut err,
        None,
    )
    .unwrap();
    let live_stdout = String::from_utf8(out).unwrap();
    assert!(
        live_stdout.contains("Live (OBS)"),
        "expected Live (OBS) in verbose output: {live_stdout}"
    );
    assert_eq!(read_matches(&live_dir).as_array().unwrap().len(), 2);

    // 2. Fallback cases emit "Live samples skipped" and invoke cpu_scanner.
    let corrupt = dir.path().join("corrupt.json");
    std::fs::write(&corrupt, "{oops").unwrap();
    let bad_ver = dir.path().join("bad_ver.json");
    std::fs::write(&bad_ver, r#"{"schema_version":2,"samples":[[0.0,140.0]]}"#).unwrap();
    let sparse = dir.path().join("sparse.json");
    std::fs::write(
        &sparse,
        r#"{"schema_version":1,"samples":[[0.0,140.0],[1.0,140.0]]}"#,
    )
    .unwrap();
    for (name, path) in [
        ("missing", dir.path().join("no_such.json")),
        ("corrupt", corrupt),
        ("bad_ver", bad_ver),
        ("sparse", sparse),
    ] {
        let fb_dir = dir.path().join(format!("fb_{name}"));
        let fb_cfg = SplitConfig {
            output_dir: fb_dir.clone(),
            ..live_cfg.clone()
        };
        let called = std::sync::atomic::AtomicBool::new(false);
        let cpu_cb = |_: &CpuScanOptions, _: Option<&mut dyn FnMut(usize, usize, usize)>| {
            called.store(true, std::sync::atomic::Ordering::SeqCst);
            Ok(trace.clone())
        };
        let mut hooks = DetectCliHooks {
            probe: Some(&probe_fn),
            detect_hooks: DetectHooks {
                frame_source: Some(&src),
                cpu_scanner: Some(&cpu_cb),
                ..DetectHooks::default()
            },
            gpu_vendors: Some(&no_vendors),
            gpu_info_lines: Some(&no_gpu_lines),
            env_header: Some(&env_hdr),
            iso_now: Some(&iso_now),
            ..DetectCliHooks::default()
        };
        let opts = DetectRunOptions {
            live_samples: Some(path),
            ..live_opts.clone()
        };
        let mut fb_out = Vec::new();
        let mut fb_err = Vec::new();
        run_detect_with_hooks(
            Path::new("synth.mp4"),
            &fb_cfg,
            &opts,
            &mut hooks,
            &mut fb_out,
            &mut fb_err,
            None,
        )
        .unwrap();
        let stdout = String::from_utf8(fb_out).unwrap();
        assert!(
            called.load(std::sync::atomic::Ordering::SeqCst),
            "expected cpu_scanner fallback for {name}"
        );
        assert!(
            stdout.contains("Live samples skipped"),
            "expected skip notice for {name}: {stdout}"
        );
        assert_eq!(read_matches(&fb_dir).as_array().unwrap().len(), 2);
    }

    // 3. --masked and --vtuber ignore live samples and fall back to cpu_scanner.
    for (name, masked, vtuber) in [("masked", true, false), ("vtuber", false, true)] {
        let route_dir = dir.path().join(format!("ignored_{name}"));
        let route_cfg = SplitConfig {
            output_dir: route_dir,
            masked,
            vtuber,
            ..live_cfg.clone()
        };
        let called = std::sync::atomic::AtomicBool::new(false);
        let cpu_cb = |_: &CpuScanOptions, _: Option<&mut dyn FnMut(usize, usize, usize)>| {
            called.store(true, std::sync::atomic::Ordering::SeqCst);
            Ok(trace.clone())
        };
        let mut hooks = DetectCliHooks {
            probe: Some(&probe_fn),
            detect_hooks: DetectHooks {
                frame_source: Some(&src),
                cpu_scanner: Some(&cpu_cb),
                ..DetectHooks::default()
            },
            gpu_vendors: Some(&no_vendors),
            gpu_info_lines: Some(&no_gpu_lines),
            env_header: Some(&env_hdr),
            iso_now: Some(&iso_now),
            ..DetectCliHooks::default()
        };
        let mut route_out = Vec::new();
        let mut route_err = Vec::new();
        run_detect_with_hooks(
            Path::new("synth.mp4"),
            &route_cfg,
            &live_opts,
            &mut hooks,
            &mut route_out,
            &mut route_err,
            None,
        )
        .unwrap();
        let stdout = String::from_utf8(route_out).unwrap();
        assert!(
            called.load(std::sync::atomic::Ordering::SeqCst),
            "expected cpu_scanner fallback for --{name}"
        );
        assert!(
            stdout.contains("Live samples ignored"),
            "expected ignore notice for --{name}: {stdout}"
        );
    }
}
