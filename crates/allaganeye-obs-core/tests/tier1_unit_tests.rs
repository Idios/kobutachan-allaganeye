//! Tier 1 unit tests for `allaganeye-obs-core` foundations (`config`, `detector`, `host`).

use std::fs;
use std::path::{Path, PathBuf};

use allaganeye_core::integrity::check_install_dir_with_log_root;
use allaganeye_obs_core::config::{
    derive_output_dir, resolve_effective_mode, validate_output_dir, validate_video_file,
    write_config_atomic, PluginConfig,
};
use allaganeye_obs_core::detector::{
    compute_mean_brightness_y800, summarize_latency_us, LiveDetectorConfig, LiveDetectorWorker,
    LiveMatchBoundary, LiveMatchState,
};
use allaganeye_obs_core::host::{resolve_bundled_tools, JobCancellation, ObsHost, SystemObsHost};

#[test]
fn y800_brightness_stride_and_latency_percentiles() {
    // 2x2 image with stride 4 (padding bytes 255 must be ignored).
    let buf = [10u8, 20, 255, 255, 30, 40, 255, 255];
    assert_eq!(compute_mean_brightness_y800(&buf, 2, 2, 4), Some(25.0));
    assert_eq!(compute_mean_brightness_y800(&buf, 2, 2, 2), Some(135.0));
    assert_eq!(compute_mean_brightness_y800(&buf, 0, 2, 4), None);
    assert_eq!(compute_mean_brightness_y800(&buf, 2, 0, 4), None);
    assert_eq!(compute_mean_brightness_y800(&buf, 3, 2, 2), None);
    assert_eq!(compute_mean_brightness_y800(&buf[..4], 2, 2, 4), None);
    assert_eq!(compute_mean_brightness_y800(&buf[..5], 2, 2, 4), None);
    assert_eq!(compute_mean_brightness_y800(&buf[..6], 2, 2, 4), Some(25.0));
    // All-white full buffer accumulates in u64 without overflow.
    assert_eq!(
        compute_mean_brightness_y800(&[255u8; 4096], 64, 64, 64),
        Some(255.0)
    );

    assert_eq!(summarize_latency_us(&[]).count, 0);
    let samples: Vec<u64> = (1..=100).rev().collect();
    let lat = summarize_latency_us(&samples);
    assert_eq!(
        (lat.count, lat.p50_us, lat.p95_us, lat.p99_us, lat.max_us),
        (100, 50, 95, 99, 100)
    );
    let single = summarize_latency_us(&[42]);
    assert_eq!((single.count, single.p50_us, single.max_us), (1, 42, 42));
}

#[test]
fn live_match_state_uses_core_defaults_and_offline_delegate() {
    let cfg = LiveDetectorConfig::default();
    assert_eq!(cfg.blackout_threshold, 15.0);
    assert_eq!(cfg.upper_margin, 2.0);
    assert_eq!(cfg.min_blackout_duration_s, 3.0);
    assert_eq!(cfg.min_match_duration_s, 300.0);

    let mut st = LiveMatchState::new(LiveDetectorConfig {
        min_match_duration_s: 10.0,
        min_blackout_duration_s: 3.0,
        ..Default::default()
    });
    assert!(st.push_brightness_s(f64::NAN, 100.0).is_none());
    assert!(st.push_brightness_s(0.0, f64::INFINITY).is_none());
    assert!(st.trace().is_empty());

    // Exact cutoff boundary: 17.0 is NOT blackout (< 17.0); 16.9 IS blackout.
    for s in 0..=10 {
        assert!(st.push_brightness_ns(s * 1_000_000_000, 17.0).is_none());
    }
    assert!(st.push_brightness_ns(11 * 1_000_000_000, 16.9).is_none());
    assert!(st.push_brightness_ns(13 * 1_000_000_000, 16.9).is_none());
    let b = st
        .push_brightness_ns(14 * 1_000_000_000, 16.9)
        .expect("exact 10s match emitted at exact 3s blackout");
    assert_eq!(
        b,
        LiveMatchBoundary {
            match_index: 1,
            start_s: 0.0,
            end_s: 10.0,
        }
    );
    assert_eq!(st.last_brightness(), Some(16.9));
    assert_eq!(st.trace().len(), 14);
    assert_eq!(st.matches().len(), 1);

    // Offline delegate uses non-transition bright frames (140.0 >= TRANSITION_THRESHOLD 55.0).
    let mut offline_st = LiveMatchState::new(LiveDetectorConfig {
        min_match_duration_s: 10.0,
        min_blackout_duration_s: 3.0,
        ..Default::default()
    });
    for s in 0..=10 {
        offline_st.push_brightness_ns(s * 1_000_000_000, 140.0);
    }
    for s in 11..=14 {
        offline_st.push_brightness_ns(s * 1_000_000_000, 5.0);
    }
    assert_eq!(offline_st.finalize_offline(14.0).len(), 1);

    // Repeated blackout sample does not re-emit.
    assert!(st.push_brightness_ns(15 * 1_000_000_000, 5.0).is_none());
    assert_eq!(st.matches().len(), 1);

    // Second match with non-zero start_s=16.0, end_s=26.0 (kills - -> / and next_match_index += -> -=/*=).
    for s in 16..=26 {
        assert!(st.push_brightness_ns(s * 1_000_000_000, 140.0).is_none());
    }
    for s in 27..=29 {
        assert!(st.push_brightness_ns(s * 1_000_000_000, 5.0).is_none());
    }
    let b2 = st
        .push_brightness_ns(30 * 1_000_000_000, 5.0)
        .expect("second match emitted");
    assert_eq!(
        b2,
        LiveMatchBoundary {
            match_index: 2,
            start_s: 16.0,
            end_s: 26.0,
        }
    );

    // Short bright segment (<10s) discarded after blackout.
    for s in 31..=36 {
        assert!(st.push_brightness_ns(s * 1_000_000_000, 100.0).is_none());
    }
    for s in 37..=40 {
        assert!(st.push_brightness_ns(s * 1_000_000_000, 5.0).is_none());
    }
    assert_eq!(st.matches().len(), 2);
}

#[test]
fn live_worker_drops_when_full_and_records_current_latency() {
    let emitted = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let emitted_c = std::sync::Arc::clone(&emitted);
    let worker = LiveDetectorWorker::spawn_with_capacity(
        LiveDetectorConfig {
            min_match_duration_s: 2.0,
            min_blackout_duration_s: 1.0,
            ..Default::default()
        },
        1,
        move |b| emitted_c.lock().unwrap().push(b),
    );
    let bright = vec![120u8; 64 * 64];
    let dark = vec![5u8; 64 * 64];
    let mut dropped = 0u64;
    for i in 0..200u64 {
        let buf = if (10..15).contains(&i) {
            &dark
        } else {
            &bright
        };
        if !worker.try_push_y800(buf, 64, 64, 64, i * 1_000_000_000) {
            dropped += 1;
        }
        worker.record_callback_latency_us(10 + (i % 5));
    }
    assert!(!worker.try_push_y800(&bright[..4], 64, 64, 64, 0));
    let (snap, trace) = worker.stop_and_take_result();
    assert_eq!(snap.frames_received, 201);
    assert_eq!(snap.frames_dropped_channel, dropped + 1);
    assert!(snap.frames_processed > 0);
    assert_eq!(snap.callback_latency.count, 200);
    assert!(snap.callback_latency.p50_us >= 10 && snap.callback_latency.max_us <= 14);
    assert_eq!(trace.len() as u64, snap.frames_processed);
    assert_eq!(snap.matches.len(), emitted.lock().unwrap().len());

    // Bounded worker drains all queued frames on stop_and_take_result (kills stop_thread -> ()).
    let w_drain =
        LiveDetectorWorker::spawn_with_capacity(LiveDetectorConfig::default(), 64, |_| {});
    for i in 0..64u64 {
        assert!(w_drain.try_push_y800(&bright, 64, 64, 64, i * 1_000_000_000));
    }
    let (drain_snap, drain_trace) = w_drain.stop_and_take_result();
    assert_eq!(drain_snap.frames_processed, 64);
    assert_eq!(drain_trace.len(), 64);

    // Drop joins worker thread so callbacks finish before returning (kills Drop::drop -> ()).
    let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let done_c = std::sync::Arc::clone(&done);
    let w_drop = LiveDetectorWorker::spawn_with_capacity(
        LiveDetectorConfig {
            min_match_duration_s: 2.0,
            min_blackout_duration_s: 1.0,
            ..Default::default()
        },
        16,
        move |_| {
            done_c.store(true, std::sync::atomic::Ordering::SeqCst);
        },
    );
    for i in 0..=4u64 {
        let buf = if i >= 3 { &dark } else { &bright };
        assert!(w_drop.try_push_y800(buf, 64, 64, 64, i * 1_000_000_000));
    }
    drop(w_drop);
    assert!(done.load(std::sync::atomic::Ordering::SeqCst));
}

#[test]
fn config_validation_output_dir_video_mode_and_atomic_write() {
    let base = PluginConfig::default();
    assert_eq!(base.mode, "option3b");
    assert_eq!(base.min_blackout_duration_s, 3.0);
    assert!(!base.add_chapters);

    let patched = base
        .apply_patch_json(
            r#"{"auto_process":false,"mode":"option3","detect_route":"masked","codec":"h264","auto_clips":true,"clips_top":50,"auto_minimap":true,"add_chapters":true,"output_dir":"C:\\Captures\\FL","min_match_duration_s":1.0,"min_blackout_duration_s":0.25}"#,
        )
        .unwrap();
    assert_eq!(patched.clips_top, 50);
    assert_eq!(patched.min_match_duration_s, 1.0);
    assert_eq!(patched.min_blackout_duration_s, 0.25);
    assert!(!patched.auto_process);
    assert!(patched.auto_clips);
    assert!(patched.auto_minimap);
    assert!(patched.add_chapters);
    assert_eq!(patched.mode, "option3");
    assert_eq!(patched.detect_route, "masked");
    assert_eq!(patched.codec, "h264");
    assert_eq!(patched.output_dir, r"C:\Captures\FL");

    let upper_bounds = base
        .apply_patch_json(
            r#"{"clips_top":1,"min_match_duration_s":86400.0,"min_blackout_duration_s":60.0}"#,
        )
        .unwrap();
    assert_eq!(upper_bounds.clips_top, 1);
    assert_eq!(upper_bounds.min_match_duration_s, 86_400.0);
    assert_eq!(upper_bounds.min_blackout_duration_s, 60.0);

    for bad in [
        "{bad",
        "[]",
        r#"{"unknown_key":1}"#,
        r#"{"mode":"option2"}"#,
        r#"{"mode":1}"#,
        r#"{"detect_route":"invalid"}"#,
        r#"{"codec":"av1"}"#,
        r#"{"auto_process":"yes"}"#,
        r#"{"auto_clips":"yes"}"#,
        r#"{"auto_minimap":"yes"}"#,
        r#"{"add_chapters":"yes"}"#,
        r#"{"clips_top":0}"#,
        r#"{"clips_top":51}"#,
        r#"{"clips_top":3.5}"#,
        r#"{"min_match_duration_s":0.9}"#,
        r#"{"min_match_duration_s":86401}"#,
        r#"{"min_match_duration_s":"x"}"#,
        r#"{"min_blackout_duration_s":0.24}"#,
        r#"{"min_blackout_duration_s":60.1}"#,
        r#"{"output_dir":123}"#,
    ] {
        assert!(
            base.apply_patch_json(bad).is_err(),
            "expected error for {bad}"
        );
    }

    assert!(validate_output_dir("").is_ok());
    assert!(validate_output_dir(&"a".repeat(4096)).is_ok());
    assert!(validate_output_dir("/tmp/out/sub").is_ok());
    assert!(validate_output_dir(r"D:\Recordings\Allagan").is_ok());
    assert!(validate_output_dir("relative/out").is_ok());
    for bad_dir in [
        &"a".repeat(4097),
        "bad\0path",
        "bad\npath",
        "../escape",
        "a/../b",
        "trailing.",
        "trailing ",
        "dir<name",
        "dir>name",
        "dir|name",
        "dir?name",
        "dir*name",
        "dir\"name",
        "C:relative",
        "1:/bad_drive",
        "foo:stream",
        "sub/C:/nested",
        "CON",
        "nul.txt",
        "dir/COM1/sub",
        "dir/lpt9.log",
    ] {
        assert!(
            validate_output_dir(bad_dir).is_err(),
            "expected reject for {bad_dir}"
        );
    }

    // Valid values pass through normalized() unchanged.
    assert_eq!(patched.clone().normalized(), patched);

    let dirty = PluginConfig {
        mode: "option2".into(),
        detect_route: "bad".into(),
        codec: "bad".into(),
        clips_top: 99,
        min_match_duration_s: f64::NAN,
        min_blackout_duration_s: -1.0,
        output_dir: "../bad".into(),
        ..Default::default()
    }
    .normalized();
    assert_eq!(dirty.mode, "option3b");
    assert_eq!(dirty.detect_route, "standard");
    assert_eq!(dirty.codec, "copy");
    assert_eq!(dirty.clips_top, 50);
    assert_eq!(dirty.min_match_duration_s, 300.0);
    assert_eq!(dirty.min_blackout_duration_s, 3.0);
    assert_eq!(dirty.output_dir, "");

    // Finite out-of-range duration also resets (kills || -> && in normalized).
    let finite_oob = PluginConfig {
        min_match_duration_s: 0.5,
        min_blackout_duration_s: 0.1,
        ..Default::default()
    }
    .normalized();
    assert_eq!(finite_oob.min_match_duration_s, 300.0);
    assert_eq!(finite_oob.min_blackout_duration_s, 3.0);

    assert_eq!(
        resolve_effective_mode("option3", "standard", Path::new("a.mkv")),
        ("option3".into(), None)
    );
    assert_eq!(
        resolve_effective_mode("option3", "standard", Path::new("a.MKV")),
        ("option3".into(), None)
    );
    let (m_mp4, notice) = resolve_effective_mode("option3", "standard", Path::new("a.mp4"));
    assert_eq!(m_mp4, "option3b");
    assert!(notice.is_some());
    assert_eq!(
        resolve_effective_mode("option3b", "standard", Path::new("a.mkv")),
        ("option3b".into(), None)
    );
    assert_eq!(
        resolve_effective_mode("option3", "masked", Path::new("a.mkv")),
        ("option3b".into(), None)
    );
    assert_eq!(
        resolve_effective_mode("option3", "vtuber", Path::new("a.mkv")),
        ("option3b".into(), None)
    );

    assert_eq!(
        derive_output_dir(Path::new("/rec/match.mkv"), ""),
        PathBuf::from("/rec/match_allaganeye")
    );
    assert_eq!(
        derive_output_dir(Path::new("match.mkv"), ""),
        PathBuf::from("./match_allaganeye")
    );
    assert_eq!(
        derive_output_dir(Path::new("/rec/match.mkv"), "/out"),
        PathBuf::from("/out/match_allaganeye")
    );

    let dir = tempfile::tempdir().unwrap();
    let cfg_path = dir.path().join("nested").join("config.json");
    write_config_atomic(&cfg_path, &patched).unwrap();
    let reloaded: PluginConfig =
        serde_json::from_str(&fs::read_to_string(&cfg_path).unwrap()).unwrap();
    assert_eq!(reloaded, patched);

    let ok_vid = dir.path().join("sample.mkv");
    fs::write(&ok_vid, b"dummy").unwrap();
    assert!(validate_video_file(&ok_vid).is_ok());
    assert!(validate_video_file(&dir.path().join("missing.mkv")).is_err());
    assert!(validate_video_file(&dir.path().join("bad.txt")).is_err());
    assert!(validate_video_file(dir.path()).is_err());
    assert!(validate_video_file(Path::new(""))
        .unwrap_err()
        .contains("invalid video path"));
    assert!(validate_video_file(Path::new("bad\0.mkv"))
        .unwrap_err()
        .contains("invalid video path"));
}

#[test]
fn resolve_bundled_tools_detects_bundled_and_fallback_and_cli_override() {
    let dir = tempfile::tempdir().unwrap();
    let fallback = resolve_bundled_tools(dir.path());
    assert!(!fallback.bundled_allaganeye_found);
    assert!(!fallback.bundled_ffmpeg_found);
    assert!(fallback.ffmpeg_dir.is_none());

    let ext = if cfg!(windows) { ".exe" } else { "" };
    let cli = dir.path().join(format!("allaganeye{ext}"));
    let ff_dir = dir.path().join("ffmpeg");
    fs::create_dir_all(&ff_dir).unwrap();
    fs::write(&cli, b"cli").unwrap();
    fs::write(ff_dir.join(format!("ffmpeg{ext}")), b"ff").unwrap();
    let partial = resolve_bundled_tools(dir.path());
    assert!(partial.bundled_allaganeye_found);
    assert!(!partial.bundled_ffmpeg_found);

    fs::write(ff_dir.join(format!("ffprobe{ext}")), b"fp").unwrap();
    let bundled = resolve_bundled_tools(dir.path());
    assert!(bundled.bundled_ffmpeg_found);
    assert_eq!(bundled.ffmpeg_dir.as_deref(), Some(ff_dir.as_path()));

    let custom = dir.path().join("custom_cli");
    fs::write(&custom, b"custom").unwrap();
    let overridden = fallback.with_cli_override(custom.clone());
    assert!(overridden.bundled_allaganeye_found);
    assert_eq!(overridden.allaganeye_bin, custom);
}

#[test]
fn system_host_verify_integrity_writes_logs_under_config_root_not_plugin_dir() {
    let dir = tempfile::tempdir().unwrap();
    let plugin_dir = dir.path().join("readonly_plugin");
    let config_dir = dir.path().join("user_config");
    fs::create_dir_all(&plugin_dir).unwrap();
    fs::create_dir_all(&config_dir).unwrap();
    let manifest = plugin_dir.join("integrity-manifest.json");
    fs::write(
        &manifest,
        r#"{"version":1,"files":[{"path":"allaganeye-obs.dll","size":10}]}"#,
    )
    .unwrap();

    let payload = check_install_dir_with_log_root(&manifest, &plugin_dir, &config_dir)
        .expect("missing dll should fail integrity");
    assert_eq!(payload.missing, vec!["allaganeye-obs.dll"]);
    assert!(payload.log_path.starts_with(config_dir.to_str().unwrap()));
    assert!(config_dir.join("logs").exists());
    assert!(!plugin_dir.join("logs").exists());

    // SystemObsHost delegates identically when ALLAGANEYE_INTEGRITY_SKIP is not "1".
    if std::env::var("ALLAGANEYE_INTEGRITY_SKIP").ok().as_deref() != Some("1") {
        let host = SystemObsHost::new(resolve_bundled_tools(&plugin_dir));
        let host_payload = host
            .verify_integrity(&plugin_dir, &config_dir)
            .expect("host should report missing dll");
        assert_eq!(host_payload.missing, vec!["allaganeye-obs.dll"]);
        assert!(!plugin_dir.join("logs").exists());
    }
}

#[test]
fn job_cancellation_tracks_and_cancels_flag() {
    let cancel = JobCancellation::new();
    assert!(!cancel.is_cancelled());
    assert!(cancel.take_child().is_none());
    cancel.cancel();
    assert!(cancel.is_cancelled());
}
