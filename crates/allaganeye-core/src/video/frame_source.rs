//! Frame-source abstraction decoupling detection from FFmpeg I/O (L5 OBS prep, spec §5.3).

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::error::{AllaganEyeError, Result};
use crate::export::paths::os_path;
use crate::ffmpeg_path::find_ffmpeg;
use crate::video::probe::{run_command_bytes_with_timeout, BinaryCommandOutcome};
use crate::video::scorebar_eval::{
    FRAME_SIZE, SAMPLE_HEIGHT, SAMPLE_WIDTH, SCOREBAR_V2_PROBE_HEIGHT, SCOREBAR_V2_PROBE_WIDTH,
};

/// Default timeout for single-frame FFmpeg probes.
pub const PROBE_FRAME_TIMEOUT: Duration = Duration::from_secs(30);

/// Abstract source of decoded raw video frames (FFmpeg file, future OBS buffer, or test stub).
pub trait FrameSource: Send + Sync {
    /// Return a `320x180` grayscale frame (`FRAME_SIZE` bytes), or `Ok(None)` on probe failure.
    fn probe_gray_320x180(&self, timestamp_s: f64) -> Result<Option<Vec<u8>>>;

    /// Return a `320xheight` RGB24 frame (`320 * height * 3` bytes), or `Ok(None)` on failure.
    fn probe_rgb_lowres(&self, timestamp_s: f64, height: usize) -> Result<Option<Vec<u8>>>;

    /// Return a `1920x1080` RGB24 frame, or `Ok(None)` on probe failure.
    fn probe_rgb_hires(&self, timestamp_s: f64) -> Result<Option<Vec<u8>>>;
}

/// Build FFmpeg argv for a single `320x180` grayscale rawvideo frame.
pub fn build_gray_probe_args(video_path: &Path, timestamp_s: f64) -> Vec<OsString> {
    vec![
        OsString::from("-threads"),
        OsString::from("1"),
        OsString::from("-ss"),
        OsString::from(format!("{timestamp_s}")),
        OsString::from("-i"),
        os_path(video_path).into_os_string(),
        OsString::from("-frames:v"),
        OsString::from("1"),
        OsString::from("-s"),
        OsString::from(format!("{SAMPLE_WIDTH}x{SAMPLE_HEIGHT}")),
        OsString::from("-f"),
        OsString::from("rawvideo"),
        OsString::from("-pix_fmt"),
        OsString::from("gray"),
        OsString::from("pipe:1"),
    ]
}

/// Build FFmpeg argv for a single aspect-preserving `320x-2` RGB24 rawvideo frame.
pub fn build_rgb_lowres_probe_args(video_path: &Path, timestamp_s: f64) -> Vec<OsString> {
    vec![
        OsString::from("-threads"),
        OsString::from("1"),
        OsString::from("-ss"),
        OsString::from(format!("{timestamp_s}")),
        OsString::from("-i"),
        os_path(video_path).into_os_string(),
        OsString::from("-frames:v"),
        OsString::from("1"),
        OsString::from("-vf"),
        OsString::from(format!("scale={SAMPLE_WIDTH}:-2,format=rgb24")),
        OsString::from("-f"),
        OsString::from("rawvideo"),
        OsString::from("pipe:1"),
    ]
}

/// Build FFmpeg argv for a single `1920x1080` RGB24 rawvideo frame.
pub fn build_rgb_hires_probe_args(video_path: &Path, timestamp_s: f64) -> Vec<OsString> {
    vec![
        OsString::from("-threads"),
        OsString::from("1"),
        OsString::from("-ss"),
        OsString::from(format!("{timestamp_s}")),
        OsString::from("-i"),
        os_path(video_path).into_os_string(),
        OsString::from("-frames:v"),
        OsString::from("1"),
        OsString::from("-vf"),
        OsString::from(format!(
            "scale={SCOREBAR_V2_PROBE_WIDTH}:{SCOREBAR_V2_PROBE_HEIGHT},format=rgb24"
        )),
        OsString::from("-f"),
        OsString::from("rawvideo"),
        OsString::from("pipe:1"),
    ]
}

/// Build FFmpeg argv for a single area-scaled `width x height` RGB24 rawvideo frame.
pub fn build_rgb_scaled_probe_args(
    video_path: &Path,
    timestamp_s: f64,
    width: usize,
    height: usize,
) -> Vec<OsString> {
    let ts = if timestamp_s.is_finite() {
        timestamp_s.max(0.0)
    } else {
        0.0
    };
    vec![
        OsString::from("-threads"),
        OsString::from("1"),
        OsString::from("-ss"),
        OsString::from(format!("{ts}")),
        OsString::from("-i"),
        os_path(video_path).into_os_string(),
        OsString::from("-frames:v"),
        OsString::from("1"),
        OsString::from("-vf"),
        OsString::from(format!("scale={width}:{height}:flags=area,format=rgb24")),
        OsString::from("-f"),
        OsString::from("rawvideo"),
        OsString::from("pipe:1"),
    ]
}

/// [`FrameSource`] backed by single-frame FFmpeg subprocess invocations.
#[derive(Debug, Clone)]
pub struct FfmpegFrameSource {
    video_path: PathBuf,
    ffmpeg_bin: Option<OsString>,
    timeout: Duration,
}

impl FfmpegFrameSource {
    /// Construct a frame source using auto-discovered `ffmpeg` and [`PROBE_FRAME_TIMEOUT`].
    pub fn new(video_path: impl Into<PathBuf>) -> Self {
        Self {
            video_path: video_path.into(),
            ffmpeg_bin: None,
            timeout: PROBE_FRAME_TIMEOUT,
        }
    }

    /// Construct a frame source targeting an explicit `ffmpeg` binary.
    pub fn with_bin(video_path: impl Into<PathBuf>, ffmpeg_bin: impl Into<OsString>) -> Self {
        Self {
            video_path: video_path.into(),
            ffmpeg_bin: Some(ffmpeg_bin.into()),
            timeout: PROBE_FRAME_TIMEOUT,
        }
    }

    /// Construct a frame source targeting an explicit `ffmpeg` binary and timeout.
    pub fn with_bin_and_timeout(
        video_path: impl Into<PathBuf>,
        ffmpeg_bin: impl Into<OsString>,
        timeout: Duration,
    ) -> Self {
        Self {
            video_path: video_path.into(),
            ffmpeg_bin: Some(ffmpeg_bin.into()),
            timeout,
        }
    }

    /// Return an area-scaled `width x height` RGB24 frame, or `Ok(None)` on failure or invalid args.
    pub fn probe_rgb_scaled(
        &self,
        timestamp_s: f64,
        width: usize,
        height: usize,
    ) -> Result<Option<Vec<u8>>> {
        if width == 0 || height == 0 || !timestamp_s.is_finite() {
            return Ok(None);
        }
        let Some(expected) = width.checked_mul(height).and_then(|px| px.checked_mul(3)) else {
            return Ok(None);
        };
        let args = build_rgb_scaled_probe_args(&self.video_path, timestamp_s, width, height);
        self.run_probe(&args, expected)
    }

    fn run_probe(&self, args: &[OsString], expected_bytes: usize) -> Result<Option<Vec<u8>>> {
        let bin = match &self.ffmpeg_bin {
            Some(b) => b.clone(),
            None => find_ffmpeg()?.into_os_string(),
        };
        let arg_refs: Vec<&OsStr> = args.iter().map(OsString::as_os_str).collect();
        match run_command_bytes_with_timeout(bin.as_os_str(), &arg_refs, self.timeout) {
            BinaryCommandOutcome::Success { mut stdout } if stdout.len() >= expected_bytes => {
                stdout.truncate(expected_bytes);
                Ok(Some(stdout))
            }
            BinaryCommandOutcome::NotFound => Err(AllaganEyeError::video_processing(
                "ffmpeg not found. Please install ffmpeg and ensure it is in PATH.",
            )),
            BinaryCommandOutcome::Success { .. }
            | BinaryCommandOutcome::NonZero { .. }
            | BinaryCommandOutcome::TimedOut
            | BinaryCommandOutcome::Io(_) => Ok(None),
        }
    }
}

impl FrameSource for FfmpegFrameSource {
    fn probe_gray_320x180(&self, timestamp_s: f64) -> Result<Option<Vec<u8>>> {
        let args = build_gray_probe_args(&self.video_path, timestamp_s);
        self.run_probe(&args, FRAME_SIZE)
    }

    fn probe_rgb_lowres(&self, timestamp_s: f64, height: usize) -> Result<Option<Vec<u8>>> {
        if height == 0 {
            return Ok(None);
        }
        let Some(expected) = SAMPLE_WIDTH
            .checked_mul(height)
            .and_then(|px| px.checked_mul(3))
        else {
            return Ok(None);
        };
        let args = build_rgb_lowres_probe_args(&self.video_path, timestamp_s);
        self.run_probe(&args, expected)
    }

    fn probe_rgb_hires(&self, timestamp_s: f64) -> Result<Option<Vec<u8>>> {
        let expected = SCOREBAR_V2_PROBE_WIDTH * SCOREBAR_V2_PROBE_HEIGHT * 3;
        let args = build_rgb_hires_probe_args(&self.video_path, timestamp_s);
        self.run_probe(&args, expected)
    }
}

type GrayHook = Box<dyn Fn(f64) -> Result<Option<Vec<u8>>> + Send + Sync>;
type RgbLowHook = Box<dyn Fn(f64, usize) -> Result<Option<Vec<u8>>> + Send + Sync>;

/// In-memory [`FrameSource`] for tests and offline simulation.
#[derive(Default)]
pub struct SyntheticFrameSource {
    gray: Option<GrayHook>,
    rgb_lowres: Option<RgbLowHook>,
    rgb_hires: Option<GrayHook>,
}

impl SyntheticFrameSource {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_gray<F>(mut self, hook: F) -> Self
    where
        F: Fn(f64) -> Result<Option<Vec<u8>>> + Send + Sync + 'static,
    {
        self.gray = Some(Box::new(hook));
        self
    }

    pub fn with_rgb_lowres<F>(mut self, hook: F) -> Self
    where
        F: Fn(f64, usize) -> Result<Option<Vec<u8>>> + Send + Sync + 'static,
    {
        self.rgb_lowres = Some(Box::new(hook));
        self
    }

    pub fn with_rgb_hires<F>(mut self, hook: F) -> Self
    where
        F: Fn(f64) -> Result<Option<Vec<u8>>> + Send + Sync + 'static,
    {
        self.rgb_hires = Some(Box::new(hook));
        self
    }
}

impl FrameSource for SyntheticFrameSource {
    fn probe_gray_320x180(&self, timestamp_s: f64) -> Result<Option<Vec<u8>>> {
        match &self.gray {
            Some(f) => f(timestamp_s),
            None => Ok(None),
        }
    }

    fn probe_rgb_lowres(&self, timestamp_s: f64, height: usize) -> Result<Option<Vec<u8>>> {
        match &self.rgb_lowres {
            Some(f) => f(timestamp_s, height),
            None => Ok(None),
        }
    }

    fn probe_rgb_hires(&self, timestamp_s: f64) -> Result<Option<Vec<u8>>> {
        match &self.rgb_hires {
            Some(f) => f(timestamp_s),
            None => Ok(None),
        }
    }
}
