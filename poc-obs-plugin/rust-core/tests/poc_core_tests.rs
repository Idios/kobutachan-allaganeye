use std::ffi::{CStr, CString};
use std::path::Path;
use std::sync::{Arc, Mutex};

use allaganeye_obs_poc_core::detector::{
    compute_mean_brightness_y800, LiveDetectorConfig, LiveDetectorWorker, LiveMatchState,
};
use allaganeye_obs_poc_core::ffi::{
    ae_poc_create, ae_poc_destroy, ae_poc_free_string, ae_poc_get_config_json,
    ae_poc_get_metrics_json, ae_poc_get_state_json, ae_poc_on_recording_start,
    ae_poc_on_recording_stop, ae_poc_push_frame_y800, ae_poc_set_config_json,
    ae_poc_take_pending_chapters_json,
};
use allaganeye_obs_poc_core::session::{
    derive_output_dir, JobStatus, PluginConfig, SessionManager,
};

#[test]
fn brightness_y800_handles_uniform_stride_and_invalid_buffers() {
    let black = vec![0u8; 4 * 3];
    assert_eq!(compute_mean_brightness_y800(&black, 4, 3, 4), Some(0.0));

    let white = vec![255u8; 4 * 3];
    assert_eq!(compute_mean_brightness_y800(&white, 4, 3, 4), Some(255.0));

    // Stride = 6 with width = 4, height = 2; padding bytes set to 255 must be ignored.
    let padded = vec![
        10, 20, 30, 40, 255, 255, // row 0
        50, 60, 70, 80, 255, 255, // row 1 (last row may omit trailing padding)
    ];
    assert_eq!(compute_mean_brightness_y800(&padded, 4, 2, 6), Some(45.0));

    // Exact minimum length without trailing padding on last row.
    assert_eq!(
        compute_mean_brightness_y800(&padded[..10], 4, 2, 6),
        Some(45.0)
    );

    // Invalid dimensions / truncated buffer / stride < width.
    assert_eq!(compute_mean_brightness_y800(&padded, 0, 2, 6), None);
    assert_eq!(compute_mean_brightness_y800(&padded, 4, 0, 6), None);
    assert_eq!(compute_mean_brightness_y800(&padded, 4, 2, 3), None);
    assert_eq!(compute_mean_brightness_y800(&padded[..9], 4, 2, 6), None);
}

#[test]
fn live_match_state_emits_two_matches_on_blackout_confirmation() {
    let mut state = LiveMatchState::new(LiveDetectorConfig {
        blackout_threshold: 20.0,
        upper_margin: 15.0,
        min_blackout_duration_s: 2.0,
        min_match_duration_s: 10.0,
    });

    let mut emitted = Vec::new();
    let samples: Vec<(u64, f64)> = vec![
        (0, 5.0),
        (1, 5.0),
        (2, 120.0),
        (12, 125.0),
        (13, 5.0),
        (14, 5.0),
        (15, 5.0),
        (16, 130.0),
        (28, 135.0),
        (29, 4.0),
        (30, 4.0),
        (31, 4.0),
    ];
    for (sec, b) in samples {
        if let Some(m) = state.push_brightness_ns(sec * 1_000_000_000, b) {
            emitted.push(m);
        }
    }

    assert_eq!(emitted.len(), 2);
    assert_eq!(emitted[0].match_index, 1);
    assert_eq!(emitted[0].start_s, 2.0);
    assert_eq!(emitted[0].end_s, 12.0);
    assert_eq!(emitted[1].match_index, 2);
    assert_eq!(emitted[1].start_s, 16.0);
    assert_eq!(emitted[1].end_s, 28.0);
}

#[test]
fn live_worker_drops_when_channel_is_full_and_counts_drops() {
    let dropped_seen = Arc::new(Mutex::new(0usize));
    let worker = LiveDetectorWorker::spawn_with_capacity(LiveDetectorConfig::default(), 1, {
        let seen = Arc::clone(&dropped_seen);
        move |_| {
            *seen.lock().unwrap() += 1;
        }
    });
    let frame = vec![100u8; 320 * 180];
    let mut dropped = 0u64;
    for i in 0..200u64 {
        if !worker.try_push_y800(&frame, 320, 180, 320, i * 1_000_000_000, 12) {
            dropped += 1;
        }
    }
    let snap = worker.stop_and_snapshot();
    assert_eq!(snap.frames_received, 200);
    assert_eq!(snap.frames_dropped_channel, dropped);
    assert_eq!(snap.frames_processed + snap.frames_dropped_channel, 200);
}

#[test]
fn config_merge_persists_and_normalizes_invalid_values() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg_path = tmp.path().join("config.json");
    let mgr = SessionManager::new(tmp.path(), Some(&cfg_path));
    assert!(mgr.set_config_json(
        r#"{"mode":"option2","detect_route":"vtuber","codec":"h264","auto_clips":true,"clips_top":5}"#
    ));
    drop(mgr);

    let mgr2 = SessionManager::new(tmp.path(), Some(&cfg_path));
    let cfg: PluginConfig = serde_json::from_str(&mgr2.get_config_json()).unwrap();
    assert_eq!(cfg.mode, "option2");
    assert_eq!(cfg.detect_route, "vtuber");
    assert_eq!(cfg.codec, "h264");
    assert!(cfg.auto_clips);
    assert_eq!(cfg.clips_top, 5);

    assert!(mgr2
        .set_config_json(r#"{"mode":"bogus","detect_route":"weird","codec":"av1","clips_top":0}"#));
    let norm: PluginConfig = serde_json::from_str(&mgr2.get_config_json()).unwrap();
    assert_eq!(norm.mode, "option3b");
    assert_eq!(norm.detect_route, "standard");
    assert_eq!(norm.codec, "copy");
    assert_eq!(norm.clips_top, 1);
}

#[test]
fn continuous_recording_isolates_outputs_and_defers_while_active() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg_path = tmp.path().join("config.json");
    let mgr = SessionManager::new(tmp.path(), Some(&cfg_path));
    // Disable auto_process on recording 2 so recording 1 remains pending checkable,
    // wait: recording 1 auto_process=true starts running immediately when stopped if idle.
    // To verify deferral cleanly, start rec2 BEFORE rec1 finishes? Use distinct output check
    // and check pending deferral while recording 2 is active via process_file.
    assert!(mgr.set_config_json(r#"{"auto_process":true,"detect_route":"masked"}"#));
    let rec1 = tmp.path().join("2026-12-26_21-00.mkv");
    let rec2 = tmp.path().join("2026-12-26_22-00.mkv");

    mgr.on_recording_start(rec2.to_str().unwrap());
    // Enqueue rec1 while rec2 is actively recording -> must remain pending_deferred.
    assert!(mgr.process_file(rec1.to_str().unwrap()));
    let state: serde_json::Value = serde_json::from_str(&mgr.get_state_json()).unwrap();
    assert_eq!(state["recording_active"], true);
    let jobs = state["jobs"].as_array().unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(
        serde_json::from_value::<JobStatus>(jobs[0]["status"].clone()).unwrap(),
        JobStatus::PendingDeferred
    );

    assert_ne!(derive_output_dir(&rec1, ""), derive_output_dir(&rec2, ""));
    assert_ne!(
        derive_output_dir(&rec1, tmp.path().to_str().unwrap()),
        derive_output_dir(&rec2, tmp.path().to_str().unwrap())
    );
    mgr.cancel_all();
    mgr.on_recording_stop(rec2.to_str().unwrap(), 0, 1800);
}

#[test]
fn c_abi_lifecycle_round_trip_and_chapters() {
    let tmp = tempfile::tempdir().unwrap();
    let plugin_dir = CString::new(tmp.path().to_str().unwrap()).unwrap();
    let cfg_path = CString::new(tmp.path().join("cfg.json").to_str().unwrap()).unwrap();

    unsafe {
        let handle = ae_poc_create(plugin_dir.as_ptr(), cfg_path.as_ptr());
        assert!(!handle.is_null());

        let cfg_json = CString::new(
            r#"{"auto_process":false,"mode":"option3b","detect_route":"standard","min_match_duration_s":5.0,"min_blackout_duration_s":1.0,"add_chapters":true}"#,
        )
        .unwrap();
        assert!(ae_poc_set_config_json(handle, cfg_json.as_ptr()));

        let rec = CString::new(Path::new("/tmp/poc_rec.mkv").to_str().unwrap()).unwrap();
        ae_poc_on_recording_start(handle, rec.as_ptr());

        let black = vec![2u8; 320 * 180];
        let bright = vec![140u8; 320 * 180];
        let push = |t_s: u64, buf: &[u8]| {
            assert!(ae_poc_push_frame_y800(
                handle,
                buf.as_ptr(),
                320,
                180,
                320,
                t_s * 1_000_000_000,
                42
            ));
        };
        push(0, &black);
        push(1, &bright);
        push(7, &bright);
        push(8, &black);
        push(10, &black);

        ae_poc_on_recording_stop(handle, rec.as_ptr(), 0, 300);

        let take_string = |ptr: *mut std::os::raw::c_char| -> String {
            assert!(!ptr.is_null());
            let s = CStr::from_ptr(ptr).to_str().unwrap().to_string();
            ae_poc_free_string(ptr);
            s
        };

        let cfg_out = take_string(ae_poc_get_config_json(handle));
        assert!(cfg_out.contains("\"option3b\""));

        let state_out: serde_json::Value =
            serde_json::from_str(&take_string(ae_poc_get_state_json(handle))).unwrap();
        assert_eq!(state_out["recording_active"], false);
        assert_eq!(state_out["last_obs_frames_dropped"], 0);
        assert_eq!(state_out["last_obs_total_frames"], 300);

        let metrics_out: serde_json::Value =
            serde_json::from_str(&take_string(ae_poc_get_metrics_json(handle))).unwrap();
        assert_eq!(
            metrics_out["sessions"][0]["live_snapshot"]["matches"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(metrics_out["sessions"][0]["obs_frames_dropped"], 0);

        let chapters: serde_json::Value =
            serde_json::from_str(&take_string(ae_poc_take_pending_chapters_json(handle))).unwrap();
        assert_eq!(chapters.as_array().unwrap().len(), 1);
        assert_eq!(chapters[0]["name"], "Match 1");

        ae_poc_destroy(handle);
    }
}
