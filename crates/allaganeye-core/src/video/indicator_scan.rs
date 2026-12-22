//! Chunk-parallel KO / ASSIST indicator scanning
//! (port of `allaganeye/video/indicator_scan.py`, `#1140`).

use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::thread;

use crate::error::{AllaganEyeError, Result};
use crate::pipeline::metadata::round_decimals;
use crate::video::frames::{iter_gray_frames, GrayFrame, HwaccelSpec};

/// `(timestamp, kind_or_none, score)` matching `indicators::group_detections`.
pub type Detection = (f64, Option<String>, f64);

/// Minimum video duration (seconds) per chunk; shorter videos run in a single chunk.
pub const MIN_CHUNK_SECONDS: f64 = 20.0;

/// Maximum automatic scan worker count (SSoT matching `allaganeye/video/indicator_scan.py`).
pub const MAX_SCAN_WORKERS: usize = 8;

/// Resolve automatic worker count for commands without `--workers`.
pub fn resolve_scan_workers() -> usize {
    thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(1, MAX_SCAN_WORKERS)
}

/// One worker's assigned time range (seconds).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScanChunk {
    pub start: f64,
    pub duration: f64,
}

/// Partition `[0, total)` into interval-aligned chunks without gaps or overlaps.
pub fn plan_chunks(
    total: f64,
    interval: f64,
    workers: usize,
    min_chunk_seconds: f64,
) -> Result<Vec<ScanChunk>> {
    if !total.is_finite() || total <= 0.0 {
        return Ok(Vec::new());
    }
    if !interval.is_finite() || interval <= 0.0 {
        return Err(AllaganEyeError::config_validation(format!(
            "interval must be positive, got {interval}"
        )));
    }
    let worker_cap = workers.max(1);
    let samples = ((total / interval - 1e-9).ceil() as usize).max(1);
    let by_length = if min_chunk_seconds > 0.0 {
        ((total / min_chunk_seconds).floor() as usize).max(1)
    } else {
        samples
    };
    let chunk_count = worker_cap.min(by_length).min(samples).max(1);
    let chunk_samples = samples.div_ceil(chunk_count).max(1);

    let mut chunks = Vec::with_capacity(chunk_count);
    let mut start_sample = 0usize;
    while start_sample < samples {
        let take = chunk_samples.min(samples - start_sample);
        let start = round_decimals((start_sample as f64) * interval, 6);
        let ends_at_range = start_sample + take >= samples;
        let end = if ends_at_range {
            total
        } else {
            round_decimals(((start_sample + take) as f64) * interval, 6)
        };
        chunks.push(ScanChunk {
            start,
            duration: (end - start).max(0.0),
        });
        start_sample += take;
    }
    Ok(chunks)
}

/// Merge per-chunk detection sequences in chronological order, deduplicating timestamps at 6 decimals.
///
/// When the same rounded timestamp appears more than once (e.g. chunk boundary), the first entry is kept.
pub fn merge_detections<I, J>(parts: I) -> Vec<Detection>
where
    I: IntoIterator<Item = J>,
    J: IntoIterator<Item = Detection>,
{
    let mut merged: Vec<Detection> = Vec::new();
    let mut seen: HashSet<u64> = HashSet::new();
    for part in parts {
        for (timestamp, kind, score) in part {
            let mut key = round_decimals(timestamp, 6);
            if key == 0.0 {
                key = 0.0; // normalize -0.0
            }
            if seen.insert(key.to_bits()) {
                merged.push((key, kind, score));
            }
        }
    }
    merged.sort_by(|a, b| a.0.total_cmp(&b.0));
    merged
}

/// Scan `[0, total)` in parallel chunks using an injectable frame-stream factory.
///
/// - Stops sibling workers immediately if any chunk returns an error (`codex P2`).
/// - Honors external `stop` flag for prompt cancellation.
/// - Emits monotonically non-decreasing scanned video seconds via `on_progress`.
#[allow(clippy::too_many_arguments)]
pub fn scan_detections_with_factory<FF, Iter, D, P>(
    interval: f64,
    total: f64,
    workers: usize,
    frames_factory: FF,
    detect: D,
    on_progress: Option<P>,
    progress_step: f64,
    stop: Option<&AtomicBool>,
) -> Result<Vec<Detection>>
where
    FF: Fn(ScanChunk) -> Result<Iter> + Sync,
    Iter: Iterator<Item = Result<(f64, GrayFrame)>>,
    D: Fn(&GrayFrame) -> Result<(Option<String>, f64)> + Sync,
    P: Fn(f64) + Sync,
{
    let chunks = plan_chunks(total, interval, workers, MIN_CHUNK_SECONDS)?;
    if chunks.is_empty() {
        return Ok(Vec::new());
    }
    let local_halt = AtomicBool::new(false);
    let is_halted = || {
        local_halt.load(Ordering::Acquire)
            || stop.is_some_and(|s| s.load(Ordering::Acquire))
    };
    let signal_halt = || {
        local_halt.store(true, Ordering::Release);
        if let Some(s) = stop {
            s.store(true, Ordering::Release);
        }
    };

    let progress_state = Mutex::new((0.0_f64, progress_step));
    let mut slot_results: Vec<Mutex<Option<Result<Vec<Detection>>>>> =
        (0..chunks.len()).map(|_| Mutex::new(None)).collect();

    thread::scope(|scope| {
        for (index, chunk) in chunks.iter().copied().enumerate() {
            let slot = &slot_results[index];
            let frames_factory = &frames_factory;
            let detect = &detect;
            let on_progress = &on_progress;
            let progress_state = &progress_state;
            let is_halted = &is_halted;
            let signal_halt = &signal_halt;

            scope.spawn(move || {
                let outcome: Result<Vec<Detection>> = (|| {
                    if is_halted() {
                        return Ok(Vec::new());
                    }
                    let mut collected = Vec::new();
                    let frames = frames_factory(chunk)?;
                    for item in frames {
                        if is_halted() {
                            break;
                        }
                        let (timestamp, frame) = item?;
                        let (kind, score) = detect(&frame)?;
                        collected.push((timestamp, kind, score));
                        if let Some(cb) = on_progress {
                            let mut guard = progress_state.lock().unwrap_or_else(|e| e.into_inner());
                            guard.0 += interval;
                            if guard.0 >= guard.1 {
                                let reported = guard.0.min(total);
                                guard.1 += progress_step;
                                drop(guard);
                                cb(reported);
                            }
                        }
                    }
                    Ok(collected)
                })();
                if outcome.is_err() {
                    signal_halt();
                }
                let mut guard = slot.lock().unwrap_or_else(|e| e.into_inner());
                *guard = Some(outcome);
            });
        }
    });

    let mut parts: Vec<Vec<Detection>> = Vec::with_capacity(chunks.len());
    for slot in &mut slot_results {
        let taken = slot
            .get_mut()
            .unwrap_or_else(|e| e.into_inner())
            .take()
            .unwrap_or_else(|| Ok(Vec::new()));
        parts.push(taken?);
    }
    Ok(merge_detections(parts))
}

/// Scan `[0, total)` in parallel chunks using live FFmpeg grayscale frame readers.
#[allow(clippy::too_many_arguments)]
pub fn scan_detections<D, P>(
    video: &Path,
    interval: f64,
    total: f64,
    frame_size: Option<(usize, usize)>,
    crop: Option<(i32, i32, i32, i32)>,
    workers: usize,
    detect: D,
    on_progress: Option<P>,
    progress_step: f64,
    stop: Option<&AtomicBool>,
    hwaccel: Option<&HwaccelSpec>,
) -> Result<Vec<Detection>>
where
    D: Fn(&GrayFrame) -> Result<(Option<String>, f64)> + Sync,
    P: Fn(f64) + Sync,
{
    let fps = if interval.is_finite() && interval > 0.0 {
        1.0 / interval
    } else {
        0.0
    };
    scan_detections_with_factory(
        interval,
        total,
        workers,
        |chunk| {
            iter_gray_frames(
                video,
                fps,
                frame_size,
                chunk.start,
                Some(chunk.duration),
                crop,
                hwaccel,
            )
        },
        detect,
        on_progress,
        progress_step,
        stop,
    )
}
