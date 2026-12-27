//! Unit and pipeline tests for `video::live_samples` and Pass 1 live sample seeding (`#1107`).

use std::fs::File;
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use allaganeye_core::video::detector::{
    detect_match_boundaries_with_hooks, CpuScanOptions, DetectCallbacks, DetectHooks, DetectOptions,
};
use allaganeye_core::video::detector_alg::DetectionStats;
use allaganeye_core::video::frame_source::SyntheticFrameSource;
use allaganeye_core::video::gpu_detector::{GpuScanCallbacks, GpuScanOptions};
use allaganeye_core::video::live_samples::{
    load_live_samples_file, parse_live_samples_json, validate_live_samples, LiveSamplesRejection,
    LIVE_SAMPLES_SCHEMA_VERSION, MAX_LIVE_SAMPLES_FILE_BYTES,
};
use allaganeye_core::video::scorebar_eval::FRAME_SIZE;

fn synthetic_trace(duration_s: usize) -> Vec<(f64, f64)> {
    (0..=duration_s)
        .map(|s| {
            let b = if (16..=19).contains(&s) { 5.0 } else { 140.0 };
            (s as f64, b)
        })
        .collect()
}

fn synthetic_frame_source() -> SyntheticFrameSource {
    SyntheticFrameSource::new().with_gray(|t| {
        let px = if (16.0..=19.0).contains(&t) {
            5u8
        } else {
            140u8
        };
        Ok(Some(vec![px; FRAME_SIZE]))
    })
}

#[test]
fn parse_and_load_handle_valid_and_invalid_inputs() {
    let valid_json = format!(
        r#"{{"schema_version":{LIVE_SAMPLES_SCHEMA_VERSION},"samples":[[0.0,120.0],[1.0,5.0]]}}"#
    );
    assert_eq!(
        parse_live_samples_json(&valid_json),
        Ok(vec![(0.0, 120.0), (1.0, 5.0)])
    );

    assert_eq!(
        parse_live_samples_json(r#"{"schema_version":2,"samples":[]}"#),
        Err(LiveSamplesRejection::UnsupportedSchemaVersion(2))
    );
    assert!(matches!(
        parse_live_samples_json("{not-json"),
        Err(LiveSamplesRejection::InvalidJson(_))
    ));

    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing.json");
    assert!(matches!(
        load_live_samples_file(&missing),
        Err(LiveSamplesRejection::ReadError(_))
    ));

    let ok_file = dir.path().join("ok.json");
    std::fs::write(&ok_file, &valid_json).unwrap();
    assert_eq!(
        load_live_samples_file(&ok_file),
        Ok(vec![(0.0, 120.0), (1.0, 5.0)])
    );

    let bad_utf8 = dir.path().join("bad_utf8.json");
    let mut f = File::create(&bad_utf8).unwrap();
    f.write_all(&[0xff, 0xfe, 0xfd]).unwrap();
    assert!(matches!(
        load_live_samples_file(&bad_utf8),
        Err(LiveSamplesRejection::InvalidJson(_))
    ));

    let too_big = dir.path().join("too_big.json");
    let f_big = File::create(&too_big).unwrap();
    f_big.set_len(MAX_LIVE_SAMPLES_FILE_BYTES + 2).unwrap();
    assert_eq!(MAX_LIVE_SAMPLES_FILE_BYTES, 16 * 1024 * 1024);
    assert_eq!(
        load_live_samples_file(&too_big),
        Err(LiveSamplesRejection::FileTooLarge {
            limit_bytes: MAX_LIVE_SAMPLES_FILE_BYTES
        })
    );

    // File at exact 16 MiB limit succeeds (kills > -> >=).
    let exact_max = dir.path().join("exact_max.json");
    let mut padded = valid_json.clone();
    padded.push_str(&" ".repeat(MAX_LIVE_SAMPLES_FILE_BYTES as usize - padded.len()));
    std::fs::write(&exact_max, padded).unwrap();
    assert_eq!(
        load_live_samples_file(&exact_max),
        Ok(vec![(0.0, 120.0), (1.0, 5.0)])
    );

    // Display formatting covers every rejection variant.
    let samples = [
        LiveSamplesRejection::ReadError("io".into()),
        LiveSamplesRejection::FileTooLarge {
            limit_bytes: MAX_LIVE_SAMPLES_FILE_BYTES,
        },
        LiveSamplesRejection::InvalidJson("bad".into()),
        LiveSamplesRejection::UnsupportedSchemaVersion(9),
        LiveSamplesRejection::InvalidDuration,
        LiveSamplesRejection::InsufficientSamples,
        LiveSamplesRejection::InsufficientCoverage,
        LiveSamplesRejection::ExcessiveGap { max_gap_s: 12.5 },
    ];
    for rej in samples {
        assert!(!rej.to_string().is_empty());
    }
}

#[test]
fn validate_filters_sorts_dedups_clamps_and_enforces_thresholds() {
    assert_eq!(
        validate_live_samples(&[(0.0, 100.0)], 0.0, 1.0),
        Err(LiveSamplesRejection::InvalidDuration)
    );
    assert_eq!(
        validate_live_samples(&[(0.0, 100.0)], f64::NAN, 1.0),
        Err(LiveSamplesRejection::InvalidDuration)
    );

    // Short video (<2s) accepts single valid sample; duration == 2.0 requires >= 2.
    assert_eq!(
        validate_live_samples(&[(0.5, 80.0)], 1.5, 1.0),
        Ok(vec![(0.5, 80.0)])
    );
    assert_eq!(
        validate_live_samples(&[(0.5, 80.0)], 2.0, 1.0),
        Err(LiveSamplesRejection::InsufficientSamples)
    );

    // Density uses duration / interval (20 / 2 * 0.5 = 5 min samples, not 20 % 2).
    assert_eq!(
        validate_live_samples(
            &[(0.0, 100.0), (2.0, 100.0), (4.0, 100.0), (20.0, 100.0)],
            20.0,
            2.0
        ),
        Err(LiveSamplesRejection::InsufficientSamples)
    );

    // Short video (<10s) skips coverage/gap checks but enforces min_samples >= 2.
    assert_eq!(
        validate_live_samples(&[(1.0, 100.0)], 5.0, 1.0),
        Err(LiveSamplesRejection::InsufficientSamples)
    );
    assert_eq!(
        validate_live_samples(
            &[
                (2.0, 100.0),
                (0.0, 50.0),
                (0.0 + 5e-7, 99.0),
                (-1.0, 10.0),
                (6.5, 120.0),
                (10.0, 120.0),
                (1.0, 260.0),
                (1.5, -1.0),
                (f64::NAN, 10.0),
                (1.2, f64::INFINITY),
            ],
            5.0,
            1.0,
        ),
        Ok(vec![(0.0, 50.0), (2.0, 100.0), (5.0, 120.0)])
    );

    // Excessive overshoot beyond duration + 2.0s is dropped (kills + -> *).
    let base = synthetic_trace(30);
    let mut only_over: Vec<(f64, f64)> = synthetic_trace(29);
    only_over.push((32.1, 140.0));
    only_over.push((33.0, 140.0));
    let out_over = validate_live_samples(&only_over, 30.0, 1.0).unwrap();
    assert_eq!(out_over.last(), Some(&(29.0, 140.0)));
    assert_eq!(out_over.len(), 30);

    // Sample at exact duration + 2.0s is accepted and clamped to duration.
    let mut at_limit: Vec<(f64, f64)> = synthetic_trace(29);
    at_limit.push((32.0, 140.0));
    let out = validate_live_samples(&at_limit, 30.0, 1.0).unwrap();
    assert_eq!(out.last(), Some(&(30.0, 140.0)));
    assert_eq!(out.len(), 31);

    // Non-positive sample_interval falls back to 1.0s.
    assert_eq!(validate_live_samples(&base, 30.0, 0.0).unwrap().len(), 31);

    // Low coverage (<70%) with non-zero start kills - -> + in (last_t - first_t).
    let low_cov: Vec<(f64, f64)> = (10..=30).map(|s| (s as f64, 100.0)).collect();
    assert_eq!(
        validate_live_samples(&low_cov, 40.0, 1.0),
        Err(LiveSamplesRejection::InsufficientCoverage)
    );

    // Exact 70% span (28.0 on 40.0s video) succeeds (kills < -> <=).
    let exact_cov: Vec<(f64, f64)> = (5..=33).map(|s| (s as f64, 100.0)).collect();
    assert!(validate_live_samples(&exact_cov, 40.0, 1.0).is_ok());

    // Exact leading gap == max_gap (10.0s) succeeds (kills > -> >=).
    let exact_lead: Vec<(f64, f64)> = (10..=40).map(|s| (s as f64, 100.0)).collect();
    assert!(validate_live_samples(&exact_lead, 40.0, 1.0).is_ok());

    // Exact trailing gap == max_gap (10.0s) succeeds (kills > -> >=).
    let exact_trail: Vec<(f64, f64)> = (0..=30).map(|s| (s as f64, 100.0)).collect();
    assert!(validate_live_samples(&exact_trail, 40.0, 1.0).is_ok());

    // Excessive leading gap (>10s).
    let mut lead_gap = Vec::new();
    for s in 11..=40 {
        lead_gap.push((s as f64, 100.0));
    }
    assert!(matches!(
        validate_live_samples(&lead_gap, 40.0, 1.0),
        Err(LiveSamplesRejection::ExcessiveGap { max_gap_s }) if (max_gap_s - 11.0).abs() < 1e-9
    ));

    // Excessive trailing gap (>10s).
    let mut trail_gap = Vec::new();
    for s in 0..=29 {
        trail_gap.push((s as f64, 100.0));
    }
    assert!(matches!(
        validate_live_samples(&trail_gap, 40.0, 1.0),
        Err(LiveSamplesRejection::ExcessiveGap { max_gap_s }) if (max_gap_s - 11.0).abs() < 1e-9
    ));

    // Excessive interior gap (>10s) while keeping >=70% span and >=50% density.
    let mut mid_gap = Vec::new();
    for s in 0..=12 {
        mid_gap.push((s as f64, 100.0));
    }
    for s in 24..=40 {
        mid_gap.push((s as f64, 100.0));
    }
    assert!(matches!(
        validate_live_samples(&mid_gap, 40.0, 1.0),
        Err(LiveSamplesRejection::ExcessiveGap { max_gap_s }) if (max_gap_s - 12.0).abs() < 1e-9
    ));

    // Interval multiplier allows larger gap when sample_interval is large (3s -> max_gap=15s).
    let mut interval_ok = Vec::new();
    for i in 0..=4 {
        interval_ok.push((i as f64 * 3.0, 100.0));
    }
    for i in 9..=13 {
        interval_ok.push((i as f64 * 3.0, 100.0));
    }
    assert!(validate_live_samples(&interval_ok, 40.0, 3.0).is_ok());
}

#[test]
fn detect_match_boundaries_uses_valid_live_samples_and_skips_pass1() {
    let trace = synthetic_trace(36);
    let src = synthetic_frame_source();

    let mut base_opts = DetectOptions::new("synth.mp4");
    base_opts.duration_hint = Some(36.0);
    base_opts.sample_interval = 1.0;
    base_opts.blackout_threshold = 15.0;
    base_opts.min_match_duration = 10.0;
    base_opts.min_blackout_duration = 1.5;

    let cpu_normal =
        |_: &CpuScanOptions, _: Option<&mut dyn FnMut(usize, usize, usize)>| Ok(trace.clone());
    let normal_hooks = DetectHooks {
        frame_source: Some(&src),
        cpu_scanner: Some(&cpu_normal),
        ..DetectHooks::default()
    };
    let expected = detect_match_boundaries_with_hooks(
        &base_opts,
        None,
        &mut DetectCallbacks::default(),
        &normal_hooks,
    )
    .unwrap();
    assert_eq!(expected.len(), 2);

    // Live-seeded run must NEVER invoke cpu_scanner or gpu_scanner.
    let mut live_opts = base_opts.clone();
    live_opts.use_gpu = true;
    live_opts.live_samples = Some(trace.clone());

    let panic_cpu = |_: &CpuScanOptions, _: Option<&mut dyn FnMut(usize, usize, usize)>| {
        panic!("cpu_scanner must not run when valid live_samples are provided");
    };
    let panic_gpu = |_: &GpuScanOptions, _: &mut GpuScanCallbacks<'_>| {
        panic!("gpu_scanner must not run when valid live_samples are provided");
    };
    let live_hooks = DetectHooks {
        frame_source: Some(&src),
        cpu_scanner: Some(&panic_cpu),
        gpu_scanner: Some(&panic_gpu),
        ..DetectHooks::default()
    };

    let mut stats = DetectionStats::default();
    let mut progress_seen = None;
    let mut brightness_seen = Vec::new();
    let mut on_progress = |c: usize, t: usize, bc: usize| {
        progress_seen = Some((c, t, bc));
    };
    let mut on_brightness = |samples: &[(f64, f64)]| {
        brightness_seen.extend_from_slice(samples);
    };
    let mut cbs = DetectCallbacks {
        progress: Some(&mut on_progress),
        brightness: Some(&mut on_brightness),
        ..DetectCallbacks::default()
    };

    let actual =
        detect_match_boundaries_with_hooks(&live_opts, Some(&mut stats), &mut cbs, &live_hooks)
            .unwrap();
    assert_eq!(actual, expected);
    assert_eq!(stats.mode.as_deref(), Some("Live (OBS)"));
    assert_eq!(progress_seen, Some((trace.len(), trace.len(), 4)));
    assert_eq!(brightness_seen, trace);
}

#[test]
fn detect_match_boundaries_falls_back_when_live_samples_invalid_or_non_standard() {
    let trace = synthetic_trace(36);
    let src = synthetic_frame_source();

    // Sparse live_samples fall back to cpu_scanner.
    let mut sparse_opts = DetectOptions::new("synth.mp4");
    sparse_opts.duration_hint = Some(36.0);
    sparse_opts.sample_interval = 1.0;
    sparse_opts.min_match_duration = 10.0;
    sparse_opts.min_blackout_duration = 1.5;
    sparse_opts.live_samples = Some(vec![(0.0, 140.0), (1.0, 140.0)]);

    let called = Arc::new(AtomicBool::new(false));
    let called_c = Arc::clone(&called);
    let cpu_cb = move |_: &CpuScanOptions, _: Option<&mut dyn FnMut(usize, usize, usize)>| {
        called_c.store(true, Ordering::SeqCst);
        Ok(trace.clone())
    };
    let hooks = DetectHooks {
        frame_source: Some(&src),
        cpu_scanner: Some(&cpu_cb),
        ..DetectHooks::default()
    };
    let mut stats = DetectionStats::default();
    let res = detect_match_boundaries_with_hooks(
        &sparse_opts,
        Some(&mut stats),
        &mut DetectCallbacks::default(),
        &hooks,
    )
    .unwrap();
    assert!(called.load(Ordering::SeqCst));
    assert_eq!(stats.mode.as_deref(), Some("CPU"));
    assert_eq!(res.len(), 2);

    // Masked and vtuber routes ignore valid live_samples completely.
    for (masked, vtuber) in [(true, false), (false, true)] {
        let mut route_opts = sparse_opts.clone();
        route_opts.masked = masked;
        route_opts.vtuber = vtuber;
        route_opts.live_samples = Some(synthetic_trace(36));

        let route_called = Arc::new(AtomicBool::new(false));
        let rc = Arc::clone(&route_called);
        let t2 = synthetic_trace(36);
        let route_cpu =
            move |_: &CpuScanOptions, _: Option<&mut dyn FnMut(usize, usize, usize)>| {
                rc.store(true, Ordering::SeqCst);
                Ok(t2.clone())
            };
        let route_hooks = DetectHooks {
            frame_source: Some(&src),
            cpu_scanner: Some(&route_cpu),
            ..DetectHooks::default()
        };
        let mut route_stats = DetectionStats::default();
        let _ = detect_match_boundaries_with_hooks(
            &route_opts,
            Some(&mut route_stats),
            &mut DetectCallbacks::default(),
            &route_hooks,
        )
        .unwrap();
        assert!(route_called.load(Ordering::SeqCst));
        assert_eq!(route_stats.mode.as_deref(), Some("CPU"));
    }
}
