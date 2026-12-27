//! Resolution and fps-cap encoding options for `allaganeye clips` (`#1228`).

use crate::error::{AllaganEyeError, Result};

/// Output resolution mode for H.264 clip and digest encodes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum VideoResolution {
    #[default]
    Original,
    P1080,
    P720,
    Vertical1080x1920,
}

impl VideoResolution {
    /// Parse a `--resolution` CLI value, failing closed with exit 5 on unknown input.
    pub fn parse(raw: &str) -> Result<Self> {
        match raw {
            "original" => Ok(Self::Original),
            "1080p" => Ok(Self::P1080),
            "720p" => Ok(Self::P720),
            "1080x1920" => Ok(Self::Vertical1080x1920),
            other => Err(AllaganEyeError::config_validation(format!(
                "--resolution must be one of original, 1080p, 720p, 1080x1920, got '{other}'"
            ))),
        }
    }

    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Original => "original",
            Self::P1080 => "1080p",
            Self::P720 => "720p",
            Self::Vertical1080x1920 => "1080x1920",
        }
    }

    pub const fn is_original(&self) -> bool {
        matches!(self, Self::Original)
    }
}

/// Output frame-rate upper bound for H.264 clip and digest encodes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum VideoFpsCap {
    #[default]
    Original,
    Fps60,
    Fps30,
}

impl VideoFpsCap {
    /// Parse an `--fps` CLI value, failing closed with exit 5 on unknown input.
    pub fn parse(raw: &str) -> Result<Self> {
        match raw {
            "original" => Ok(Self::Original),
            "60" => Ok(Self::Fps60),
            "30" => Ok(Self::Fps30),
            other => Err(AllaganEyeError::config_validation(format!(
                "--fps must be one of original, 60, 30, got '{other}'"
            ))),
        }
    }

    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Original => "original",
            Self::Fps60 => "60",
            Self::Fps30 => "30",
        }
    }

    pub const fn is_original(&self) -> bool {
        matches!(self, Self::Original)
    }

    /// Resolve whether an `fps=` filter should be applied based on `metadata.source_fps`.
    /// Missing/invalid `source_fps` follows `DEFAULT_FPS=60` (`docs/metadata-spec.md`).
    pub fn effective_cap(&self, source_fps: Option<f64>) -> Option<u32> {
        let valid = source_fps.filter(|f| f.is_finite() && *f > 0.0);
        match self {
            Self::Original => None,
            Self::Fps60 => match valid {
                Some(fps) if fps > 60.0 => Some(60),
                _ => None,
            },
            Self::Fps30 => match valid {
                Some(fps) if fps <= 30.0 => None,
                _ => Some(30),
            },
        }
    }
}

/// Combined `--resolution` and `--fps` encoding options.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct ClipVideoOptions {
    pub resolution: VideoResolution,
    pub fps: VideoFpsCap,
}

impl ClipVideoOptions {
    /// Reject non-`original` resolution or fps cap when `codec == "copy"`.
    pub fn validate_for_codec(&self, codec: &str) -> Result<()> {
        if codec == "copy" && (!self.resolution.is_original() || !self.fps.is_original()) {
            return Err(AllaganEyeError::config_validation(
                "--resolution and --fps cannot be combined with --codec copy (use --codec h264)",
            ));
        }
        Ok(())
    }

    /// Build the FFmpeg `-vf` graph (`None` preserves NVDEC zero-copy for default H.264).
    /// `fps=` runs before `scale` / `split` to drop excess frames before blurring/scaling.
    pub fn build_video_filter(&self, source_fps: Option<f64>) -> Option<String> {
        let fps_cap = self.fps.effective_cap(source_fps);
        let fps_prefix = fps_cap.map_or_else(String::new, |cap| format!("fps={cap},"));
        match (self.resolution, fps_cap) {
            (VideoResolution::Original, None) => None,
            (VideoResolution::Original, Some(cap)) => Some(format!("fps={cap},format=yuv420p")),
            (VideoResolution::P1080, _) => Some(format!(
                "{fps_prefix}scale='min(1920,iw)':'min(1080,ih)':force_original_aspect_ratio=decrease:force_divisible_by=2,setsar=1,format=yuv420p"
            )),
            (VideoResolution::P720, _) => Some(format!(
                "{fps_prefix}scale='min(1280,iw)':'min(720,ih)':force_original_aspect_ratio=decrease:force_divisible_by=2,setsar=1,format=yuv420p"
            )),
            (VideoResolution::Vertical1080x1920, _) => Some(format!(
                "{fps_prefix}split[bg][fg];[bg]scale=270:480:force_original_aspect_ratio=increase,crop=270:480,gblur=sigma=6,scale=1080:1920,setsar=1[b];[fg]scale='min(1080,iw)':'min(1920,ih)':force_original_aspect_ratio=decrease:force_divisible_by=2,setsar=1[f];[b][f]overlay=(W-w)/2:(H-h)/2,format=yuv420p"
            )),
        }
    }

    /// Format the parenthetical summary label for human-readable `[OK] digest` output.
    pub fn format_summary_label(&self, codec: &str, source_fps: Option<f64>) -> String {
        let mut parts = vec![codec.to_string()];
        if codec != "copy" {
            if !self.resolution.is_original() {
                parts.push(self.resolution.as_str().to_string());
            }
            if let Some(cap) = self.fps.effective_cap(source_fps) {
                parts.push(format!("{cap}fps"));
            }
        }
        parts.join(", ")
    }
}
