//! Video metadata extraction using `ffprobe` (port of `allaganeye/video/probe.py`).

use std::ffi::{OsStr, OsString};
use std::io::{self, Read};
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{truncate_stderr_tail, AllaganEyeError, Result};
use crate::export::paths::os_path;
use crate::ffmpeg_path::find_ffprobe;

/// Default timeout for `ffprobe` invocations.
pub const FFPROBE_TIMEOUT: Duration = Duration::from_secs(30);

/// Metadata returned by [`probe_video`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProbeResult {
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub fps_num: u64,
    pub fps_den: u64,
    pub codec: String,
    pub audio_codec: Option<String>,
}

/// Parse a frame rate string such as `"30/1"` or `"60000/1001"`. Returns `0.0` on failure.
pub fn parse_frame_rate(rate_str: &str) -> f64 {
    let Some((num_s, den_s)) = rate_str.split_once('/') else {
        return 0.0;
    };
    if den_s.contains('/') {
        return 0.0;
    }
    let (Ok(num), Ok(den)) = (num_s.trim().parse::<f64>(), den_s.trim().parse::<f64>()) else {
        return 0.0;
    };
    let fps = num / den;
    if fps.is_finite() && fps > 0.0 {
        fps
    } else {
        0.0
    }
}

/// Parse a frame rate string into positive integer `(num, den)`, or `(0, 0)` on failure (#576).
pub fn parse_frame_rate_rational(rate_str: &str) -> (u64, u64) {
    let Some((num_s, den_s)) = rate_str.split_once('/') else {
        return (0, 0);
    };
    if den_s.contains('/') {
        return (0, 0);
    }
    let (Ok(num), Ok(den)) = (num_s.trim().parse::<i64>(), den_s.trim().parse::<i64>()) else {
        return (0, 0);
    };
    if num <= 0 || den <= 0 {
        (0, 0)
    } else {
        (num as u64, den as u64)
    }
}

/// Return the relative difference ratio if `r_fps` and `avg_fps` diverge by more than 1% (#576).
pub fn vfr_diff_ratio(r_fps: f64, avg_fps: f64) -> Option<f64> {
    if r_fps <= 0.0 || avg_fps <= 0.0 || !r_fps.is_finite() || !avg_fps.is_finite() {
        return None;
    }
    let ratio = (r_fps - avg_fps).abs() / r_fps;
    (ratio > 0.01).then_some(ratio)
}

fn parse_positive_duration(raw: Option<&Value>) -> Result<f64> {
    let val = raw.unwrap_or(&Value::Null);
    let parsed = match val {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        Value::Null => Some(0.0),
        _ => None,
    };
    let Some(dur) = parsed else {
        return Err(AllaganEyeError::video_processing(format!(
            "Cannot parse video duration from ffprobe output: {val}"
        )));
    };
    if !dur.is_finite() || dur <= 0.0 {
        return Err(AllaganEyeError::video_processing(
            "Cannot determine video duration from ffprobe output",
        ));
    }
    Ok(dur)
}

fn parse_positive_dim(raw: Option<&Value>) -> Result<u32> {
    let parsed: Option<i64> = match raw.unwrap_or(&Value::Null) {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        Value::Null => Some(0),
        _ => None,
    };
    match parsed {
        Some(v) if v > 0 && u32::try_from(v).is_ok() => Ok(v as u32),
        _ => Err(AllaganEyeError::video_processing(
            "Cannot determine video resolution from ffprobe output",
        )),
    }
}

/// Parse `ffprobe` JSON stdout into `(ProbeResult, optional_vfr_diff_ratio)`.
pub fn parse_ffprobe_json(stdout: &str) -> Result<(ProbeResult, Option<f64>)> {
    let data: Value = serde_json::from_str(stdout)
        .map_err(|_| AllaganEyeError::video_processing("ffprobe returned invalid JSON"))?;
    let mut video_stream: Option<&Value> = None;
    let mut audio_stream: Option<&Value> = None;
    if let Some(streams) = data.get("streams").and_then(Value::as_array) {
        for s in streams {
            match s.get("codec_type").and_then(Value::as_str) {
                Some("video") if video_stream.is_none() => video_stream = Some(s),
                Some("audio") if audio_stream.is_none() => audio_stream = Some(s),
                _ => {}
            }
        }
    }
    let Some(vs) = video_stream else {
        return Err(AllaganEyeError::input_file("No video stream found in file"));
    };
    let r_rate = vs.get("r_frame_rate").and_then(Value::as_str).unwrap_or("");
    let avg_rate = vs.get("avg_frame_rate").and_then(Value::as_str).unwrap_or("");
    let mut fps = parse_frame_rate(r_rate);
    let (mut fps_num, mut fps_den) = parse_frame_rate_rational(r_rate);
    if fps <= 0.0 {
        fps = parse_frame_rate(avg_rate);
        (fps_num, fps_den) = parse_frame_rate_rational(avg_rate);
    }
    if fps <= 0.0 {
        return Err(AllaganEyeError::video_processing(
            "Cannot determine video frame rate from ffprobe output",
        ));
    }
    let vfr_ratio = vfr_diff_ratio(fps, parse_frame_rate(avg_rate));
    let duration = parse_positive_duration(data.get("format").and_then(|f| f.get("duration")))?;
    let width = parse_positive_dim(vs.get("width"))?;
    let height = parse_positive_dim(vs.get("height"))?;
    let codec = vs
        .get("codec_name")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_string();
    let audio_codec = audio_stream.map(|a| {
        a.get("codec_name")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_string()
    });
    Ok((
        ProbeResult {
            duration,
            width,
            height,
            fps,
            fps_num,
            fps_den,
            codec,
            audio_codec,
        },
        vfr_ratio,
    ))
}

/// Convenience wrapper returning only [`ProbeResult`].
pub fn parse_ffprobe_output(stdout: &str) -> Result<ProbeResult> {
    parse_ffprobe_json(stdout).map(|(r, _)| r)
}

pub(crate) enum CommandOutcome {
    Success { stdout: String },
    NonZero { code: Option<i32>, stderr: String },
    NotFound,
    TimedOut,
    Io(io::Error),
}

pub(crate) enum BinaryCommandOutcome {
    Success { stdout: Vec<u8> },
    NonZero { code: Option<i32>, stderr: String },
    NotFound,
    TimedOut,
    Io(io::Error),
}

pub(crate) fn read_all_bytes<R: Read + Send + 'static>(pipe: Option<R>) -> thread::JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut reader) = pipe {
            let _ = reader.read_to_end(&mut buf);
        }
        buf
    })
}

/// Execute a subprocess returning raw stdout bytes with concurrent pipe draining and timeout.
pub(crate) fn run_command_bytes_with_timeout(
    program: &OsStr,
    args: &[&OsStr],
    timeout: Duration,
) -> BinaryCommandOutcome {
    let mut cmd = Command::new(program);
    cmd.args(args).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return BinaryCommandOutcome::NotFound,
        Err(e) => return BinaryCommandOutcome::Io(e),
    };
    let out_handle = read_all_bytes(child.stdout.take());
    let err_handle = read_all_bytes(child.stderr.take());
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Ok(st),
            Ok(None) if start.elapsed() >= timeout => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = out_handle.join();
                let _ = err_handle.join();
                return BinaryCommandOutcome::TimedOut;
            }
            Ok(None) => thread::sleep(Duration::from_millis(10)),
            Err(e) => break Err(e),
        }
    };
    let stdout = out_handle.join().unwrap_or_default();
    let stderr = String::from_utf8_lossy(&err_handle.join().unwrap_or_default()).into_owned();
    match status {
        Ok(st) if st.success() => BinaryCommandOutcome::Success { stdout },
        Ok(st) => BinaryCommandOutcome::NonZero {
            code: st.code(),
            stderr,
        },
        Err(e) => BinaryCommandOutcome::Io(e),
    }
}

/// Execute a subprocess with concurrent pipe draining, timeout enforcement, and lossy UTF-8 decoding.
pub(crate) fn run_command_with_timeout(
    program: &OsStr,
    args: &[&OsStr],
    timeout: Duration,
) -> CommandOutcome {
    match run_command_bytes_with_timeout(program, args, timeout) {
        BinaryCommandOutcome::Success { stdout } => CommandOutcome::Success {
            stdout: String::from_utf8_lossy(&stdout).into_owned(),
        },
        BinaryCommandOutcome::NonZero { code, stderr } => CommandOutcome::NonZero { code, stderr },
        BinaryCommandOutcome::NotFound => CommandOutcome::NotFound,
        BinaryCommandOutcome::TimedOut => CommandOutcome::TimedOut,
        BinaryCommandOutcome::Io(e) => CommandOutcome::Io(e),
    }
}

/// Run an explicit `ffprobe` binary against `video_path` with a custom timeout.
pub fn probe_video_with_bin_and_timeout(
    video_path: &Path,
    ffprobe_bin: &Path,
    timeout: Duration,
) -> Result<ProbeResult> {
    let os_video = os_path(video_path);
    let args: [&OsStr; 7] = [
        OsStr::new("-v"),
        OsStr::new("quiet"),
        OsStr::new("-print_format"),
        OsStr::new("json"),
        OsStr::new("-show_format"),
        OsStr::new("-show_streams"),
        os_video.as_os_str(),
    ];
    let mut cmd_display = vec![ffprobe_bin.to_string_lossy().into_owned()];
    cmd_display.extend(args.iter().map(|a| a.to_string_lossy().into_owned()));
    match run_command_with_timeout(ffprobe_bin.as_os_str(), &args, timeout) {
        CommandOutcome::Success { stdout } => parse_ffprobe_output(&stdout),
        CommandOutcome::NotFound => Err(AllaganEyeError::video_processing(
            "ffprobe not found. Please install ffmpeg and ensure it is in PATH.",
        )),
        CommandOutcome::TimedOut => Err(AllaganEyeError::video_processing(format!(
            "ffprobe timed out after {}s for {}",
            timeout.as_secs(),
            video_path.display()
        ))),
        CommandOutcome::NonZero { code, stderr } => Err(AllaganEyeError::video_processing("ffprobe failed")
            .with_context("command", cmd_display.join(" "))
            .with_context("return_code", code.map_or_else(|| "unknown".into(), |c| c.to_string()))
            .with_context("stderr_tail", truncate_stderr_tail(&stderr))),
        CommandOutcome::Io(e) => Err(AllaganEyeError::video_processing(format!(
            "ffprobe execution failed: {e}"
        ))),
    }
}

/// Run an explicit `ffprobe` binary with the default 30-second timeout.
pub fn probe_video_with_bin(video_path: &Path, ffprobe_bin: &Path) -> Result<ProbeResult> {
    probe_video_with_bin_and_timeout(video_path, ffprobe_bin, FFPROBE_TIMEOUT)
}

/// Extract video metadata using auto-discovered `ffprobe`.
pub fn probe_video(video_path: &Path) -> Result<ProbeResult> {
    let ffprobe_bin: OsString = find_ffprobe()?.into_os_string();
    probe_video_with_bin(video_path, Path::new(&ffprobe_bin))
}
