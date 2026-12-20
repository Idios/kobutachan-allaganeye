//! Error types and exit code mapping (port of `allaganeye/exceptions.py`).

use std::fmt;

/// Maximum stderr tail length (Unicode scalar count) attached to diagnostic context.
pub const STDERR_TAIL_BYTES: usize = 2000;

/// Truncate `stderr` to at most the last `STDERR_TAIL_BYTES` Unicode scalar values
/// without splitting multi-byte UTF-8 sequences.
pub fn truncate_stderr_tail(stderr: &str) -> &str {
    match stderr.char_indices().rev().nth(STDERR_TAIL_BYTES - 1) {
        Some((idx, _)) => &stderr[idx..],
        None => stderr,
    }
}

/// Canonical error category mapped to CLI exit codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    General,
    InputFile,
    VideoProcessing,
    Detection,
    ConfigValidation,
    MetadataConflict,
    Integrity,
    Cancelled,
}

impl ErrorKind {
    /// Returns the CLI exit code matching `allaganeye/exceptions.py` and `AGENTS.md`.
    pub const fn exit_code(self) -> u8 {
        match self {
            Self::General => 1,
            Self::InputFile => 2,
            Self::VideoProcessing => 3,
            Self::Detection => 4,
            Self::ConfigValidation => 5,
            Self::MetadataConflict => 6,
            Self::Integrity => 7,
            Self::Cancelled => 130,
        }
    }
}

/// Structured error carrying an exit-code category, short message, and optional
/// diagnostic key/value pairs shown only in verbose mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllaganEyeError {
    kind: ErrorKind,
    message: String,
    context: Vec<(String, String)>,
}

impl AllaganEyeError {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            context: Vec::new(),
        }
    }

    pub fn general(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::General, message)
    }

    pub fn input_file(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::InputFile, message)
    }

    pub fn video_processing(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::VideoProcessing, message)
    }

    pub fn detection(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Detection, message)
    }

    pub fn config_validation(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::ConfigValidation, message)
    }

    pub fn metadata_conflict(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::MetadataConflict, message)
    }

    pub fn integrity(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Integrity, message)
    }

    pub fn cancelled(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Cancelled, message)
    }

    pub fn with_context(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.context.push((key.into(), value.into()));
        self
    }

    pub fn with_context_entries<I, K, V>(mut self, entries: I) -> Self
    where
        I: IntoIterator<Item = (K, V)>,
        K: Into<String>,
        V: Into<String>,
    {
        for (k, v) in entries {
            self.context.push((k.into(), v.into()));
        }
        self
    }

    pub const fn kind(&self) -> ErrorKind {
        self.kind
    }

    pub const fn exit_code(&self) -> u8 {
        self.kind.exit_code()
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn context(&self) -> &[(String, String)] {
        &self.context
    }

    /// Render diagnostic context matching Python's `AllaganEyeError.verbose_detail()`.
    pub fn verbose_detail(&self) -> String {
        if self.context.is_empty() {
            return String::new();
        }
        let mut lines = Vec::new();
        for (key, value) in &self.context {
            if value.contains('\n') {
                let indented = value
                    .lines()
                    .map(|ln| format!("    {ln}"))
                    .collect::<Vec<_>>()
                    .join("\n");
                lines.push(format!("  {key}:\n{indented}"));
            } else {
                lines.push(format!("  {key}: {value}"));
            }
        }
        lines.join("\n")
    }
}

impl fmt::Display for AllaganEyeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for AllaganEyeError {}

/// Convenience result alias using [`AllaganEyeError`].
pub type Result<T> = std::result::Result<T, AllaganEyeError>;
