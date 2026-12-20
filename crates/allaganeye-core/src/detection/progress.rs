//! JSON-lines progress emitter for GUI subprocess streaming (#569).

use std::io::{self, Write};
use std::time::Instant;

use serde_json::{Map, Value};

/// Streams one compact JSON object per line when enabled; swallows write errors.
pub struct ProgressEmitter<W: Write> {
    enabled: bool,
    writer: W,
    clock: Box<dyn Fn() -> f64 + Send>,
    start: f64,
}

impl ProgressEmitter<io::Stdout> {
    /// Construct an emitter writing to stdout with a monotonic clock.
    pub fn stdout(enabled: bool) -> Self {
        let origin = Instant::now();
        Self::with_writer_and_clock(enabled, io::stdout(), move || {
            origin.elapsed().as_secs_f64()
        })
    }
}

impl<W: Write> ProgressEmitter<W> {
    /// Construct an emitter with a caller-supplied writer and monotonic clock.
    pub fn with_writer_and_clock<F>(enabled: bool, writer: W, clock: F) -> Self
    where
        F: Fn() -> f64 + Send + 'static,
    {
        let start = clock();
        Self {
            enabled,
            writer,
            clock: Box::new(clock),
            start,
        }
    }

    pub const fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Elapsed seconds since construction.
    pub fn elapsed_s(&self) -> f64 {
        (self.clock)() - self.start
    }

    /// Emit one JSON line with `phase`, non-null `extras`, and rounded `elapsed_s`.
    pub fn emit(&mut self, phase: &str, extras: &[(&str, Value)]) {
        if !self.enabled {
            return;
        }
        let mut payload = Map::new();
        payload.insert("phase".to_string(), Value::String(phase.to_string()));
        for (k, v) in extras {
            if !v.is_null() {
                payload.insert((*k).to_string(), v.clone());
            }
        }
        let rounded = ((self.elapsed_s() * 1000.0).round() / 1000.0) + 0.0;
        if let Some(num) = serde_json::Number::from_f64(rounded) {
            payload.insert("elapsed_s".to_string(), Value::Number(num));
        }
        if let Ok(line) = serde_json::to_string(&Value::Object(payload)) {
            let _ = writeln!(self.writer, "{line}");
            let _ = self.writer.flush();
        }
    }

    /// Emit a `(completed, total)` progress event plus optional extra fields.
    pub fn emit_progress(
        &mut self,
        phase: &str,
        completed: u64,
        total: u64,
        extras: &[(&str, Value)],
    ) {
        let mut merged = Vec::with_capacity(extras.len() + 2);
        merged.push(("completed", Value::from(completed)));
        merged.push(("total", Value::from(total)));
        merged.extend_from_slice(extras);
        self.emit(phase, &merged);
    }
}

/// Return a disabled no-op emitter writing to [`io::sink`].
pub fn disabled_emitter() -> ProgressEmitter<io::Sink> {
    ProgressEmitter::with_writer_and_clock(false, io::sink(), || 0.0)
}
