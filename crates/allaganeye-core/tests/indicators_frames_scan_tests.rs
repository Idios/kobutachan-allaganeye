//! Unit and property tests for `video::frames` and `video::indicator_scan`
//! (port of `tests/test_indicators_frames.py` 18 + `tests/test_indicator_scan.py` 16).

use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use allaganeye_core::error::{AllaganEyeError, ErrorKind};
use allaganeye_core::video::frames::{
    build_frame_command_with_ffmpeg, iter_gray_frames_with_ffmpeg, resolve_hwaccel_with_vendors,
    resolve_stream_dimensions, FrameDecoderProcess, GrayFrame, GrayFrameStream, HwaccelSpec,
};
use allaganeye_core::video::indicator_scan::{
    merge_detections, plan_chunks, resolve_scan_workers, scan_detections_with_factory, Detection,
    ScanChunk, MAX_SCAN_WORKERS, MIN_CHUNK_SECONDS,
};
use proptest::prelude::*;

const INTERVAL: f64 = 0.1;
const WINDOWS: &[(f64, f64)] = &[(1.0, 1.4), (14.8, 15.2), (29.9, 30.3)];
const MARK_HIT: u8 = 15;
const MARK_IDLE: u8 = 0;

fn round6(v: f64) -> f64 {
    format!("{v:.6}").parse::<f64>().unwrap()
}

fn synthetic_frame(ts: f64) -> GrayFrame {
    let mark = if WINDOWS.iter().any(|&(lo, hi)| lo <= ts && ts <= hi) {
        MARK_HIT
    } else {
        MARK_IDLE
    };
    GrayFrame {
        width: 2,
        height: 2,
        data: vec![mark; 4],
    }
}

fn synthetic_detect(frame: &GrayFrame) -> allaganeye_core::error::Result<(Option<String>, f64)> {
    if frame.data[0] == MARK_HIT {
        Ok((Some("assist".to_string()), 0.8))
    } else {
        Ok((None, 0.0))
    }
}

fn sequential_reference(total: f64, interval: f64) -> Vec<Detection> {
    let count = (total / interval).ceil() as usize;
    (0..count)
        .map(|i| {
            let ts = round6((i as f64) * interval);
            let (kind, score) = synthetic_detect(&synthetic_frame(ts)).unwrap();
            (ts, kind, score)
        })
        .collect()
}

fn fake_chunk_frames(
    total: f64,
    interval: f64,
    chunk: ScanChunk,
    stop_after: Option<usize>,
    stop: Option<&AtomicBool>,
) -> Vec<allaganeye_core::error::Result<(f64, GrayFrame)>> {
    let end = (chunk.start + chunk.duration).min(total);
    let mut out = Vec::new();
    let mut index = 0usize;
    loop {
        if stop.is_some_and(|s| s.load(Ordering::Acquire)) {
            break;
        }
        let ts = round6(chunk.start + (index as f64) * interval);
        if ts >= end - 1e-9 {
            break;
        }
        out.push(Ok((ts, synthetic_frame(ts))));
        index += 1;
        if let Some(limit) = stop_after {
            if index >= limit {
                if let Some(s) = stop {
                    s.store(true, Ordering::Release);
                }
                break;
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// video::frames command & hwaccel tests (18 Python equivalents)
// ---------------------------------------------------------------------------

#[test]
fn frame_command_argument_ordering_and_filters() {
    let video = Path::new("in.mp4");

    // -ss before -i
    let cmd = build_frame_command_with_ffmpeg("ffmpeg", video, 10.0, 493.2, None, None, None)
        .unwrap();
    let ss_idx = cmd.iter().position(|s| s == "-ss").unwrap();
    let i_idx = cmd.iter().position(|s| s == "-i").unwrap();
    assert!(ss_idx < i_idx);
    assert_eq!(cmd[ss_idx + 1], "493.200");
    assert!(!cmd.contains(&"-t".to_string()));
    assert_eq!(cmd.last().unwrap(), "-");
    assert_eq!(cmd[cmd.iter().position(|s| s == "-f").unwrap() + 1], "rawvideo");
    assert_eq!(cmd[cmd.iter().position(|s| s == "-pix_fmt").unwrap() + 1], "gray");
    assert_eq!(cmd[cmd.iter().position(|s| s == "-vf").unwrap() + 1], "fps=10.0");

    // -t after -i
    let cmd_t =
        build_frame_command_with_ffmpeg("ffmpeg", video, 10.0, 10.0, Some(5.0), None, None)
            .unwrap();
    let i_idx = cmd_t.iter().position(|s| s == "-i").unwrap();
    let t_idx = cmd_t.iter().position(|s| s == "-t").unwrap();
    assert!(t_idx > i_idx);
    assert_eq!(cmd_t[t_idx + 1], "5.000");

    // format=gray before crop
    let cmd_crop = build_frame_command_with_ffmpeg(
        "ffmpeg",
        video,
        10.0,
        0.0,
        None,
        Some((640, 620, 340, 140)),
        None,
    )
    .unwrap();
    assert_eq!(
        cmd_crop[cmd_crop.iter().position(|s| s == "-vf").unwrap() + 1],
        "format=gray,crop=340:140:640:620,fps=10.0"
    );

    // hwaccel before -ss/-i + hwdownload prefix for AMD
    let nv = HwaccelSpec {
        vendor: "nvidia".into(),
        args: vec![
            "-hwaccel".into(),
            "cuda".into(),
            "-c:v".into(),
            "h264_cuvid".into(),
        ],
        filter_prefix: String::new(),
    };
    let cmd_nv =
        build_frame_command_with_ffmpeg("ffmpeg", video, 10.0, 5.0, None, None, Some(&nv))
            .unwrap();
    assert!(
        cmd_nv.iter().position(|s| s == "cuda").unwrap()
            < cmd_nv.iter().position(|s| s == "-ss").unwrap()
    );
    assert!(
        cmd_nv.iter().position(|s| s == "-c:v").unwrap()
            < cmd_nv.iter().position(|s| s == "-i").unwrap()
    );
    assert_eq!(
        cmd_nv[cmd_nv.iter().position(|s| s == "-vf").unwrap() + 1],
        "fps=10.0"
    );

    let amd = HwaccelSpec {
        vendor: "amd".into(),
        args: vec![
            "-hwaccel".into(),
            "d3d11va".into(),
            "-hwaccel_output_format".into(),
            "d3d11".into(),
        ],
        filter_prefix: "hwdownload,format=nv12,".into(),
    };
    let cmd_amd = build_frame_command_with_ffmpeg(
        "ffmpeg",
        video,
        10.0,
        0.0,
        None,
        Some((10, 20, 30, 40)),
        Some(&amd),
    )
    .unwrap();
    assert_eq!(
        cmd_amd[cmd_amd.iter().position(|s| s == "-vf").unwrap() + 1],
        "hwdownload,format=nv12,format=gray,crop=30:40:10:20,fps=10.0"
    );
}

#[test]
fn frame_command_and_dimensions_reject_invalid_inputs() {
    let video = Path::new("in.mp4");
    for (fps, start, dur, crop) in [
        (0.0, 0.0, None, None),
        (-1.0, 0.0, None, None),
        (f64::NAN, 0.0, None, None),
        (1.0, -0.5, None, None),
        (1.0, f64::INFINITY, None, None),
        (1.0, 0.0, Some(0.0), None),
        (1.0, 0.0, Some(-2.0), None),
        (1.0, 0.0, Some(f64::NAN), None),
        (2.0, 0.0, None, Some((0, 0, 0, 10))),
        (2.0, 0.0, None, Some((-1, 0, 10, 10))),
        (2.0, 0.0, None, Some((0, -1, 10, 10))),
        (2.0, 0.0, None, Some((0, 0, 10, 0))),
    ] {
        let err =
            build_frame_command_with_ffmpeg("ffmpeg", video, fps, start, dur, crop, None)
                .unwrap_err();
        assert_eq!(err.exit_code(), ErrorKind::ConfigValidation.exit_code());
    }

    // Stream dimension validation
    assert_eq!(resolve_stream_dimensions(Some((4, 2)), None).unwrap(), (4, 2));
    assert_eq!(
        resolve_stream_dimensions(None, Some((1, 2, 10, 20))).unwrap(),
        (10, 20)
    );
    assert_eq!(
        resolve_stream_dimensions(Some((10, 20)), Some((1, 2, 10, 20))).unwrap(),
        (10, 20)
    );
    assert!(resolve_stream_dimensions(None, None).is_err());
    assert!(resolve_stream_dimensions(Some((0, 10)), None).is_err());
    assert!(resolve_stream_dimensions(Some((10, 0)), None).is_err());
    assert!(resolve_stream_dimensions(Some((9, 20)), Some((0, 0, 10, 20))).is_err());
    assert!(resolve_stream_dimensions(None, Some((-1, 0, 10, 20))).is_err());
}

#[test]
fn resolve_hwaccel_vendor_selection_and_fallback() {
    let nv = resolve_hwaccel_with_vendors(Some("h264"), &["nvidia"]).unwrap();
    assert_eq!(nv.vendor, "nvidia");
    assert!(nv.args.contains(&"h264_cuvid".to_string()));
    assert!(nv.filter_prefix.is_empty());

    let amd = resolve_hwaccel_with_vendors(Some("h264"), &["amd"]).unwrap();
    assert_eq!(amd.vendor, "amd");
    assert!(amd.args.contains(&"d3d11".to_string()));
    assert_eq!(amd.filter_prefix, "hwdownload,format=nv12,");

    let intel = resolve_hwaccel_with_vendors(Some("h264"), &["intel"]).unwrap();
    assert_eq!(intel.vendor, "intel");
    assert!(intel.args.contains(&"qsv".to_string()));
    assert_eq!(intel.filter_prefix, "hwdownload,format=nv12,");

    assert!(resolve_hwaccel_with_vendors::<&str>(Some("h264"), &[]).is_none());
    assert!(resolve_hwaccel_with_vendors(Some("theora"), &["nvidia"]).is_none());
    assert!(resolve_hwaccel_with_vendors(None, &["nvidia"]).is_none());
    assert!(resolve_hwaccel_with_vendors(Some(""), &["nvidia"]).is_none());
}

// ---------------------------------------------------------------------------
// video::frames decoder anomaly & process lifecycle tests
// ---------------------------------------------------------------------------

struct FakeProcess {
    chunks: VecDeque<Vec<u8>>,
    returncode: i32,
    stderr: String,
    always_running: bool,
    killed: Arc<AtomicBool>,
}

impl FakeProcess {
    fn new(chunks: Vec<Vec<u8>>, returncode: i32) -> (Self, Arc<AtomicBool>) {
        let killed = Arc::new(AtomicBool::new(false));
        (
            Self {
                chunks: chunks.into(),
                returncode,
                stderr: "decoder error".into(),
                always_running: false,
                killed: Arc::clone(&killed),
            },
            killed,
        )
    }
}

impl FrameDecoderProcess for FakeProcess {
    fn read_stdout(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let Some(front) = self.chunks.front_mut() else {
            return Ok(0);
        };
        let n = buf.len().min(front.len());
        buf[..n].copy_from_slice(&front[..n]);
        if n == front.len() {
            self.chunks.pop_front();
        } else {
            front.drain(..n);
        }
        Ok(n)
    }

    fn try_exit_code(&mut self) -> Option<i32> {
        if self.always_running || !self.chunks.is_empty() {
            None
        } else {
            Some(self.returncode)
        }
    }

    fn kill_process(&mut self) {
        self.killed.store(true, Ordering::Release);
    }

    fn finish(&mut self) -> (i32, String) {
        (self.returncode, self.stderr.clone())
    }
}

#[test]
fn gray_frame_stream_handles_clean_eof_truncation_failure_and_early_drop() {
    // Clean EOF -> timestamps 0.0, 0.1
    let (proc, killed) = FakeProcess::new(vec![vec![1u8; 8], vec![2u8; 8]], 0);
    let stream = GrayFrameStream::from_process(proc, "in.mp4", 4, 2, 0.0, 10.0);
    let frames: Vec<_> = stream.collect::<allaganeye_core::error::Result<Vec<_>>>().unwrap();
    assert_eq!(frames.len(), 2);
    assert!((frames[0].0 - 0.0).abs() < 1e-9);
    assert!((frames[1].0 - 0.1).abs() < 1e-9);
    assert_eq!(frames[0].1.data, vec![1u8; 8]);
    assert!(!killed.load(Ordering::Acquire));

    // Clean EOF when poll() still returns None -> MUST NOT kill
    let (mut proc, killed) = FakeProcess::new(vec![vec![0u8; 8]], 0);
    proc.always_running = true;
    let stream = GrayFrameStream::from_process(proc, "in.mp4", 4, 2, 0.0, 10.0);
    let frames: Vec<_> = stream.collect::<allaganeye_core::error::Result<Vec<_>>>().unwrap();
    assert_eq!(frames.len(), 1);
    assert!(!killed.load(Ordering::Acquire));

    // Partial output + non-zero exit -> VideoProcessingError
    let (proc, _) = FakeProcess::new(vec![vec![0u8; 8], vec![0u8; 8]], 1);
    let stream = GrayFrameStream::from_process(proc, "in.mp4", 4, 2, 0.0, 10.0);
    let err = stream.collect::<allaganeye_core::error::Result<Vec<_>>>().unwrap_err();
    assert_eq!(err.exit_code(), ErrorKind::VideoProcessing.exit_code());
    assert!(err.to_string().contains("ffmpeg"));

    // Truncated final frame -> VideoProcessingError ("truncated")
    let (proc, _) = FakeProcess::new(vec![vec![0u8; 8], vec![0u8; 3]], 0);
    let stream = GrayFrameStream::from_process(proc, "in.mp4", 4, 2, 0.0, 10.0);
    let err = stream.collect::<allaganeye_core::error::Result<Vec<_>>>().unwrap_err();
    assert_eq!(err.exit_code(), ErrorKind::VideoProcessing.exit_code());
    assert!(err.to_string().contains("truncated"));

    // Early drop before EOF -> MUST kill running decoder
    let (mut proc, killed) = FakeProcess::new(vec![vec![0u8; 8], vec![0u8; 8]], 0);
    proc.always_running = true;
    {
        let mut stream = GrayFrameStream::from_process(proc, "in.mp4", 4, 2, 0.0, 10.0);
        let first = stream.next().unwrap().unwrap();
        assert_eq!(first.1.data.len(), 8);
    }
    assert!(killed.load(Ordering::Acquire));

    // Launch failure (missing executable) -> VideoProcessingError
    let err = iter_gray_frames_with_ffmpeg(
        "/nonexistent/allaganeye-fake-ffmpeg-bin",
        Path::new("in.mp4"),
        10.0,
        Some((4, 2)),
        0.0,
        None,
        None,
        None,
    )
    .err()
    .expect("missing ffmpeg binary must fail");
    assert_eq!(err.exit_code(), ErrorKind::VideoProcessing.exit_code());
    assert!(err.to_string().contains("ffmpeg"));
}

// ---------------------------------------------------------------------------
// video::indicator_scan tests (16 Python equivalents)
// ---------------------------------------------------------------------------

#[test]
fn indicator_scan_chunk_planning_and_merging() {
    let w = resolve_scan_workers();
    assert!((1..=MAX_SCAN_WORKERS).contains(&w));

    // No gaps or overlaps + grid alignment
    let chunks = plan_chunks(100.0, INTERVAL, 4, MIN_CHUNK_SECONDS).unwrap();
    assert_eq!(chunks[0].start, 0.0);
    let last = chunks.last().unwrap();
    assert!((last.start + last.duration - 100.0).abs() < 1e-6);
    for pair in chunks.windows(2) {
        assert!(((pair[0].start + pair[0].duration) - pair[1].start).abs() < 1e-6);
    }
    for c in &chunks {
        let q = c.start / INTERVAL;
        assert!((q - q.round()).abs() < 1e-6);
    }

    assert_eq!(
        plan_chunks(3.0, INTERVAL, 8, MIN_CHUNK_SECONDS).unwrap().len(),
        1
    );
    assert!(
        plan_chunks(10_000.0, INTERVAL, 3, MIN_CHUNK_SECONDS)
            .unwrap()
            .len()
            <= 3
    );
    assert!(plan_chunks(0.0, INTERVAL, 4, MIN_CHUNK_SECONDS)
        .unwrap()
        .is_empty());
    assert!(plan_chunks(100.0, 0.0, 4, MIN_CHUNK_SECONDS).is_err());

    let non_mult = plan_chunks(100.03, INTERVAL, 4, MIN_CHUNK_SECONDS).unwrap();
    for c in &non_mult[..non_mult.len() - 1] {
        let q = c.start / INTERVAL;
        assert!((q - q.round()).abs() < 1e-6);
    }
    let last_nm = non_mult.last().unwrap();
    assert!((last_nm.start + last_nm.duration - 100.03).abs() < 1e-6);

    // merge_detections sorting + deduplication (keeps first)
    let merged = merge_detections(vec![
        vec![(0.2, None, 0.0)],
        vec![(0.0, Some("ko".into()), 0.9), (0.1, None, 0.0)],
    ]);
    let ts: Vec<f64> = merged.iter().map(|d| d.0).collect();
    assert_eq!(ts, vec![0.0, 0.1, 0.2]);

    let dedup = merge_detections(vec![
        vec![(0.1, Some("ko".into()), 0.9)],
        vec![(0.1, Some("assist".into()), 0.5), (0.2, None, 0.0)],
    ]);
    assert_eq!(dedup.len(), 2);
    assert_eq!(dedup[0].1.as_deref(), Some("ko"));
}

#[test]
fn parallel_scan_matches_sequential_splits_chunks_and_reports_progress() {
    let total = 60.0;
    let parallel = scan_detections_with_factory(
        INTERVAL,
        total,
        4,
        |chunk| Ok(fake_chunk_frames(total, INTERVAL, chunk, None, None).into_iter()),
        synthetic_detect,
        None::<fn(f64)>,
        30.0,
        None,
    )
    .unwrap();
    assert_eq!(parallel, sequential_reference(total, INTERVAL));

    // Splits work across 4 chunks vs 1 worker = 1 chunk
    let seen4 = Mutex::new(Vec::new());
    scan_detections_with_factory(
        INTERVAL,
        120.0,
        4,
        |chunk| {
            seen4.lock().unwrap().push(chunk);
            Ok(fake_chunk_frames(120.0, INTERVAL, chunk, None, None).into_iter())
        },
        synthetic_detect,
        None::<fn(f64)>,
        30.0,
        None,
    )
    .unwrap();
    assert_eq!(seen4.lock().unwrap().len(), 4);

    let seen1 = Mutex::new(Vec::new());
    scan_detections_with_factory(
        INTERVAL,
        120.0,
        1,
        |chunk| {
            seen1.lock().unwrap().push(chunk);
            Ok(fake_chunk_frames(120.0, INTERVAL, chunk, None, None).into_iter())
        },
        synthetic_detect,
        None::<fn(f64)>,
        30.0,
        None,
    )
    .unwrap();
    assert_eq!(seen1.lock().unwrap().len(), 1);

    // Monotonic progress reporting
    let progress = Mutex::new(Vec::new());
    scan_detections_with_factory(
        INTERVAL,
        120.0,
        4,
        |chunk| Ok(fake_chunk_frames(120.0, INTERVAL, chunk, None, None).into_iter()),
        synthetic_detect,
        Some(|v: f64| progress.lock().unwrap().push(v)),
        10.0,
        None,
    )
    .unwrap();
    let p = progress.lock().unwrap();
    assert!(p.len() >= 10);
    assert!(*p.last().unwrap() <= 120.0);
    for pair in p.windows(2) {
        assert!(pair[0] <= pair[1]);
    }
}

#[test]
fn parallel_scan_honors_stop_flag_and_halts_siblings_on_error() {
    // Stop flag halts after 5 frames even while frame iterator still has frames remaining
    let stop = AtomicBool::new(false);
    let seen_count = AtomicUsize::new(0);
    let stopped = scan_detections_with_factory(
        INTERVAL,
        120.0,
        1,
        |chunk| Ok(fake_chunk_frames(120.0, INTERVAL, chunk, None, None).into_iter()),
        |frame| {
            let res = synthetic_detect(frame);
            if seen_count.fetch_add(1, Ordering::AcqRel) + 1 >= 5 {
                stop.store(true, Ordering::Release);
            }
            res
        },
        None::<fn(f64)>,
        30.0,
        Some(&stop),
    )
    .unwrap();
    assert_eq!(stopped.len(), 5);

    // Propagates detector errors
    let err = scan_detections_with_factory(
        INTERVAL,
        120.0,
        2,
        |chunk| Ok(fake_chunk_frames(120.0, INTERVAL, chunk, None, None).into_iter()),
        |_| Err(AllaganEyeError::config_validation("bad band")),
        None::<fn(f64)>,
        30.0,
        None,
    )
    .unwrap_err();
    assert_eq!(err.exit_code(), ErrorKind::ConfigValidation.exit_code());

    // Failing second chunk immediately stops first chunk's sibling worker
    let produced = AtomicUsize::new(0);
    struct SlowChunkIter<'a> {
        start: f64,
        end: f64,
        mark: u8,
        index: usize,
        produced: &'a AtomicUsize,
    }
    impl Iterator for SlowChunkIter<'_> {
        type Item = allaganeye_core::error::Result<(f64, GrayFrame)>;
        fn next(&mut self) -> Option<Self::Item> {
            let ts = round6(self.start + (self.index as f64) * INTERVAL);
            if ts >= self.end - 1e-9 {
                return None;
            }
            self.index += 1;
            self.produced.fetch_add(1, Ordering::Relaxed);
            thread::sleep(Duration::from_millis(1));
            Some(Ok((
                ts,
                GrayFrame {
                    width: 2,
                    height: 2,
                    data: vec![self.mark; 4],
                },
            )))
        }
    }

    let sibling_err = scan_detections_with_factory(
        INTERVAL,
        200.0,
        2,
        |chunk| {
            let mark = if chunk.start >= 100.0 {
                MARK_HIT
            } else {
                MARK_IDLE
            };
            Ok(SlowChunkIter {
                start: chunk.start,
                end: (chunk.start + chunk.duration).min(200.0),
                mark,
                index: 0,
                produced: &produced,
            })
        },
        |frame| {
            if frame.data[0] == MARK_HIT {
                Err(AllaganEyeError::video_processing("second chunk failed"))
            } else {
                Ok((None, 0.0))
            }
        },
        None::<fn(f64)>,
        30.0,
        None,
    )
    .unwrap_err();
    assert_eq!(sibling_err.exit_code(), ErrorKind::VideoProcessing.exit_code());
    assert!(
        produced.load(Ordering::Relaxed) < 600,
        "sibling kept scanning: {} frames",
        produced.load(Ordering::Relaxed)
    );
}

#[test]
fn frames_and_scan_mutation_hardening() {
    let video = Path::new("in.mp4");

    // 1. Exact zero origin crop (0, 0, 10, 20) must be ACCEPTED in both command builder and dimension resolver.
    let cmd0 = build_frame_command_with_ffmpeg(
        "ffmpeg",
        video,
        10.0,
        0.0,
        None,
        Some((0, 0, 10, 20)),
        None,
    )
    .unwrap();
    assert!(cmd0.iter().any(|s| s == "format=gray,crop=10:20:0:0,fps=10.0"));
    assert_eq!(
        resolve_stream_dimensions(None, Some((0, 0, 10, 20))).unwrap(),
        (10, 20)
    );
    // Individual negative/zero crop dimensions in resolve_stream_dimensions
    assert!(resolve_stream_dimensions(None, Some((0, -1, 10, 20))).is_err());
    assert!(resolve_stream_dimensions(None, Some((0, 0, 0, 20))).is_err());
    assert!(resolve_stream_dimensions(None, Some((0, 0, 10, 0))).is_err());

    // 2. GrayFrameStream retries Interrupted (EINTR) and turns fatal IO errors into VideoProcessingError.
    struct EintrProcess {
        step: usize,
        fail_fatal: bool,
        killed: bool,
    }
    impl FrameDecoderProcess for EintrProcess {
        fn read_stdout(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.step += 1;
            match self.step {
                1 => Err(std::io::Error::new(std::io::ErrorKind::Interrupted, "eintr")),
                2 if !self.fail_fatal => {
                    let n = buf.len().min(8);
                    buf[..n].fill(7);
                    Ok(n)
                }
                2 => Err(std::io::Error::new(std::io::ErrorKind::BrokenPipe, "pipe")),
                _ => Ok(0),
            }
        }
        fn try_exit_code(&mut self) -> Option<i32> {
            None
        }
        fn kill_process(&mut self) {
            self.killed = true;
        }
        fn finish(&mut self) -> (i32, String) {
            (0, String::new())
        }
    }
    let ok_frames: Vec<_> = GrayFrameStream::from_process(
        EintrProcess {
            step: 0,
            fail_fatal: false,
            killed: false,
        },
        "in.mp4",
        4,
        2,
        0.0,
        10.0,
    )
    .collect::<allaganeye_core::error::Result<Vec<_>>>()
    .unwrap();
    assert_eq!(ok_frames.len(), 1);
    assert_eq!(ok_frames[0].1.data, vec![7u8; 8]);

    let io_err = GrayFrameStream::from_process(
        EintrProcess {
            step: 0,
            fail_fatal: true,
            killed: false,
        },
        "in.mp4",
        4,
        2,
        0.0,
        10.0,
    )
    .collect::<allaganeye_core::error::Result<Vec<_>>>()
    .unwrap_err();
    assert_eq!(io_err.exit_code(), ErrorKind::VideoProcessing.exit_code());
    assert!(io_err.to_string().contains("stdout read failed"));

    // 3. Real ChildFrameProcess lifecycle on Unix (clean frames, stderr on exit 1, early drop kill)
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();

        let ok_script = dir.path().join("fake_ok.sh");
        std::fs::write(
            &ok_script,
            "#!/bin/sh\nprintf 'AAAAAAAABBBBBBBB'\nexit 0\n",
        )
        .unwrap();
        std::fs::set_permissions(&ok_script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let frames: Vec<_> = iter_gray_frames_with_ffmpeg(
            ok_script.to_str().unwrap(),
            video,
            10.0,
            Some((4, 2)),
            0.0,
            None,
            None,
            None,
        )
        .unwrap()
        .collect::<allaganeye_core::error::Result<Vec<_>>>()
        .unwrap();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].1.data, b"AAAAAAAA");
        assert_eq!(frames[1].1.data, b"BBBBBBBB");

        let fail_script = dir.path().join("fake_fail.sh");
        std::fs::write(
            &fail_script,
            "#!/bin/sh\nprintf 'AAAAAAAA'\necho 'custom decoder boom' >&2\nexit 1\n",
        )
        .unwrap();
        std::fs::set_permissions(&fail_script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let err = iter_gray_frames_with_ffmpeg(
            fail_script.to_str().unwrap(),
            video,
            10.0,
            Some((4, 2)),
            0.0,
            None,
            None,
            None,
        )
        .unwrap()
        .collect::<allaganeye_core::error::Result<Vec<_>>>()
        .unwrap_err();
        assert!(err.to_string().contains("custom decoder boom"));
        assert!(err.to_string().contains("exit 1"));

        let slow_script = dir.path().join("fake_slow.sh");
        std::fs::write(
            &slow_script,
            "#!/bin/sh\nprintf 'AAAAAAAA'\nexec sleep 30\n",
        )
        .unwrap();
        std::fs::set_permissions(&slow_script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let start = std::time::Instant::now();
        {
            let mut stream = iter_gray_frames_with_ffmpeg(
                slow_script.to_str().unwrap(),
                video,
                10.0,
                Some((4, 2)),
                0.0,
                None,
                None,
                None,
            )
            .unwrap();
            let first = stream.next().unwrap().unwrap();
            assert_eq!(first.1.data, b"AAAAAAAA");
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "early drop did not kill slow decoder promptly"
        );
    }
}

proptest! {
    #[test]
    fn plan_chunks_always_tiles_positive_duration_without_gaps(
        total in 0.1f64..10_000.0f64,
        interval in 0.05f64..2.0f64,
        workers in 1usize..=16usize
    ) {
        let chunks = plan_chunks(total, interval, workers, MIN_CHUNK_SECONDS).unwrap();
        prop_assert!(!chunks.is_empty());
        prop_assert!(chunks.len() <= workers);
        prop_assert_eq!(chunks[0].start, 0.0);
        let last = chunks.last().unwrap();
        prop_assert!((last.start + last.duration - total).abs() < 1e-4);
        for pair in chunks.windows(2) {
            prop_assert!(((pair[0].start + pair[0].duration) - pair[1].start).abs() < 1e-5);
        }
    }
}
