//! Pure naming, sandbox, ordering, and concat-list helpers for highlight digests (`#1228`).
//! Two-stage orchestration lives in follow-up PR 5-2b2.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::error::{AllaganEyeError, Result};
use crate::export::clips::Clip;
use crate::export::ffmpeg_runner::{name_utf16_units, MAX_FILENAME_UTF16_UNITS};
use crate::export::paths::resolve_for_check;
use crate::export::pool::{
    identity_key_for, is_relative_to_for, is_reserved_partial_filename, is_win32_reserved_name,
    normalized_components, paths_equal_for,
};
use crate::highlights::scoring::Highlight;
use crate::integrity::iso8601_now;

/// Default filename when `--digest` is passed without `--digest-name`.
pub const DEFAULT_DIGEST_NAME: &str = "digest.mp4";

/// Segment ordering in the concatenated digest (does not renumber `clip.index`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum DigestOrder {
    #[default]
    Chronological,
    Score,
}

impl DigestOrder {
    pub fn parse(raw: &str) -> Result<Self> {
        match raw {
            "chronological" => Ok(Self::Chronological),
            "score" => Ok(Self::Score),
            other => Err(AllaganEyeError::config_validation(format!(
                "--digest-order must be one of chronological, score, got '{other}'"
            ))),
        }
    }

    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Chronological => "chronological",
            Self::Score => "score",
        }
    }
}

/// Render `--digest-name` tokens (`{date}`, `{codec}`, `{resolution}`) in a single pass;
/// unknown tokens stay literal and substituted values are never re-expanded.
pub fn format_digest_name_with_date(p: &str, codec: &str, res: &str, date: &str) -> String {
    let mut out = String::with_capacity(p.len());
    let mut rest = p;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after_open = &rest[open + 1..];
        let Some(close) = after_open.find('}') else {
            out.push_str(&rest[open..]);
            return out;
        };
        let token = &after_open[..close];
        match token {
            "date" => out.push_str(date),
            "codec" => out.push_str(codec),
            "resolution" => out.push_str(res),
            _ => {
                out.push('{');
                out.push_str(token);
                out.push('}');
            }
        }
        rest = &after_open[close + 1..];
    }
    out.push_str(rest);
    out
}

/// Render `--digest-name` tokens using the current UTC date (`YYYY-MM-DD`).
pub fn format_digest_name(pattern: &str, codec: &str, resolution: &str) -> String {
    let iso = iso8601_now();
    format_digest_name_with_date(
        pattern,
        codec,
        resolution,
        iso.get(..10).unwrap_or("1970-01-01"),
    )
}

fn bad_digest(msg: impl Into<String>) -> AllaganEyeError {
    AllaganEyeError::config_validation(msg)
}

/// Validate `--digest-name` against layer-1 sandbox, flat-filename, `.mp4`, and collision rules.
#[allow(clippy::too_many_arguments)]
pub fn resolve_digest_path_for(
    raw_name: &str,
    codec: &str,
    resolution: &str,
    output_dir: &Path,
    source_video: &Path,
    keep_clip_paths: &[PathBuf],
    is_windows: bool,
    utc_date: &str,
) -> Result<PathBuf> {
    let r = format_digest_name_with_date(raw_name, codec, resolution, utc_date);
    if r.trim().is_empty() || r.contains('\0') {
        return Err(bad_digest(format!(
            "--digest-name produced an unusable output path {r:?}"
        )));
    }
    if r.contains('\r') || r.contains('\n') {
        return Err(bad_digest(format!(
            "--digest-name contains a newline/control character: {r:?}"
        )));
    }
    if r.contains('/') || r.contains('\\') {
        return Err(bad_digest(format!(
            "--digest-name must be a file name without path separators: {r:?}"
        )));
    }
    if r == "." || r == ".." {
        return Err(bad_digest(format!(
            "--digest-name must stay inside the output directory: {r:?}"
        )));
    }
    if is_reserved_partial_filename(&r)
        || (is_windows && is_reserved_partial_filename(&r.to_ascii_lowercase()))
    {
        return Err(bad_digest(format!(
            "--digest-name produced a reserved temporary-file name {r:?}"
        )));
    }
    if is_windows {
        let bad_char = r
            .chars()
            .any(|c| matches!(c, ':' | '<' | '>' | '"' | '|' | '?' | '*') || (c as u32) < 0x20);
        let bad_dots =
            r.trim_matches(['.', ' ']).is_empty() || r.ends_with('.') || r.ends_with(' ');
        let stem = r
            .split('.')
            .next()
            .unwrap_or("")
            .trim_end_matches(['.', ' ']);
        let full = r.trim_end_matches(['.', ' ']);
        if bad_char
            || bad_dots
            || is_win32_reserved_name(&full.to_ascii_uppercase())
            || is_win32_reserved_name(&stem.to_ascii_uppercase())
        {
            return Err(bad_digest(format!(
                "--digest-name produced an invalid Windows filename {r:?}"
            )));
        }
    }
    if !r.to_ascii_lowercase().ends_with(".mp4")
        || r[..r.len() - 4].trim_matches(['.', ' ']).is_empty()
    {
        return Err(bad_digest(format!(
            "--digest-name must end with .mp4 and have a non-empty stem: {r:?}"
        )));
    }
    if name_utf16_units(&r) > MAX_FILENAME_UTF16_UNITS {
        return Err(bad_digest(format!(
            "--digest-name is too long ({} UTF-16 units; Windows allows at most {MAX_FILENAME_UTF16_UNITS})",
            name_utf16_units(&r)
        )));
    }
    let candidate = output_dir.join(&r);
    let root = resolve_for_check(output_dir);
    let resolved = resolve_for_check(&candidate);
    let source = resolve_for_check(source_video);
    if paths_equal_for(&resolved, &root, is_windows)
        || !is_relative_to_for(&resolved, &root, is_windows)
    {
        return Err(bad_digest(format!(
            "--digest-name must stay inside the output directory: {r:?}"
        )));
    }
    let resolved_id = identity_key_for(&resolved, is_windows);
    let source_id = identity_key_for(&source, is_windows);
    if paths_equal_for(&resolved_id, &source_id, is_windows) {
        return Err(bad_digest(format!(
            "--digest-name would overwrite the source video: {r:?}"
        )));
    }
    let key = normalized_components(&resolved_id, is_windows);
    for clip_path in keep_clip_paths {
        let ck = normalized_components(
            &identity_key_for(&resolve_for_check(clip_path), is_windows),
            is_windows,
        );
        if key == ck {
            return Err(bad_digest(format!(
                "--digest-name collides with an individual clip output filename: {r:?}"
            )));
        }
    }
    Ok(candidate)
}

/// Platform convenience wrapper around [`resolve_digest_path_for`].
pub fn resolve_digest_path(
    raw_name: &str,
    codec: &str,
    resolution: &str,
    output_dir: &Path,
    source_video: &Path,
    keep_clip_paths: &[PathBuf],
) -> Result<PathBuf> {
    let iso = iso8601_now();
    resolve_digest_path_for(
        raw_name,
        codec,
        resolution,
        output_dir,
        source_video,
        keep_clip_paths,
        cfg!(windows),
        iso.get(..10).unwrap_or("1970-01-01"),
    )
}

/// Order clips for Stage 2 concatenation without renumbering `clip.index`.
pub fn order_clips_for_digest(
    clips: &[Clip],
    order: DigestOrder,
    effective_rank: bool,
    highlights: Option<&[Highlight]>,
) -> Vec<Clip> {
    let mut out = clips.to_vec();
    match order {
        DigestOrder::Chronological => out.sort_by(|a, b| {
            a.match_index
                .cmp(&b.match_index)
                .then_with(|| a.start.total_cmp(&b.start))
                .then_with(|| a.end.total_cmp(&b.end))
                .then_with(|| a.index.cmp(&b.index))
        }),
        DigestOrder::Score if !effective_rank => {
            let mut best: HashMap<usize, f64> = HashMap::new();
            for hl in highlights.unwrap_or(&[]) {
                for &pos in &hl.event_positions {
                    best.entry(pos)
                        .and_modify(|v| *v = v.max(hl.score))
                        .or_insert(hl.score);
                }
            }
            let score = |c: &Clip| {
                c.event_indexes
                    .iter()
                    .map(|p| best.get(p).copied().unwrap_or(0.0))
                    .fold(0.0_f64, f64::max)
            };
            out.sort_by(|a, b| {
                (-score(a))
                    .total_cmp(&(-score(b)))
                    .then_with(|| a.match_index.cmp(&b.match_index))
                    .then_with(|| a.start.total_cmp(&b.start))
                    .then_with(|| a.end.total_cmp(&b.end))
                    .then_with(|| a.index.cmp(&b.index))
            });
        }
        DigestOrder::Score => {}
    }
    out
}

/// Format an FFmpeg concat demuxer list using `file './<escaped>'` lines (UTF-8, no BOM).
pub fn format_concat_list(relative_filenames: &[String]) -> Result<String> {
    let mut out = String::new();
    for raw in relative_filenames {
        if raw.contains('\r') || raw.contains('\n') || raw.contains('\0') {
            return Err(bad_digest(format!(
                "clip path contains disallowed control character for concat list: {raw:?}"
            )));
        }
        let norm = raw.replace('\\', "/");
        let stripped = norm.strip_prefix("./").unwrap_or(&norm);
        if stripped.is_empty() || stripped == "." || stripped.split('/').any(|seg| seg == "..") {
            return Err(bad_digest(format!(
                "clip path is empty or escapes output directory in concat list: {raw:?}"
            )));
        }
        let escaped = stripped.replace('\'', "'\\''");
        out.push_str(&format!("file './{escaped}'\n"));
    }
    Ok(out)
}
