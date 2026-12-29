//! Two-stage highlight digest concatenation (`#1228`):
//! Stage 1 parallel segment encode (single-encoder uniformity) -> Stage 2 `concat -c copy`.

use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::error::{AllaganEyeError, Result};
use crate::export::clips::Clip;
use crate::export::encoder::{EncoderSlot, H264Encoder};
use crate::export::ffmpeg_runner::{
    assert_output_replaceable, cleanup_stale_partials, file_identity, name_utf16_units,
    publish_output, reserve_partial_output_path, run_export_into_partial,
    run_single_attempt_in_dir, unlink_partial, AttemptOutcome, ExportAttemptRequest, FallbackCb,
    ProgressCb, LIBOPENH264_CODEC, MAX_FILENAME_UTF16_UNITS,
};
use crate::export::paths::{display_io_error, os_path, resolve_for_check};
use crate::export::pool::{
    identity_key_for, is_relative_to_for, is_reserved_partial_filename, is_win32_reserved_name,
    normalized_components, paths_equal_for, verify_written_identity, ExportMatch,
};
use crate::export::schema::{ExportError, ExportResult, ExportSummary, ProgressEvent};
use crate::ffmpeg_path::find_ffmpeg;
use crate::highlights::scoring::Highlight;
use crate::integrity::iso8601_now;

/// Default filename when `--digest` is passed without `--digest-name`.
pub const DEFAULT_DIGEST_NAME: &str = "digest.mp4";
const CANCEL_POLL_INTERVAL: Duration = Duration::from_millis(20);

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

/// Configuration for [`export_digest`] and [`export_digest_with_hooks`].
#[derive(Debug, Clone, Copy)]
pub struct DigestConfig<'a> {
    pub source_video: &'a Path,
    pub output_dir: &'a Path,
    pub digest_path: &'a Path,
    pub codec: &'a str,
    pub keep_clips: bool,
    pub keep_clip_paths: &'a [PathBuf],
}

struct TempFilesGuard(Mutex<HashSet<PathBuf>>);

impl TempFilesGuard {
    fn new() -> Self {
        Self(Mutex::new(HashSet::new()))
    }
    fn insert(&self, p: &Path) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(p.to_path_buf());
    }
    fn remove(&self, p: &Path) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).remove(p);
    }
    fn cleanup_now(&self) {
        let paths: Vec<PathBuf> = self
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .drain()
            .collect();
        for p in paths {
            unlink_partial(&p);
        }
    }
    fn fail_summary(
        &self,
        cb: &(dyn Fn(ProgressEvent) + Sync),
        idx: usize,
        err: &ExportError,
        ok: usize,
        cancelled: bool,
    ) -> ExportSummary {
        self.cleanup_now();
        cb(ProgressEvent::error(idx, err));
        ExportSummary {
            success: ok,
            failure: 1,
            skipped: 0,
            cancelled,
        }
    }
}

impl Drop for TempFilesGuard {
    fn drop(&mut self) {
        self.cleanup_now();
    }
}

fn target_for(cfg: &DigestConfig<'_>, pos: usize, m: &ExportMatch) -> PathBuf {
    if cfg.keep_clips {
        cfg.keep_clip_paths[pos].clone()
    } else {
        cfg.output_dir.join(format!("seg{:03}.mp4", m.index))
    }
}

fn check_hardlink(
    path: &Path,
    source: &Path,
    source_id: Option<(u64, u64)>,
    flag: &str,
) -> Result<()> {
    if source_id.is_some() && file_identity(path) == source_id {
        return Err(bad_digest(format!(
            "{flag} output {} is a hardlink alias of the source video {}",
            path.display(),
            source.display()
        )));
    }
    Ok(())
}

struct Stage1Done {
    partial: PathBuf,
    result: ExportResult,
}

type SegRunner<'a> = dyn Fn(
        &ExportAttemptRequest<'_>,
        &Path,
        &mut ProgressCb<'_>,
        Option<&mut FallbackCb<'_>>,
        &AtomicBool,
    ) -> std::result::Result<ExportResult, ExportError>
    + Sync
    + 'a;
type ConcatRunner<'a> = dyn Fn(
        &[OsString],
        &Path,
        f64,
        &mut ProgressCb<'_>,
        &AtomicBool,
    ) -> std::result::Result<AttemptOutcome, ExportError>
    + 'a;

fn rel_paths_for_concat(output_dir: &Path, paths: &[PathBuf]) -> Result<Vec<String>> {
    let mut out = Vec::with_capacity(paths.len());
    for p in paths {
        let rel = p.strip_prefix(output_dir).map_err(|_| {
            bad_digest(format!(
                "clip path {} is outside output directory {} for concat list",
                p.display(),
                output_dir.display()
            ))
        })?;
        let rel_str = rel.to_str().ok_or_else(|| {
            bad_digest(format!(
                "clip path {} contains non-UTF-8 bytes for concat list",
                p.display()
            ))
        })?;
        out.push(rel_str.to_string());
    }
    Ok(out)
}

struct MonitorStopGuard<'a>(&'a (Mutex<bool>, Condvar));

impl Drop for MonitorStopGuard<'_> {
    fn drop(&mut self) {
        let (mu, cv) = self.0;
        *mu.lock().unwrap_or_else(|e| e.into_inner()) = true;
        cv.notify_all();
    }
}

fn run_stage1_parallel(
    ordered: &[ExportMatch],
    slots: &[EncoderSlot],
    cfg: &DigestConfig<'_>,
    temp: &TempFilesGuard,
    cb: &(dyn Fn(ProgressEvent) + Sync),
    user_cancel: &AtomicBool,
    seg_runner: &SegRunner<'_>,
) -> std::result::Result<Vec<Stage1Done>, ExportSummary> {
    let internal_abort = AtomicBool::new(false);
    let worker_stop = AtomicBool::new(user_cancel.load(Ordering::Acquire));
    let done_pair = Arc::new((Mutex::new(false), Condvar::new()));
    let queue: Mutex<VecDeque<(usize, &ExportMatch)>> =
        Mutex::new(ordered.iter().enumerate().collect());
    let results: Mutex<Vec<Option<Stage1Done>>> =
        Mutex::new((0..ordered.len()).map(|_| None).collect());
    let failures = Mutex::new(0usize);

    std::thread::scope(|outer| {
        let mon_done = Arc::clone(&done_pair);
        let mon_stop = &worker_stop;
        let _mon = std::thread::Builder::new()
            .name("digest-cancel-monitor".into())
            .spawn_scoped(outer, move || {
                let (mu, cv) = &*mon_done;
                let mut finished = mu.lock().unwrap_or_else(|e| e.into_inner());
                while !*finished {
                    if user_cancel.load(Ordering::Acquire) {
                        mon_stop.store(true, Ordering::Release);
                        break;
                    }
                    finished = cv
                        .wait_timeout(finished, CANCEL_POLL_INTERVAL)
                        .unwrap_or_else(|e| e.into_inner())
                        .0;
                }
            });
        let _mon_guard = MonitorStopGuard(&done_pair);
        std::thread::scope(|workers| {
            for slot in slots {
                let (q_ref, r_ref, f_ref, a_ref, s_ref) =
                    (&queue, &results, &failures, &internal_abort, &worker_stop);
                let _ = std::thread::Builder::new()
                    .name(format!("digest-worker-{}", slot.slot_index))
                    .spawn_scoped(workers, move || {
                        while !s_ref.load(Ordering::Acquire) && !user_cancel.load(Ordering::Acquire)
                        {
                            let Some((pos, m)) =
                                q_ref.lock().unwrap_or_else(|e| e.into_inner()).pop_front()
                            else {
                                break;
                            };
                            let target = target_for(cfg, pos, m);
                            let partial = match reserve_partial_output_path(
                                &target,
                                Some(cfg.source_video),
                            ) {
                                Ok(p) => p,
                                Err(err) => {
                                    cb(ProgressEvent::error(m.index, &err));
                                    *f_ref.lock().unwrap_or_else(|e| e.into_inner()) += 1;
                                    a_ref.store(true, Ordering::Release);
                                    s_ref.store(true, Ordering::Release);
                                    break;
                                }
                            };
                            temp.insert(&partial);
                            cb(ProgressEvent::partial(m.index, &partial));
                            if s_ref.load(Ordering::Acquire) || user_cancel.load(Ordering::Acquire)
                            {
                                break;
                            }
                            let req = ExportAttemptRequest {
                                video: cfg.source_video,
                                start: m.start,
                                end: m.end,
                                output: &target,
                                codec: cfg.codec,
                                encoder: slot.encoder_kind,
                                video_filter: m.video_filter.as_deref(),
                            };
                            let mut on_prog =
                                |pct: f64, st: &str| cb(ProgressEvent::progress(m.index, pct, st));
                            let mut on_fb = |s: &str, d: &str, msg: &str| {
                                cb(ProgressEvent::fallback(m.index, s, d, msg))
                            };
                            match seg_runner(&req, &partial, &mut on_prog, Some(&mut on_fb), s_ref)
                            {
                                Ok(res) => {
                                    r_ref.lock().unwrap_or_else(|e| e.into_inner())[pos] =
                                        Some(Stage1Done {
                                            partial,
                                            result: res,
                                        })
                                }
                                Err(err) => {
                                    unlink_partial(&partial);
                                    if !os_path(&partial).exists() {
                                        temp.remove(&partial);
                                    }
                                    if !(err.kind == "cancelled"
                                        && !user_cancel.load(Ordering::Acquire))
                                    {
                                        cb(ProgressEvent::error(m.index, &err));
                                        *f_ref.lock().unwrap_or_else(|e| e.into_inner()) += 1;
                                    }
                                    if !user_cancel.load(Ordering::Acquire) {
                                        a_ref.store(true, Ordering::Release);
                                    }
                                    s_ref.store(true, Ordering::Release);
                                    break;
                                }
                            }
                        }
                    });
            }
        });
    });

    let fail_count = failures.into_inner().unwrap_or_else(|e| e.into_inner());
    let cancelled = user_cancel.load(Ordering::Acquire);
    let raw = results.into_inner().unwrap_or_else(|e| e.into_inner());
    if cancelled || internal_abort.load(Ordering::Acquire) || raw.iter().any(Option::is_none) {
        temp.cleanup_now();
        if cancelled && fail_count == 0 {
            cb(ProgressEvent::error(
                0,
                &ExportError::new("cancelled", "digest cancelled by user", None::<&str>),
            ));
        }
        return Err(ExportSummary {
            success: 0,
            failure: if cfg.keep_clips { fail_count.max(1) } else { 1 },
            skipped: 0,
            cancelled,
        });
    }
    Ok(raw.into_iter().flatten().collect())
}

fn unify_stage1_encoders(
    ordered: &[ExportMatch],
    done: &mut [Stage1Done],
    cfg: &DigestConfig<'_>,
    temp: &TempFilesGuard,
    cb: &(dyn Fn(ProgressEvent) + Sync),
    user_cancel: &AtomicBool,
    seg_runner: &SegRunner<'_>,
) -> std::result::Result<(), ExportSummary> {
    if cfg.codec != "h264" || done.len() < 2 {
        return Ok(());
    }
    let distinct: HashSet<&str> = done
        .iter()
        .map(|s| s.result.encoder_used.as_str())
        .collect();
    if distinct.len() <= 1 {
        return Ok(());
    }
    let target_codec = if distinct.contains(LIBOPENH264_CODEC)
        && !distinct.contains(H264Encoder::Libx264.as_ffmpeg_codec())
    {
        LIBOPENH264_CODEC
    } else {
        H264Encoder::Libx264.as_ffmpeg_codec()
    };
    for (pos, seg) in done.iter_mut().enumerate() {
        if user_cancel.load(Ordering::Acquire) {
            let err = ExportError::new("cancelled", "digest cancelled by user", None::<&str>);
            return Err(temp.fail_summary(cb, 0, &err, 0, true));
        }
        if seg.result.encoder_used == target_codec {
            continue;
        }
        let m = &ordered[pos];
        let target = target_for(cfg, pos, m);
        cb(ProgressEvent::fallback(
            m.index,
            &seg.result.encoder_used,
            target_codec,
            &format!(
                "mixed Stage 1 encoders detected; re-encoding segment with {target_codec} for uniform concat"
            ),
        ));
        let req = ExportAttemptRequest {
            video: cfg.source_video,
            start: m.start,
            end: m.end,
            output: &target,
            codec: cfg.codec,
            encoder: H264Encoder::Libx264,
            video_filter: m.video_filter.as_deref(),
        };
        let mut on_prog = |pct: f64, st: &str| cb(ProgressEvent::progress(m.index, pct, st));
        match seg_runner(&req, &seg.partial, &mut on_prog, None, user_cancel) {
            Ok(res) if res.encoder_used == target_codec => seg.result = res,
            Ok(res) => {
                let err = ExportError::new(
                    "ffmpeg.exit_failed",
                    format!(
                        "uniform re-encode produced '{}' instead of expected '{target_codec}'",
                        res.encoder_used
                    ),
                    Some("Check ffmpeg/codec installation before concatenating segments."),
                );
                return Err(temp.fail_summary(cb, m.index, &err, 0, false));
            }
            Err(err) => {
                let cancelled = user_cancel.load(Ordering::Acquire) || err.kind == "cancelled";
                return Err(temp.fail_summary(cb, m.index, &err, 0, cancelled));
            }
        }
    }
    Ok(())
}

type PublishedPair = (Vec<PathBuf>, Vec<PathBuf>);

fn publish_kept_clips(
    ordered: &[ExportMatch],
    done: &[Stage1Done],
    cfg: &DigestConfig<'_>,
    temp: &TempFilesGuard,
    cb: &(dyn Fn(ProgressEvent) + Sync),
    user_cancel: &AtomicBool,
) -> Result<std::result::Result<PublishedPair, ExportSummary>> {
    if user_cancel.load(Ordering::Acquire) {
        let err = ExportError::new("cancelled", "digest cancelled by user", None::<&str>);
        return Ok(Err(temp.fail_summary(cb, 0, &err, 0, true)));
    }
    if !cfg.keep_clips {
        return Ok(Ok((
            done.iter().map(|s| s.partial.clone()).collect(),
            Vec::new(),
        )));
    }
    let (mut seg_paths, mut published) = (
        Vec::with_capacity(done.len()),
        Vec::with_capacity(done.len()),
    );
    for (pos, seg) in done.iter().enumerate() {
        let (m, clip_out) = (&ordered[pos], &cfg.keep_clip_paths[pos]);
        if let Err(err) = publish_output(&seg.partial, clip_out) {
            return Ok(Err(temp.fail_summary(
                cb,
                m.index,
                &err,
                published.len(),
                false,
            )));
        }
        temp.remove(&seg.partial);
        published.push(clip_out.clone());
        seg_paths.push(clip_out.clone());
        cb(ProgressEvent::result(
            m.index,
            clip_out,
            seg.result.duration_ms,
            &seg.result.encoder_used,
        ));
    }
    if let Err(err) = verify_written_identity(&published) {
        temp.cleanup_now();
        return Err(err);
    }
    Ok(Ok((seg_paths, published)))
}

#[allow(clippy::too_many_arguments)]
fn run_stage2_concat(
    ordered: &[ExportMatch],
    segment_paths: &[PathBuf],
    mut published_clips: Vec<PathBuf>,
    source_id: Option<(u64, u64)>,
    cfg: &DigestConfig<'_>,
    ffmpeg_bin: &OsStr,
    temp: &TempFilesGuard,
    cb: &(dyn Fn(ProgressEvent) + Sync),
    user_cancel: &AtomicBool,
    concat_runner: &ConcatRunner<'_>,
) -> Result<ExportSummary> {
    let kept = published_clips.len();
    if user_cancel.load(Ordering::Acquire) {
        let err = ExportError::new("cancelled", "digest concat cancelled by user", None::<&str>);
        return Ok(temp.fail_summary(cb, 0, &err, kept, true));
    }
    let rel_names =
        rel_paths_for_concat(cfg.output_dir, segment_paths).inspect_err(|_| temp.cleanup_now())?;
    let list_text = format_concat_list(&rel_names).inspect_err(|_| temp.cleanup_now())?;
    let list_path = match reserve_partial_output_path(
        &cfg.output_dir.join("digest-list.txt"),
        Some(cfg.source_video),
    ) {
        Ok(p) => p,
        Err(err) => return Ok(temp.fail_summary(cb, 0, &err, kept, false)),
    };
    temp.insert(&list_path);
    cb(ProgressEvent::partial(0, &list_path));
    if let Err(io_err) = fs::write(os_path(&list_path), list_text.as_bytes()) {
        let err = ExportError::new(
            "output.temp_create_failed",
            format!(
                "cannot write concat list {}: {}",
                list_path.display(),
                display_io_error(&io_err, Some(&list_path), None)
            ),
            Some("Check that the output directory is writable."),
        );
        return Ok(temp.fail_summary(cb, 0, &err, kept, false));
    }
    let partial_digest = match reserve_partial_output_path(cfg.digest_path, Some(cfg.source_video))
    {
        Ok(p) => p,
        Err(err) => return Ok(temp.fail_summary(cb, 0, &err, kept, false)),
    };
    temp.insert(&partial_digest);
    cb(ProgressEvent::partial(0, &partial_digest));
    let args: Vec<OsString> = vec![
        ffmpeg_bin.to_os_string(),
        "-hide_banner".into(),
        "-loglevel".into(),
        "info".into(),
        "-progress".into(),
        "pipe:2".into(),
        "-y".into(),
        "-f".into(),
        "concat".into(),
        "-safe".into(),
        "0".into(),
        "-i".into(),
        list_path
            .file_name()
            .map(OsStr::to_os_string)
            .unwrap_or_else(|| list_path.clone().into_os_string()),
        "-c".into(),
        "copy".into(),
        "-movflags".into(),
        "+faststart".into(),
        partial_digest
            .file_name()
            .map(OsStr::to_os_string)
            .unwrap_or_else(|| partial_digest.clone().into_os_string()),
    ];
    let total_s: f64 = ordered.iter().map(|m| (m.end - m.start).max(0.0)).sum();
    let started = Instant::now();
    let mut on_concat = |pct: f64, _st: &str| cb(ProgressEvent::progress(0, pct, "concat"));
    let outcome = match concat_runner(&args, cfg.output_dir, total_s, &mut on_concat, user_cancel) {
        Ok(o) => o,
        Err(err) => {
            let cancelled = user_cancel.load(Ordering::Acquire) || err.kind == "cancelled";
            return Ok(temp.fail_summary(cb, 0, &err, kept, cancelled));
        }
    };
    if user_cancel.load(Ordering::Acquire) {
        let err = ExportError::new("cancelled", "digest concat cancelled by user", None::<&str>);
        return Ok(temp.fail_summary(cb, 0, &err, kept, true));
    }
    if outcome.returncode != 0 {
        let err = ExportError::new(
            "ffmpeg.exit_failed",
            format!(
                "ffmpeg (concat_copy) exited with {}: {}",
                outcome.returncode,
                outcome.stderr_tail.trim()
            ),
            Some("Check ffmpeg installation or retry with --codec h264."),
        );
        return Ok(temp.fail_summary(cb, 0, &err, kept, false));
    }
    if let Err(err) = publish_output(&partial_digest, cfg.digest_path) {
        return Ok(temp.fail_summary(cb, 0, &err, kept, false));
    }
    temp.remove(&partial_digest);
    if source_id.is_some() && file_identity(cfg.digest_path) == source_id {
        temp.cleanup_now();
        return Err(bad_digest(format!(
            "--digest-name output {} shares filesystem identity with the source video",
            cfg.digest_path.display()
        )));
    }
    published_clips.push(cfg.digest_path.to_path_buf());
    verify_written_identity(&published_clips).inspect_err(|_| temp.cleanup_now())?;
    temp.cleanup_now();
    cb(ProgressEvent::result(
        0,
        cfg.digest_path,
        started.elapsed().as_millis() as u64,
        "concat_copy",
    ));
    Ok(ExportSummary {
        success: kept + 1,
        failure: 0,
        skipped: 0,
        cancelled: false,
    })
}

/// Execute the two-stage digest pipeline using injectable segment/concat runners.
#[allow(clippy::too_many_arguments)]
pub fn export_digest_with_hooks<P, S, C>(
    ordered_matches: &[ExportMatch],
    slots: &[EncoderSlot],
    cfg: &DigestConfig<'_>,
    ffmpeg_bin: &OsStr,
    progress_cb: P,
    user_cancel_flag: &AtomicBool,
    segment_runner: S,
    concat_runner: C,
) -> Result<ExportSummary>
where
    P: Fn(ProgressEvent) + Sync,
    S: Fn(
            &ExportAttemptRequest<'_>,
            &Path,
            &mut ProgressCb<'_>,
            Option<&mut FallbackCb<'_>>,
            &AtomicBool,
        ) -> std::result::Result<ExportResult, ExportError>
        + Sync,
    C: Fn(
        &[OsString],
        &Path,
        f64,
        &mut ProgressCb<'_>,
        &AtomicBool,
    ) -> std::result::Result<AttemptOutcome, ExportError>,
{
    if slots.is_empty() {
        return Err(bad_digest(
            "export_digest: slots is empty (need at least 1)",
        ));
    }
    if ordered_matches.is_empty() {
        return Err(bad_digest("export_digest: ordered_matches is empty"));
    }
    if cfg.keep_clips && cfg.keep_clip_paths.len() != ordered_matches.len() {
        return Err(bad_digest(
            "export_digest: keep_clip_paths length must match ordered_matches length",
        ));
    }
    let source_id = file_identity(cfg.source_video);
    check_hardlink(
        cfg.digest_path,
        cfg.source_video,
        source_id,
        "--digest-name",
    )?;
    if cfg.keep_clips {
        for p in cfg.keep_clip_paths {
            check_hardlink(p, cfg.source_video, source_id, "--name-pattern")?;
        }
    }
    if cfg.keep_clips {
        let rel_names = rel_paths_for_concat(cfg.output_dir, cfg.keep_clip_paths)?;
        format_concat_list(&rel_names)?;
    }
    if let Err(err) = assert_output_replaceable(cfg.digest_path) {
        progress_cb(ProgressEvent::error(0, &err));
        return Ok(ExportSummary {
            success: 0,
            failure: 1,
            skipped: 0,
            cancelled: false,
        });
    }
    if cfg.keep_clips {
        for (m, p) in ordered_matches.iter().zip(cfg.keep_clip_paths.iter()) {
            if let Err(err) = assert_output_replaceable(p) {
                progress_cb(ProgressEvent::error(m.index, &err));
                return Ok(ExportSummary {
                    success: 0,
                    failure: 1,
                    skipped: 0,
                    cancelled: false,
                });
            }
        }
    }
    cleanup_stale_partials(
        &cfg.output_dir.join("digest-list.txt"),
        Some(cfg.source_video),
    );
    let temp = TempFilesGuard::new();
    let mut done = match run_stage1_parallel(
        ordered_matches,
        slots,
        cfg,
        &temp,
        &progress_cb,
        user_cancel_flag,
        &segment_runner,
    ) {
        Ok(d) => d,
        Err(summary) => return Ok(summary),
    };
    if let Err(summary) = unify_stage1_encoders(
        ordered_matches,
        &mut done,
        cfg,
        &temp,
        &progress_cb,
        user_cancel_flag,
        &segment_runner,
    ) {
        return Ok(summary);
    }
    let (seg_paths, published) = match publish_kept_clips(
        ordered_matches,
        &done,
        cfg,
        &temp,
        &progress_cb,
        user_cancel_flag,
    )? {
        Ok(pair) => pair,
        Err(summary) => return Ok(summary),
    };
    run_stage2_concat(
        ordered_matches,
        &seg_paths,
        published,
        source_id,
        cfg,
        ffmpeg_bin,
        &temp,
        &progress_cb,
        user_cancel_flag,
        &concat_runner,
    )
}

/// Execute the two-stage digest pipeline using the auto-discovered `ffmpeg` binary.
pub fn export_digest<P>(
    ordered_matches: &[ExportMatch],
    slots: &[EncoderSlot],
    cfg: &DigestConfig<'_>,
    progress_cb: P,
    user_cancel_flag: &AtomicBool,
) -> Result<ExportSummary>
where
    P: Fn(ProgressEvent) + Sync,
{
    let ffmpeg = find_ffmpeg()?;
    export_digest_with_hooks(
        ordered_matches,
        slots,
        cfg,
        ffmpeg.as_os_str(),
        progress_cb,
        user_cancel_flag,
        |req, partial, progress, fallback, cancel| {
            run_export_into_partial(req, partial, progress, fallback, cancel)
        },
        |args, cwd, dur, progress, cancel| {
            run_single_attempt_in_dir(args, Some(cwd), dur, progress, cancel)
        },
    )
}
