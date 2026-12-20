//! Shared format helpers for the detection pipeline (port of `allaganeye/detection/format.py`).

use serde_json::Value;

fn safe_nonneg_secs(seconds: f64) -> u64 {
    if !seconds.is_finite() || seconds <= 0.0 {
        return 0;
    }
    seconds as u64
}

/// Format seconds as `MM:SS` or `H:MM:SS`.
pub fn format_timestamp(seconds: f64) -> String {
    let total = safe_nonneg_secs(seconds);
    let (m, s) = (total / 60, total % 60);
    let (h, m) = (m / 60, m % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

/// Format duration as e.g. `14m02s` or `1h05m`.
pub fn format_duration(seconds: f64) -> String {
    let total = safe_nonneg_secs(seconds);
    let (m, s) = (total / 60, total % 60);
    let (h, m) = (m / 60, m % 60);
    if h > 0 {
        format!("{h}h{m:02}m")
    } else {
        format!("{m}m{s:02}s")
    }
}

/// Format seconds as zero-padded `hh:mm:ss` (clamping negatives and non-finite values to `0`).
pub fn format_hms(seconds: f64) -> String {
    let total = safe_nonneg_secs(seconds);
    let (h, rest) = (total / 3600, total % 3600);
    let (m, s) = (rest / 60, rest % 60);
    format!("{h:02}:{m:02}:{s:02}")
}

/// Format the one-line KO / ASSIST event count summary (#1141).
pub fn format_indicator_summary(events: &[Value]) -> String {
    let mut ko = 0usize;
    let mut assist = 0usize;
    for event in events {
        match event.get("signal_id").and_then(Value::as_str) {
            Some("ko_indicator") => ko += 1,
            Some("assist_indicator") => assist += 1,
            _ => {}
        }
    }
    format!("KO: {ko} / ASSIST: {assist} ({} intervals)", events.len())
}

/// UTC timestamp in ISO 8601 format with trailing `Z` (e.g. `2026-04-19T12:34:56Z`).
pub fn iso_utc_now() -> String {
    crate::integrity::iso8601_now()
}
