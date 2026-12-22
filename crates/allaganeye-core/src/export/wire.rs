//! Thread-safe stdout JSON Lines emitter (`#761`, port of `allaganeye/export/wire.py`).

use std::io::{self, Write};
use std::sync::{Mutex, PoisonError};

use crate::export::schema::ProgressEvent;

/// Serialize [`ProgressEvent`] emission to a single stream with per-line atomicity and flush.
pub struct WireWriter<W: Write> {
    stream: Mutex<W>,
}

impl WireWriter<io::Stdout> {
    /// Construct a [`WireWriter`] targeting process `stdout`.
    pub fn stdout() -> Self {
        Self::new(io::stdout())
    }
}

impl<W: Write> WireWriter<W> {
    /// Construct a [`WireWriter`] wrapping `stream`.
    pub fn new(stream: W) -> Self {
        Self {
            stream: Mutex::new(stream),
        }
    }

    /// Write one ndjson line and flush under the internal lock (thread-safe).
    pub fn emit(&self, event: &ProgressEvent) -> io::Result<()> {
        let line = event.to_json_line();
        let mut guard = self.stream.lock().unwrap_or_else(PoisonError::into_inner);
        guard.write_all(line.as_bytes())?;
        guard.flush()
    }

    /// Consume the writer and return the underlying stream.
    pub fn into_inner(self) -> W {
        self.stream
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner)
    }
}
