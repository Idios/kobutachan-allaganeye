//! Warning scaffold and sanitizer for `metadata.json` (#518, #805).

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Allowed severity levels for a [`MetadataWarning`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Info,
    Warn,
    Error,
}

impl Severity {
    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "info" => Some(Self::Info),
            "warn" => Some(Self::Warn),
            "error" => Some(Self::Error),
            _ => None,
        }
    }
}

/// Structured warning entry stored in `metadata.json["warnings"]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MetadataWarning {
    pub code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message_en: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub severity: Option<Severity>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<Map<String, Value>>,
}

/// Known warning codes mapped to their default English messages.
pub const WARNING_CODES: &[(&str, &str)] = &[
    (
        "post_match_trailing_dropped",
        "A trailing post-match segment was dropped because no scorebar was detected in its early candidate-match window; re-run with --keep-trailing to retain it.",
    ),
    (
        "indicators_failed",
        "KO / ASSIST indicator detection failed; the match boundaries were kept. Re-run `allaganeye indicators <metadata.json>` to retry.",
    ),
];

/// Look up the default English message registered for `code`.
pub fn default_warning_message(code: &str) -> Option<&'static str> {
    WARNING_CODES
        .iter()
        .find(|(k, _)| *k == code)
        .map(|(_, msg)| *msg)
}

/// Return the default empty warnings list for newly written `metadata.json`.
pub fn build_warnings() -> Vec<MetadataWarning> {
    Vec::new()
}

/// Coerce an arbitrary JSON value into schema-valid [`MetadataWarning`] entries.
///
/// Drops non-array roots, non-object entries, entries without a non-empty string
/// `code`, invalid optional fields, and unknown keys (`additionalProperties: false`).
pub fn sanitize_warnings(raw: &Value) -> Vec<MetadataWarning> {
    let Some(items) = raw.as_array() else {
        return Vec::new();
    };
    let mut cleaned = Vec::new();
    for entry in items {
        let Some(obj) = entry.as_object() else {
            continue;
        };
        let Some(code) = obj.get("code").and_then(Value::as_str) else {
            continue;
        };
        if code.is_empty() {
            continue;
        }
        let message_en = obj
            .get("message_en")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        let severity = obj
            .get("severity")
            .and_then(Value::as_str)
            .and_then(Severity::parse);
        let context = obj.get("context").and_then(Value::as_object).cloned();
        cleaned.push(MetadataWarning {
            code: code.to_owned(),
            message_en,
            severity,
            context,
        });
    }
    cleaned
}
