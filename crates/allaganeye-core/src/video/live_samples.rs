//! Loader and validator for OBS live brightness sample files (`--live-samples`, `#1107`).

use std::fmt;
use std::fs::File;
use std::io::Read;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::export::paths::os_path;

/// Supported JSON schema version for live brightness sample payloads.
pub const LIVE_SAMPLES_SCHEMA_VERSION: u32 = 1;

/// Maximum accepted `--live-samples` JSON file size (16 MiB).
pub const MAX_LIVE_SAMPLES_FILE_BYTES: u64 = 16 * 1024 * 1024;

/// Allowed overshoot past `duration_hint` when accepting trailing OBS timestamps (seconds).
pub const LIVE_SAMPLES_END_TOLERANCE_S: f64 = 2.0;

/// Minimum required span coverage ratio relative to `duration_hint` when duration >= 10s.
pub const LIVE_SAMPLES_MIN_COVERAGE_RATIO: f64 = 0.70;

/// Minimum sample count ratio relative to `duration_hint / sample_interval`.
pub const LIVE_SAMPLES_MIN_DENSITY_RATIO: f64 = 0.50;

/// Floor for maximum allowed gap between consecutive samples or at video edges (seconds).
pub const LIVE_SAMPLES_MIN_GAP_TOLERANCE_S: f64 = 10.0;

/// Interval multiplier for maximum allowed gap (`max(10.0, sample_interval * 5.0)`).
pub const LIVE_SAMPLES_GAP_INTERVAL_MULT: f64 = 5.0;

/// Timestamp delta threshold for collapsing duplicate adjacent samples (seconds).
pub const LIVE_SAMPLES_DEDUP_EPS_S: f64 = 1e-6;

/// Serialized JSON shape written by the OBS plugin and consumed by `detect --live-samples`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LiveSamplesPayload {
    pub schema_version: u32,
    pub samples: Vec<[f64; 2]>,
}

/// Reasons why a live samples file or sequence was rejected and fell back to Pass 1 scanning.
#[derive(Debug, Clone, PartialEq)]
pub enum LiveSamplesRejection {
    ReadError(String),
    FileTooLarge { limit_bytes: u64 },
    InvalidJson(String),
    UnsupportedSchemaVersion(u32),
    InvalidDuration,
    InsufficientSamples,
    InsufficientCoverage,
    ExcessiveGap { max_gap_s: f64 },
}

impl fmt::Display for LiveSamplesRejection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ReadError(msg) => write!(f, "failed to read live samples: {msg}"),
            Self::FileTooLarge { limit_bytes } => {
                write!(f, "live samples file exceeds {limit_bytes} bytes")
            }
            Self::InvalidJson(msg) => write!(f, "invalid live samples JSON: {msg}"),
            Self::UnsupportedSchemaVersion(v) => {
                write!(f, "unsupported live samples schema_version: {v}")
            }
            Self::InvalidDuration => write!(f, "invalid video duration for live samples"),
            Self::InsufficientSamples => write!(f, "too few valid live samples"),
            Self::InsufficientCoverage => write!(f, "live samples span coverage is too low"),
            Self::ExcessiveGap { max_gap_s } => {
                write!(f, "live samples contain excessive gap ({max_gap_s:.2}s)")
            }
        }
    }
}

/// Parse a `schema_version = 1` live samples JSON string into `(timestamp_s, brightness)` pairs.
pub fn parse_live_samples_json(raw: &str) -> Result<Vec<(f64, f64)>, LiveSamplesRejection> {
    let payload: LiveSamplesPayload =
        serde_json::from_str(raw).map_err(|e| LiveSamplesRejection::InvalidJson(e.to_string()))?;
    if payload.schema_version != LIVE_SAMPLES_SCHEMA_VERSION {
        return Err(LiveSamplesRejection::UnsupportedSchemaVersion(
            payload.schema_version,
        ));
    }
    Ok(payload.samples.into_iter().map(|[t, b]| (t, b)).collect())
}

fn read_capped_utf8<R: Read>(reader: R, limit_bytes: u64) -> Result<String, LiveSamplesRejection> {
    let mut bytes = Vec::new();
    reader
        .take(limit_bytes + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| LiveSamplesRejection::ReadError(e.to_string()))?;
    if bytes.len() as u64 > limit_bytes {
        return Err(LiveSamplesRejection::FileTooLarge { limit_bytes });
    }
    String::from_utf8(bytes).map_err(|e| LiveSamplesRejection::InvalidJson(e.to_string()))
}

/// Read and parse a `--live-samples` file safely with a hard 16 MiB cap.
pub fn load_live_samples_file(path: &Path) -> Result<Vec<(f64, f64)>, LiveSamplesRejection> {
    let file =
        File::open(os_path(path)).map_err(|e| LiveSamplesRejection::ReadError(e.to_string()))?;
    let meta = file
        .metadata()
        .map_err(|e| LiveSamplesRejection::ReadError(e.to_string()))?;
    if meta.len() > MAX_LIVE_SAMPLES_FILE_BYTES {
        return Err(LiveSamplesRejection::FileTooLarge {
            limit_bytes: MAX_LIVE_SAMPLES_FILE_BYTES,
        });
    }
    let text = read_capped_utf8(file, MAX_LIVE_SAMPLES_FILE_BYTES)?;
    parse_live_samples_json(&text)
}

/// Filter, sort, deduplicate, and validate live brightness samples against video duration.
pub fn validate_live_samples(
    samples: &[(f64, f64)],
    duration_hint: f64,
    sample_interval: f64,
) -> Result<Vec<(f64, f64)>, LiveSamplesRejection> {
    if !duration_hint.is_finite() || duration_hint <= 0.0 {
        return Err(LiveSamplesRejection::InvalidDuration);
    }

    let max_t = duration_hint + LIVE_SAMPLES_END_TOLERANCE_S;
    let mut cleaned: Vec<(f64, f64)> = samples
        .iter()
        .copied()
        .filter(|&(t, b)| {
            t.is_finite()
                && b.is_finite()
                && (0.0..=max_t).contains(&t)
                && (0.0..=255.0).contains(&b)
        })
        .map(|(t, b)| (t.min(duration_hint), b))
        .collect();
    cleaned.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut deduped: Vec<(f64, f64)> = Vec::with_capacity(cleaned.len());
    for (t, b) in cleaned {
        if let Some(&(prev_t, _)) = deduped.last() {
            if (t - prev_t) <= LIVE_SAMPLES_DEDUP_EPS_S {
                continue;
            }
        }
        deduped.push((t, b));
    }

    let eff_interval = if sample_interval.is_finite() && sample_interval > 0.0 {
        sample_interval
    } else {
        1.0
    };
    let min_samples = if duration_hint < 2.0 {
        1
    } else {
        ((duration_hint / eff_interval) * LIVE_SAMPLES_MIN_DENSITY_RATIO)
            .floor()
            .max(2.0) as usize
    };
    if deduped.len() < min_samples {
        return Err(LiveSamplesRejection::InsufficientSamples);
    }

    if duration_hint >= 10.0 {
        let first_t = deduped[0].0;
        let last_t = deduped[deduped.len() - 1].0;
        if (last_t - first_t) < duration_hint * LIVE_SAMPLES_MIN_COVERAGE_RATIO {
            return Err(LiveSamplesRejection::InsufficientCoverage);
        }
        let max_gap =
            LIVE_SAMPLES_MIN_GAP_TOLERANCE_S.max(eff_interval * LIVE_SAMPLES_GAP_INTERVAL_MULT);
        if first_t > max_gap {
            return Err(LiveSamplesRejection::ExcessiveGap { max_gap_s: first_t });
        }
        let trailing_gap = duration_hint - last_t;
        if trailing_gap > max_gap {
            return Err(LiveSamplesRejection::ExcessiveGap {
                max_gap_s: trailing_gap,
            });
        }
        for pair in deduped.windows(2) {
            let gap = pair[1].0 - pair[0].0;
            if gap > max_gap {
                return Err(LiveSamplesRejection::ExcessiveGap { max_gap_s: gap });
            }
        }
    }

    Ok(deduped)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_capped_utf8_enforces_exact_byte_limit() {
        assert_eq!(read_capped_utf8(b"abc".as_slice(), 3).unwrap(), "abc");
        assert_eq!(
            read_capped_utf8(b"abcd".as_slice(), 3),
            Err(LiveSamplesRejection::FileTooLarge { limit_bytes: 3 })
        );
        assert_eq!(
            read_capped_utf8(b"abcde".as_slice(), 3),
            Err(LiveSamplesRejection::FileTooLarge { limit_bytes: 3 })
        );
    }
}
