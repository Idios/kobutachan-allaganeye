//! NVENC physical engine count probe via SKU table (port of `allaganeye/export/nvenc_probe.py`, `#761`).

/// Default NVENC engine count for unknown NVIDIA cards (conservative 1-engine fallback).
pub const DEFAULT_NVENC_COUNT: usize = 1;

/// Environment variable overriding NVENC export concurrency when set to a positive integer.
pub const EXPORT_CONCURRENCY_ENV: &str = "ALLAGANEYE_EXPORT_CONCURRENCY";

/// `(lowercased GPU model substring, physical NVENC engine count)` lookup table.
pub const SKU_TABLE: &[(&str, usize)] = &[
    // RTX 50 series
    ("rtx 5090", 3),
    ("rtx 5080", 2),
    ("rtx 5070", 2),
    ("rtx 5060", 1),
    // RTX 40 series
    ("rtx 4090", 2),
    ("rtx 4080", 2),
    ("rtx 4070", 2),
    ("rtx 4060", 1),
];

/// Determine NVENC engine count from `gpu_models` with an optional explicit env override string.
///
/// Priority:
/// 1. `env_override` trimmed ASCII positive integer (`> 0`) -> returned directly.
/// 2. Any SKU substring match (case-insensitive) -> conservative minimum across all matched counts.
/// 3. Fallback -> [`DEFAULT_NVENC_COUNT`] (`1`).
pub fn probe_nvenc_engine_count_with_override(
    gpu_models: &[String],
    env_override: Option<&str>,
) -> usize {
    if let Some(raw) = env_override {
        let trimmed = raw.trim();
        if !trimmed.is_empty() && trimmed.chars().all(|c| c.is_ascii_digit()) {
            if let Ok(n) = trimmed.parse::<usize>() {
                if n > 0 {
                    return n;
                }
            }
        }
    }

    let lc: Vec<String> = gpu_models.iter().map(|m| m.to_lowercase()).collect();
    let mut min_matched: Option<usize> = None;
    for &(needle, count) in SKU_TABLE {
        if lc.iter().any(|m| m.contains(needle)) {
            min_matched = Some(match min_matched {
                Some(cur) => cur.min(count),
                None => count,
            });
        }
    }
    min_matched.unwrap_or(DEFAULT_NVENC_COUNT)
}

/// Determine NVENC engine count from `gpu_models`, consulting [`EXPORT_CONCURRENCY_ENV`].
pub fn probe_nvenc_engine_count(gpu_models: &[String]) -> usize {
    let env_val = std::env::var(EXPORT_CONCURRENCY_ENV).ok();
    probe_nvenc_engine_count_with_override(gpu_models, env_val.as_deref())
}
