//! `metadata.json` schema_version validation and migrations (#515).

use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde_json::{Map, Value};

use crate::error::{AllaganEyeError, Result};

/// Current `metadata.json` schema version written by v0.5.0.
pub const CURRENT_SCHEMA_VERSION: &str = "1";

/// Pure schema migration hook upgrading a JSON object payload to a newer version.
pub type MigrationFn = fn(Map<String, Value>) -> Map<String, Value>;

/// Validate `schema_version` using the default (empty) migration registry.
pub fn check_schema_version(payload: &Map<String, Value>, source: &Path) -> Result<()> {
    check_schema_version_with_registry(payload, source, &HashMap::new())
}

/// Validate `schema_version` against [`CURRENT_SCHEMA_VERSION`] and `registry`.
pub fn check_schema_version_with_registry(
    payload: &Map<String, Value>,
    source: &Path,
    registry: &HashMap<&str, MigrationFn>,
) -> Result<()> {
    let Some(raw) = payload.get("schema_version") else {
        return Ok(());
    };
    if raw.is_null() {
        return Ok(());
    }
    let Some(version) = raw.as_str() else {
        return Err(AllaganEyeError::input_file(format!(
            "metadata file {} has non-string schema_version ({}); expected string like \"1\"",
            source.display(),
            json_type_name(raw)
        )));
    };
    if version == CURRENT_SCHEMA_VERSION || registry.contains_key(version) {
        return Ok(());
    }
    Err(AllaganEyeError::input_file(format!(
        "metadata file {} has unsupported schema_version \"{version}\" (this build understands up to \"{CURRENT_SCHEMA_VERSION}\"); update allaganeye to a newer version or re-run detect",
        source.display()
    )))
}

/// Run registered migrations using the default (empty) registry without mutating `payload`.
pub fn apply_migrations(payload: &Map<String, Value>) -> Result<Map<String, Value>> {
    apply_migrations_with_registry(payload, &HashMap::new())
}

/// Run migrations registered in `registry` until `CURRENT_SCHEMA_VERSION` is reached.
pub fn apply_migrations_with_registry(
    payload: &Map<String, Value>,
    registry: &HashMap<&str, MigrationFn>,
) -> Result<Map<String, Value>> {
    let mut version = match payload.get("schema_version") {
        None => CURRENT_SCHEMA_VERSION.to_string(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => {
            return Err(AllaganEyeError::input_file(format!(
                "schema_version must be a string, got {}",
                json_type_name(other)
            )));
        }
    };
    let mut current = payload.clone();
    current
        .entry("schema_version".to_string())
        .or_insert_with(|| Value::String(CURRENT_SCHEMA_VERSION.to_string()));
    let mut visited = HashSet::new();
    while version != CURRENT_SCHEMA_VERSION {
        visited.insert(version.clone());
        let Some(migrate) = registry.get(version.as_str()) else {
            return Err(AllaganEyeError::input_file(format!(
                "no migration path from schema_version \"{version}\" to \"{CURRENT_SCHEMA_VERSION}\""
            )));
        };
        current = migrate(current);
        let new_version = match current.get("schema_version").and_then(Value::as_str) {
            Some(s) if s != version && !visited.contains(s) => s.to_string(),
            _ => {
                return Err(AllaganEyeError::input_file(format!(
                    "migration from \"{version}\" did not advance schema_version"
                )));
            }
        };
        version = new_version;
    }
    Ok(current)
}

fn json_type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "bool",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}
