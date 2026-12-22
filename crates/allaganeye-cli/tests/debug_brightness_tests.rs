//! Unit and integration tests for `allaganeye debug-brightness`
//! (port of `tests/test_debug_brightness.py`, 19 tests).

use allaganeye_cli::cli::execute_cli;
use allaganeye_cli::commands::debug_brightness::{
    run_debug_brightness_with_source, DebugBrightnessOptions,
};
use allaganeye_core::error::{AllaganEyeError, ErrorKind};
use allaganeye_core::video::detector_alg::generate_timestamps;
use allaganeye_core::video::frame_source::SyntheticFrameSource;
use allaganeye_core::video::probe::ProbeResult;
use allaganeye_core::video::scorebar_eval::{
    FRAME_SIZE, SAMPLE_HEIGHT, SAMPLE_WIDTH, SCOREBAR_ROI_X_END, SCOREBAR_ROI_X_START,
    SCOREBAR_ROI_Y_END,
};

fn probe_meta(duration: f64) -> ProbeResult {
    ProbeResult {
        duration,
        width: 1920,
        height: 1080,
        fps: 30.0,
        fps_num: 30,
        fps_den: 1,
        codec: "h264".to_string(),
        audio_codec: Some("aac".to_string()),
    }
}

fn gray_frame(val: u8) -> Vec<u8> {
    vec![val; FRAME_SIZE]
}

fn rgb_frame(r: u8, g: u8, b: u8, height: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(height * SAMPLE_WIDTH * 3);
    for _ in 0..height * SAMPLE_WIDTH {
        out.extend_from_slice(&[r, g, b]);
    }
    out
}

fn run_lines(
    meta: &ProbeResult,
    src: &SyntheticFrameSource,
    opts: &DebugBrightnessOptions,
) -> Vec<String> {
    let mut out = Vec::new();
    let mut err = Vec::new();
    run_debug_brightness_with_source(meta, src, opts, &mut out, &mut err).unwrap();
    String::from_utf8(out)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect()
}

#[test]
fn brightness_csv_range_defaults_clamping_interval_and_varying_values() {
    let meta = probe_meta(300.0);
    let src_42 = SyntheticFrameSource::new().with_gray(|_| Ok(Some(gray_frame(42))));

    // Basic CSV header + 3 rows
    let lines = run_lines(
        &meta,
        &src_42,
        &DebugBrightnessOptions {
            start: 0.0,
            end: Some(3.0),
            interval: 1.0,
            workers: Some(2),
            roi_mode: None,
        },
    );
    assert_eq!(lines, vec!["timestamp,brightness", "0.0,42.0", "1.0,42.0", "2.0,42.0"]);

    // start..end range
    let range_lines = run_lines(
        &meta,
        &src_42,
        &DebugBrightnessOptions {
            start: 100.0,
            end: Some(103.0),
            interval: 1.0,
            workers: Some(2),
            roi_mode: None,
        },
    );
    assert_eq!(range_lines.len(), 4);
    assert!(range_lines[1].starts_with("100.0,"));
    assert!(range_lines[2].starts_with("101.0,"));
    assert!(range_lines[3].starts_with("102.0,"));

    // end=None defaults to video duration; end > duration clamped
    let short_meta = probe_meta(5.0);
    let def_lines = run_lines(
        &short_meta,
        &src_42,
        &DebugBrightnessOptions {
            start: 0.0,
            end: None,
            interval: 1.0,
            workers: Some(2),
            roi_mode: None,
        },
    );
    assert_eq!(def_lines.len(), 6);

    let clamped = run_lines(
        &probe_meta(3.0),
        &src_42,
        &DebugBrightnessOptions {
            start: 0.0,
            end: Some(999.0),
            interval: 1.0,
            workers: Some(2),
            roi_mode: None,
        },
    );
    assert_eq!(clamped.len(), 4);

    // Custom interval=2.0 on 0..5 -> 0, 2, 4 (3 rows)
    let custom = run_lines(
        &meta,
        &src_42,
        &DebugBrightnessOptions {
            start: 0.0,
            end: Some(5.0),
            interval: 2.0,
            workers: Some(2),
            roi_mode: None,
        },
    );
    assert_eq!(custom.len(), 4);

    // Varying brightness per timestamp + VideoProcessingError fallback to 255.0
    let src_var = SyntheticFrameSource::new().with_gray(|t| {
        if (t - 0.0).abs() < 1e-6 {
            Ok(Some(gray_frame(5)))
        } else if (t - 1.0).abs() < 1e-6 {
            Err(AllaganEyeError::video_processing("probe failed"))
        } else {
            Ok(Some(gray_frame(128)))
        }
    });
    let var_lines = run_lines(
        &meta,
        &src_var,
        &DebugBrightnessOptions {
            start: 0.0,
            end: Some(3.0),
            interval: 1.0,
            workers: Some(2),
            roi_mode: None,
        },
    );
    assert_eq!(var_lines, vec!["timestamp,brightness", "0.0,5.0", "1.0,255.0", "2.0,128.0"]);
}

#[test]
fn debug_brightness_rejects_start_ge_end_and_nonpositive_interval() {
    let meta = probe_meta(300.0);
    let src = SyntheticFrameSource::new();
    let mut out = Vec::new();
    let mut err = Vec::new();

    // start >= end -> exit 1
    let res = run_debug_brightness_with_source(
        &meta,
        &src,
        &DebugBrightnessOptions {
            start: 200.0,
            end: Some(100.0),
            interval: 1.0,
            workers: None,
            roi_mode: None,
        },
        &mut out,
        &mut err,
    );
    assert_eq!(res.unwrap_err().exit_code(), 1);
    assert!(String::from_utf8(err).unwrap().contains("--start must be less than --end"));

    // Non-positive / non-finite interval -> exit 5 BEFORE any probe
    for bad in [0.0, -2.0, f64::NAN, f64::INFINITY] {
        assert!(generate_timestamps(100.0, bad).is_err());
        let mut o = Vec::new();
        let mut e = Vec::new();
        let err_res = run_debug_brightness_with_source(
            &meta,
            &src,
            &DebugBrightnessOptions {
                start: 0.0,
                end: Some(10.0),
                interval: bad,
                workers: None,
                roi_mode: None,
            },
            &mut o,
            &mut e,
        )
        .unwrap_err();
        assert_eq!(err_res.exit_code(), ErrorKind::ConfigValidation.exit_code());
    }
    assert_eq!(generate_timestamps(5.0, 2.0).unwrap(), vec![0.0, 2.0, 4.0]);

    // CLI path also exits 5 before probing ffprobe
    let dir = tempfile::tempdir().unwrap();
    let dummy = dir.path().join("dummy.mp4");
    std::fs::write(&dummy, b"\x00").unwrap();
    let mut o = Vec::new();
    let mut e = Vec::new();
    let code = execute_cli(
        ["allaganeye", "debug-brightness", dummy.to_str().unwrap(), "--interval", "0"],
        &mut o,
        &mut e,
    );
    assert_eq!(code, 5);
}

#[test]
fn scorebar_and_scorebar_detail_modes_compute_roi_means_and_fallbacks() {
    let meta = probe_meta(300.0);
    let roi_x1 = ((SAMPLE_WIDTH as f64) * SCOREBAR_ROI_X_START) as usize;
    let roi_x2 = ((SAMPLE_WIDTH as f64) * SCOREBAR_ROI_X_END) as usize;
    let roi_y_end = ((SAMPLE_HEIGHT as f64) * SCOREBAR_ROI_Y_END) as usize;

    // Scorebar ROI distinct R=200, G=30, B=80 on background=50
    let mut frame = vec![50u8; SAMPLE_HEIGHT * SAMPLE_WIDTH * 3];
    for y in 0..roi_y_end {
        for x in roi_x1..roi_x2 {
            let off = (y * SAMPLE_WIDTH + x) * 3;
            frame[off] = 200;
            frame[off + 1] = 30;
            frame[off + 2] = 80;
        }
    }
    let frame_clone = frame.clone();
    let src_sb = SyntheticFrameSource::new().with_rgb_lowres(move |t, _h| {
        if (t - 0.0).abs() < 1e-6 {
            Ok(Some(frame_clone.clone()))
        } else {
            Err(AllaganEyeError::video_processing("probe failed"))
        }
    });
    let sb_lines = run_lines(
        &meta,
        &src_sb,
        &DebugBrightnessOptions {
            start: 0.0,
            end: Some(2.0),
            interval: 1.0,
            workers: Some(2),
            roi_mode: Some("scorebar".into()),
        },
    );
    assert_eq!(
        sb_lines[0],
        "timestamp,brightness,roi_r_mean,roi_g_mean,roi_b_mean,roi_brightness"
    );
    let p0: Vec<&str> = sb_lines[1].split(',').collect();
    assert_eq!(p0.len(), 6);
    assert_eq!(p0[0], "0.0");
    assert!(p0[1].parse::<f64>().unwrap() > 50.0 && p0[1].parse::<f64>().unwrap() < 60.0);
    assert_eq!(p0[2], "200.0");
    assert_eq!(p0[3], "30.0");
    assert_eq!(p0[4], "80.0");
    assert_eq!(p0[5], "103.3");
    // t=1.0 fallback row
    assert_eq!(sb_lines[2], "1.0,255.0,0.0,0.0,0.0,0.0");

    // Truncated RGB frame falls back safely in both scorebar modes
    let src_trunc = SyntheticFrameSource::new().with_rgb_lowres(|_, _| Ok(Some(vec![10u8; 12])));
    let sb_trunc = run_lines(
        &meta,
        &src_trunc,
        &DebugBrightnessOptions {
            start: 0.0,
            end: Some(1.0),
            interval: 1.0,
            workers: Some(1),
            roi_mode: Some("scorebar".into()),
        },
    );
    assert_eq!(sb_trunc[1], "0.0,255.0,0.0,0.0,0.0,0.0");
    let det_trunc = run_lines(
        &meta,
        &src_trunc,
        &DebugBrightnessOptions {
            start: 0.0,
            end: Some(1.0),
            interval: 1.0,
            workers: Some(1),
            roi_mode: Some("scorebar-detail".into()),
        },
    );
    assert_eq!(det_trunc[1], "0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0");

    // Scorebar-detail 3-section RGB (left=red, center=green, right=blue) + failure fallback
    let sec_w = (roi_x2 - roi_x1) / 3;
    let mut detail_frame = vec![0u8; SAMPLE_HEIGHT * SAMPLE_WIDTH * 3];
    for y in 0..roi_y_end {
        for x in roi_x1..roi_x1 + sec_w {
            let off = (y * SAMPLE_WIDTH + x) * 3;
            detail_frame[off..off + 3].copy_from_slice(&[200, 30, 30]);
        }
        for x in roi_x1 + sec_w..roi_x1 + 2 * sec_w {
            let off = (y * SAMPLE_WIDTH + x) * 3;
            detail_frame[off..off + 3].copy_from_slice(&[30, 200, 30]);
        }
        for x in roi_x1 + 2 * sec_w..roi_x2 {
            let off = (y * SAMPLE_WIDTH + x) * 3;
            detail_frame[off..off + 3].copy_from_slice(&[30, 30, 200]);
        }
    }
    let src_detail = SyntheticFrameSource::new().with_rgb_lowres(move |t, h| {
        if (t - 0.0).abs() < 1e-6 {
            Err(AllaganEyeError::video_processing("probe failed"))
        } else if (t - 1.0).abs() < 1e-6 {
            Ok(Some(detail_frame.clone()))
        } else {
            Ok(Some(rgb_frame(100, 50, 200, h)))
        }
    });
    let det_lines = run_lines(
        &meta,
        &src_detail,
        &DebugBrightnessOptions {
            start: 0.0,
            end: Some(2.0),
            interval: 1.0,
            workers: Some(2),
            roi_mode: Some("scorebar-detail".into()),
        },
    );
    assert_eq!(
        det_lines[0],
        "timestamp,roi_brightness,left_r,left_g,left_b,center_r,center_g,center_b,right_r,right_g,right_b"
    );
    assert_eq!(det_lines[1], "0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0");
    let d1: Vec<f64> = det_lines[2]
        .split(',')
        .map(|s| s.parse::<f64>().unwrap())
        .collect();
    assert_eq!(d1.len(), 11);
    assert!((d1[1] - 86.7).abs() < 0.2, "roi_brightness={}", d1[1]);
    assert!(d1[2] > 150.0 && d1[3] < 50.0); // left red
    assert!(d1[6] > 150.0); // center green
    assert!(d1[10] > 150.0); // right blue
}
