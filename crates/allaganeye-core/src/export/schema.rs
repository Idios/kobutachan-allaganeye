//! Wire-protocol types for stdout JSON Lines (`#761`, port of `allaganeye/export/schema.py`).

use std::fmt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::pipeline::metadata::lexical_abspath_with_cwd;

/// Successful per-match export outcome.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportResult {
    pub match_index: usize,
    pub output_path: PathBuf,
    pub duration_ms: u64,
    pub encoder_used: String,
    pub fallback_from: Option<String>,
}

/// Per-match export failure with optional corrective hint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportError {
    pub kind: String,
    pub message: String,
    pub hint: Option<String>,
}

impl ExportError {
    pub fn new(
        kind: impl Into<String>,
        message: impl Into<String>,
        hint: Option<impl Into<String>>,
    ) -> Self {
        Self {
            kind: kind.into(),
            message: message.into(),
            hint: hint.map(Into::into),
        }
    }
}

impl fmt::Display for ExportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ExportError {}

/// Terminal aggregate emitted as the last JSON line.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportSummary {
    pub success: usize,
    pub failure: usize,
    pub skipped: usize,
    pub cancelled: bool,
}

/// Pixel-space minimap proposal rectangle emitted in `proposal` events.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposalRegion {
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
}

/// One JSON line emitted on stdout (`--json` mode).
#[derive(Debug, Clone, PartialEq)]
pub struct ProgressEvent {
    payload: Value,
}

impl ProgressEvent {
    /// Wrap a raw JSON object payload.
    pub fn from_payload(payload: Value) -> Self {
        Self { payload }
    }

    /// Borrow the underlying JSON value.
    pub fn payload(&self) -> &Value {
        &self.payload
    }

    /// Serialize to a single UTF-8 ndjson line terminated with `\n`.
    pub fn to_json_line(&self) -> String {
        let mut s = serde_json::to_string(&self.payload).expect("valid JSON payload");
        s.push('\n');
        s
    }

    pub fn progress(match_index: usize, percent: f64, stage: &str) -> Self {
        Self {
            payload: json!({
                "type": "progress",
                "match_index": match_index,
                "percent": percent,
                "stage": stage,
            }),
        }
    }

    pub fn fallback(
        match_index: usize,
        fallback_from: &str,
        fallback_to: &str,
        message: &str,
    ) -> Self {
        Self {
            payload: json!({
                "type": "fallback",
                "match_index": match_index,
                "fallback_from": fallback_from,
                "fallback_to": fallback_to,
                "message": message,
            }),
        }
    }

    /// Build a `result` event resolving relative `output_path` lexically against `cwd`
    /// (without resolving symlinks) and formatting separators as POSIX `/`.
    pub fn result_with_cwd(
        match_index: usize,
        output_path: &Path,
        cwd: &Path,
        duration_ms: u64,
        encoder_used: &str,
    ) -> Self {
        let abs = lexical_abspath_with_cwd(output_path, cwd);
        let posix = abs.to_string_lossy().replace('\\', "/");
        Self {
            payload: json!({
                "type": "result",
                "match_index": match_index,
                "output_path": posix,
                "duration_ms": duration_ms,
                "encoder_used": encoder_used,
            }),
        }
    }

    /// Build a `partial` event announcing a reserved `.allaganeye-part.*` temp path,
    /// resolving relative `partial_path` lexically against `cwd` and formatting as POSIX `/`.
    pub fn partial_with_cwd(match_index: usize, partial_path: &Path, cwd: &Path) -> Self {
        let abs = lexical_abspath_with_cwd(partial_path, cwd);
        let posix = abs.to_string_lossy().replace('\\', "/");
        Self {
            payload: json!({
                "type": "partial",
                "match_index": match_index,
                "path": posix,
            }),
        }
    }

    /// Build a `partial` event using the current working directory for relative paths.
    pub fn partial(match_index: usize, partial_path: &Path) -> Self {
        let cwd = std::env::current_dir().unwrap_or_default();
        Self::partial_with_cwd(match_index, partial_path, &cwd)
    }

    pub fn result(
        match_index: usize,
        output_path: &Path,
        duration_ms: u64,
        encoder_used: &str,
    ) -> Self {
        let cwd = std::env::current_dir().unwrap_or_default();
        Self::result_with_cwd(match_index, output_path, &cwd, duration_ms, encoder_used)
    }

    pub fn error(match_index: usize, error: &ExportError) -> Self {
        Self {
            payload: json!({
                "type": "error",
                "match_index": match_index,
                "error_kind": error.kind,
                "error_message": error.message,
                "error_hint": error.hint,
            }),
        }
    }

    pub fn summary(summary: &ExportSummary) -> Self {
        Self {
            payload: json!({
                "type": "summary",
                "success": summary.success,
                "failure": summary.failure,
                "skipped": summary.skipped,
                "cancelled": summary.cancelled,
            }),
        }
    }

    pub fn proposal(
        match_index: usize,
        region: Option<ProposalRegion>,
        confidence: f64,
        scattered: bool,
    ) -> Self {
        Self {
            payload: json!({
                "type": "proposal",
                "match_index": match_index,
                "region": region,
                "confidence": confidence,
                "scattered": scattered,
            }),
        }
    }
}
