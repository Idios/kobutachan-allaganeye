//! Tier 1 unit tests for `allaganeye-obs-core` foundations (`config`, `detector`, `host`).

use std::ffi::{CStr, CString};
use std::fs;
use std::os::raw::c_char;
use std::path::{Path, PathBuf};

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use allaganeye_core::integrity::{check_install_dir_with_log_root, IntegrityErrorPayload};
use allaganeye_obs_core::config::{
    derive_output_dir, resolve_effective_mode, validate_output_dir, validate_video_file,
    write_config_atomic, PluginConfig,
};
use allaganeye_obs_core::detector::{
    compute_mean_brightness_y800, summarize_latency_us, LiveDetectorConfig, LiveDetectorWorker,
    LiveMatchBoundary, LiveMatchState,
};
use allaganeye_obs_core::ffi::{
    ae_obs_cancel_all, ae_obs_create, ae_obs_destroy, ae_obs_free_string, ae_obs_get_config_json,
    ae_obs_get_metrics_json, ae_obs_get_state_json, ae_obs_on_recording_start,
    ae_obs_on_recording_stop, ae_obs_process_file_json, ae_obs_push_frame_y800,
    ae_obs_record_callback_us, ae_obs_set_config_json, ae_obs_take_pending_chapters_json,
    AeObsHandle,
};
use allaganeye_obs_core::host::{
    group_minimap_crop_batches, parse_minimap_proposal_value, resolve_bundled_tools, BundledTools,
    CliRunSpec, CliStepOutcome, JobCancellation, MinimapProposalRegion, ObsHost, Option3CutMetric,
    SystemObsHost,
};
use allaganeye_obs_core::session::{JobStage, JobStatus, SessionManager};
use serde_json::Value;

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

#[derive(Default)]
struct MockState {
    calls: Vec<(String, Vec<String>)>,
    on_detect_complete: Option<Box<dyn Fn() + Send>>,
    on_minimap_proposal_complete: Option<Box<dyn Fn() + Send>>,
    minimap_proposals: Vec<MinimapProposalRegion>,
    minimap_proposal_exit_code: Option<i32>,
    minimap_crop_exit_code: i32,
    fail_first_minimap_crop: bool,
    write_match_count: Option<usize>,
}

struct MockHost {
    tools: BundledTools,
    debounce: Duration,
    integrity: Option<IntegrityErrorPayload>,
    state: Arc<Mutex<MockState>>,
    cut_calls: Arc<Mutex<Vec<LiveMatchBoundary>>>,
}

impl ObsHost for MockHost {
    fn tools(&self) -> &BundledTools {
        &self.tools
    }

    fn verify_integrity(
        &self,
        _plugin_dir: &Path,
        _log_root: &Path,
    ) -> Option<IntegrityErrorPayload> {
        self.integrity.clone()
    }

    fn run_cli_step(
        &self,
        spec: &CliRunSpec,
        cancel: &JobCancellation,
        on_progress: &mut dyn FnMut(u32),
    ) -> Result<CliStepOutcome, String> {
        if cancel.is_cancelled() {
            return Ok(CliStepOutcome::from_code(-1));
        }
        on_progress(spec.pct_end);
        let args: Vec<String> = spec
            .args
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let is_minimap_proposal =
            spec.phase == "minimap" && !args.iter().any(|a| a == "--region");
        let is_minimap_crop = spec.phase == "minimap" && args.iter().any(|a| a == "--region");
        let (cb, match_count, proposals, prop_exit, crop_exit) = {
            let mut st = self.state.lock().unwrap();
            st.calls.push((spec.phase.clone(), args.clone()));
            let cb = if spec.phase == "detecting" {
                st.on_detect_complete.take()
            } else if is_minimap_proposal {
                st.on_minimap_proposal_complete.take()
            } else {
                None
            };
            let proposals = if is_minimap_proposal {
                std::mem::take(&mut st.minimap_proposals)
            } else {
                Vec::new()
            };
            let crop_exit = if is_minimap_crop && st.fail_first_minimap_crop {
                st.fail_first_minimap_crop = false;
                1
            } else {
                st.minimap_crop_exit_code
            };
            (
                cb,
                st.write_match_count,
                proposals,
                st.minimap_proposal_exit_code.unwrap_or(4),
                crop_exit,
            )
        };
        if spec.phase == "detecting" {
            if let (Some(n), Some(pos)) = (match_count, args.iter().position(|a| a == "-o")) {
                if let Some(out_dir) = args.get(pos + 1) {
                    let matches: Vec<Value> = (0..n)
                        .map(|i| serde_json::json!({"index": i + 1}))
                        .collect();
                    let body = serde_json::json!({ "matches": matches }).to_string();
                    fs::create_dir_all(out_dir).unwrap();
                    fs::write(Path::new(out_dir).join("metadata.json"), body).unwrap();
                }
            }
        }
        if let Some(f) = cb {
            f();
        }
        if is_minimap_proposal {
            return Ok(CliStepOutcome {
                exit_code: prop_exit,
                minimap_proposals: proposals,
            });
        }
        if is_minimap_crop {
            return Ok(CliStepOutcome::from_code(crop_exit));
        }
        Ok(CliStepOutcome::from_code(0))
    }

    fn run_option3_cut(
        &self,
        session_id: u64,
        _recording_path: &Path,
        out_dir: &Path,
        boundary: &LiveMatchBoundary,
        _cancel: &JobCancellation,
    ) -> Option3CutMetric {
        self.cut_calls.lock().unwrap().push(boundary.clone());
        Option3CutMetric {
            session_id,
            match_index: boundary.match_index,
            start_s: boundary.start_s,
            end_s: boundary.end_s,
            output_path: out_dir.join("cut.mp4").to_string_lossy().into_owned(),
            success: true,
            ..Default::default()
        }
    }

    fn debounce_duration(&self) -> Duration {
        self.debounce
    }
}

fn wait_until(timeout: Duration, mut pred: impl FnMut() -> bool) {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if pred() {
            return;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    panic!("condition not met within {timeout:?}");
}

fn push_mgr_frame_eventually(
    mgr: &SessionManager,
    data: &[u8],
    width: usize,
    height: usize,
    linesize: usize,
    timestamp_ns: u64,
) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if mgr.push_frame_y800(data, width, height, linesize, timestamp_ns) {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("push_frame_y800 timed out waiting for worker channel space at ts={timestamp_ns}");
}

unsafe fn push_ffi_frame_eventually(
    handle: *mut AeObsHandle,
    data: *const u8,
    width: u32,
    height: u32,
    linesize: u32,
    timestamp_ns: u64,
) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if ae_obs_push_frame_y800(handle, data, width, height, linesize, timestamp_ns) {
            return;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!(
        "ae_obs_push_frame_y800 timed out waiting for worker channel space at ts={timestamp_ns}"
    );
}

#[test]
fn continuous_recording_debounce_fifo_and_stage_deferral() {
    let dir = tempfile::tempdir().unwrap();
    let state = Arc::new(Mutex::new(MockState {
        write_match_count: Some(2),
        ..Default::default()
    }));
    let cuts = Arc::new(Mutex::new(Vec::new()));
    let host = Arc::new(MockHost {
        tools: resolve_bundled_tools(dir.path()),
        debounce: Duration::from_millis(800),
        integrity: None,
        state: Arc::clone(&state),
        cut_calls: Arc::clone(&cuts),
    });
    let mgr = Arc::new(SessionManager::new_with_host(dir.path(), None, host));
    let _ = mgr
        .set_config_json(r#"{"auto_clips":true,"auto_minimap":true,"clips_top":5}"#)
        .unwrap();

    // (a) Debounce prevents Job #1 from starting during Recording 2 and preserves FIFO order.
    let rec1 = dir.path().join("rec1.mkv");
    let rec2 = dir.path().join("rec2.mkv");
    mgr.on_recording_start(rec1.to_str().unwrap());
    let bright = vec![140u8; 16 * 16];
    assert!(mgr.push_frame_y800(&bright, 16, 16, 16, 0));
    mgr.on_recording_stop(rec1.to_str().unwrap(), 0, 100);
    std::thread::sleep(Duration::from_millis(20));
    mgr.on_recording_start(rec2.to_str().unwrap());

    let temp_live = mgr.snapshot_jobs()[0].live_samples_path.clone().unwrap();
    assert!(temp_live.is_file(), "temp live samples must be written");
    let payload: Value = serde_json::from_str(&fs::read_to_string(&temp_live).unwrap()).unwrap();
    assert_eq!(payload["schema_version"], 1);
    assert_eq!(payload["samples"].as_array().unwrap().len(), 1);

    std::thread::sleep(Duration::from_millis(900));
    assert!(
        state.lock().unwrap().calls.is_empty(),
        "debounce must suppress Job #1 during rec2"
    );
    mgr.on_recording_stop(rec2.to_str().unwrap(), 0, 50);

    wait_until(Duration::from_secs(5), || {
        let jobs = mgr.snapshot_jobs();
        jobs.len() == 2 && jobs.iter().all(|j| j.status == JobStatus::Completed)
    });
    let jobs = mgr.snapshot_jobs();
    assert_eq!(jobs[0].job_id, 1);
    assert_eq!(jobs[1].job_id, 2);
    assert_eq!(jobs[0].match_count, 2);
    assert_eq!(jobs[0].completed_stage, JobStage::ClipsDone);
    assert!(
        !temp_live.exists(),
        "temp live samples must be removed after detect"
    );

    let calls = state.lock().unwrap().calls.clone();
    assert!(
        calls[0].1.iter().any(|a| a.ends_with("rec1.mkv")),
        "FIFO must finish rec1 before rec2"
    );
    assert!(calls[0].1.iter().any(|a| a == "--live-samples"));
    assert!(!calls[0].1.iter().any(|a| a == "--no-indicators"));
    assert_eq!(calls[1].0, "exporting");
    assert!(calls[1].1.windows(2).any(|w| w == ["--codec", "copy"]));
    assert!(calls[1].1.iter().any(|a| a == "--json"));
    assert_eq!(calls[2].0, "minimap");
    assert!(calls[2].1.iter().any(|a| a == "--json"));
    assert_eq!(calls[3].0, "clips");
    assert!(calls[3].1.windows(2).any(|w| w == ["--top", "5"]));

    // (b) Stage-boundary deferral pauses after detect when rec4 starts and resumes at export.
    state.lock().unwrap().calls.clear();
    let mgr_cb = Arc::clone(&mgr);
    let rec4 = dir.path().join("rec4.mkv");
    let rec4_c = rec4.clone();
    state.lock().unwrap().on_detect_complete = Some(Box::new(move || {
        mgr_cb.on_recording_start(rec4_c.to_str().unwrap());
    }));
    let rec3 = dir.path().join("rec3.mkv");
    mgr.on_recording_start(rec3.to_str().unwrap());
    mgr.on_recording_stop(rec3.to_str().unwrap(), 0, 100);

    wait_until(Duration::from_secs(5), || {
        let j = &mgr.snapshot_jobs()[2];
        j.phase == "deferred_recording" && j.completed_stage == JobStage::DetectDone
    });
    let after_pause = state.lock().unwrap().calls.clone();
    assert_eq!(after_pause.len(), 1);
    assert_eq!(after_pause[0].0, "detecting");

    mgr.on_recording_stop(rec4.to_str().unwrap(), 0, 100);
    wait_until(Duration::from_secs(5), || {
        mgr.snapshot_jobs()[2].status == JobStatus::Completed
    });
    let final_calls = state.lock().unwrap().calls.clone();
    assert_eq!(
        final_calls
            .iter()
            .filter(|(p, a)| p == "detecting" && a.iter().any(|x| x.ends_with("rec3.mkv")))
            .count(),
        1
    );
    assert!(final_calls.iter().any(|(p, _)| p == "exporting"));

    // (c) With auto_process=false, a manual process_file enqueued during recording wakes on stop.
    mgr.set_config_json(r#"{"auto_process":false,"auto_clips":false,"auto_minimap":false}"#)
        .unwrap();
    let manual = dir.path().join("manual.mkv");
    fs::write(&manual, b"vid").unwrap();
    let rec5 = dir.path().join("rec5.mkv");
    mgr.on_recording_start(rec5.to_str().unwrap());
    let manual_id = mgr.process_file(manual.to_str().unwrap()).unwrap();
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(
        mgr.snapshot_jobs()
            .iter()
            .find(|j| j.job_id == manual_id)
            .unwrap()
            .status,
        JobStatus::PendingDeferred
    );
    mgr.on_recording_stop(rec5.to_str().unwrap(), 0, 10);
    wait_until(Duration::from_secs(3), || {
        mgr.snapshot_jobs()
            .iter()
            .find(|j| j.job_id == manual_id)
            .unwrap()
            .status
            == JobStatus::Completed
    });
}

#[test]
fn session_integrity_chapters_option3_cut_routes_and_fallback_notice() {
    let dir = tempfile::tempdir().unwrap();
    let plugin_dir = dir.path().join("readonly_plugin");
    let config_dir = dir.path().join("user_config");
    fs::create_dir_all(&plugin_dir).unwrap();
    fs::create_dir_all(&config_dir).unwrap();
    fs::write(
        plugin_dir.join("integrity-manifest.json"),
        r#"{"version":1,"files":[{"path":"allaganeye-obs.dll","size":10}]}"#,
    )
    .unwrap();
    let cfg_path = config_dir.join("config.json");
    let integrity_mgr = SessionManager::new(&plugin_dir, Some(&cfg_path));
    if std::env::var("ALLAGANEYE_INTEGRITY_SKIP").ok().as_deref() != Some("1") {
        let state: Value = serde_json::from_str(&integrity_mgr.get_state_json()).unwrap();
        let metrics: Value = serde_json::from_str(&integrity_mgr.get_metrics_json()).unwrap();
        assert_eq!(state["integrity_error"]["missing"][0], "allaganeye-obs.dll");
        assert_eq!(
            metrics["integrity_error"]["missing"][0],
            "allaganeye-obs.dll"
        );
        assert!(state["integrity_error"]["logPath"]
            .as_str()
            .unwrap()
            .starts_with(config_dir.to_str().unwrap()));
        assert!(!plugin_dir.join("logs").exists());
    }

    // Invalid set_config_json leaves previous config intact.
    assert!(integrity_mgr
        .set_config_json(r#"{"mode":"option2"}"#)
        .is_err());
    let cur_cfg: Value = serde_json::from_str(&integrity_mgr.get_config_json()).unwrap();
    assert_eq!(cur_cfg["mode"], "option3b");

    // MKV + option3 + add_chapters fires run_option3_cut and emits chapter markers + latency.
    let state = Arc::new(Mutex::new(MockState::default()));
    let cuts = Arc::new(Mutex::new(Vec::new()));
    let host = Arc::new(MockHost {
        tools: resolve_bundled_tools(dir.path()),
        debounce: Duration::from_millis(10),
        integrity: None,
        state: Arc::clone(&state),
        cut_calls: Arc::clone(&cuts),
    });
    let mgr = SessionManager::new_with_host(dir.path(), None, host);
    mgr.set_config_json(
        r#"{"mode":"option3","add_chapters":true,"min_match_duration_s":2.0,"min_blackout_duration_s":1.0}"#,
    )
    .unwrap();
    let mkv = dir.path().join("cap.mkv");
    mgr.on_recording_start(mkv.to_str().unwrap());
    let bright = vec![140u8; 16 * 16];
    let dark = vec![5u8; 16 * 16];
    for s in 0..=3u64 {
        push_mgr_frame_eventually(&mgr, &bright, 16, 16, 16, s * 1_000_000_000);
        mgr.record_callback_us(15);
    }
    push_mgr_frame_eventually(&mgr, &dark, 16, 16, 16, 4 * 1_000_000_000);
    push_mgr_frame_eventually(&mgr, &dark, 16, 16, 16, 5 * 1_000_000_000);
    mgr.on_recording_stop(mkv.to_str().unwrap(), 0, 6);

    wait_until(Duration::from_secs(3), || {
        mgr.snapshot_jobs()[0].status == JobStatus::Completed && !cuts.lock().unwrap().is_empty()
    });
    let chapters: Value = serde_json::from_str(&mgr.take_pending_chapters_json()).unwrap();
    assert_eq!(chapters.as_array().unwrap().len(), 1);
    let metrics: Value = serde_json::from_str(&mgr.get_metrics_json()).unwrap();
    // record_callback_us uses non-blocking try_lock(), so contention with the
    // dispatcher thread on recording_start can drop a sample.
    let lat_count = metrics["sessions"][0]["live"]["callback_latency"]["count"]
        .as_u64()
        .unwrap();
    assert!(
        (1..=4).contains(&lat_count),
        "expected 1..=4 best-effort callback latency samples, got {lat_count}"
    );
    assert_eq!(
        metrics["sessions"][0]["live"]["callback_latency"]["max_us"],
        15
    );
    assert!(state
        .lock()
        .unwrap()
        .calls
        .iter()
        .any(|(p, a)| p == "detecting" && a.iter().any(|x| x == "--no-indicators")));

    // MP4 + option3 falls back to option3b with notice and 0 option3 cuts.
    let cuts_before = cuts.lock().unwrap().len();
    let mp4 = dir.path().join("cap.mp4");
    mgr.on_recording_start(mp4.to_str().unwrap());
    for s in 0..=3u64 {
        push_mgr_frame_eventually(&mgr, &bright, 16, 16, 16, s * 1_000_000_000);
    }
    push_mgr_frame_eventually(&mgr, &dark, 16, 16, 16, 4 * 1_000_000_000);
    push_mgr_frame_eventually(&mgr, &dark, 16, 16, 16, 5 * 1_000_000_000);
    mgr.on_recording_stop(mp4.to_str().unwrap(), 0, 6);
    let st_mp4: Value = serde_json::from_str(&mgr.get_state_json()).unwrap();
    assert!(st_mp4["mode_fallback_notice"].is_string());
    wait_until(Duration::from_secs(3), || {
        mgr.snapshot_jobs()[1].status == JobStatus::Completed
    });
    assert_eq!(cuts.lock().unwrap().len(), cuts_before);

    // masked / vtuber routes do not attach raw hook and pass --masked / --vtuber without --live-samples.
    for (route, flag) in [("masked", "--masked"), ("vtuber", "--vtuber")] {
        state.lock().unwrap().calls.clear();
        mgr.set_config_json(&format!(r#"{{"detect_route":"{route}"}}"#))
            .unwrap();
        let path = dir.path().join(format!("{route}.mkv"));
        mgr.on_recording_start(path.to_str().unwrap());
        assert!(!mgr.push_frame_y800(&bright, 16, 16, 16, 0));
        mgr.on_recording_stop(path.to_str().unwrap(), 0, 1);
        wait_until(Duration::from_secs(3), || {
            mgr.snapshot_jobs()
                .last()
                .is_some_and(|j| j.status == JobStatus::Completed)
        });
        let detect_args = state
            .lock()
            .unwrap()
            .calls
            .iter()
            .find(|(p, _)| p == "detecting")
            .unwrap()
            .1
            .clone();
        assert!(detect_args.iter().any(|a| a == flag));
        assert!(!detect_args.iter().any(|a| a == "--live-samples"));
    }
}

#[test]
fn ffi_lifecycle_validation_chapters_and_null_safety() {
    unsafe {
        // Null-pointer safety for every C-ABI entrypoint.
        ae_obs_destroy(std::ptr::null_mut());
        ae_obs_free_string(std::ptr::null_mut());
        ae_obs_on_recording_start(std::ptr::null_mut(), std::ptr::null());
        ae_obs_on_recording_stop(std::ptr::null_mut(), std::ptr::null(), 0, 0);
        ae_obs_record_callback_us(std::ptr::null_mut(), 12);
        ae_obs_cancel_all(std::ptr::null_mut());
        assert!(!ae_obs_push_frame_y800(
            std::ptr::null_mut(),
            std::ptr::null(),
            1,
            1,
            1,
            0
        ));
        assert!(ae_obs_get_config_json(std::ptr::null_mut()).is_null());
        assert!(ae_obs_get_state_json(std::ptr::null_mut()).is_null());
        assert!(ae_obs_get_metrics_json(std::ptr::null_mut()).is_null());
        assert!(ae_obs_take_pending_chapters_json(std::ptr::null_mut()).is_null());

        let bad_set = ae_obs_set_config_json(std::ptr::null_mut(), std::ptr::null());
        let bad_set_v: Value =
            serde_json::from_str(CStr::from_ptr(bad_set).to_str().unwrap()).unwrap();
        assert_eq!(bad_set_v["ok"], false);
        ae_obs_free_string(bad_set);

        let bad_pf = ae_obs_process_file_json(std::ptr::null_mut(), std::ptr::null());
        let bad_pf_v: Value =
            serde_json::from_str(CStr::from_ptr(bad_pf).to_str().unwrap()).unwrap();
        assert_eq!(bad_pf_v["ok"], false);
        ae_obs_free_string(bad_pf);

        let dir = tempfile::tempdir().unwrap();
        let pd = CString::new(dir.path().to_str().unwrap()).unwrap();
        let cp = CString::new(dir.path().join("config.json").to_str().unwrap()).unwrap();
        let h = ae_obs_create(pd.as_ptr(), cp.as_ptr());
        assert!(!h.is_null());

        // Null and invalid UTF-8 string inputs return ok=false.
        let bad_utf8: [u8; 2] = [0xff, 0x00];
        for ptr in [std::ptr::null(), bad_utf8.as_ptr() as *const c_char] {
            let r_s = ae_obs_set_config_json(h, ptr);
            let r_sv: Value = serde_json::from_str(CStr::from_ptr(r_s).to_str().unwrap()).unwrap();
            assert_eq!(r_sv["ok"], false);
            ae_obs_free_string(r_s);

            let r_p = ae_obs_process_file_json(h, ptr);
            let r_pv: Value = serde_json::from_str(CStr::from_ptr(r_p).to_str().unwrap()).unwrap();
            assert_eq!(r_pv["ok"], false);
            ae_obs_free_string(r_p);
        }

        // Rejected config patch leaves defaults intact.
        let patch_bad = CString::new(r#"{"mode":"option2"}"#).unwrap();
        let r_bad = ae_obs_set_config_json(h, patch_bad.as_ptr());
        let r_bad_v: Value = serde_json::from_str(CStr::from_ptr(r_bad).to_str().unwrap()).unwrap();
        assert_eq!(r_bad_v["ok"], false);
        ae_obs_free_string(r_bad);

        let patch_ok = CString::new(
            r#"{"auto_process":false,"mode":"option3","add_chapters":true,"min_match_duration_s":2.0,"min_blackout_duration_s":1.0}"#,
        )
        .unwrap();
        let r_ok = ae_obs_set_config_json(h, patch_ok.as_ptr());
        let r_ok_v: Value = serde_json::from_str(CStr::from_ptr(r_ok).to_str().unwrap()).unwrap();
        assert_eq!(r_ok_v["ok"], true);
        assert_eq!(r_ok_v["config"]["add_chapters"], true);
        ae_obs_free_string(r_ok);

        let mp4 = CString::new(dir.path().join("cap.mp4").to_str().unwrap()).unwrap();
        ae_obs_on_recording_start(h, mp4.as_ptr());

        // Invalid geometry and oversized frame (>64 MiB) return false before reading plane_data.
        let frame = vec![140u8; 16 * 16];
        let dark = vec![5u8; 16 * 16];
        assert!(!ae_obs_push_frame_y800(h, std::ptr::null(), 16, 16, 16, 0));
        assert!(!ae_obs_push_frame_y800(h, frame.as_ptr(), 0, 16, 16, 0));
        assert!(!ae_obs_push_frame_y800(h, frame.as_ptr(), 16, 0, 16, 0));
        assert!(!ae_obs_push_frame_y800(h, frame.as_ptr(), 16, 16, 8, 0));
        assert!(!ae_obs_push_frame_y800(
            h,
            frame.as_ptr(),
            16384,
            16384,
            16384,
            0
        ));
        // Real 1080p Y800 frame (2,073,600 B) passes MAX_Y800_FRAME_BYTES (kills * -> + mutants).
        let hd = vec![140u8; 1920 * 1080];
        assert!(ae_obs_push_frame_y800(h, hd.as_ptr(), 1920, 1080, 1920, 0));

        for s in 0..=3u64 {
            push_ffi_frame_eventually(h, frame.as_ptr(), 16, 16, 16, s * 1_000_000_000);
            ae_obs_record_callback_us(h, 15);
        }
        push_ffi_frame_eventually(h, dark.as_ptr(), 16, 16, 16, 4 * 1_000_000_000);
        push_ffi_frame_eventually(h, dark.as_ptr(), 16, 16, 16, 5 * 1_000_000_000);
        ae_obs_on_recording_stop(h, mp4.as_ptr(), 0, 6);

        let ch_ptr = ae_obs_take_pending_chapters_json(h);
        let ch: Value = serde_json::from_str(CStr::from_ptr(ch_ptr).to_str().unwrap()).unwrap();
        assert_eq!(ch.as_array().unwrap().len(), 1);
        ae_obs_free_string(ch_ptr);

        let st_ptr = ae_obs_get_state_json(h);
        let st_v: Value = serde_json::from_str(CStr::from_ptr(st_ptr).to_str().unwrap()).unwrap();
        assert!(st_v["mode_fallback_notice"].is_string());
        ae_obs_free_string(st_ptr);

        let cfg_ptr = ae_obs_get_config_json(h);
        assert!(CStr::from_ptr(cfg_ptr)
            .to_str()
            .unwrap()
            .contains("\"add_chapters\":true"));
        ae_obs_free_string(cfg_ptr);

        let m_ptr = ae_obs_get_metrics_json(h);
        let m_v: Value = serde_json::from_str(CStr::from_ptr(m_ptr).to_str().unwrap()).unwrap();
        let ffi_lat_count = m_v["sessions"][0]["live"]["callback_latency"]["count"]
            .as_u64()
            .unwrap();
        assert!(
            (1..=4).contains(&ffi_lat_count),
            "expected 1..=4 best-effort callback latency samples, got {ffi_lat_count}"
        );
        assert_eq!(m_v["sessions"][0]["live"]["callback_latency"]["max_us"], 15);
        ae_obs_free_string(m_ptr);

        // process_file rejects .txt, accepts existing .mkv while recording is active (stays deferred).
        let pf_bad = CString::new(dir.path().join("nope.txt").to_str().unwrap()).unwrap();
        let pf_ptr = ae_obs_process_file_json(h, pf_bad.as_ptr());
        let pf_v: Value = serde_json::from_str(CStr::from_ptr(pf_ptr).to_str().unwrap()).unwrap();
        assert_eq!(pf_v["ok"], false);
        ae_obs_free_string(pf_ptr);

        let ok_mkv_path = dir.path().join("queued.mkv");
        fs::write(&ok_mkv_path, b"dummy").unwrap();
        let ok_mkv = CString::new(ok_mkv_path.to_str().unwrap()).unwrap();
        ae_obs_on_recording_start(h, ok_mkv.as_ptr());
        let pf_ok = ae_obs_process_file_json(h, ok_mkv.as_ptr());
        let pf_ok_v: Value = serde_json::from_str(CStr::from_ptr(pf_ok).to_str().unwrap()).unwrap();
        assert_eq!(pf_ok_v["ok"], true);
        assert_eq!(pf_ok_v["job_id"], 1);
        ae_obs_free_string(pf_ok);

        ae_obs_cancel_all(h);
        ae_obs_destroy(h);
    }
}

#[test]
fn minimap_proposal_parsing_and_batch_grouping_units() {
    let valid = serde_json::json!({
        "type": "proposal", "match_index": 2,
        "region": {"x": 10, "y": 20, "w": 300, "h": 400},
        "confidence": 1.0, "scattered": false
    });
    assert_eq!(
        parse_minimap_proposal_value(&valid),
        Some(MinimapProposalRegion { match_index: 2, x: 10, y: 20, w: 300, h: 400 })
    );
    let null_reg = serde_json::json!({"type": "proposal", "match_index": 1, "region": null});
    assert_eq!(parse_minimap_proposal_value(&null_reg), None);
    let too_small = serde_json::json!({
        "type": "proposal", "match_index": 1, "region": {"x": 0, "y": 0, "w": 15, "h": 100}
    });
    assert_eq!(parse_minimap_proposal_value(&too_small), None);
    let neg_xy = serde_json::json!({
        "type": "proposal", "match_index": 1, "region": {"x": -1, "y": 0, "w": 100, "h": 100}
    });
    assert_eq!(parse_minimap_proposal_value(&neg_xy), None);
    let other_ev = serde_json::json!({"type": "summary", "match_index": 1});
    assert_eq!(parse_minimap_proposal_value(&other_ev), None);

    let batches = group_minimap_crop_batches(&[
        MinimapProposalRegion { match_index: 3, x: 10, y: 20, w: 300, h: 400 },
        MinimapProposalRegion { match_index: 1, x: 10, y: 20, w: 300, h: 400 },
        MinimapProposalRegion { match_index: 1, x: 99, y: 99, w: 200, h: 200 }, // dup ignored
        MinimapProposalRegion { match_index: 2, x: 50, y: 60, w: 200, h: 200 },
    ]);
    assert_eq!(
        batches,
        vec![
            ((10, 20, 300, 400), vec![1, 3]),
            ((50, 60, 200, 200), vec![2]),
        ]
    );
}

#[test]
fn auto_minimap_runs_crop_after_proposal_soft_skips_and_defers() {
    let dir = tempfile::tempdir().unwrap();
    let state = Arc::new(Mutex::new(MockState {
        write_match_count: Some(2),
        minimap_proposals: vec![
            MinimapProposalRegion { match_index: 1, x: 0, y: 0, w: 300, h: 300 },
            MinimapProposalRegion { match_index: 2, x: 0, y: 0, w: 300, h: 300 },
        ],
        ..Default::default()
    }));
    let host = Arc::new(MockHost {
        tools: resolve_bundled_tools(dir.path()),
        debounce: Duration::from_millis(20),
        integrity: None,
        state: Arc::clone(&state),
        cut_calls: Arc::new(Mutex::new(Vec::new())),
    });
    let mgr = Arc::new(SessionManager::new_with_host(dir.path(), None, host));
    mgr.set_config_json(r#"{"auto_minimap":true,"auto_clips":false}"#)
        .unwrap();

    // (a) Proposal returns two matching regions -> crops once with --region and --include 1,2.
    let rec1 = dir.path().join("r1.mkv");
    mgr.on_recording_start(rec1.to_str().unwrap());
    mgr.on_recording_stop(rec1.to_str().unwrap(), 0, 100);
    wait_until(Duration::from_secs(5), || {
        mgr.snapshot_jobs().len() == 1 && mgr.snapshot_jobs()[0].status == JobStatus::Completed
    });
    let calls = state.lock().unwrap().calls.clone();
    let mm_calls: Vec<&Vec<String>> = calls
        .iter()
        .filter(|(p, _)| p == "minimap")
        .map(|(_, a)| a)
        .collect();
    assert_eq!(mm_calls.len(), 2);
    assert!(!mm_calls[0].iter().any(|a| a == "--region"));
    assert!(mm_calls[1].windows(2).any(|w| w == ["--region", "0,0,300,300"]));
    assert!(mm_calls[1].windows(2).any(|w| w == ["--include", "1,2"]));

    // (b) Crop failure still completes the job (soft skip).
    {
        let mut st = state.lock().unwrap();
        st.calls.clear();
        st.minimap_proposals = vec![MinimapProposalRegion {
            match_index: 1, x: 10, y: 20, w: 300, h: 300,
        }];
        st.minimap_crop_exit_code = 1;
    }
    let rec2 = dir.path().join("r2.mkv");
    mgr.on_recording_start(rec2.to_str().unwrap());
    mgr.on_recording_stop(rec2.to_str().unwrap(), 0, 100);
    wait_until(Duration::from_secs(5), || {
        mgr.snapshot_jobs().len() == 2 && mgr.snapshot_jobs()[1].status == JobStatus::Completed
    });

    // (c) Recording restart between proposal and crop defers the job instead of cropping mid-rec.
    let rec_block = dir.path().join("block.mkv");
    let rec_block_c = rec_block.clone();
    let mgr_cb = Arc::clone(&mgr);
    {
        let mut st = state.lock().unwrap();
        st.calls.clear();
        st.minimap_crop_exit_code = 0;
        st.minimap_proposals = vec![MinimapProposalRegion {
            match_index: 1, x: 10, y: 20, w: 300, h: 300,
        }];
        st.on_minimap_proposal_complete = Some(Box::new(move || {
            mgr_cb.on_recording_start(rec_block_c.to_str().unwrap());
        }));
    }
    let rec3 = dir.path().join("r3.mkv");
    mgr.on_recording_start(rec3.to_str().unwrap());
    mgr.on_recording_stop(rec3.to_str().unwrap(), 0, 100);
    wait_until(Duration::from_secs(5), || {
        let j = &mgr.snapshot_jobs()[2];
        j.phase == "deferred_recording" && j.completed_stage == JobStage::ExportDone
    });
    assert!(
        !state
            .lock()
            .unwrap()
            .calls
            .iter()
            .any(|(p, a)| p == "minimap" && a.iter().any(|x| x == "--region")),
        "must not start minimap crop while recording is active"
    );
    mgr.on_recording_stop(rec_block.to_str().unwrap(), 0, 100);
    wait_until(Duration::from_secs(5), || {
        let jobs = mgr.snapshot_jobs();
        jobs.len() >= 4 && jobs.iter().all(|j| j.status == JobStatus::Completed)
    });

    // (d) Unknown match indexes are dropped, distinct batches are capped at 64,
    // and one failed batch does not skip remaining batches.
    {
        let mut st = state.lock().unwrap();
        st.calls.clear();
        st.write_match_count = Some(70);
        st.fail_first_minimap_crop = true;
        st.minimap_crop_exit_code = 0;
        let mut props: Vec<MinimapProposalRegion> = (1..=70)
            .map(|i| MinimapProposalRegion {
                match_index: i,
                x: (i * 10) as i64,
                y: 0,
                w: 200,
                h: 200,
            })
            .collect();
        props.push(MinimapProposalRegion {
            match_index: 999,
            x: 5,
            y: 5,
            w: 200,
            h: 200,
        });
        st.minimap_proposals = props;
    }
    let rec4 = dir.path().join("r4.mkv");
    mgr.on_recording_start(rec4.to_str().unwrap());
    mgr.on_recording_stop(rec4.to_str().unwrap(), 0, 100);
    wait_until(Duration::from_secs(5), || {
        mgr.snapshot_jobs()
            .iter()
            .any(|j| j.video_path.ends_with("r4.mkv") && j.status == JobStatus::Completed)
    });
    let calls4 = state.lock().unwrap().calls.clone();
    let crop_calls: Vec<&Vec<String>> = calls4
        .iter()
        .filter(|(p, a)| p == "minimap" && a.iter().any(|x| x == "--region"))
        .map(|(_, a)| a)
        .collect();
    assert_eq!(crop_calls.len(), 64);
    assert!(!crop_calls.iter().any(|a| a.iter().any(|x| x == "999")));
}
