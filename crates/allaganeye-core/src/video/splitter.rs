//! Video splitting via FFmpeg stream-copy mode (port of `allaganeye/video/splitter.py`).

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::error::{AllaganEyeError, Result};
use crate::export::paths::os_path;
use crate::ffmpeg_path::find_ffmpeg;
use crate::video::detector_alg::MatchBoundary;
use crate::video::probe::{run_command_with_timeout, CommandOutcome};

/// Splitting execution options (includes L5 recording-concurrent controls, spec §5.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitOptions {
    pub copy_mode_preferred: bool,
    pub lower_process_priority: bool,
    pub timeout_override: Option<Duration>,
}

impl Default for SplitOptions {
    fn default() -> Self {
        Self {
            copy_mode_preferred: true,
            lower_process_priority: false,
            timeout_override: None,
        }
    }
}

/// Compute scaled FFmpeg split timeout: `max(int(duration * 2) + 60, 120)` seconds.
pub fn split_timeout_secs(duration_s: f64) -> u64 {
    let base = (duration_s.max(0.0) * 2.0) as u64;
    base.saturating_add(60).max(120)
}

/// Build FFmpeg `-c copy` split arguments (`-ss` placed before `-i`, `-to` is duration).
pub fn build_ffmpeg_split_args(
    input_path: &Path,
    start: f64,
    end: f64,
    output: &Path,
) -> Vec<OsString> {
    let duration = end - start;
    vec![
        OsString::from("-y"),
        OsString::from("-ss"),
        OsString::from(format!("{start}")),
        OsString::from("-i"),
        os_path(input_path).into_os_string(),
        OsString::from("-to"),
        OsString::from(format!("{duration}")),
        OsString::from("-c"),
        OsString::from("copy"),
        OsString::from("-avoid_negative_ts"),
        OsString::from("make_zero"),
        os_path(output).into_os_string(),
    ]
}

const SPLIT_STDERR_TAIL_CHARS: usize = 500;

fn split_stderr_tail(stderr: &str) -> &str {
    match stderr.char_indices().rev().nth(SPLIT_STDERR_TAIL_CHARS - 1) {
        Some((idx, _)) => &stderr[idx..],
        None => stderr,
    }
}

/// Run an explicit `ffmpeg` binary to extract `[start, end]` without re-encoding.
pub fn ffmpeg_split_with_bin(
    input_path: &Path,
    start: f64,
    end: f64,
    output: &Path,
    ffmpeg_bin: &Path,
    options: &SplitOptions,
) -> Result<()> {
    let timeout = options
        .timeout_override
        .unwrap_or_else(|| Duration::from_secs(split_timeout_secs(end - start)));
    let args = build_ffmpeg_split_args(input_path, start, end, output);
    let arg_refs: Vec<&OsStr> = args.iter().map(OsString::as_os_str).collect();
    let out_name = output.file_name().and_then(OsStr::to_str).unwrap_or("");
    match run_command_with_timeout(ffmpeg_bin.as_os_str(), &arg_refs, timeout) {
        CommandOutcome::Success { .. } => Ok(()),
        CommandOutcome::NotFound => Err(AllaganEyeError::video_processing(
            "ffmpeg not found. Please install ffmpeg and ensure it is in PATH.",
        )),
        CommandOutcome::TimedOut => Err(AllaganEyeError::video_processing(format!(
            "ffmpeg split timed out after {}s for {out_name}",
            timeout.as_secs()
        ))),
        CommandOutcome::NonZero { stderr, .. } => Err(AllaganEyeError::video_processing(format!(
            "ffmpeg split failed for {out_name}: {} (previous output files may remain in the output directory)",
            split_stderr_tail(&stderr)
        ))),
        CommandOutcome::Io(e) => Err(AllaganEyeError::video_processing(format!(
            "ffmpeg split failed for {out_name}: {e}"
        ))),
    }
}

/// Split `video_path` into `match_NNN.mp4` segments using an explicit `ffmpeg` binary.
pub fn split_video_with_bin<F>(
    video_path: &Path,
    boundaries: &[MatchBoundary],
    output_dir: &Path,
    ffmpeg_bin: &Path,
    options: &SplitOptions,
    mut progress_callback: Option<&mut F>,
) -> Result<Vec<PathBuf>>
where
    F: FnMut(usize, usize),
{
    let total = boundaries.len();
    let mut outputs = Vec::with_capacity(total);
    for (idx, boundary) in boundaries.iter().enumerate() {
        let num = idx + 1;
        let out_file = output_dir.join(format!("match_{num:03}.mp4"));
        ffmpeg_split_with_bin(
            video_path,
            boundary.start,
            boundary.end,
            &out_file,
            ffmpeg_bin,
            options,
        )?;
        outputs.push(out_file);
        if let Some(cb) = progress_callback.as_deref_mut() {
            cb(num, total);
        }
    }
    Ok(outputs)
}

/// Split `video_path` into `match_NNN.mp4` segments using auto-discovered `ffmpeg`.
pub fn split_video<F>(
    video_path: &Path,
    boundaries: &[MatchBoundary],
    output_dir: &Path,
    progress_callback: Option<&mut F>,
) -> Result<Vec<PathBuf>>
where
    F: FnMut(usize, usize),
{
    if boundaries.is_empty() {
        return Ok(Vec::new());
    }
    let ffmpeg_bin: OsString = find_ffmpeg()?.into_os_string();
    split_video_with_bin(
        video_path,
        boundaries,
        output_dir,
        Path::new(&ffmpeg_bin),
        &SplitOptions::default(),
        progress_callback,
    )
}
