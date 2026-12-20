//! Neutral contract types for probe-failure degradation (#824, port of `allaganeye/video/probe_state.py`).

use serde::{Deserialize, Serialize};

/// Tri-state scorebar presence so `Unknown` (probe failure) is never silently folded into `Absent`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PresenceState {
    Present,
    Absent,
    Unknown,
}

/// One time-grid sample (`confidence` is `0.0` for `Absent` / `Unknown`).
///
/// Intentionally exposes no `present() -> bool` escape hatch (#824).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PresenceSample {
    pub time: f64,
    pub state: PresenceState,
    pub confidence: f64,
}

/// Aggregation-layer policy for handling `PresenceState::Unknown`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProbeFailurePolicy {
    Raise,
    Isolate,
}
