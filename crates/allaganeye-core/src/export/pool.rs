//! Parallel match-export orchestrator and `--name-pattern` sandbox
//! (port of `allaganeye/export/pool.py`, `#761` / `#930` / `#932` / `#937` / `#1132`).

use std::collections::{HashMap, VecDeque};
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use crate::error::{AllaganEyeError, Result};
use crate::export::encoder::{EncoderSlot, H264Encoder};
use crate::export::ffmpeg_runner::{
    file_identity, run_export_attempt_with_hook, ExportAttemptRequest, FallbackCb,
    PartialCreatedCb, ProgressCb,
};
use crate::export::paths::resolve_for_check;
use crate::export::schema::{ExportError, ExportResult, ExportSummary, ProgressEvent};
use crate::integrity::iso8601_now;

/// Single match to export (mirrors `metadata.json` `matches[]` entry).
#[derive(Debug, Clone, PartialEq)]
pub struct ExportMatch {
    pub index: usize,
    pub start: f64,
    pub end: f64,
    pub type_label: String,
    pub video_filter: Option<String>,
}

/// Shared configuration for [`export_matches`] and [`export_matches_with`].
#[derive(Debug, Clone, Copy)]
pub struct ExportPoolConfig<'a> {
    pub source_video: &'a Path,
    pub output_dir: &'a Path,
    pub codec: &'a str,
    pub name_pattern: &'a str,
}

/// Format seconds into `H-MM-SS` / `MM-SS` (no `:` for Windows filenames; mirrors GUI `#932`).
/// Non-finite and negative inputs clamp to `0`.
pub fn format_start_for_filename(seconds: f64) -> String {
    let clamped = if seconds.is_finite() && seconds >= 0.0 {
        seconds
    } else {
        0.0
    };
    let total = clamped as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}-{m:02}-{s:02}")
    } else {
        format!("{m:02}-{s:02}")
    }
}

/// Render `pattern` for `m` using an explicit UTC `YYYY-MM-DD` date string.
pub fn format_filename_with_date(m: &ExportMatch, pattern: &str, utc_date: &str) -> String {
    let start_disp = format_start_for_filename(m.start);
    pattern
        .replace("{idx:03}", &format!("{:03}", m.index))
        .replace("{idx}", &m.index.to_string())
        .replace("{type}", &m.type_label)
        .replace("{start}", &start_disp)
        .replace("{date}", utc_date)
}

/// Render `pattern` for `m` using the current UTC date (`YYYY-MM-DD`).
pub fn format_filename(m: &ExportMatch, pattern: &str) -> String {
    let iso = iso8601_now();
    let today = iso.get(..10).unwrap_or("1970-01-01");
    format_filename_with_date(m, pattern, today)
}

/// True iff `upper` (already trimmed of trailing `.` / ` ` and uppercased) is a Win32 reserved device name.
pub fn is_win32_reserved_name(upper: &str) -> bool {
    matches!(upper, "CON" | "PRN" | "AUX" | "NUL")
        || matches!(
            upper.as_bytes(),
            [b'C', b'O', b'M', b'1'..=b'9'] | [b'L', b'P', b'T', b'1'..=b'9']
        )
}

/// True iff `final_part` matches `^\.allaganeye-part\..+\.[0-9a-f]{12}\.part(?:\..*)?$` (`ae-eval7`).
pub fn is_reserved_partial_filename(final_part: &str) -> bool {
    let Some(rest) = final_part.strip_prefix(".allaganeye-part.") else {
        return false;
    };
    for (idx, _) in rest.match_indices(".part") {
        let tail = &rest[idx + ".part".len()..];
        if !tail.is_empty() && !tail.starts_with('.') {
            continue;
        }
        let before = &rest[..idx];
        if let Some((stem, hex)) = before.rsplit_once('.') {
            if !stem.is_empty()
                && hex.len() == 12
                && hex
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            {
                return true;
            }
        }
    }
    false
}

/// Fold `resolved` onto the Win32 open-identity by stripping trailing `.` / ` ` from non-anchor
/// components (no-op when `is_windows == false`; dot/space-only components are left untouched).
pub fn identity_key_for(resolved: &Path, is_windows: bool) -> PathBuf {
    if !is_windows {
        return resolved.to_path_buf();
    }
    let mut out = PathBuf::new();
    for comp in resolved.components() {
        match comp {
            Component::Normal(seg) => {
                if let Some(s) = seg.to_str() {
                    let trimmed = s.trim_end_matches(['.', ' ']);
                    if trimmed.is_empty() {
                        out.push(seg);
                    } else {
                        out.push(trimmed);
                    }
                } else {
                    out.push(seg);
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Platform convenience wrapper around [`identity_key_for`].
pub fn identity_key(resolved: &Path) -> PathBuf {
    identity_key_for(resolved, cfg!(windows))
}

pub(crate) fn normalized_components(path: &Path, is_windows: bool) -> Vec<OsString> {
    path.components()
        .map(|c| {
            let os = c.as_os_str();
            if is_windows {
                match os.to_str() {
                    Some(s) => OsString::from(s.to_lowercase()),
                    None => os.to_os_string(),
                }
            } else {
                os.to_os_string()
            }
        })
        .collect()
}

pub(crate) fn paths_equal_for(a: &Path, b: &Path, is_windows: bool) -> bool {
    normalized_components(a, is_windows) == normalized_components(b, is_windows)
}

pub(crate) fn is_relative_to_for(path: &Path, root: &Path, is_windows: bool) -> bool {
    let p_comps = normalized_components(path, is_windows);
    let r_comps = normalized_components(root, is_windows);
    p_comps.len() >= r_comps.len() && p_comps[..r_comps.len()] == r_comps[..]
}

fn render_and_sandbox(
    m: &ExportMatch,
    pattern: &str,
    output_dir: &Path,
    source_video: &Path,
    is_windows: bool,
) -> Result<(String, PathBuf, PathBuf)> {
    let rendered = format_filename(m, pattern);
    if rendered.contains('\0') {
        return Err(AllaganEyeError::config_validation(format!(
            "--name-pattern produced an unusable output path {rendered:?}: contains NUL byte"
        )));
    }
    let candidate = output_dir.join(&rendered);
    let root = resolve_for_check(output_dir);
    let resolved = resolve_for_check(&candidate);
    let source = resolve_for_check(source_video);

    if paths_equal_for(&resolved, &root, is_windows)
        || !is_relative_to_for(&resolved, &root, is_windows)
    {
        let where_desc = if paths_equal_for(&resolved, &root, is_windows) {
            format!("the output directory itself ({})", root.display())
        } else {
            format!("{} (outside {})", resolved.display(), root.display())
        };
        return Err(AllaganEyeError::config_validation(format!(
            "--name-pattern must stay inside the output directory: {rendered:?} resolves to {where_desc}. Remove '..' segments and absolute/drive-relative paths (note: the {{type}} token is taken verbatim from metadata.json)"
        )));
    }

    if paths_equal_for(&resolved, &source, is_windows) {
        return Err(AllaganEyeError::config_validation(format!(
            "--name-pattern would overwrite the source video: {rendered:?} resolves to {}. Choose a different --output-dir or pattern",
            resolved.display()
        )));
    }

    if is_windows
        && resolved.components().any(|c| match c {
            Component::Normal(seg) => seg.to_string_lossy().contains(':'),
            _ => false,
        })
    {
        return Err(AllaganEyeError::config_validation(format!(
            "--name-pattern produced an invalid Windows filename {rendered:?}: ':' cannot appear in a file or directory name. Windows reads it as an NTFS alternate data stream and writes the file named before the ':', so two matches can silently land on one file (note: the {{type}} token is taken verbatim from metadata.json)"
        )));
    }

    let normalized_rendered = rendered.replace('\\', "/");
    let final_part = normalized_rendered.rsplit('/').next().unwrap_or("");
    if is_reserved_partial_filename(final_part) {
        return Err(AllaganEyeError::config_validation(format!(
            "--name-pattern produced a reserved temporary-file name {rendered:?}: names matching .allaganeye-part.<name>.<12 hex>.part<suffix> are reserved for in-progress exports. Choose another --name-pattern"
        )));
    }

    if is_windows {
        for part in normalized_rendered.split('/') {
            if part.is_empty() || part == "." || part == ".." {
                continue;
            }
            if part.trim_matches(['.', ' ']).is_empty() {
                return Err(AllaganEyeError::config_validation(format!(
                    "--name-pattern produced an invalid Windows filename {rendered:?}: component {part:?} consists only of dots or spaces, which Windows cannot create as a file or directory name"
                )));
            }
            if part.ends_with('.') || part.ends_with(' ') {
                return Err(AllaganEyeError::config_validation(format!(
                    "--name-pattern produced an invalid Windows filename {rendered:?}: component {part:?} ends with a dot or space, which Windows strips on open. Remove the trailing dot/space from --name-pattern so the same name is used on every path length"
                )));
            }
        }
        for comp in resolved.components() {
            if let Component::Normal(seg) = comp {
                let raw = seg.to_string_lossy();
                let upper = raw.trim_end_matches(['.', ' ']).to_ascii_uppercase();
                if is_win32_reserved_name(&upper) {
                    return Err(AllaganEyeError::config_validation(format!(
                        "--name-pattern produced an invalid Windows filename {rendered:?}: {raw:?} is a reserved device name (NUL / CON / PRN / AUX / COM1-9 / LPT1-9). Windows writes to the device instead of creating a file, so the export would report success with no output (note: the {{type}} token is taken verbatim from metadata.json)"
                    )));
                }
            }
        }
    }

    Ok((rendered, candidate, resolved))
}

/// Resolve every match's output path and reject escapes, source overwrites, and duplicate identities.
pub fn resolve_output_paths_for(
    matches: &[ExportMatch],
    pattern: &str,
    output_dir: &Path,
    source_video: &Path,
    is_windows: bool,
) -> Result<Vec<PathBuf>> {
    let mut out = Vec::with_capacity(matches.len());
    let mut seen: HashMap<Vec<OsString>, String> = HashMap::new();
    for m in matches {
        let (rendered, candidate, resolved) =
            render_and_sandbox(m, pattern, output_dir, source_video, is_windows)?;
        let folded = identity_key_for(&resolved, is_windows);
        let dedup_key = normalized_components(&folded, is_windows);
        if let Some(first) = seen.get(&dedup_key) {
            if first == &rendered {
                return Err(AllaganEyeError::config_validation(format!(
                    "name pattern produces duplicate output filenames ({rendered:?}); add {{idx}} or {{idx:03}} to the --name-pattern"
                )));
            }
            return Err(AllaganEyeError::config_validation(format!(
                "name pattern maps two matches onto the same output file: {first:?} and {rendered:?} both denote {}; add {{idx}} or {{idx:03}} to the --name-pattern (two names can differ as text yet denote one file -- on Windows, letter case and a trailing dot or space are all ignored when the file is opened; a '..' segment is normalised away on every platform; the {{type}} token is taken verbatim from metadata.json)",
                folded.display()
            )));
        }
        seen.insert(dedup_key, rendered);
        out.push(candidate);
    }
    Ok(out)
}

/// Platform convenience wrapper around [`resolve_output_paths_for`].
pub fn resolve_output_paths(
    matches: &[ExportMatch],
    pattern: &str,
    output_dir: &Path,
    source_video: &Path,
) -> Result<Vec<PathBuf>> {
    resolve_output_paths_for(matches, pattern, output_dir, source_video, cfg!(windows))
}

/// Resolve and sandbox a single match's output path (`is_windows` explicit for testing).
pub fn resolve_output_path_for(
    m: &ExportMatch,
    pattern: &str,
    output_dir: &Path,
    source_video: &Path,
    is_windows: bool,
) -> Result<PathBuf> {
    let (_rendered, candidate, _resolved) =
        render_and_sandbox(m, pattern, output_dir, source_video, is_windows)?;
    Ok(candidate)
}

/// Platform convenience wrapper around [`resolve_output_path_for`].
pub fn resolve_output_path(
    m: &ExportMatch,
    pattern: &str,
    output_dir: &Path,
    source_video: &Path,
) -> Result<PathBuf> {
    resolve_output_path_for(m, pattern, output_dir, source_video, cfg!(windows))
}

/// Post-write duplicate-file detection via OS file identity (`#937 (b)`).
pub fn verify_written_identity(written: &[PathBuf]) -> Result<()> {
    let mut by_identity: HashMap<(u64, u64), &Path> = HashMap::new();
    for p in written {
        let Some(key) = file_identity(p) else {
            continue;
        };
        if let Some(first) = by_identity.get(&key) {
            if *first != p.as_path() {
                return Err(AllaganEyeError::config_validation(format!(
                    "two exported matches landed on the same file: {} and {} share one filesystem identity (dev={}, ino={}); a pre-existing hardlink pair or an NTFS 8.3 short-name alias makes two names denote one file, which no path-string check can see before both names exist. Remove the alias from the output directory and re-run, then verify the earlier output's content (#937 (b))",
                    first.display(),
                    p.display(),
                    key.0,
                    key.1
                )));
            }
        }
        by_identity.insert(key, p.as_path());
    }
    Ok(())
}

struct PoolShared {
    summary: ExportSummary,
    saw_cancelled_error: bool,
    written_outputs: Vec<PathBuf>,
    fatal_error: Option<AllaganEyeError>,
}

/// Execute parallel match export across `slots.len()` scoped worker threads using an injectable
/// attempt runner that receives the `partial_cb` hook for `.allaganeye-part.*` tracking.
pub fn export_matches_with_hooks<P, R>(
    matches: &[ExportMatch],
    slots: &[EncoderSlot],
    cfg: &ExportPoolConfig<'_>,
    progress_cb: P,
    cancel_flag: &AtomicBool,
    is_windows: bool,
    attempt_fn: R,
) -> Result<ExportSummary>
where
    P: Fn(ProgressEvent) + Sync,
    R: Fn(
            &ExportAttemptRequest<'_>,
            &mut ProgressCb<'_>,
            Option<&mut FallbackCb<'_>>,
            Option<&mut PartialCreatedCb<'_>>,
            &AtomicBool,
        ) -> std::result::Result<ExportResult, ExportError>
        + Sync,
{
    if slots.is_empty() {
        return Err(AllaganEyeError::config_validation(
            "export_matches: slots is empty (need at least 1)",
        ));
    }

    // All-or-nothing preflight before spawning any worker.
    resolve_output_paths_for(
        matches,
        cfg.name_pattern,
        cfg.output_dir,
        cfg.source_video,
        is_windows,
    )?;

    let source_identity = file_identity(cfg.source_video);
    let queue: Mutex<VecDeque<&ExportMatch>> = Mutex::new(matches.iter().collect());
    let shared = Mutex::new(PoolShared {
        summary: ExportSummary::default(),
        saw_cancelled_error: false,
        written_outputs: Vec::new(),
        fatal_error: None,
    });

    std::thread::scope(|scope| {
        for slot in slots {
            let queue_ref = &queue;
            let shared_ref = &shared;
            let cb_ref = &progress_cb;
            let runner_ref = &attempt_fn;
            let _ = std::thread::Builder::new()
                .name(format!("export-worker-{}", slot.slot_index))
                .spawn_scoped(scope, move || {
                    while !cancel_flag.load(Ordering::Acquire) {
                        let next_match = {
                            let mut q = queue_ref.lock().unwrap_or_else(|e| e.into_inner());
                            q.pop_front()
                        };
                        let Some(m) = next_match else {
                            break;
                        };

                        let output_path = match resolve_output_path_for(
                            m,
                            cfg.name_pattern,
                            cfg.output_dir,
                            cfg.source_video,
                            is_windows,
                        ) {
                            Ok(p) => p,
                            Err(err) => {
                                cancel_flag.store(true, Ordering::Release);
                                let mut guard =
                                    shared_ref.lock().unwrap_or_else(|e| e.into_inner());
                                if guard.fatal_error.is_none() {
                                    guard.fatal_error = Some(err);
                                }
                                break;
                            }
                        };

                        // #937 (b): pre-write source hardlink alias guard.
                        if source_identity.is_some()
                            && file_identity(&output_path) == source_identity
                        {
                            cancel_flag.store(true, Ordering::Release);
                            let err = AllaganEyeError::config_validation(format!(
                                "--name-pattern output {} is a hardlink alias of the source video {}: writing it would truncate the input. Remove the pre-existing hardlink from the output directory (the path-based overwrite check cannot see this -- #937 (b))",
                                output_path.display(),
                                cfg.source_video.display()
                            ));
                            let mut guard = shared_ref.lock().unwrap_or_else(|e| e.into_inner());
                            if guard.fatal_error.is_none() {
                                guard.fatal_error = Some(err);
                            }
                            break;
                        }

                        let req = ExportAttemptRequest {
                            video: cfg.source_video,
                            start: m.start,
                            end: m.end,
                            output: &output_path,
                            codec: cfg.codec,
                            encoder: slot.encoder_kind,
                            video_filter: m.video_filter.as_deref(),
                        };
                        let mut on_progress = |percent: f64, stage: &str| {
                            cb_ref(ProgressEvent::progress(m.index, percent, stage));
                        };
                        let mut on_fallback = |src: H264Encoder, dst: H264Encoder, msg: &str| {
                            cb_ref(ProgressEvent::fallback(
                                m.index,
                                src.as_ffmpeg_codec(),
                                dst.as_ffmpeg_codec(),
                                msg,
                            ));
                        };
                        let mut on_partial = |partial_path: &Path| {
                            cb_ref(ProgressEvent::partial(m.index, partial_path));
                        };

                        match runner_ref(
                            &req,
                            &mut on_progress,
                            Some(&mut on_fallback),
                            Some(&mut on_partial),
                            cancel_flag,
                        ) {
                            Ok(result) => {
                                cb_ref(ProgressEvent::result(
                                    m.index,
                                    &result.output_path,
                                    result.duration_ms,
                                    &result.encoder_used,
                                ));
                                let mut guard =
                                    shared_ref.lock().unwrap_or_else(|e| e.into_inner());
                                guard.summary.success += 1;
                                guard.written_outputs.push(output_path);
                            }
                            Err(err) => {
                                let is_cancel = err.kind == "cancelled";
                                cb_ref(ProgressEvent::error(m.index, &err));
                                let mut guard =
                                    shared_ref.lock().unwrap_or_else(|e| e.into_inner());
                                guard.summary.failure += 1;
                                if is_cancel {
                                    guard.saw_cancelled_error = true;
                                }
                            }
                        }
                    }
                });
        }
    });

    let mut state = shared.into_inner().unwrap_or_else(|e| e.into_inner());
    if let Some(err) = state.fatal_error.take() {
        return Err(err);
    }

    verify_written_identity(&state.written_outputs)?;
    state.summary.cancelled = cancel_flag.load(Ordering::Acquire) || state.saw_cancelled_error;
    Ok(state.summary)
}

/// Execute parallel match export across `slots.len()` scoped worker threads using an injectable
/// attempt runner and explicit platform flag.
pub fn export_matches_with_platform<P, R>(
    matches: &[ExportMatch],
    slots: &[EncoderSlot],
    cfg: &ExportPoolConfig<'_>,
    progress_cb: P,
    cancel_flag: &AtomicBool,
    is_windows: bool,
    attempt_fn: R,
) -> Result<ExportSummary>
where
    P: Fn(ProgressEvent) + Sync,
    R: Fn(
            &ExportAttemptRequest<'_>,
            &mut ProgressCb<'_>,
            Option<&mut FallbackCb<'_>>,
            &AtomicBool,
        ) -> std::result::Result<ExportResult, ExportError>
        + Sync,
{
    export_matches_with_hooks(
        matches,
        slots,
        cfg,
        progress_cb,
        cancel_flag,
        is_windows,
        |req, progress, fallback, _partial, cancel| attempt_fn(req, progress, fallback, cancel),
    )
}

/// Platform convenience wrapper around [`export_matches_with_platform`] with injectable attempt runner.
pub fn export_matches_with<P, R>(
    matches: &[ExportMatch],
    slots: &[EncoderSlot],
    cfg: &ExportPoolConfig<'_>,
    progress_cb: P,
    cancel_flag: &AtomicBool,
    attempt_fn: R,
) -> Result<ExportSummary>
where
    P: Fn(ProgressEvent) + Sync,
    R: Fn(
            &ExportAttemptRequest<'_>,
            &mut ProgressCb<'_>,
            Option<&mut FallbackCb<'_>>,
            &AtomicBool,
        ) -> std::result::Result<ExportResult, ExportError>
        + Sync,
{
    export_matches_with_platform(
        matches,
        slots,
        cfg,
        progress_cb,
        cancel_flag,
        cfg!(windows),
        attempt_fn,
    )
}

/// Run `slots.len()` parallel workers invoking [`run_export_attempt_with_hook`] and return the aggregate summary.
pub fn export_matches<P>(
    matches: &[ExportMatch],
    slots: &[EncoderSlot],
    cfg: &ExportPoolConfig<'_>,
    progress_cb: P,
    cancel_flag: &AtomicBool,
) -> Result<ExportSummary>
where
    P: Fn(ProgressEvent) + Sync,
{
    export_matches_with_hooks(
        matches,
        slots,
        cfg,
        progress_cb,
        cancel_flag,
        cfg!(windows),
        run_export_attempt_with_hook,
    )
}
