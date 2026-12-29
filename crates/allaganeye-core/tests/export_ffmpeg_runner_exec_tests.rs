//! Runtime, stderr ring pump, real-subprocess, and 3-tier fallback orchestration tests
//! for `export::ffmpeg_runner` (`PR 3-4b2`, completing port of `tests/test_export_ffmpeg_runner.py`).

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, BufRead, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use allaganeye_core::export::encoder::H264Encoder;
use allaganeye_core::export::ffmpeg_runner::{
    pump_attempt_io, run_export_attempt, run_export_attempt_with,
    run_export_attempt_with_partial, run_single_attempt, AttemptOutcome, ExportAttemptRequest,
    STDERR_MAX_TAIL, STDERR_QUEUE_MAX,
};
use allaganeye_core::export::schema::ExportError;
use tempfile::TempDir;

// --- Bounded stderr ring pump & cancel responsiveness (P2-40) ---

struct BlockingReader {
    gate: Arc<(Mutex<bool>, Condvar)>,
}

impl Read for BlockingReader {
    fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
        let (lock, cvar) = &*self.gate;
        let guard = lock.lock().unwrap();
        let _ = cvar
            .wait_timeout_while(guard, Duration::from_secs(4), |released| !*released)
            .unwrap();
        Ok(0)
    }
}

impl BufRead for BlockingReader {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        let _ = self.read(&mut [])?;
        Ok(&[])
    }
    fn consume(&mut self, _amt: usize) {}
}

#[test]
fn pump_responds_to_cancel_promptly_when_stderr_silent() {
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let reader = BlockingReader {
        gate: Arc::clone(&gate),
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_bg = Arc::clone(&cancel);
    let timer = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(250));
        cancel_bg.store(true, Ordering::Release);
    });

    let killed = AtomicBool::new(false);
    let started = Instant::now();
    let mut progress = |_: f64, _: &str| {};
    let outcome = pump_attempt_io(
        reader,
        100.0,
        &mut progress,
        &cancel,
        || killed.store(true, Ordering::Release),
        || -9,
    );
    let elapsed = started.elapsed();

    {
        let (lock, cvar) = &*gate;
        *lock.lock().unwrap() = true;
        cvar.notify_all();
    }
    timer.join().unwrap();

    assert!(killed.load(Ordering::Acquire));
    assert_eq!(outcome.returncode, -9);
    assert!(
        elapsed < Duration::from_secs(2),
        "cancel should be bounded, took {elapsed:?}"
    );
}

struct ContinuousReader {
    keep_emitting: Arc<AtomicBool>,
    dropped: Arc<AtomicBool>,
}

impl Drop for ContinuousReader {
    fn drop(&mut self) {
        self.dropped.store(true, Ordering::Release);
    }
}

impl Read for ContinuousReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if !self.keep_emitting.load(Ordering::Acquire) {
            return Ok(0);
        }
        let line = b"noise\n";
        let n = line.len().min(buf.len());
        buf[..n].copy_from_slice(&line[..n]);
        Ok(n)
    }
}

impl BufRead for ContinuousReader {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        if self.keep_emitting.load(Ordering::Acquire) {
            Ok(b"noise\n")
        } else {
            Ok(&[])
        }
    }
    fn consume(&mut self, _amt: usize) {}
}

#[test]
fn pump_stops_continuous_reader_thread_after_cancel() {
    let keep = Arc::new(AtomicBool::new(true));
    let dropped = Arc::new(AtomicBool::new(false));
    let reader = ContinuousReader {
        keep_emitting: Arc::clone(&keep),
        dropped: Arc::clone(&dropped),
    };

    let cancel = AtomicBool::new(true);
    let mut progress = |_: f64, _: &str| {};
    let _ = pump_attempt_io(reader, 10.0, &mut progress, &cancel, || {}, || -9);

    let deadline = Instant::now() + Duration::from_secs(2);
    while !dropped.load(Ordering::Acquire) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    let stopped = dropped.load(Ordering::Acquire);
    keep.store(false, Ordering::Release);
    assert!(stopped, "reader thread leaked after attempt (P2-40 regression)");
}

#[test]
fn pump_retains_recent_tail_under_stderr_flood_and_trims_utf8_safely() {
    let mut payload = Vec::new();
    for i in 0..(STDERR_QUEUE_MAX + 200) {
        payload.extend_from_slice(format!("noise line {i:06}\n").as_bytes());
    }
    payload.extend_from_slice(b"out_time_ms=2500000\n");
    payload.extend_from_slice("日本語エラー: ".as_bytes());
    payload.extend_from_slice(b"FATAL_SENTINEL: No NVENC capable devices found\n");
    payload.extend_from_slice(b"progress=end\n");

    let cancel = AtomicBool::new(false);
    let mut seen_progress: Vec<(f64, String)> = Vec::new();
    let mut progress_cb = |p: f64, s: &str| seen_progress.push((p, s.to_string()));

    let outcome = pump_attempt_io(
        io::Cursor::new(payload),
        10.0,
        &mut progress_cb,
        &cancel,
        || {},
        || 1,
    );

    assert_eq!(outcome.returncode, 1);
    assert_eq!(outcome.stderr_tail.chars().count(), STDERR_MAX_TAIL);
    assert!(outcome
        .stderr_tail
        .contains("日本語エラー: FATAL_SENTINEL: No NVENC capable devices found"));
    assert!(seen_progress
        .iter()
        .any(|(p, s)| (*p - 25.0).abs() < 1e-6 && s == "encoding"));
    assert!(seen_progress
        .iter()
        .any(|(p, s)| (*p - 100.0).abs() < 1e-6 && s == "done"));

    // Short stderr below STDERR_MAX_TAIL is preserved verbatim
    let mut progress_noop = |_: f64, _: &str| {};
    let short = pump_attempt_io(
        io::Cursor::new(b"short error\n".to_vec()),
        10.0,
        &mut progress_noop,
        &cancel,
        || {},
        || 0,
    );
    assert_eq!(short.stderr_tail, "short error\n");
}

// --- run_single_attempt: argv errors & real subprocess ---

#[test]
fn run_single_attempt_handles_empty_argv_and_missing_binary() {
    let cancel = AtomicBool::new(false);
    let mut progress = |_: f64, _: &str| {};
    let err = run_single_attempt(&[], 10.0, &mut progress, &cancel).unwrap_err();
    assert_eq!(err.kind, "ffmpeg.spawn_failed");

    let missing = vec![OsString::from("allaganeye-nonexistent-ffmpeg-binary-xyz")];
    let err2 = run_single_attempt(&missing, 10.0, &mut progress, &cancel).unwrap_err();
    assert_eq!(err2.kind, "ffmpeg.spawn_failed");
}

#[cfg(unix)]
#[test]
fn run_single_attempt_real_subprocess_progress_exit_and_cancel() {
    let cancel = AtomicBool::new(false);
    let mut seen: Vec<(f64, String)> = Vec::new();
    let mut progress = |p: f64, s: &str| seen.push((p, s.to_string()));
    let args: Vec<OsString> = [
        "/bin/sh",
        "-c",
        "echo out_time_ms=5000000 >&2; echo 'real stderr line' >&2; echo progress=end >&2; exit 7",
    ]
    .into_iter()
    .map(OsString::from)
    .collect();
    let outcome = run_single_attempt(&args, 10.0, &mut progress, &cancel).unwrap();
    assert_eq!(outcome.returncode, 7);
    assert!(outcome.stderr_tail.contains("real stderr line"));
    assert!(seen
        .iter()
        .any(|(p, s)| (*p - 50.0).abs() < 1e-6 && s == "encoding"));
    assert!(seen
        .iter()
        .any(|(p, s)| (*p - 100.0).abs() < 1e-6 && s == "done"));

    // Cancel kills a long-running real child process promptly
    let cancel_live = Arc::new(AtomicBool::new(false));
    let cancel_bg = Arc::clone(&cancel_live);
    let timer = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        cancel_bg.store(true, Ordering::Release);
    });
    let sleep_args: Vec<OsString> = ["/bin/sh", "-c", "sleep 15"]
        .into_iter()
        .map(OsString::from)
        .collect();
    let mut noop = |_: f64, _: &str| {};
    let started = Instant::now();
    let cancelled_out = run_single_attempt(&sleep_args, 10.0, &mut noop, &cancel_live).unwrap();
    let elapsed = started.elapsed();
    timer.join().unwrap();
    assert_ne!(cancelled_out.returncode, 0);
    assert!(
        elapsed < Duration::from_secs(3),
        "real child cancel took too long: {elapsed:?}"
    );

    // Child closes stderr before exiting: wait loop must NOT prematurely kill it
    let early_eof_args: Vec<OsString> = ["/bin/sh", "-c", "exec 2>&-; sleep 0.2; exit 0"]
        .into_iter()
        .map(OsString::from)
        .collect();
    let mut noop2 = |_: f64, _: &str| {};
    let early_out = run_single_attempt(&early_eof_args, 10.0, &mut noop2, &cancel).unwrap();
    assert_eq!(early_out.returncode, 0);
}

#[test]
fn pump_returns_promptly_on_immediate_eof_and_unclosed_line() {
    let cancel = AtomicBool::new(false);
    let mut noop = |_: f64, _: &str| {};
    let started = Instant::now();
    let out = pump_attempt_io(
        io::Cursor::new(Vec::<u8>::new()),
        10.0,
        &mut noop,
        &cancel,
        || {},
        || 0,
    );
    assert_eq!(out.returncode, 0);
    assert!(
        started.elapsed() < Duration::from_millis(80),
        "immediate EOF should not wait for 100ms cancel poll interval"
    );

    // Reader emits one progress line then blocks; consumer must receive it immediately (<80ms)
    struct OneLineThenBlock {
        sent: bool,
        gate: Arc<(Mutex<bool>, Condvar)>,
    }
    impl Read for OneLineThenBlock {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if !self.sent {
                self.sent = true;
                let msg = b"out_time_ms=5000000\n";
                let n = msg.len().min(buf.len());
                buf[..n].copy_from_slice(&msg[..n]);
                return Ok(n);
            }
            let (lock, cvar) = &*self.gate;
            let guard = lock.lock().unwrap();
            let _ = cvar
                .wait_timeout_while(guard, Duration::from_secs(2), |done| !*done)
                .unwrap();
            Ok(0)
        }
    }
    impl BufRead for OneLineThenBlock {
        fn fill_buf(&mut self) -> io::Result<&[u8]> {
            if !self.sent {
                Ok(b"out_time_ms=5000000\n")
            } else {
                let (lock, cvar) = &*self.gate;
                let guard = lock.lock().unwrap();
                let _ = cvar
                    .wait_timeout_while(guard, Duration::from_secs(2), |done| !*done)
                    .unwrap();
                Ok(&[])
            }
        }
        fn consume(&mut self, amt: usize) {
            if amt > 0 {
                self.sent = true;
            }
        }
    }

    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let gate_cb = Arc::clone(&gate);
    let cancel2 = Arc::new(AtomicBool::new(false));
    let cancel2_cb = Arc::clone(&cancel2);
    let t0 = Instant::now();
    let mut first_cb_latency = None;
    let mut cb = |pct: f64, stage: &str| {
        if first_cb_latency.is_none() && stage == "encoding" && pct > 0.0 {
            first_cb_latency = Some(t0.elapsed());
            cancel2_cb.store(true, Ordering::Release);
            let (lock, cvar) = &*gate_cb;
            *lock.lock().unwrap() = true;
            cvar.notify_all();
        }
    };
    let _ = pump_attempt_io(
        OneLineThenBlock {
            sent: false,
            gate: Arc::clone(&gate),
        },
        10.0,
        &mut cb,
        &cancel2,
        || {},
        || 0,
    );
    let lat = first_cb_latency.expect("progress callback must fire");
    assert!(
        lat < Duration::from_millis(80),
        "non-empty open queue should wake immediately, took {lat:?}"
    );
}

// --- 3-tier fallback orchestration & partial ownership safety ---

fn make_request<'a>(
    video: &'a Path,
    output: &'a Path,
    codec: &'a str,
    encoder: H264Encoder,
    video_filter: Option<&'a str>,
) -> ExportAttemptRequest<'a> {
    ExportAttemptRequest {
        video,
        start: 10.0,
        end: 20.0,
        output,
        codec,
        encoder,
        video_filter,
    }
}

#[test]
fn run_export_attempt_rejects_filter_with_copy() {
    let tmp = TempDir::new().unwrap();
    let video = tmp.path().join("in.mkv");
    let output = tmp.path().join("out.mp4");
    let req = make_request(
        &video,
        &output,
        "copy",
        H264Encoder::Libx264,
        Some("crop=2:2:0:0"),
    );
    let cancel = AtomicBool::new(false);
    let mut progress = |_: f64, _: &str| {};
    let mut runner = |_: &[OsString], _: f64, _: &mut _, _: &AtomicBool| -> Result<AttemptOutcome, ExportError> {
        panic!("runner must not execute when config is invalid");
    };
    let err = run_export_attempt_with(
        &req,
        OsStr::new("ffmpeg"),
        &mut progress,
        None,
        &cancel,
        &mut runner,
    )
    .unwrap_err();
    assert_eq!(err.kind, "config.invalid");

    // Top-level run_export_attempt validates before find_ffmpeg()
    let err_top = run_export_attempt(&req, &mut progress, None, &cancel).unwrap_err();
    assert_eq!(err_top.kind, "config.invalid");
}

#[test]
fn run_export_attempt_success_publishes_and_preserves_decoy_part_file() {
    let tmp = TempDir::new().unwrap();
    let video = tmp.path().join("in.mp4");
    let output = tmp.path().join("sub").join("out.mp4");
    fs::create_dir_all(output.parent().unwrap()).unwrap();
    let decoy = output.parent().unwrap().join("out.part.mp4");
    fs::write(&decoy, b"keep me").unwrap();

    let req = make_request(&video, &output, "h264", H264Encoder::Nvenc, None);
    let cancel = AtomicBool::new(false);
    let mut progress_calls = Vec::new();
    let mut progress = |p: f64, s: &str| progress_calls.push((p, s.to_string()));
    let mut seen_partial: Option<PathBuf> = None;
    let mut seen_duration = 0.0;

    let res = run_export_attempt_with(
        &req,
        OsStr::new("ffmpeg"),
        &mut progress,
        None,
        &cancel,
        &mut |args, dur, cb, _cancel| {
            seen_duration = dur;
            let p = PathBuf::from(args.last().unwrap());
            fs::write(&p, b"real output").unwrap();
            seen_partial = Some(p);
            cb(50.0, "encoding");
            cb(100.0, "done");
            Ok(AttemptOutcome {
                returncode: 0,
                stderr_tail: String::new(),
            })
        },
    )
    .unwrap();
    let partial = seen_partial.unwrap();
    assert!((seen_duration - 10.0).abs() < 1e-9);
    assert_eq!(res.encoder_used, "h264_nvenc");
    assert_eq!(res.fallback_from, None);
    assert_eq!(res.output_path, output);
    assert_eq!(fs::read(&output).unwrap(), b"real output");
    assert!(!partial.exists());
    assert_ne!(partial, decoy);
    assert_eq!(fs::read(&decoy).unwrap(), b"keep me");
    assert!(progress_calls.iter().any(|(_, s)| s == "encoding"));
}

#[test]
fn three_tier_fallback_ladder_for_filtered_and_unfiltered_encoders() {
    // (1) Filtered NVENC: tier1 decode fail -> tier2 software decode + NVENC succeeds (NO fallback_cb!)
    {
        let tmp = TempDir::new().unwrap();
        let video = tmp.path().join("in.mkv");
        let output = tmp.path().join("out.mp4");
        let req = make_request(
            &video,
            &output,
            "h264",
            H264Encoder::Nvenc,
            Some("crop=100:100:0:0"),
        );
        let cancel = AtomicBool::new(false);
        let mut progress = |_: f64, _: &str| {};
        let mut fallbacks = Vec::new();
        let mut fb_cb = |f: &str, t: &str, m: &str| {
            fallbacks.push((f.to_string(), t.to_string(), m.to_string()));
        };
        let mut captured: Vec<Vec<String>> = Vec::new();
        let mut step = 0;
        let mut runner = |args: &[OsString], _: f64, _: &mut _, _: &AtomicBool| {
            captured.push(
                args.iter()
                    .map(|s| s.to_string_lossy().into_owned())
                    .collect(),
            );
            step += 1;
            if step == 1 {
                Ok(AttemptOutcome {
                    returncode: 1,
                    stderr_tail: "cuvidCreateDecoder failed".to_string(),
                })
            } else {
                fs::write(Path::new(args.last().unwrap()), b"tier2-ok").unwrap();
                Ok(AttemptOutcome {
                    returncode: 0,
                    stderr_tail: String::new(),
                })
            }
        };

        let res = run_export_attempt_with(
            &req,
            OsStr::new("ffmpeg"),
            &mut progress,
            Some(&mut fb_cb),
            &cancel,
            &mut runner,
        )
        .unwrap();
        assert_eq!(captured.len(), 2);
        assert!(captured[0].contains(&"-hwaccel".to_string()));
        assert!(!captured[1].contains(&"-hwaccel".to_string()));
        assert!(captured[1].contains(&"h264_nvenc".to_string()));
        assert_eq!(captured[0].last(), captured[1].last());
        assert_eq!(res.encoder_used, "h264_nvenc");
        assert_eq!(res.fallback_from, None);
        assert!(fallbacks.is_empty());
    }

    // (2) Filtered NVENC: tier1 encode-init fail -> skips tier2 -> tier3 libx264 (2 attempts)
    {
        let tmp = TempDir::new().unwrap();
        let video = tmp.path().join("in.mkv");
        let output = tmp.path().join("out.mp4");
        let req = make_request(
            &video,
            &output,
            "h264",
            H264Encoder::Nvenc,
            Some("crop=100:100:0:0"),
        );
        let cancel = AtomicBool::new(false);
        let mut progress = |_: f64, _: &str| {};
        let mut fallbacks = Vec::new();
        let mut fb_cb = |f: &str, t: &str, m: &str| {
            fallbacks.push((f.to_string(), t.to_string(), m.to_string()));
        };
        let mut captured: Vec<Vec<String>> = Vec::new();
        let mut step = 0;
        let mut runner = |args: &[OsString], _: f64, _: &mut _, _: &AtomicBool| {
            captured.push(
                args.iter()
                    .map(|s| s.to_string_lossy().into_owned())
                    .collect(),
            );
            step += 1;
            if step == 1 {
                Ok(AttemptOutcome {
                    returncode: 1,
                    stderr_tail: "No NVENC capable devices found".to_string(),
                })
            } else {
                fs::write(Path::new(args.last().unwrap()), b"tier3-ok").unwrap();
                Ok(AttemptOutcome {
                    returncode: 0,
                    stderr_tail: String::new(),
                })
            }
        };

        let res = run_export_attempt_with(
            &req,
            OsStr::new("ffmpeg"),
            &mut progress,
            Some(&mut fb_cb),
            &cancel,
            &mut runner,
        )
        .unwrap();
        assert_eq!(captured.len(), 2);
        assert!(captured[1].contains(&"libx264".to_string()));
        assert!(!captured[1].contains(&"-hwaccel".to_string()));
        assert_eq!(res.encoder_used, "libx264");
        assert_eq!(res.fallback_from.as_deref(), Some("h264_nvenc"));
        assert_eq!(fallbacks.len(), 1);
        assert_eq!(fallbacks[0].0, "h264_nvenc");
        assert_eq!(fallbacks[0].1, "libx264");
        assert!(fallbacks[0].2.contains("NVENC init failed"));
    }

    // (3) Filtered NVENC: tier1 decode fail -> tier2 encode fail -> tier3 libx264 (3 attempts)
    {
        let tmp = TempDir::new().unwrap();
        let video = tmp.path().join("in.mkv");
        let output = tmp.path().join("out.mp4");
        let req = make_request(
            &video,
            &output,
            "h264",
            H264Encoder::Nvenc,
            Some("crop=100:100:0:0"),
        );
        let cancel = AtomicBool::new(false);
        let mut progress = |_: f64, _: &str| {};
        let mut captured: Vec<Vec<String>> = Vec::new();
        let mut step = 0;
        let mut runner = |args: &[OsString], _: f64, _: &mut _, _: &AtomicBool| {
            captured.push(
                args.iter()
                    .map(|s| s.to_string_lossy().into_owned())
                    .collect(),
            );
            step += 1;
            match step {
                1 => Ok(AttemptOutcome {
                    returncode: 1,
                    stderr_tail: "hwaccel transfer data failed".to_string(),
                }),
                2 => Ok(AttemptOutcome {
                    returncode: 1,
                    stderr_tail: "No NVENC capable devices found".to_string(),
                }),
                _ => {
                    fs::write(Path::new(args.last().unwrap()), b"tier3-ok").unwrap();
                    Ok(AttemptOutcome {
                        returncode: 0,
                        stderr_tail: String::new(),
                    })
                }
            }
        };

        let res = run_export_attempt_with(
            &req,
            OsStr::new("ffmpeg"),
            &mut progress,
            None,
            &cancel,
            &mut runner,
        )
        .unwrap();
        assert_eq!(captured.len(), 3);
        assert!(captured[0].contains(&"-hwaccel".to_string()));
        assert!(!captured[1].contains(&"-hwaccel".to_string()));
        assert!(captured[1].contains(&"h264_nvenc".to_string()));
        assert!(captured[2].contains(&"libx264".to_string()));
        assert_eq!(res.encoder_used, "libx264");
        assert_eq!(res.fallback_from.as_deref(), Some("h264_nvenc"));
    }

    // (4) Unfiltered NVENC decode fail goes straight to libx264 (no tier2)
    {
        let tmp = TempDir::new().unwrap();
        let video = tmp.path().join("in.mp4");
        let output = tmp.path().join("out.mp4");
        let req = make_request(&video, &output, "h264", H264Encoder::Nvenc, None);
        let cancel = AtomicBool::new(false);
        let mut progress = |_: f64, _: &str| {};
        let mut captured: Vec<Vec<String>> = Vec::new();
        let mut step = 0;
        let mut runner = |args: &[OsString], _: f64, _: &mut _, _: &AtomicBool| {
            captured.push(
                args.iter()
                    .map(|s| s.to_string_lossy().into_owned())
                    .collect(),
            );
            step += 1;
            if step == 1 {
                Ok(AttemptOutcome {
                    returncode: 1,
                    stderr_tail: "cuvidCreateDecoder failed".to_string(),
                })
            } else {
                fs::write(Path::new(args.last().unwrap()), b"ok").unwrap();
                Ok(AttemptOutcome {
                    returncode: 0,
                    stderr_tail: String::new(),
                })
            }
        };

        let res = run_export_attempt_with(
            &req,
            OsStr::new("ffmpeg"),
            &mut progress,
            None,
            &cancel,
            &mut runner,
        )
        .unwrap();
        assert_eq!(captured.len(), 2);
        assert!(captured[0].contains(&"-hwaccel".to_string()));
        assert!(!captured[1].contains(&"-hwaccel".to_string()));
        assert!(captured[1].contains(&"libx264".to_string()));
        assert_eq!(res.encoder_used, "libx264");
        assert_eq!(res.fallback_from.as_deref(), Some("h264_nvenc"));
    }

    // (5) QSV init fail falls back to libx264 with fallback_from="h264_qsv"
    {
        let tmp = TempDir::new().unwrap();
        let video = tmp.path().join("in.mp4");
        let output = tmp.path().join("out.mp4");
        let req = make_request(&video, &output, "h264", H264Encoder::Qsv, None);
        let cancel = AtomicBool::new(false);
        let mut progress = |_: f64, _: &str| {};
        let mut step = 0;
        let mut runner = |args: &[OsString], _: f64, _: &mut _, _: &AtomicBool| {
            step += 1;
            if step == 1 {
                Ok(AttemptOutcome {
                    returncode: 1,
                    stderr_tail: "Error creating a MFX session".to_string(),
                })
            } else {
                fs::write(Path::new(args.last().unwrap()), b"qsv-fb").unwrap();
                Ok(AttemptOutcome {
                    returncode: 0,
                    stderr_tail: String::new(),
                })
            }
        };
        let res = run_export_attempt_with(
            &req,
            OsStr::new("ffmpeg"),
            &mut progress,
            None,
            &cancel,
            &mut runner,
        )
        .unwrap();
        assert_eq!(res.encoder_used, "libx264");
        assert_eq!(res.fallback_from.as_deref(), Some("h264_qsv"));
    }
}

#[test]
fn failure_cancel_and_runner_error_cleanup_partial_while_preserving_preexisting_output() {
    // Both attempts fail -> partial deleted, final never created
    {
        let tmp = TempDir::new().unwrap();
        let video = tmp.path().join("in.mp4");
        let output = tmp.path().join("out.mp4");
        let req = make_request(&video, &output, "h264", H264Encoder::Nvenc, None);
        let cancel = AtomicBool::new(false);
        let mut progress = |_: f64, _: &str| {};
        let mut step = 0;
        let mut runner = |args: &[OsString], _: f64, _: &mut _, _: &AtomicBool| {
            fs::write(Path::new(args.last().unwrap()), b"partial").unwrap();
            step += 1;
            if step == 1 {
                Ok(AttemptOutcome {
                    returncode: 1,
                    stderr_tail: "No NVENC capable devices found".to_string(),
                })
            } else {
                Ok(AttemptOutcome {
                    returncode: 2,
                    stderr_tail: "Error opening codec".to_string(),
                })
            }
        };
        let err = run_export_attempt_with(
            &req,
            OsStr::new("ffmpeg"),
            &mut progress,
            None,
            &cancel,
            &mut runner,
        )
        .unwrap_err();
        assert_eq!(err.kind, "ffmpeg.exit_failed");
        assert!(err.message.contains("libx264 retry exited with 2"));
        assert!(!output.exists());
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 0);
    }

    // Pre-existing final output preserved on failure (ownership-safe)
    {
        let tmp = TempDir::new().unwrap();
        let video = tmp.path().join("in.mp4");
        let output = tmp.path().join("out.mp4");
        fs::write(&output, b"good prior output").unwrap();
        let req = make_request(&video, &output, "h264", H264Encoder::Libx264, None);
        let cancel = AtomicBool::new(false);
        let mut progress = |_: f64, _: &str| {};
        let mut runner = |_: &[OsString], _: f64, _: &mut _, _: &AtomicBool| {
            Ok(AttemptOutcome {
                returncode: 1,
                stderr_tail: "Error opening codec".to_string(),
            })
        };
        let err = run_export_attempt_with(
            &req,
            OsStr::new("ffmpeg"),
            &mut progress,
            None,
            &cancel,
            &mut runner,
        )
        .unwrap_err();
        assert_eq!(err.kind, "ffmpeg.exit_failed");
        assert_eq!(fs::read(&output).unwrap(), b"good prior output");
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1);
    }

    // Pre-existing final output preserved on cancel; partial deleted
    {
        let tmp = TempDir::new().unwrap();
        let video = tmp.path().join("in.mp4");
        let output = tmp.path().join("out.mp4");
        fs::write(&output, b"good prior output").unwrap();
        let req = make_request(&video, &output, "h264", H264Encoder::Libx264, None);
        let cancel = AtomicBool::new(true);
        let mut progress = |_: f64, _: &str| {};
        let mut runner = |_: &[OsString], _: f64, _: &mut _, _: &AtomicBool| {
            Ok(AttemptOutcome {
                returncode: -9,
                stderr_tail: String::new(),
            })
        };
        let err = run_export_attempt_with(
            &req,
            OsStr::new("ffmpeg"),
            &mut progress,
            None,
            &cancel,
            &mut runner,
        )
        .unwrap_err();
        assert_eq!(err.kind, "cancelled");
        assert_eq!(fs::read(&output).unwrap(), b"good prior output");
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1);
    }

    // Runner error (e.g. spawn failure) unlinks partial
    {
        let tmp = TempDir::new().unwrap();
        let video = tmp.path().join("in.mp4");
        let output = tmp.path().join("out.mp4");
        let req = make_request(&video, &output, "h264", H264Encoder::Libx264, None);
        let cancel = AtomicBool::new(false);
        let mut progress = |_: f64, _: &str| {};
        let mut runner = |_: &[OsString], _: f64, _: &mut _, _: &AtomicBool| {
            Err(ExportError::new(
                "ffmpeg.spawn_failed",
                "boom",
                None::<&str>,
            ))
        };
        let err = run_export_attempt_with(
            &req,
            OsStr::new("ffmpeg"),
            &mut progress,
            None,
            &cancel,
            &mut runner,
        )
        .unwrap_err();
        assert_eq!(err.kind, "ffmpeg.spawn_failed");
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 0);
    }

    // codec=copy success reports encoder_used="copy" and non-zero copy exit never falls back
    {
        let tmp = TempDir::new().unwrap();
        let video = tmp.path().join("in.mp4");
        let output = tmp.path().join("out.mp4");
        fs::write(&output, b"old").unwrap();
        let req = make_request(&video, &output, "copy", H264Encoder::Nvenc, None);
        let cancel = AtomicBool::new(false);
        let mut progress = |_: f64, _: &str| {};
        let mut runner = |args: &[OsString], _: f64, _: &mut _, _: &AtomicBool| {
            fs::write(Path::new(args.last().unwrap()), b"new").unwrap();
            Ok(AttemptOutcome {
                returncode: 0,
                stderr_tail: String::new(),
            })
        };
        let res = run_export_attempt_with(
            &req,
            OsStr::new("ffmpeg"),
            &mut progress,
            None,
            &cancel,
            &mut runner,
        )
        .unwrap();
        assert_eq!(res.encoder_used, "copy");
        assert_eq!(fs::read(&output).unwrap(), b"new");

        // Failure with codec="copy" must NOT retry with libx264 even if stderr mentions NVENC
        let mut calls = 0;
        let mut fail_runner = |_: &[OsString], _: f64, _: &mut _, _: &AtomicBool| {
            calls += 1;
            Ok(AttemptOutcome {
                returncode: 1,
                stderr_tail: "No NVENC capable devices found".to_string(),
            })
        };
        let err = run_export_attempt_with(
            &req,
            OsStr::new("ffmpeg"),
            &mut progress,
            None,
            &cancel,
            &mut fail_runner,
        )
        .unwrap_err();
        assert_eq!(err.kind, "ffmpeg.exit_failed");
        assert!(
            err.message.starts_with("ffmpeg (copy) exited with 1:"),
            "unexpected copy failure message: {}",
            err.message
        );
        assert!(
            !err.message.contains("h264_nvenc"),
            "copy failure must not mention h264_nvenc: {}",
            err.message
        );
        assert_eq!(calls, 1);
    }
}

#[test]
fn run_export_attempt_notifies_partial_cb_before_runner_executes() {
    use std::cell::RefCell;
    let tmp = TempDir::new().unwrap();
    let video = tmp.path().join("in.mp4");
    let output = tmp.path().join("out.mp4");
    let req = make_request(&video, &output, "copy", H264Encoder::Libx264, None);
    let cancel = AtomicBool::new(false);
    let mut progress = |_: f64, _: &str| {};
    let notified: RefCell<Option<PathBuf>> = RefCell::new(None);
    let mut saw_notification_before_run = false;
    let mut partial_cb = |p: &Path| {
        assert!(p.exists(), "partial file must already be reserved on disk");
        *notified.borrow_mut() = Some(p.to_path_buf());
    };
    let mut runner = |args: &[OsString], _: f64, _: &mut _, _: &AtomicBool| {
        let cur = notified.borrow();
        saw_notification_before_run = cur.is_some();
        let target = Path::new(args.last().unwrap());
        assert_eq!(Some(target), cur.as_deref());
        fs::write(target, b"done").unwrap();
        Ok(AttemptOutcome {
            returncode: 0,
            stderr_tail: String::new(),
        })
    };
    let res = run_export_attempt_with_partial(
        &req,
        OsStr::new("ffmpeg"),
        &mut progress,
        None,
        Some(&mut partial_cb),
        &cancel,
        &mut runner,
    )
    .unwrap();
    assert!(saw_notification_before_run);
    assert!(res.output_path.exists());
    assert!(!notified.into_inner().unwrap().exists());
}
