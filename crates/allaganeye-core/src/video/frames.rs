//! Sequential grayscale frame reader for L4 signal extraction
//! (port of `allaganeye/video/frames.py`).
//!
//! Preserves exact FFmpeg argument order (`-hwaccel` / `-c:v` before `-ss` / `-i`,
//! `-t` after `-i`, `format=gray,crop=...` before `fps=...`) and strict EOF /
//! truncated-frame / early-drop kill semantics.

use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread::{self, JoinHandle};

use crate::error::{truncate_stderr_tail, AllaganEyeError, Result};
use crate::ffmpeg_path::find_ffmpeg;
use crate::system_info::probe_gpu_vendors;
use crate::video::gpu_detector::{
    gpu_decoder_for, hwaccel_output_format, vendor_hwaccel, VENDOR_PREFERENCE,
};

const STDERR_TAIL_BYTES: usize = 64 * 1024;

/// Hardware decode FFmpeg arguments (`#1151`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HwaccelSpec {
    pub vendor: String,
    pub args: Vec<String>,
    pub filter_prefix: String,
}

/// Format float identically to Python `str(float)` for FFmpeg `fps=` filters (`10.0` -> `"10.0"`).
fn format_py_float(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{value:.1}")
    } else {
        format!("{value}")
    }
}

/// Resolve FFmpeg hardware decode spec from a codec name and explicit available vendor list.
///
/// Unknown codecs or missing GPUs return `None` (CPU fallback).
pub fn resolve_hwaccel_with_vendors<S: AsRef<str>>(
    codec: Option<&str>,
    vendors: &[S],
) -> Option<HwaccelSpec> {
    let codec = codec.filter(|c| !c.is_empty())?;
    let vendor = VENDOR_PREFERENCE.iter().copied().find(|candidate| {
        vendor_hwaccel(candidate).is_some() && vendors.iter().any(|v| v.as_ref() == *candidate)
    })?;
    let decoder = gpu_decoder_for(vendor, codec)?;
    let hwaccel = vendor_hwaccel(vendor)?;
    let mut args = vec!["-hwaccel".to_string(), hwaccel.to_string()];
    if let Some(output_format) = hwaccel_output_format(hwaccel) {
        args.push("-hwaccel_output_format".to_string());
        args.push(output_format.to_string());
    }
    args.push("-c:v".to_string());
    args.push(decoder.to_string());
    let filter_prefix = if matches!(hwaccel, "d3d11va" | "qsv") {
        "hwdownload,format=nv12,".to_string()
    } else {
        String::new()
    };
    Some(HwaccelSpec {
        vendor: vendor.to_string(),
        args,
        filter_prefix,
    })
}

/// Resolve FFmpeg hardware decode spec by probing available GPU vendors on this host.
pub fn resolve_hwaccel(codec: Option<&str>) -> Option<HwaccelSpec> {
    let codec = codec.filter(|c| !c.is_empty())?;
    let vendors = probe_gpu_vendors();
    resolve_hwaccel_with_vendors(Some(codec), &vendors)
}

/// Build the FFmpeg argv for raw grayscale frame streaming using an explicit executable path.
///
/// Argument order is part of the contract:
/// - `hwaccel.args` precede `-ss` and `-i`.
/// - `-ss` precedes `-i` (accurate input seek).
/// - `-t` follows `-i` (output duration; placing `-t` before `-i` shifts timestamps by a GOP).
/// - `format=gray` precedes `crop=...` so odd coordinates are not chroma-rounded.
pub fn build_frame_command_with_ffmpeg(
    ffmpeg: &str,
    video: &Path,
    fps: f64,
    start: f64,
    duration: Option<f64>,
    crop: Option<(i32, i32, i32, i32)>,
    hwaccel: Option<&HwaccelSpec>,
) -> Result<Vec<String>> {
    if !fps.is_finite() || fps <= 0.0 {
        return Err(AllaganEyeError::config_validation(format!(
            "fps must be positive, got {fps}"
        )));
    }
    if !start.is_finite() || start < 0.0 {
        return Err(AllaganEyeError::config_validation(format!(
            "start must be >= 0, got {start}"
        )));
    }
    if let Some(d) = duration {
        if !d.is_finite() || d <= 0.0 {
            return Err(AllaganEyeError::config_validation(format!(
                "duration must be positive, got {d}"
            )));
        }
    }

    let mut filters: Vec<String> = Vec::new();
    if let Some(hw) = hwaccel {
        if !hw.filter_prefix.is_empty() {
            filters.push(hw.filter_prefix.trim_end_matches(',').to_string());
        }
    }
    if let Some((x, y, width, height)) = crop {
        if x < 0 || y < 0 || width <= 0 || height <= 0 {
            return Err(AllaganEyeError::config_validation(format!(
                "crop must be (x >= 0, y >= 0, w > 0, h > 0), got ({x}, {y}, {width}, {height})"
            )));
        }
        filters.push("format=gray".to_string());
        filters.push(format!("crop={width}:{height}:{x}:{y}"));
    }
    filters.push(format!("fps={}", format_py_float(fps)));

    let mut command = vec![ffmpeg.to_string(), "-v".to_string(), "error".to_string()];
    if let Some(hw) = hwaccel {
        command.extend(hw.args.iter().cloned());
    }
    command.extend([
        "-ss".to_string(),
        format!("{start:.3}"),
        "-i".to_string(),
        video.to_string_lossy().into_owned(),
    ]);
    if let Some(d) = duration {
        command.push("-t".to_string());
        command.push(format!("{d:.3}"));
    }
    command.extend([
        "-vf".to_string(),
        filters.join(","),
        "-f".to_string(),
        "rawvideo".to_string(),
        "-pix_fmt".to_string(),
        "gray".to_string(),
        "-".to_string(),
    ]);
    Ok(command)
}

/// Build the FFmpeg argv for raw grayscale frame streaming using auto-detected `ffmpeg`.
pub fn build_frame_command(
    video: &Path,
    fps: f64,
    start: f64,
    duration: Option<f64>,
    crop: Option<(i32, i32, i32, i32)>,
    hwaccel: Option<&HwaccelSpec>,
) -> Result<Vec<String>> {
    let ffmpeg = find_ffmpeg()?.to_string_lossy().into_owned();
    build_frame_command_with_ffmpeg(&ffmpeg, video, fps, start, duration, crop, hwaccel)
}

/// Raw 8-bit grayscale frame (`data.len() == width * height`, row-major).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrayFrame {
    pub width: usize,
    pub height: usize,
    pub data: Vec<u8>,
}

/// Validate and resolve output frame `(width, height)` from optional `frame_size` and `crop`.
pub fn resolve_stream_dimensions(
    frame_size: Option<(usize, usize)>,
    crop: Option<(i32, i32, i32, i32)>,
) -> Result<(usize, usize)> {
    let (width, height) = if let Some((x, y, cw, ch)) = crop {
        if x < 0 || y < 0 || cw <= 0 || ch <= 0 {
            return Err(AllaganEyeError::config_validation(format!(
                "crop must be (x >= 0, y >= 0, w > 0, h > 0), got ({x}, {y}, {cw}, {ch})"
            )));
        }
        let crop_dims = (cw as usize, ch as usize);
        if let Some(fs) = frame_size {
            if fs != crop_dims {
                return Err(AllaganEyeError::config_validation(format!(
                    "frame_size {fs:?} does not match the crop size {crop_dims:?}"
                )));
            }
        }
        crop_dims
    } else {
        match frame_size {
            Some(dims) => dims,
            None => {
                return Err(AllaganEyeError::config_validation(
                    "frame_size is required when no crop is given",
                ));
            }
        }
    };
    if width == 0 || height == 0 {
        return Err(AllaganEyeError::config_validation(format!(
            "frame_size must be positive, got ({width}, {height})"
        )));
    }
    Ok((width, height))
}

/// Process handle abstraction enabling deterministic unit testing of EOF / truncation / kill rules.
pub trait FrameDecoderProcess {
    /// Read up to `buf.len()` bytes from stdout (`0` on EOF).
    fn read_stdout(&mut self, buf: &mut [u8]) -> std::io::Result<usize>;
    /// Return `Some(code)` if already exited, `None` if still running.
    fn try_exit_code(&mut self) -> Option<i32>;
    /// Kill a still-running decoder (called only on early drop before clean stdout EOF).
    fn kill_process(&mut self);
    /// Wait for decoder termination and return `(exit_code, stderr_message)`.
    fn finish(&mut self) -> (i32, String);
}

struct ChildFrameProcess {
    child: Child,
    stdout: Option<std::process::ChildStdout>,
    stderr_thread: Option<JoinHandle<String>>,
    reaped: Option<i32>,
}

impl ChildFrameProcess {
    fn spawn(command: &[String], video: &Path) -> Result<Self> {
        let Some((exe, args)) = command.split_first() else {
            return Err(AllaganEyeError::video_processing(
                "empty ffmpeg command for frame reader",
            ));
        };
        let mut child = Command::new(exe)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| {
                AllaganEyeError::video_processing(format!(
                    "cannot launch ffmpeg ({exe}) for {}: {e}",
                    video.display()
                ))
            })?;
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let stderr_thread = stderr.map(|mut pipe| {
            thread::spawn(move || {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                while let Ok(n) = pipe.read(&mut chunk) {
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    if buf.len() > STDERR_TAIL_BYTES * 2 {
                        let drop_n = buf.len() - STDERR_TAIL_BYTES;
                        buf.drain(..drop_n);
                    }
                }
                let text = String::from_utf8_lossy(&buf);
                truncate_stderr_tail(text.trim()).to_string()
            })
        });
        Ok(Self {
            child,
            stdout,
            stderr_thread,
            reaped: None,
        })
    }

    fn status_code(status: ExitStatus) -> i32 {
        status.code().unwrap_or(-1)
    }
}

impl FrameDecoderProcess for ChildFrameProcess {
    fn read_stdout(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self.stdout.as_mut() {
            Some(pipe) => pipe.read(buf),
            None => Ok(0),
        }
    }

    fn try_exit_code(&mut self) -> Option<i32> {
        if let Some(code) = self.reaped {
            return Some(code);
        }
        match self.child.try_wait() {
            Ok(Some(status)) => {
                let code = Self::status_code(status);
                self.reaped = Some(code);
                Some(code)
            }
            _ => None,
        }
    }

    fn kill_process(&mut self) {
        let _ = self.child.kill();
    }

    fn finish(&mut self) -> (i32, String) {
        self.stdout = None;
        let code = if let Some(c) = self.reaped {
            c
        } else {
            let c = self
                .child
                .wait()
                .map(Self::status_code)
                .unwrap_or(-1);
            self.reaped = Some(c);
            c
        };
        let stderr = self
            .stderr_thread
            .take()
            .and_then(|h| h.join().ok())
            .unwrap_or_default();
        (code, stderr)
    }
}

/// Streaming iterator yielding `(timestamp, GrayFrame)` from a `FrameDecoderProcess`.
///
/// On clean stdout EOF, waits without killing and verifies exit code `0`.
/// On truncated trailing bytes or non-zero exit code, yields `Err(VideoProcessingError)`.
/// On early drop (before clean EOF), kills a still-running decoder and reaps it.
pub struct GrayFrameStream<P: FrameDecoderProcess> {
    process: P,
    video_label: String,
    width: usize,
    height: usize,
    start: f64,
    fps: f64,
    index: usize,
    completed: bool,
    finished: bool,
}

impl<P: FrameDecoderProcess> GrayFrameStream<P> {
    pub fn from_process(
        process: P,
        video_label: impl Into<String>,
        width: usize,
        height: usize,
        start: f64,
        fps: f64,
    ) -> Self {
        Self {
            process,
            video_label: video_label.into(),
            width,
            height,
            start,
            fps,
            index: 0,
            completed: false,
            finished: false,
        }
    }
}

impl<P: FrameDecoderProcess> Iterator for GrayFrameStream<P> {
    type Item = Result<(f64, GrayFrame)>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.finished {
            return None;
        }
        let frame_bytes = self.width * self.height;
        let mut buf = vec![0u8; frame_bytes];
        let mut filled = 0usize;
        while filled < frame_bytes {
            match self.process.read_stdout(&mut buf[filled..]) {
                Ok(0) => break,
                Ok(n) => filled += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => {
                    self.finished = true;
                    if self.process.try_exit_code().is_none() {
                        self.process.kill_process();
                    }
                    let _ = self.process.finish();
                    return Some(Err(AllaganEyeError::video_processing(format!(
                        "ffmpeg stdout read failed for {}: {e}",
                        self.video_label
                    ))));
                }
            }
        }
        if filled == 0 {
            self.completed = true;
            self.finished = true;
            let (code, stderr) = self.process.finish();
            if code != 0 {
                return Some(Err(AllaganEyeError::video_processing(format!(
                    "ffmpeg failed while decoding {} (exit {code}, {} frames): {stderr}",
                    self.video_label, self.index
                ))));
            }
            return None;
        }
        if filled < frame_bytes {
            self.finished = true;
            if self.process.try_exit_code().is_none() {
                self.process.kill_process();
            }
            let _ = self.process.finish();
            return Some(Err(AllaganEyeError::video_processing(format!(
                "truncated frame after {} frames from {}: expected {frame_bytes} bytes, got {filled}",
                self.index, self.video_label
            ))));
        }
        let ts = self.start + (self.index as f64) / self.fps;
        self.index += 1;
        Some(Ok((
            ts,
            GrayFrame {
                width: self.width,
                height: self.height,
                data: buf,
            },
        )))
    }
}

impl<P: FrameDecoderProcess> Drop for GrayFrameStream<P> {
    fn drop(&mut self) {
        if !self.finished {
            if !self.completed && self.process.try_exit_code().is_none() {
                self.process.kill_process();
            }
            let _ = self.process.finish();
            self.finished = true;
        }
    }
}

/// Launch FFmpeg and return a streaming iterator of `(timestamp, GrayFrame)` pairs.
#[allow(clippy::too_many_arguments)]
pub fn iter_gray_frames_with_ffmpeg(
    ffmpeg: &str,
    video: &Path,
    fps: f64,
    frame_size: Option<(usize, usize)>,
    start: f64,
    duration: Option<f64>,
    crop: Option<(i32, i32, i32, i32)>,
    hwaccel: Option<&HwaccelSpec>,
) -> Result<GrayFrameStream<impl FrameDecoderProcess>> {
    let (width, height) = resolve_stream_dimensions(frame_size, crop)?;
    let command =
        build_frame_command_with_ffmpeg(ffmpeg, video, fps, start, duration, crop, hwaccel)?;
    let process = ChildFrameProcess::spawn(&command, video)?;
    Ok(GrayFrameStream::from_process(
        process,
        video.display().to_string(),
        width,
        height,
        start,
        fps,
    ))
}

/// Launch auto-detected FFmpeg and stream `(timestamp, GrayFrame)` pairs.
pub fn iter_gray_frames(
    video: &Path,
    fps: f64,
    frame_size: Option<(usize, usize)>,
    start: f64,
    duration: Option<f64>,
    crop: Option<(i32, i32, i32, i32)>,
    hwaccel: Option<&HwaccelSpec>,
) -> Result<GrayFrameStream<impl FrameDecoderProcess>> {
    let ffmpeg = find_ffmpeg()?.to_string_lossy().into_owned();
    iter_gray_frames_with_ffmpeg(
        &ffmpeg, video, fps, frame_size, start, duration, crop, hwaccel,
    )
}
