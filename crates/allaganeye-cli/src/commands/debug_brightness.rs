//! `allaganeye debug-brightness` command: probe frame brightness / scorebar ROI CSV.
//!
//! Port of `allaganeye/commands/debug_brightness.py`.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;
use std::sync::Mutex;
use std::thread;

use allaganeye_core::error::{AllaganEyeError, Result};
use allaganeye_core::video::capture_region::CaptureRegion;
use allaganeye_core::video::detector::probe_single_frame_brightness;
use allaganeye_core::video::detector_alg::generate_timestamps;
use allaganeye_core::video::frame_source::{FfmpegFrameSource, FrameSource};
use allaganeye_core::video::probe::{probe_video, ProbeResult};
use allaganeye_core::video::scorebar::resolve_workers;
use allaganeye_core::video::scorebar_eval::{
    scaled_height, SAMPLE_WIDTH, SCOREBAR_ROI_X_END, SCOREBAR_ROI_X_START, SCOREBAR_ROI_Y_END,
    SCOREBAR_ROI_Y_START,
};

use crate::error_report::writeln_tolerant;

/// Options for `allaganeye debug-brightness`.
#[derive(Debug, Clone)]
pub struct DebugBrightnessOptions {
    pub start: f64,
    pub end: Option<f64>,
    pub interval: f64,
    pub workers: Option<usize>,
    pub roi_mode: Option<String>,
}

/// Run `debug-brightness` using live `ffprobe` + `ffmpeg`.
pub fn run_debug_brightness(
    video_path: &Path,
    opts: &DebugBrightnessOptions,
    out: &mut impl Write,
    err: &mut impl Write,
) -> Result<()> {
    if !opts.interval.is_finite() || opts.interval <= 0.0 {
        return Err(AllaganEyeError::config_validation(format!(
            "--interval must be positive, got {}",
            opts.interval
        )));
    }
    let metadata = probe_video(video_path)?;
    let source = FfmpegFrameSource::new(video_path);
    run_debug_brightness_with_source(&metadata, &source, opts, out, err)
}

/// Core `debug-brightness` engine with injectable metadata + [`FrameSource`] for deterministic testing.
pub fn run_debug_brightness_with_source<S: FrameSource + Sync>(
    metadata: &ProbeResult,
    source: &S,
    opts: &DebugBrightnessOptions,
    out: &mut impl Write,
    err: &mut impl Write,
) -> Result<()> {
    if !opts.interval.is_finite() || opts.interval <= 0.0 {
        return Err(AllaganEyeError::config_validation(format!(
            "--interval must be positive, got {}",
            opts.interval
        )));
    }
    let duration = metadata.duration;
    let end = match opts.end {
        None => duration,
        Some(e) => e.min(duration),
    };
    if opts.start >= end {
        let _ = writeln!(err, "Error: --start must be less than --end");
        return Err(AllaganEyeError::general("--start must be less than --end"));
    }

    let raw_timestamps = generate_timestamps(end - opts.start, opts.interval)?;
    let timestamps: Vec<f64> = raw_timestamps.into_iter().map(|t| opts.start + t).collect();
    if timestamps.is_empty() {
        let _ = writeln!(err, "No timestamps to probe.");
        return Err(AllaganEyeError::general("No timestamps to probe."));
    }

    let max_workers = resolve_workers(opts.workers).max(1);
    match opts.roi_mode.as_deref() {
        Some("scorebar") => {
            let scaled_h = scaled_height(metadata.width, metadata.height);
            run_scorebar_mode(source, &timestamps, max_workers, scaled_h, out);
        }
        Some("scorebar-detail") => {
            let scaled_h = scaled_height(metadata.width, metadata.height);
            run_scorebar_detail_mode(source, &timestamps, max_workers, scaled_h, out);
        }
        _ => {
            run_brightness_mode(source, &timestamps, max_workers, out);
        }
    }
    Ok(())
}

fn parallel_map<T, F>(timestamps: &[f64], max_workers: usize, f: F) -> BTreeMap<usize, T>
where
    T: Send,
    F: Fn(f64) -> T + Sync,
{
    let workers = max_workers.min(timestamps.len()).max(1);
    let next_idx = Mutex::new(0usize);
    let results = Mutex::new(BTreeMap::new());
    thread::scope(|scope| {
        for _ in 0..workers {
            let next_idx = &next_idx;
            let results = &results;
            let f = &f;
            scope.spawn(move || loop {
                let idx = {
                    let mut guard = next_idx.lock().unwrap_or_else(|e| e.into_inner());
                    if *guard >= timestamps.len() {
                        break;
                    }
                    let i = *guard;
                    *guard += 1;
                    i
                };
                let val = f(timestamps[idx]);
                results
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(idx, val);
            });
        }
    });
    results.into_inner().unwrap_or_else(|e| e.into_inner())
}

fn run_brightness_mode<S: FrameSource + Sync>(
    source: &S,
    timestamps: &[f64],
    max_workers: usize,
    out: &mut impl Write,
) {
    let region = CaptureRegion::full_frame();
    let rows = parallel_map(timestamps, max_workers, |t| {
        probe_single_frame_brightness(source, t, &region)
    });
    let _ = writeln_tolerant(out, "timestamp,brightness");
    for (idx, val) in rows {
        let _ = writeln_tolerant(out, &format!("{:.1},{val:.1}", timestamps[idx]));
    }
}

fn channel_means_rgb(frame: &[u8], width: usize, x1: usize, x2: usize, y1: usize, y2: usize) -> (f64, f64, f64, f64) {
    let mut sum_r = 0u64;
    let mut sum_g = 0u64;
    let mut sum_b = 0u64;
    let mut count = 0u64;
    for y in y1..y2 {
        for x in x1..x2 {
            let off = (y * width + x) * 3;
            sum_r += u64::from(frame[off]);
            sum_g += u64::from(frame[off + 1]);
            sum_b += u64::from(frame[off + 2]);
            count += 1;
        }
    }
    if count == 0 {
        return (0.0, 0.0, 0.0, 0.0);
    }
    let c = count as f64;
    let r = (sum_r as f64) / c;
    let g = (sum_g as f64) / c;
    let b = (sum_b as f64) / c;
    let mean = ((sum_r + sum_g + sum_b) as f64) / (c * 3.0);
    (r, g, b, mean)
}

fn run_scorebar_mode<S: FrameSource + Sync>(
    source: &S,
    timestamps: &[f64],
    max_workers: usize,
    scaled_h: usize,
    out: &mut impl Write,
) {
    let rows = parallel_map(timestamps, max_workers, |t| {
        source.probe_rgb_lowres(t, scaled_h).ok().flatten()
    });
    let x1 = ((SAMPLE_WIDTH as f64) * SCOREBAR_ROI_X_START) as usize;
    let x2 = ((SAMPLE_WIDTH as f64) * SCOREBAR_ROI_X_END) as usize;
    let y1 = ((scaled_h as f64) * SCOREBAR_ROI_Y_START) as usize;
    let y2 = ((scaled_h as f64) * SCOREBAR_ROI_Y_END) as usize;
    let expected = scaled_h * SAMPLE_WIDTH * 3;

    let _ = writeln_tolerant(
        out,
        "timestamp,brightness,roi_r_mean,roi_g_mean,roi_b_mean,roi_brightness",
    );
    for (idx, maybe_raw) in rows {
        let t = timestamps[idx];
        let Some(raw) = maybe_raw.filter(|b| b.len() >= expected) else {
            let _ = writeln_tolerant(out, &format!("{t:.1},255.0,0.0,0.0,0.0,0.0"));
            continue;
        };
        let brightness = raw[..expected].iter().map(|&b| u64::from(b)).sum::<u64>() as f64
            / (expected as f64);
        let (r, g, b, roi_b) = channel_means_rgb(&raw, SAMPLE_WIDTH, x1, x2, y1, y2);
        let _ = writeln_tolerant(
            out,
            &format!("{t:.1},{brightness:.1},{r:.1},{g:.1},{b:.1},{roi_b:.1}"),
        );
    }
}

fn run_scorebar_detail_mode<S: FrameSource + Sync>(
    source: &S,
    timestamps: &[f64],
    max_workers: usize,
    scaled_h: usize,
    out: &mut impl Write,
) {
    let rows = parallel_map(timestamps, max_workers, |t| {
        source.probe_rgb_lowres(t, scaled_h).ok().flatten()
    });
    let x1 = ((SAMPLE_WIDTH as f64) * SCOREBAR_ROI_X_START) as usize;
    let x2 = ((SAMPLE_WIDTH as f64) * SCOREBAR_ROI_X_END) as usize;
    let y1 = ((scaled_h as f64) * SCOREBAR_ROI_Y_START) as usize;
    let y2 = ((scaled_h as f64) * SCOREBAR_ROI_Y_END) as usize;
    let sec_w = (x2 - x1) / 3;
    let expected = scaled_h * SAMPLE_WIDTH * 3;

    let _ = writeln_tolerant(
        out,
        "timestamp,roi_brightness,left_r,left_g,left_b,center_r,center_g,center_b,right_r,right_g,right_b",
    );
    for (idx, maybe_raw) in rows {
        let t = timestamps[idx];
        let Some(raw) = maybe_raw.filter(|b| b.len() >= expected) else {
            let _ = writeln_tolerant(out, &format!("{t:.1},0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0"));
            continue;
        };
        let (_, _, _, roi_b) = channel_means_rgb(&raw, SAMPLE_WIDTH, x1, x2, y1, y2);
        let (lr, lg, lb, _) = channel_means_rgb(&raw, SAMPLE_WIDTH, x1, x1 + sec_w, y1, y2);
        let (cr, cg, cb, _) =
            channel_means_rgb(&raw, SAMPLE_WIDTH, x1 + sec_w, x1 + 2 * sec_w, y1, y2);
        let (rr, rg, rb, _) = channel_means_rgb(&raw, SAMPLE_WIDTH, x1 + 2 * sec_w, x2, y1, y2);
        let _ = writeln_tolerant(
            out,
            &format!(
                "{t:.1},{roi_b:.1},{lr:.1},{lg:.1},{lb:.1},{cr:.1},{cg:.1},{cb:.1},{rr:.1},{rg:.1},{rb:.1}"
            ),
        );
    }
}
