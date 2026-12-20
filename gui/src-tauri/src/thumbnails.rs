use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::OnceLock;

use futures::future::join_all;
use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio::sync::Semaphore;

use crate::error::AppError;
use crate::process_util;


/// Process-global cap on concurrent thumbnail ffmpeg jobs. Previously a fresh
/// Semaphore::new(4) was created inside generate_match_thumbnails on each invoke,
/// so N matches each spawned up to 4 ffmpeg => up to 4N concurrent (audit P2-21).
/// A single static semaphore bounds the whole screen to 4 at a time.
static THUMBNAIL_SEMAPHORE: OnceLock<Semaphore> = OnceLock::new();

fn thumbnail_semaphore() -> &'static Semaphore {
    THUMBNAIL_SEMAPHORE.get_or_init(|| Semaphore::new(4))
}


/// #465 -- per-candidate thumbnail entry returned to the GUI.
///
/// `t_seconds` is the absolute timestamp (seconds from video start) where the
/// thumbnail was extracted; `file_path` is an absolute path to the cached
/// WebP file the frontend can read (via tauri_plugin_fs) or serve via the
/// video HTTP server in a later iteration.
#[derive(Debug, Serialize, specta::Type)]
pub struct ThumbnailEntry {
    pub t_seconds: f64,
    pub file_path: String,
}

/// #465 -- stable per-video cache key derived from the absolute path and the
/// file's last-modified time. Recreating the same video (even at the same
/// path) yields a different hash because mtime changes, forcing a fresh
/// thumbnail cache and preventing stale frames from being served.
fn compute_video_cache_hash(video_path: &Path, mtime_ms: u64) -> String {
    let mut hasher = Sha256::new();
    let key = format!("{}:{}", video_path.display(), mtime_ms);
    hasher.update(key.as_bytes());
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest.iter() {
        hex.push_str(&format!("{:02x}", byte));
    }
    hex
}

/// #465 -- resolve `<install dir>/cache/<video_hash>/thumbs/`.
///
/// Returns the path without creating it; callers that intend to write thumbs
/// are responsible for `create_dir_all`.
///
/// PR #655 Round 2: relocated from `~/.allaganeye/cache/...` to the exe
/// directory to match the Portable ZIP philosophy already adopted by
/// `recent.json` (#571). Tool deletion = folder deletion = no leftover
/// state in the user profile. Production = `<bundle install dir>/cache/...`,
/// dev = `target/debug/cache/...` (gitignored).
fn thumb_cache_dir(video_hash: &str) -> Result<PathBuf, AppError> {
    let exe = std::env::current_exe().map_err(|e| {
        AppError::new(
            "path.install_dir_unresolved",
            format!("failed to resolve current_exe: {}", e),
        )
        .with_default_hint()
    })?;
    let dir = exe.parent().ok_or_else(|| {
        AppError::new(
            "path.install_dir_unresolved",
            format!("current_exe has no parent: {}", exe.display()),
        )
        .with_default_hint()
    })?;
    Ok(dir.join("cache").join(video_hash).join("thumbs"))
}

/// #465 -- compute the evenly-spaced timestamps for a given boundary window.
///
/// Produces `count` samples covering
/// `[boundary - window_seconds, boundary + window_seconds]`, clamped at 0.
/// Pulled out for unit testing (no ffmpeg involvement).
fn compute_candidate_timestamps(
    boundary_t_seconds: f64,
    window_seconds: f64,
    count: u32,
) -> Vec<f64> {
    if count == 0 {
        return Vec::new();
    }
    if count == 1 {
        return vec![boundary_t_seconds.max(0.0)];
    }
    let start = boundary_t_seconds - window_seconds;
    let end = boundary_t_seconds + window_seconds;
    let step = (end - start) / f64::from(count - 1);
    let mut out = Vec::with_capacity(count as usize);
    for i in 0..count {
        let t = start + step * f64::from(i);
        out.push(t.max(0.0));
    }
    out
}

/// #465 -- filesystem-safe token for a single cached thumbnail.
///
/// Format: `match{match_index:03}_t{timestamp_ms}` so the filename carries
/// enough context to debug cache entries by eye (e.g. `match003_t452500`).
fn thumb_token(match_index: u32, t_seconds: f64) -> String {
    let t_ms = (t_seconds * 1000.0).round() as i64;
    let t_ms = t_ms.max(0) as u64;
    format!("match{:03}_t{}", match_index, t_ms)
}

/// #465 -- generate (or reuse cached) thumbnails for a match boundary window.
///
/// Spawns `ffmpeg` per missing frame with bounded concurrency. Returns one
/// entry per requested timestamp in order; any ffmpeg failure aborts the
/// whole call so the caller never sees a partially populated list.
#[tauri::command]
pub async fn generate_match_thumbnails(
    video_path: String,
    match_index: u32,
    boundary_t_seconds: f64,
    window_seconds: f64,
    count: u32,
) -> Result<Vec<ThumbnailEntry>, AppError> {
    let video = PathBuf::from(&video_path);
    if !video.exists() {
        return Err(AppError::new(
            "io.file_not_found",
            format!("video file not found: {}", video.display()),
        )
        .with_default_hint());
    }
    let meta = fs::metadata(&video).map_err(|e| {
        AppError::new(
            "io.read_failed",
            format!("stat failed ({}): {}", video.display(), e),
        )
        .with_default_hint()
    })?;
    let mtime_ms = meta
        .modified()
        .map_err(|e| {
            AppError::new(
                "io.read_failed",
                format!("mtime failed ({}): {}", video.display(), e),
            )
            .with_default_hint()
        })?
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .map_err(|e| {
            AppError::new(
                "io.read_failed",
                format!("mtime before epoch ({}): {}", video.display(), e),
            )
            .with_default_hint()
        })?;
    let canonical = fs::canonicalize(&video).map_err(|e| {
        AppError::new(
            "io.read_failed",
            format!("canonicalize failed ({}): {}", video.display(), e),
        )
        .with_default_hint()
    })?;

    let video_hash = compute_video_cache_hash(&canonical, mtime_ms);
    let cache_dir = thumb_cache_dir(&video_hash)?;
    fs::create_dir_all(&cache_dir).map_err(|e| {
        AppError::new(
            "io.write_failed",
            format!("create cache dir {} failed: {}", cache_dir.display(), e),
        )
        .with_default_hint()
    })?;

    let timestamps = compute_candidate_timestamps(boundary_t_seconds, window_seconds, count);

    let mut tasks = Vec::with_capacity(timestamps.len());
    for t in timestamps.iter().copied() {
        let token = thumb_token(match_index, t);
        let out_path = cache_dir.join(format!("{}.webp", token));
        let video_for_task = canonical.clone();
        tasks.push(async move {
            // #834 -- acquire from the process-global semaphore so concurrency is
            // bounded across the whole screen, not per-invoke.
            let _permit = thumbnail_semaphore().acquire().await.map_err(|e| {
                AppError::new("internal.error", format!("semaphore closed: {}", e))
                    .with_default_hint()
            })?;
            ensure_thumbnail_exists(&video_for_task, t, &out_path).await?;
            Ok::<ThumbnailEntry, AppError>(ThumbnailEntry {
                t_seconds: t,
                file_path: out_path.to_string_lossy().to_string(),
            })
        });
    }

    let results = join_all(tasks).await;
    let mut entries = Vec::with_capacity(results.len());
    for r in results {
        entries.push(r?);
    }
    Ok(entries)
}

/// #465 -- spawn ffmpeg to materialise a single thumbnail unless the cache
/// file is already present and non-empty. On any non-zero exit, the stderr
/// is folded into the returned error so the GUI can surface it.
async fn ensure_thumbnail_exists(
    video_path: &Path,
    t_seconds: f64,
    out_path: &Path,
) -> Result<(), AppError> {
    if let Ok(meta) = fs::metadata(out_path) {
        if meta.is_file() && meta.len() > 0 {
            return Ok(());
        }
    }
    if let Some(parent) = out_path.parent() {
        if !parent.exists() {
            fs::create_dir_all(parent).map_err(|e| {
                AppError::new(
                    "io.write_failed",
                    format!("create dir {} failed: {}", parent.display(), e),
                )
                .with_default_hint()
            })?;
        }
    }

    let t_arg = format!("{:.3}", t_seconds.max(0.0));
    let mut cmd = tokio::process::Command::new("ffmpeg");
    cmd.arg("-y")
        .arg("-ss")
        .arg(&t_arg)
        .arg("-i")
        .arg(video_path)
        .arg("-frames:v")
        .arg("1")
        .arg("-vf")
        .arg("scale=160:90")
        .arg("-q:v")
        .arg("80")
        .arg("-f")
        .arg("webp")
        .arg("-loglevel")
        .arg("error")
        .arg(out_path);
    process_util::apply_no_window(&mut cmd);
    let output = cmd.output().await.map_err(|e| {
        AppError::new(
            "subprocess.spawn_failed",
            format!("spawn ffmpeg failed at t={}: {}", t_arg, e),
        )
        .with_default_hint()
    })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(AppError::new(
            "subprocess.exit_failed",
            format!(
                "ffmpeg failed at t={} (exit={:?}): {}",
                t_arg,
                output.status.code(),
                stderr.trim()
            ),
        )
        .with_default_hint());
    }
    Ok(())
}

/// #645 -- response payload of `extract_brightness_window`. `samples` is the
/// per-frame average brightness in `[0.0, 255.0]` (gray plane byte averaged
/// across a 320x180 downscaled frame). `t_start` / `t_end` / `fps` echo the
/// **requested** values so the frontend can correlate the response with the
/// issuing FrameStrip overlay call site without trusting only the call ordering.
///
/// Note on the `t_start` echo: if the request had `t_start < 0` the helper
/// clamps the ffmpeg `-ss` argument to `0.0`, but the response still echoes
/// the original (negative) `t_start`. PreviewScreen passes the active
/// editing position (currentT) minus 3 seconds, so this only matters for
/// boundaries within the first 3 seconds of a video (rare for FL matches).
/// Consumers that may receive `t_start < 0` should treat the actual sample
/// window as `[max(0.0, t_start), t_end]`.
#[derive(Debug, Clone, Serialize, specta::Type)]
pub struct BrightnessWindow {
    pub samples: Vec<f64>,
    pub t_start: f64,
    pub t_end: f64,
    pub fps: f64,
}

/// #645 -- extract per-frame average brightness for a `[t_start, t_end]`
/// window of `video_path` at the requested `fps`. Used by the PreviewScreen
/// FrameStrip brightness overlay (±3s zoom around currentT): the frontend
/// invokes this on selectedMatch / currentT change (200ms debounced) and
/// renders the returned `samples` as a semi-transparent SVG overlay
/// (waveform + threshold + blackout band) on top of the candidate frame
/// thumbnails.
///
/// **Why on-demand instead of reading `metadata.brightness_samples`**:
/// the existing pipeline-wide samples cap at 512 for the entire video,
/// which is too sparse for a ±3s zoom (we need ~60 samples in 6 s).
/// Sampling on demand at 10 fps gives the right density without bloating
/// `metadata.json`.
///
/// **ffmpeg invocation**: `ffmpeg -ss {t_start} -i {video} -t {dur}
/// -vf fps={fps},scale=320:180,format=gray -f rawvideo -`. stdout is a
/// concatenation of `320 * 180 = 57600`-byte gray frames; we average each
/// frame's bytes to a single `f64`. Any trailing partial frame (stdout len
/// not a multiple of `FRAME_BYTES`) is implicitly dropped by the integer
/// chunk iteration.
///
/// `pub` (not `pub(crate)`) so the integration test under
/// `gui/src-tauri/tests/extract_brightness_window.rs` can invoke this
/// helper directly without going through the Tauri command runtime. The
/// Tauri command `extract_brightness_window` below stays private and is
/// registered via `tauri::generate_handler!`.
pub async fn extract_brightness_window_impl(
    video_path: String,
    t_start: f64,
    t_end: f64,
    fps: f64,
) -> Result<BrightnessWindow, AppError> {
    const WIDTH: usize = 320;
    const HEIGHT: usize = 180;
    const FRAME_BYTES: usize = WIDTH * HEIGHT; // 57600

    let t_start_clamped = t_start.max(0.0);
    let duration = (t_end - t_start_clamped).max(0.0);
    let ss_arg = format!("{:.3}", t_start_clamped);
    let dur_arg = format!("{:.3}", duration);
    let fps_arg = format!("{}", fps);
    let vf_arg = format!("fps={fps_arg},scale={WIDTH}:{HEIGHT},format=gray");

    let mut cmd = tokio::process::Command::new("ffmpeg");
    cmd.arg("-ss")
        .arg(&ss_arg)
        .arg("-i")
        .arg(&video_path)
        .arg("-t")
        .arg(&dur_arg)
        .arg("-vf")
        .arg(&vf_arg)
        .arg("-f")
        .arg("rawvideo")
        .arg("-loglevel")
        .arg("error")
        .arg("-")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    process_util::apply_no_window(&mut cmd);
    let output = cmd.output().await.map_err(|e| {
        AppError::new(
            "subprocess.spawn_failed",
            format!("ffmpeg spawn failed: {e}"),
        )
        .with_default_hint()
    })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(AppError::new(
            "subprocess.exit_failed",
            format!(
                "ffmpeg failed (exit {:?}) extracting brightness window [{}, {}] @ {} fps: {}",
                output.status.code(),
                ss_arg,
                t_end,
                fps_arg,
                stderr.trim()
            ),
        )
        .with_default_hint());
    }

    let samples: Vec<f64> = output
        .stdout
        .chunks_exact(FRAME_BYTES)
        .map(|frame| {
            let sum: u64 = frame.iter().map(|&b| b as u64).sum();
            sum as f64 / FRAME_BYTES as f64
        })
        .collect();

    Ok(BrightnessWindow {
        samples,
        t_start,
        t_end,
        fps,
    })
}

/// #645 -- Tauri command wrapper around `extract_brightness_window_impl`.
/// Private; surface to the frontend through `tauri::generate_handler!` only.
#[tauri::command]
pub async fn extract_brightness_window(
    video_path: String,
    t_start: f64,
    t_end: f64,
    fps: f64,
) -> Result<BrightnessWindow, AppError> {
    extract_brightness_window_impl(video_path, t_start, t_end, fps).await
}


#[cfg(test)]
mod tests {
    use super::*;

    // #834 (P2-21) -- thumbnail semaphore は process-global な 1 インスタンスで、
    // 並列上限 4 が画面全体に効く (修正前は invoke ごとに別 Semaphore::new(4) で
    // 4N 並列。audit P2-21)。本 test が suite 内で唯一 permit を取得する。
    #[tokio::test]
    async fn thumbnail_semaphore_caps_concurrency_at_4_globally() {
        let a = thumbnail_semaphore() as *const Semaphore;
        let b = thumbnail_semaphore() as *const Semaphore;
        assert_eq!(a, b, "one process-global semaphore, not per-invoke");
        let s = thumbnail_semaphore();
        assert_eq!(s.available_permits(), 4);
        let permits: Vec<_> = (0..4).map(|_| s.try_acquire().unwrap()).collect();
        assert!(
            s.try_acquire().is_err(),
            "5th concurrent thumbnail must be capped"
        );
        drop(permits);
        assert_eq!(s.available_permits(), 4);
    }


    /// #465 -- same path + same mtime must produce the same hash across
    /// invocations (cache hits rely on this).
    #[test]
    fn compute_video_cache_hash_is_deterministic() {
        let path = Path::new("C:/videos/sample.mp4");
        let h1 = compute_video_cache_hash(path, 1_700_000_000_000);
        let h2 = compute_video_cache_hash(path, 1_700_000_000_000);
        assert_eq!(h1, h2);
        assert_eq!(h1.len(), 64, "SHA256 hex is 64 chars");
    }

    /// #465 -- mtime deltas invalidate the cache so re-encoded videos at the
    /// same path never serve stale thumbnails.
    #[test]
    fn compute_video_cache_hash_changes_with_mtime() {
        let path = Path::new("C:/videos/sample.mp4");
        let h1 = compute_video_cache_hash(path, 1_700_000_000_000);
        let h2 = compute_video_cache_hash(path, 1_700_000_000_001);
        assert_ne!(h1, h2);
    }

    /// #465 -- different paths never collide, even with identical mtimes.
    #[test]
    fn compute_video_cache_hash_changes_with_path() {
        let mtime = 1_700_000_000_000u64;
        let h1 = compute_video_cache_hash(Path::new("C:/videos/a.mp4"), mtime);
        let h2 = compute_video_cache_hash(Path::new("C:/videos/b.mp4"), mtime);
        assert_ne!(h1, h2);
    }

    /// #465 / PR #655 Round 2 -- `thumb_cache_dir` must place the hash
    /// segment and the literal `thumbs` leaf under `<install dir>/cache/`.
    /// We check path components to stay OS-separator-agnostic. Relocated
    /// from `~/.allaganeye/cache/...` to the exe directory in PR #655 Round
    /// 2 (Portable ZIP philosophy).
    #[test]
    fn thumb_cache_dir_includes_hash_and_thumbs_suffix() {
        let hash = "deadbeef".repeat(8); // 64 chars like a real digest
        let dir = thumb_cache_dir(&hash).unwrap();
        let components: Vec<String> = dir
            .components()
            .map(|c| c.as_os_str().to_string_lossy().to_string())
            .collect();
        // Must end with ... / cache / <hash> / thumbs (no `.allaganeye`
        // segment anymore — it lives next to the exe now).
        let n = components.len();
        assert!(n >= 3, "path too short: {:?}", components);
        assert_eq!(components[n - 1], "thumbs");
        assert_eq!(components[n - 2], hash);
        assert_eq!(components[n - 3], "cache");
        // Sanity: the dir must be sibling-of-exe, so its parent of
        // `cache` should match the exe's parent.
        let exe = std::env::current_exe().unwrap();
        let exe_parent = exe.parent().unwrap();
        let cache_parent = dir
            .ancestors()
            .nth(3) // dir / thumbs / hash / cache → exe parent
            .expect("cache parent");
        assert_eq!(cache_parent, exe_parent);
    }

    /// #465 -- timestamp grid is centred on the boundary, spans the full
    /// window, and contains exactly `count` samples.
    #[test]
    fn compute_candidate_timestamps_centres_window() {
        let ts = compute_candidate_timestamps(100.0, 2.0, 5);
        assert_eq!(ts.len(), 5);
        assert!((ts[0] - 98.0).abs() < 1e-9);
        assert!((ts[2] - 100.0).abs() < 1e-9);
        assert!((ts[4] - 102.0).abs() < 1e-9);
    }

    /// #465 -- the grid must never produce negative timestamps (ffmpeg
    /// rejects `-ss <0`); clamp at 0.
    #[test]
    fn compute_candidate_timestamps_clamps_below_zero() {
        let ts = compute_candidate_timestamps(1.0, 3.0, 5);
        for t in &ts {
            assert!(*t >= 0.0, "negative t: {}", t);
        }
        assert!((ts[0] - 0.0).abs() < 1e-9);
    }

    /// #465 -- single-sample requests return exactly the boundary.
    #[test]
    fn compute_candidate_timestamps_single_sample() {
        let ts = compute_candidate_timestamps(42.5, 1.0, 1);
        assert_eq!(ts, vec![42.5]);
    }

    /// #465 -- the token format carries the match index (3-digit pad) and
    /// the ms timestamp so cached files are self-describing.
    #[test]
    fn thumb_token_formats_index_and_ms() {
        assert_eq!(thumb_token(3, 452.5), "match003_t452500");
        assert_eq!(thumb_token(0, 0.0), "match000_t0");
        assert_eq!(thumb_token(999, 1.001), "match999_t1001");
    }

}
