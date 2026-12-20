//! Configuration types and validation (port of `allaganeye/config.py`).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{AllaganEyeError, Result};

/// Supported input video container extensions (lowercase, leading dot).
pub const SUPPORTED_EXTENSIONS: &[&str] = &[".mp4", ".mkv", ".avi", ".mov"];

/// Cache schema version for `.detection_cache.json`.
///
/// Bumped above Python's `_CACHE_VERSION = 4` per PR 1-1 spec §7.2 so pre-0.5.0
/// Python caches are never silently reused by the Rust implementation.
pub const DETECTION_CACHE_VERSION: u32 = 5;

/// Return `true` if `path` has a supported video extension (case-insensitive).
pub fn is_supported_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| {
            let dotted = format!(".{}", ext.to_ascii_lowercase());
            SUPPORTED_EXTENSIONS.contains(&dotted.as_str())
        })
        .unwrap_or(false)
}

/// GPU decode vendor selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GpuVendor {
    Auto,
    Nvidia,
    Amd,
    Intel,
}

impl GpuVendor {
    pub fn parse_str(value: &str) -> Result<Self> {
        match value {
            "auto" => Ok(Self::Auto),
            "nvidia" => Ok(Self::Nvidia),
            "amd" => Ok(Self::Amd),
            "intel" => Ok(Self::Intel),
            other => Err(AllaganEyeError::config_validation(format!(
                "--gpu-vendor must be one of auto/nvidia/amd/intel, got '{other}'"
            ))),
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Nvidia => "nvidia",
            Self::Amd => "amd",
            Self::Intel => "intel",
        }
    }
}

/// Configuration for match detection and splitting.
///
/// Note: `no_audio` is intentionally omitted per PR 1-1 spec §7.1 (audio module
/// and `--no-audio` CLI option are retired in v0.5.0).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SplitConfig {
    pub output_dir: PathBuf,
    pub sample_interval: f64,
    pub blackout_threshold: f64,
    pub min_match_duration: f64,
    pub min_blackout_duration: f64,
    pub dry_run: bool,
    pub use_gpu: Option<bool>,
    pub gpu_vendor: Option<String>,
    pub workers: Option<i32>,
    pub no_cache: bool,
    pub vtuber: bool,
    pub masked: bool,
    pub keep_trailing: bool,
}

impl Default for SplitConfig {
    fn default() -> Self {
        Self {
            output_dir: PathBuf::from("./output"),
            sample_interval: 1.0,
            blackout_threshold: 15.0,
            min_match_duration: 300.0,
            min_blackout_duration: 3.0,
            dry_run: false,
            use_gpu: None,
            gpu_vendor: None,
            workers: None,
            no_cache: false,
            vtuber: false,
            masked: false,
            keep_trailing: false,
        }
    }
}

impl SplitConfig {
    /// Validate configuration parameters, returning exit code 5 on violation.
    pub fn validate(&self) -> Result<()> {
        if let Some(workers) = self.workers {
            if workers < 1 {
                return Err(AllaganEyeError::config_validation(format!(
                    "--workers must be at least 1, got {workers}"
                )));
            }
        }
        if let Some(vendor) = &self.gpu_vendor {
            GpuVendor::parse_str(vendor)?;
        }
        if !self.sample_interval.is_finite() || self.sample_interval <= 0.0 {
            return Err(AllaganEyeError::config_validation(format!(
                "--sample-interval must be positive, got {}",
                self.sample_interval
            )));
        }
        if !self.blackout_threshold.is_finite() || !(0.0..=255.0).contains(&self.blackout_threshold)
        {
            return Err(AllaganEyeError::config_validation(format!(
                "--blackout-threshold must be 0-255, got {}",
                self.blackout_threshold
            )));
        }
        if !self.min_match_duration.is_finite() || self.min_match_duration <= 0.0 {
            return Err(AllaganEyeError::config_validation(format!(
                "--min-match-duration must be positive, got {}",
                self.min_match_duration
            )));
        }
        if !self.min_blackout_duration.is_finite() || self.min_blackout_duration < 0.0 {
            return Err(AllaganEyeError::config_validation(format!(
                "--min-blackout-duration must be non-negative, got {}",
                self.min_blackout_duration
            )));
        }
        Ok(())
    }

    /// Return the parsed [`GpuVendor`] when configured.
    pub fn parsed_gpu_vendor(&self) -> Result<Option<GpuVendor>> {
        self.gpu_vendor
            .as_deref()
            .map(GpuVendor::parse_str)
            .transpose()
    }
}
