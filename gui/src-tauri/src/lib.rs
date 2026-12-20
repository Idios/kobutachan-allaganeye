use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::{
    extract::{Path as AxumPath, State},
    http::StatusCode,
    response::IntoResponse,
    routing::get,
    Router,
};
use futures::future::join_all;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tauri::{Emitter, Manager};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::{Mutex, Semaphore};
use tower_http::services::ServeFile;
use uuid::Uuid;

mod error;
mod integrity;
mod logging;
mod process_util;

use error::AppError;

/// #465 -- per-token mapping from opaque UUID to absolute video file path.
///
/// Shared between the axum server's handler state and the Tauri commands so
/// that `register_video` can insert and the handler can look up without
/// copying the whole map each request.
type TokenMap = Arc<Mutex<HashMap<Uuid, PathBuf>>>;

/// #465 -- process-global video-server handle.
///
/// Holds the bound port (`None` until the first `register_video` call starts
/// the server) and the shared token map. Wrapped in a `tokio::sync::Mutex`
/// so multiple concurrent Tauri async commands can await it safely.
struct VideoServer {
    port: Option<u16>,
    tokens: TokenMap,
}

impl VideoServer {
    fn new() -> Self {
        Self {
            port: None,
            tokens: Arc::new(Mutex::new(HashMap::new())),
        }
    }
}

static VIDEO_SERVER: OnceLock<Mutex<VideoServer>> = OnceLock::new();

fn video_server() -> &'static Mutex<VideoServer> {
    VIDEO_SERVER.get_or_init(|| Mutex::new(VideoServer::new()))
}

/// Strip a leading UTF-8 BOM (U+FEFF / bytes EF BB BF) so serde_json::from_str
/// accepts files an editor saved with one. serde_json rejects a BOM with
/// "expected value" (audit P2-19); metadata.json hand-edited on Windows
/// commonly carries one. Returns the input unchanged when no BOM is present.
fn strip_bom(s: &str) -> &str {
    s.strip_prefix('\u{FEFF}').unwrap_or(s)
}

/// #465 -- payload returned to the GUI from `register_video`.
///
/// The frontend sets `url` as the `<video>` element's `src` and keeps `token`
/// around in case it later needs to unregister the file (future feature).
#[derive(Debug, Serialize)]
pub struct RegisteredVideo {
    pub url: String,
    pub token: String,
}

#[tauri::command]
async fn load_metadata(path: String) -> Result<Value, AppError> {
    load_metadata_sync(&PathBuf::from(&path))
}

fn load_metadata_sync(meta_path: &Path) -> Result<Value, AppError> {
    if !meta_path.exists() {
        return Err(AppError::new(
            "io.file_not_found",
            format!("metadata file not found: {}", meta_path.display()),
        )
        .with_default_hint());
    }
    let content = fs::read_to_string(meta_path).map_err(|e| {
        AppError::new(
            "io.read_failed",
            format!("read failed ({}): {}", meta_path.display(), e),
        )
        .with_default_hint()
    })?;
    let value: Value = serde_json::from_str(strip_bom(&content)).map_err(|e| {
        AppError::new(
            "parse.json_invalid",
            format!("invalid JSON in {}: {}", meta_path.display(), e),
        )
        .with_default_hint()
    })?;
    if !value.is_object() {
        return Err(AppError::new(
            "parse.schema_invalid",
            format!(
                "metadata file {} root must be a JSON object",
                meta_path.display()
            ),
        )
        .with_default_hint());
    }
    Ok(value)
}

/// #514 — return the mtime (ms since epoch) of an existing metadata file,
/// or `None` when the file is missing. Used by the GUI to detect external
/// modifications between load and apply.
#[tauri::command]
async fn get_metadata_mtime(path: String) -> Result<Option<u64>, AppError> {
    Ok(file_mtime_ms(&PathBuf::from(&path)))
}

fn file_mtime_ms(path: &Path) -> Option<u64> {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t: SystemTime| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
}

#[tauri::command]
async fn apply_changes(
    path: String,
    metadata: Value,
    expected_mtime_ms: Option<u64>,
) -> Result<u64, AppError> {
    let meta_path = PathBuf::from(&path);
    apply_changes_sync(&meta_path, &metadata, expected_mtime_ms)?;
    file_mtime_ms(&meta_path).ok_or_else(|| {
        AppError::new(
            "io.read_failed",
            format!(
                "apply succeeded but could not read post-write mtime: {}",
                meta_path.display()
            ),
        )
        .with_default_hint()
    })
}

/// #517 — persist the in-memory edit buffer as `metadata.draft.json` next to
/// the live `metadata.json`. Survives WebView reloads and app crashes.
#[tauri::command]
async fn save_draft(path: String, draft: Value) -> Result<(), AppError> {
    save_draft_sync(&PathBuf::from(&path), &draft)
}

/// #517 — reload the draft buffer if one exists. Returns `None` when no
/// draft is on disk (fresh session or post-apply state).
#[tauri::command]
async fn load_draft(path: String) -> Result<Option<Value>, AppError> {
    load_draft_sync(&PathBuf::from(&path))
}

/// #517 — delete the draft file. Called after a successful `apply` so a
/// restart doesn't re-prompt about stale edits.
#[tauri::command]
async fn clear_draft(path: String) -> Result<(), AppError> {
    clear_draft_sync(&PathBuf::from(&path))
}

fn draft_path_for(meta_path: &Path) -> Result<PathBuf, AppError> {
    let parent = meta_path.parent().ok_or_else(|| {
        AppError::new(
            "validation.path_invalid",
            format!("metadata path has no parent: {}", meta_path.display()),
        )
        .with_default_hint()
    })?;
    Ok(parent.join("metadata.draft.json"))
}

fn save_draft_sync(meta_path: &Path, draft: &Value) -> Result<(), AppError> {
    let draft_path = draft_path_for(meta_path)?;
    write_metadata_atomic(&draft_path, draft)
}

fn load_draft_sync(meta_path: &Path) -> Result<Option<Value>, AppError> {
    let draft_path = draft_path_for(meta_path)?;
    if !draft_path.exists() {
        return Ok(None);
    }
    let content = fs::read_to_string(&draft_path).map_err(|e| {
        AppError::new(
            "io.read_failed",
            format!("read draft failed ({}): {}", draft_path.display(), e),
        )
        .with_default_hint()
    })?;
    let value: Value = serde_json::from_str(strip_bom(&content)).map_err(|e| {
        AppError::new(
            "parse.json_invalid",
            format!("invalid JSON in draft {}: {}", draft_path.display(), e),
        )
        .with_default_hint()
    })?;
    Ok(Some(value))
}

fn clear_draft_sync(meta_path: &Path) -> Result<(), AppError> {
    let draft_path = draft_path_for(meta_path)?;
    if !draft_path.exists() {
        // Nothing to clear — treat as success so callers don't have to
        // special-case the post-apply no-draft state.
        return Ok(());
    }
    fs::remove_file(&draft_path).map_err(|e| {
        AppError::new(
            "io.delete_failed",
            format!("remove draft failed ({}): {}", draft_path.display(), e),
        )
        .with_default_hint()
    })
}

/// #516 — atomically restore metadata.json from the first-Apply backup.
#[tauri::command]
async fn restore_from_original(path: String) -> Result<(), AppError> {
    restore_from_original_sync(&PathBuf::from(&path))
}

fn restore_from_original_sync(meta_path: &Path) -> Result<(), AppError> {
    let parent = meta_path.parent().ok_or_else(|| {
        AppError::new(
            "validation.path_invalid",
            format!("metadata path has no parent: {}", meta_path.display()),
        )
        .with_default_hint()
    })?;
    let original_path = parent.join("metadata.original.json");
    if !original_path.exists() {
        return Err(AppError::new(
            "io.file_not_found",
            format!("no backup to restore: {}", original_path.display()),
        )
        .with_default_hint());
    }
    let content = fs::read_to_string(&original_path).map_err(|e| {
        AppError::new(
            "io.read_failed",
            format!("read backup failed ({}): {}", original_path.display(), e),
        )
        .with_default_hint()
    })?;
    let value: Value = serde_json::from_str(strip_bom(&content)).map_err(|e| {
        AppError::new(
            "parse.json_invalid",
            format!("parse backup failed ({}): {}", original_path.display(), e),
        )
        .with_default_hint()
    })?;
    write_metadata_atomic(meta_path, &value)
}

/// #516 — report whether a metadata.original.json exists next to the active
/// metadata.json. Used by the GUI to enable/disable the [元に戻す] button.
#[tauri::command]
async fn check_backup_exists(path: String) -> Result<bool, AppError> {
    let meta_path = PathBuf::from(&path);
    let parent = meta_path.parent().ok_or_else(|| {
        AppError::new(
            "validation.path_invalid",
            format!("metadata path has no parent: {}", meta_path.display()),
        )
        .with_default_hint()
    })?;
    Ok(parent.join("metadata.original.json").exists())
}

/// #571 — single entry of the recent-videos history persisted at
/// `<install dir>/recent.json` (relocated from `<home>/.allaganeye/` in
/// PR #655 Round 2; resolution logic lives in `recent_path()`).
///
/// `path` is the absolute file path with the Windows extended-length `\\?\`
/// prefix already stripped (see `setSelectedVideoPath` on the TS side).
/// `mtime_ms` is the file's last-modified timestamp at insert time; the GUI
/// uses it to decide whether the cached `recent.json` entry still points at
/// the same content (subsequent edits to the same path bump mtime). The GUI
/// re-checks `Path::exists` on every load so deleted files are surfaced as
/// "not found" without us having to prune them eagerly.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RecentEntry {
    pub path: String,
    #[serde(rename = "fileName")]
    pub file_name: String,
    #[serde(rename = "sizeBytes")]
    pub size_bytes: u64,
    #[serde(rename = "mtimeMs")]
    pub mtime_ms: u64,
    #[serde(rename = "addedAtMs")]
    pub added_at_ms: u64,
}

const RECENT_LIMIT: usize = 10;

/// #571 — strip the Windows extended-length path prefix (`\\?\` / `\\?\UNC\`).
///
/// Tauri's dialog and drag-drop sometimes hand back paths with the `\\?\`
/// prefix (Win32's "long path" form). Storing those verbatim makes the UI
/// inconsistent with normal `E:\…` rendering and breaks naive consumers
/// (e.g. `Path::exists` mis-resolution noted in PR #655 review). This
/// mirrors the TS-side `stripExtendedPathPrefix` (`gui/src/utils/path.ts`)
/// so both the recent-list (`add_recent`) and the export output dir
/// (`ExportScreen.handlePickDir`) end up with the same canonical form.
fn strip_extended_path_prefix(p: &str) -> String {
    if let Some(rest) = p.strip_prefix("\\\\?\\UNC\\") {
        format!("\\\\{}", rest)
    } else if let Some(rest) = p.strip_prefix("\\\\?\\") {
        rest.to_string()
    } else {
        p.to_string()
    }
}

/// #571 — resolve `<install dir>/recent.json` without creating it.
///
/// PR #655 Round 2 review: keep the recent-videos history alongside the
/// executable so the tool is fully self-contained — Portable ZIP philosophy
/// (extract = install, delete = uninstall, no leftover state in the user
/// profile). Production = `<bundle install dir>/recent.json`, dev =
/// `target/debug/recent.json` (gitignored). The same review also moved the
/// thumbnail cache (`thumb_cache_dir`, #465) to `<install dir>/cache/`
/// for the same philosophy.
fn recent_path() -> Result<PathBuf, AppError> {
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
    Ok(dir.join("recent.json"))
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// #571 — load the persisted history. Returns an empty vec when the file is
/// missing (fresh install) or when the JSON cannot be parsed (treat corrupt
/// state as empty rather than blocking the drop screen).
fn read_recent_sync(path: &Path) -> Vec<RecentEntry> {
    if !path.exists() {
        return Vec::new();
    }
    let Ok(content) = fs::read_to_string(path) else {
        return Vec::new();
    };
    serde_json::from_str::<Vec<RecentEntry>>(strip_bom(&content)).unwrap_or_default()
}

/// #571 — normalize a path string for the recent-list dedup key.
///
/// Two paths point at the same file on Windows when they differ only in
/// (a) letter case (`E:\` ≡ `e:\`) or (b) directory separator (`/` vs `\`,
/// the Tauri dialog usually returns `\` while D&D fixtures and CLI handoff
/// can produce `/`). We collapse both so the dedup logic doesn't miss
/// either form. Stays a private helper because the persisted entry keeps
/// the original separators — only the comparison key is normalized.
fn normalize_path_key(p: &str) -> String {
    p.to_lowercase().replace('/', "\\")
}

/// #571 — push `entry` to the front of the history, dedup by `path`, and
/// truncate to `RECENT_LIMIT`. Returns the post-write list so the caller
/// (Zustand store) can mirror it without an extra `read_recent` round trip.
fn add_recent_sync(path: &Path, entry: RecentEntry) -> Result<Vec<RecentEntry>, AppError> {
    let mut list = read_recent_sync(path);
    // Dedup via `normalize_path_key` (case-insensitive + separator-insensitive).
    // The drop happens before we push so the new entry's mtime / addedAt
    // overwrite the stale ones — selecting an existing recent moves it to
    // the top with refreshed metadata.
    let key = normalize_path_key(&entry.path);
    list.retain(|e| normalize_path_key(&e.path) != key);
    list.insert(0, entry);
    list.truncate(RECENT_LIMIT);
    write_recent_atomic(path, &list)?;
    Ok(list)
}

/// #571 — wipe the history (used by the GUI's "履歴をクリア" affordance and
/// by tests). Treats "file already absent" as success so callers don't have
/// to special-case the fresh-install state.
fn clear_recent_sync(path: &Path) -> Result<(), AppError> {
    if !path.exists() {
        return Ok(());
    }
    fs::remove_file(path).map_err(|e| {
        AppError::new(
            "io.delete_failed",
            format!("remove recent.json failed ({}): {}", path.display(), e),
        )
        .with_default_hint()
    })
}

fn write_recent_atomic(path: &Path, list: &[RecentEntry]) -> Result<(), AppError> {
    let parent = path.parent().ok_or_else(|| {
        AppError::new(
            "validation.path_invalid",
            format!("recent path has no parent: {}", path.display()),
        )
        .with_default_hint()
    })?;
    if !parent.exists() {
        fs::create_dir_all(parent).map_err(|e| {
            AppError::new(
                "io.write_failed",
                format!("create dir {} failed: {}", parent.display(), e),
            )
            .with_default_hint()
        })?;
    }
    let mut tmp_path = path.to_path_buf();
    let tmp_name = match path.file_name() {
        Some(n) => format!("{}.tmp", n.to_string_lossy()),
        None => {
            return Err(AppError::new(
                "validation.path_invalid",
                format!("recent path has no file name: {}", path.display()),
            )
            .with_default_hint())
        }
    };
    tmp_path.set_file_name(tmp_name);
    let serialized = serde_json::to_string_pretty(list).map_err(|e| {
        AppError::new(
            "parse.json_serialize_failed",
            format!("serialize recent failed: {}", e),
        )
        .with_default_hint()
    })?;
    fs::write(&tmp_path, serialized).map_err(|e| {
        AppError::new(
            "io.write_failed",
            format!("write tmp {} failed: {}", tmp_path.display(), e),
        )
        .with_default_hint()
    })?;
    if let Err(e) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(AppError::new(
            "io.write_failed",
            format!(
                "rename {} -> {} failed: {}",
                tmp_path.display(),
                path.display(),
                e
            ),
        )
        .with_default_hint());
    }
    Ok(())
}

/// #571 — drop entries whose backing file no longer exists.
///
/// PR #655 review (Round 2): the original design rendered missing entries
/// as grey-out + click → toast. The user feedback simplified that to "if
/// the file is gone, just drop it from the list" — so this prune runs on
/// every read and on every add. The cost is O(RECENT_LIMIT) `exists()`
/// syscalls per command which is negligible at the 10-item cap.
fn prune_missing(entries: Vec<RecentEntry>) -> Vec<RecentEntry> {
    entries
        .into_iter()
        .filter(|e| Path::new(&e.path).exists())
        .collect()
}

#[tauri::command]
async fn read_recent() -> Result<Vec<RecentEntry>, AppError> {
    let path = recent_path()?;
    let raw = read_recent_sync(&path);
    let original_len = raw.len();
    let pruned = prune_missing(raw);
    // Persist the prune so the user's `recent.json` doesn't keep accreting
    // dead entries — but only when something actually changed, to avoid
    // pointless mtime bumps on idle reads.
    if pruned.len() != original_len {
        write_recent_atomic(&path, &pruned)?;
    }
    Ok(pruned)
}

#[tauri::command]
async fn add_recent(path: String) -> Result<Vec<RecentEntry>, AppError> {
    let video_path = PathBuf::from(&path);
    if !video_path.exists() {
        return Err(AppError::new(
            "io.file_not_found",
            format!("file not found: {}", video_path.display()),
        )
        .with_default_hint());
    }
    let meta = fs::metadata(&video_path).map_err(|e| {
        AppError::new(
            "io.read_failed",
            format!("stat failed ({}): {}", video_path.display(), e),
        )
        .with_default_hint()
    })?;
    let size_bytes = meta.len();
    let mtime_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    // PR #655 review (Round 2): strip the Windows `\\?\` extended-length
    // prefix before persisting. Tauri dialogs/drag-drop hand it to us but
    // the rest of the app (UI display, dedup, downstream consumers) wants
    // the canonical form. Mirrors `stripExtendedPathPrefix` on the TS side.
    let canonical_path = strip_extended_path_prefix(&path);
    let file_name = video_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| canonical_path.clone());
    let entry = RecentEntry {
        path: canonical_path,
        file_name,
        size_bytes,
        mtime_ms,
        added_at_ms: now_ms(),
    };
    let recent_p = recent_path()?;
    add_recent_with_prune(&recent_p, entry)
}

/// PR #655 Round 4 — wrapper around `add_recent_sync` that also prunes
/// stale neighbors before returning.
///
/// Round 3 verification surfaced a bug: when the user dragged in a fresh
/// video while the existing list already contained an entry whose file had
/// been moved/deleted, the stale neighbor stuck around. `read_recent`
/// pruned on every call but `add_recent` only called the un-pruned
/// `add_recent_sync`, so the just-returned list was the only thing the
/// frontend's `recentStore.add` saw — and it kept the stale entry.
///
/// Splitting the prune into a thin wrapper keeps the pure
/// `add_recent_sync` testable with synthetic paths (the existing 8 tests
/// use `make_recent_entry("E:\\videos\\a.mkv", …)` paths that don't exist
/// on disk; pruning inside `add_recent_sync` would empty the list out
/// from under them). The just-inserted entry is guaranteed to exist
/// (`add_recent` checks at the top), so it survives the prune.
fn add_recent_with_prune(path: &Path, entry: RecentEntry) -> Result<Vec<RecentEntry>, AppError> {
    let inserted = add_recent_sync(path, entry)?;
    let initial_len = inserted.len();
    let pruned = prune_missing(inserted);
    if pruned.len() != initial_len {
        write_recent_atomic(path, &pruned)?;
    }
    Ok(pruned)
}

#[tauri::command]
async fn clear_recent() -> Result<(), AppError> {
    clear_recent_sync(&recent_path()?)
}

/// #465 -- register a video file with the local HTTP server and return a
/// playback URL for the GUI's `<video>` element.
///
/// Starts the axum server lazily on the first call (subsequent calls reuse
/// the same bound port). The returned URL has the form
/// `http://127.0.0.1:{port}/video/{token}` and is only reachable from the
/// same machine; the server binds exclusively to 127.0.0.1.
#[tauri::command]
async fn register_video(path: String) -> Result<RegisteredVideo, AppError> {
    let file_path = PathBuf::from(&path);
    let canonical = validate_video_path(&file_path)?;

    let port = ensure_server_started().await?;
    let token = {
        let guard = video_server().lock().await;
        let mut tokens = guard.tokens.lock().await;
        register_video_sync(&canonical, &mut tokens)
    };

    Ok(RegisteredVideo {
        url: format!("http://127.0.0.1:{}/video/{}", port, token),
        token: token.to_string(),
    })
}

/// #465 review (B): drop で確定した video ファイルを ffprobe で読み、
/// duration / fps / width / height / codec / size を返す。Phase 2 で
/// `dummyProbeVideo` (固定値) を返していた経路をこの実装で置換する。
///
/// 実装は ffprobe を subprocess 起動し JSON で出力されるストリーム情報を
/// パースする。Python 側 (`allaganeye/video/probe.py`) と同じ ffprobe
/// 経路を踏襲しており、結果は detection 用 ProbeResult と概ね一致する
/// (audio_codec は Phase 3 GUI には不要なので返さない)。
#[derive(Serialize, Clone, Debug)]
struct VideoProbeInfo {
    path: String,
    #[serde(rename = "fileName")]
    file_name: String,
    #[serde(rename = "sizeBytes")]
    size_bytes: u64,
    #[serde(rename = "durationSeconds")]
    duration_seconds: f64,
    width: u32,
    height: u32,
    fps: f64,
    codec: String,
}

#[tauri::command]
async fn probe_video(path: String) -> Result<VideoProbeInfo, AppError> {
    let file_path = PathBuf::from(&path);
    let canonical = validate_video_path(&file_path)?;
    probe_video_with(&canonical, "ffprobe").await
}

/// Pure helper testable in cargo unit tests by injecting an ffprobe-like
/// command (e.g. a fixture-emitting shell script).
async fn probe_video_with(path: &Path, ffprobe: &str) -> Result<VideoProbeInfo, AppError> {
    let size_bytes = fs::metadata(path)
        .map_err(|e| {
            AppError::new(
                "io.read_failed",
                format!("stat failed ({}): {}", path.display(), e),
            )
            .with_default_hint()
        })?
        .len();

    let mut cmd = tokio::process::Command::new(ffprobe);
    cmd.arg("-v")
        .arg("quiet")
        .arg("-print_format")
        .arg("json")
        .arg("-show_format")
        .arg("-show_streams")
        .arg(path);
    process_util::apply_no_window(&mut cmd);
    let output = cmd.output().await.map_err(|e| {
        AppError::new(
            "subprocess.spawn_failed",
            format!("ffprobe spawn failed: {e}"),
        )
        .with_default_hint()
    })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(AppError::new(
            "subprocess.exit_failed",
            format!(
                "ffprobe failed (exit {:?}): {}",
                output.status.code(),
                stderr.trim()
            ),
        )
        .with_default_hint());
    }

    let json: Value = serde_json::from_slice(&output.stdout).map_err(|e| {
        AppError::new(
            "parse.ffprobe_output_invalid",
            format!("ffprobe json parse failed: {e}"),
        )
        .with_default_hint()
    })?;

    let streams = json
        .get("streams")
        .and_then(|s| s.as_array())
        .ok_or_else(|| {
            AppError::new(
                "parse.ffprobe_output_invalid",
                "ffprobe output missing 'streams' array",
            )
            .with_default_hint()
        })?;
    let video_stream = streams
        .iter()
        .find(|s| s.get("codec_type").and_then(|v| v.as_str()) == Some("video"))
        .ok_or_else(|| {
            AppError::new(
                "parse.ffprobe_output_invalid",
                "no video stream in ffprobe output",
            )
            .with_default_hint()
        })?;

    let width = video_stream
        .get("width")
        .and_then(|v| v.as_u64())
        .ok_or_else(|| {
            AppError::new("parse.ffprobe_output_invalid", "video stream missing width")
                .with_default_hint()
        })? as u32;
    let height = video_stream
        .get("height")
        .and_then(|v| v.as_u64())
        .ok_or_else(|| {
            AppError::new(
                "parse.ffprobe_output_invalid",
                "video stream missing height",
            )
            .with_default_hint()
        })? as u32;
    let codec = video_stream
        .get("codec_name")
        .and_then(|v| v.as_str())
        .unwrap_or("unknown")
        .to_string();

    // Frame rate: prefer r_frame_rate (e.g. "60/1" or "60000/1001"), fall
    // back to avg_frame_rate. Mirrors Python's probe.py logic.
    let fps = parse_frame_rate_str(video_stream.get("r_frame_rate").and_then(|v| v.as_str()))
        .or_else(|| {
            parse_frame_rate_str(video_stream.get("avg_frame_rate").and_then(|v| v.as_str()))
        })
        .ok_or_else(|| {
            AppError::new(
                "parse.ffprobe_output_invalid",
                "cannot determine frame rate",
            )
            .with_default_hint()
        })?;

    let duration_seconds = json
        .get("format")
        .and_then(|f| f.get("duration"))
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse::<f64>().ok())
        .ok_or_else(|| {
            AppError::new(
                "parse.ffprobe_output_invalid",
                "format.duration missing or unparseable",
            )
            .with_default_hint()
        })?;
    if duration_seconds <= 0.0 {
        return Err(
            AppError::new("validation.range_invalid", "duration is non-positive")
                .with_default_hint(),
        );
    }

    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();

    Ok(VideoProbeInfo {
        path: path.to_string_lossy().to_string(),
        file_name,
        size_bytes,
        duration_seconds,
        width,
        height,
        fps,
        codec,
    })
}

/// Parse a frame rate string like "60/1" or "60000/1001". Returns None when
/// the string is missing, malformed, or evaluates to <= 0.
fn parse_frame_rate_str(s: Option<&str>) -> Option<f64> {
    let raw = s?;
    let (num, den) = raw.split_once('/')?;
    let num: f64 = num.parse().ok()?;
    let den: f64 = den.parse().ok()?;
    if den == 0.0 {
        return None;
    }
    let fps = num / den;
    if fps > 0.0 {
        Some(fps)
    } else {
        None
    }
}

/// Validate that `path` points to an existing regular file and return the
/// canonicalized absolute path on success.
fn validate_video_path(path: &Path) -> Result<PathBuf, AppError> {
    if !path.exists() {
        return Err(AppError::new(
            "io.file_not_found",
            format!("video file not found: {}", path.display()),
        )
        .with_default_hint());
    }
    let meta = fs::metadata(path).map_err(|e| {
        AppError::new(
            "io.read_failed",
            format!("stat failed ({}): {}", path.display(), e),
        )
        .with_default_hint()
    })?;
    if !meta.is_file() {
        return Err(AppError::new(
            "validation.not_a_file",
            format!("video path is not a regular file: {}", path.display()),
        )
        .with_default_hint());
    }
    fs::canonicalize(path).map_err(|e| {
        AppError::new(
            "io.read_failed",
            format!("canonicalize failed ({}): {}", path.display(), e),
        )
        .with_default_hint()
    })
}

/// Pure helper: mint a new UUID, insert `(token, path)` into the token map,
/// and return the token. Extracted so unit tests can exercise the
/// registration logic without starting an axum server.
fn register_video_sync(path: &Path, tokens: &mut HashMap<Uuid, PathBuf>) -> Uuid {
    let token = Uuid::new_v4();
    tokens.insert(token, path.to_path_buf());
    token
}

/// Ensure the local video server is listening on 127.0.0.1 and return the
/// bound port. Idempotent: re-uses the existing port on every call after the
/// first.
async fn ensure_server_started() -> Result<u16, AppError> {
    let mut guard = video_server().lock().await;
    if let Some(port) = guard.port {
        return Ok(port);
    }

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| {
            AppError::new(
                "subprocess.spawn_failed",
                format!("bind 127.0.0.1:0 failed: {}", e),
            )
            .with_default_hint()
        })?;
    let addr = listener
        .local_addr()
        .map_err(|e| format!("local_addr failed: {}", e))?;

    let tokens = guard.tokens.clone();
    let app = build_router(tokens);

    tokio::spawn(async move {
        if let Err(e) = axum::serve(listener, app).await {
            eprintln!("video server error: {}", e);
        }
    });

    guard.port = Some(addr.port());
    Ok(addr.port())
}

/// Build the axum `Router` that serves `GET /video/{token}` and dispatches
/// to `ServeFile` (which handles HTTP Range requests natively) when the
/// token resolves to a registered file.
fn build_router(tokens: TokenMap) -> Router {
    Router::new()
        .route("/video/{token}", get(serve_video))
        .with_state(tokens)
}

async fn serve_video(
    State(tokens): State<TokenMap>,
    AxumPath(token): AxumPath<String>,
    request: axum::extract::Request,
) -> axum::response::Response {
    let parsed = match Uuid::parse_str(&token) {
        Ok(t) => t,
        Err(_) => return (StatusCode::NOT_FOUND, "unknown token").into_response(),
    };

    let path = {
        let map = tokens.lock().await;
        map.get(&parsed).cloned()
    };

    match path {
        Some(p) => {
            // ServeFile handles Range, Content-Type sniffing, and If-Range.
            // Forward the original request so the Range header survives.
            let mut svc = ServeFile::new(p);
            match svc.try_call(request).await {
                Ok(resp) => resp.into_response(),
                Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, "serve failed").into_response(),
            }
        }
        None => (StatusCode::NOT_FOUND, "unknown token").into_response(),
    }
}

/// #814 -- validate a metadata payload before it is persisted by
/// `apply_changes`. `apply_changes` accepts arbitrary `serde_json::Value`, so
/// this is the write-side guard that prevents persisting a `metadata.json` the
/// GUI's zod schema cannot reload (audit P1-2; codex adversarial-review rounds
/// 1-2). It mirrors the REQUIRED parts of `gui/src/types/metadata.schema.ts`
/// (`MetadataSchema` / `MatchSchema` / `GapSchema`) -- keep the two in sync.
///
/// Deliberate read/write asymmetry on matches: the GUI edits match boundaries,
/// so we enforce strict `end > start` on write (zero-length clips are invalid,
/// AC1) even though the read schema is lenient (`>=`). Gaps are not editable,
/// so we mirror the read schema's `end >= start`.
///
/// Codes: `parse.schema_invalid` for missing / wrong-type required fields,
/// `validation.boundary_invalid` for malformed match / gap boundaries.

/// #879 -- shared AppError constructor for optional-field shape violations.
fn schema_invalid(msg: String) -> AppError {
    AppError::new("parse.schema_invalid", msg).with_default_hint()
}

/// #879 -- CaptureRegion shape (mirror zod CaptureRegionSchema): x/y/w/h/
/// confidence are numbers in [0,1]; source is a non-empty string. Shared by
/// capture_regions.coarse, capture_regions.segments[].region, and
/// minimap_regions[].region. Extra keys are allowed (zod strips them; the doc
/// stays readable).
fn validate_capture_region(v: &Value, ctx: &str) -> Result<(), AppError> {
    let obj = v
        .as_object()
        .ok_or_else(|| schema_invalid(format!("{ctx} must be an object")))?;
    for key in ["x", "y", "w", "h", "confidence"] {
        match obj.get(key).and_then(Value::as_f64) {
            Some(n) if (0.0..=1.0).contains(&n) => {}
            _ => {
                return Err(schema_invalid(format!(
                    "{ctx}.{key} must be a number in [0,1]"
                )))
            }
        }
    }
    match obj.get("source").and_then(Value::as_str) {
        Some(s) if !s.is_empty() => {}
        _ => {
            return Err(schema_invalid(format!(
                "{ctx}.source must be a non-empty string"
            )))
        }
    }
    Ok(())
}

/// #879 -- capture_regions shape (mirror zod CaptureRegionsSchema).
fn validate_capture_regions(v: &Value) -> Result<(), AppError> {
    let obj = v
        .as_object()
        .ok_or_else(|| schema_invalid("metadata.capture_regions must be an object".into()))?;
    let coarse = obj
        .get("coarse")
        .ok_or_else(|| schema_invalid("metadata.capture_regions.coarse is required".into()))?;
    validate_capture_region(coarse, "metadata.capture_regions.coarse")?;
    let segments = obj
        .get("segments")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            schema_invalid("metadata.capture_regions.segments must be an array".into())
        })?;
    for (i, seg) in segments.iter().enumerate() {
        let so = seg.as_object().ok_or_else(|| {
            schema_invalid(format!(
                "metadata.capture_regions.segments[{i}] must be an object"
            ))
        })?;
        let tr = so
            .get("time_range")
            .and_then(Value::as_array)
            .ok_or_else(|| {
                schema_invalid(format!(
                    "metadata.capture_regions.segments[{i}].time_range must be an array"
                ))
            })?;
        if tr.len() != 2 || !tr.iter().all(|t| matches!(t.as_f64(), Some(n) if n >= 0.0)) {
            return Err(schema_invalid(format!(
                "metadata.capture_regions.segments[{i}].time_range must be [n>=0, n>=0]"
            )));
        }
        let region = so.get("region").ok_or_else(|| {
            schema_invalid(format!(
                "metadata.capture_regions.segments[{i}].region is required"
            ))
        })?;
        validate_capture_region(
            region,
            &format!("metadata.capture_regions.segments[{i}].region"),
        )?;
    }
    match obj.get("fallback_reason") {
        Some(Value::String(_)) | Some(Value::Null) => {}
        _ => {
            return Err(schema_invalid(
                "metadata.capture_regions.fallback_reason must be a string or null".into(),
            ))
        }
    }
    Ok(())
}

/// #879 -- minimap_regions shape (mirror zod array of MinimapRegionEntrySchema).
/// match_index mirrors z.number().int().min(1): accept int-valued floats (2.0)
/// as zod does, reject non-integers and < 1.
fn validate_minimap_regions(v: &Value) -> Result<(), AppError> {
    let arr = v
        .as_array()
        .ok_or_else(|| schema_invalid("metadata.minimap_regions must be an array".into()))?;
    for (i, entry) in arr.iter().enumerate() {
        let eo = entry.as_object().ok_or_else(|| {
            schema_invalid(format!("metadata.minimap_regions[{i}] must be an object"))
        })?;
        match eo.get("match_index").and_then(Value::as_f64) {
            Some(n) if n >= 1.0 && n.fract() == 0.0 => {}
            _ => {
                return Err(schema_invalid(format!(
                    "metadata.minimap_regions[{i}].match_index must be an integer >= 1"
                )))
            }
        }
        let region = eo.get("region").ok_or_else(|| {
            schema_invalid(format!("metadata.minimap_regions[{i}].region is required"))
        })?;
        validate_capture_region(region, &format!("metadata.minimap_regions[{i}].region"))?;
    }
    Ok(())
}

/// #879 -- system_info shape (mirror zod SystemInfoSchema). gpu_vendors_available
/// / vendor_preference are required string arrays; gpu_vendor_used is a required
/// string-or-null; gpu is an optional string array.
fn validate_system_info(v: &Value) -> Result<(), AppError> {
    let obj = v
        .as_object()
        .ok_or_else(|| schema_invalid("metadata.system_info must be an object".into()))?;
    let is_string_array = |val: Option<&Value>| matches!(val, Some(Value::Array(a)) if a.iter().all(Value::is_string));
    for key in ["gpu_vendors_available", "vendor_preference"] {
        if !is_string_array(obj.get(key)) {
            return Err(schema_invalid(format!(
                "metadata.system_info.{key} must be an array of strings"
            )));
        }
    }
    match obj.get("gpu_vendor_used") {
        Some(Value::String(_)) | Some(Value::Null) => {}
        _ => {
            return Err(schema_invalid(
                "metadata.system_info.gpu_vendor_used must be a string or null".into(),
            ))
        }
    }
    if obj.contains_key("gpu") && !is_string_array(obj.get("gpu")) {
        return Err(schema_invalid(
            "metadata.system_info.gpu must be an array of strings".into(),
        ));
    }
    Ok(())
}

/// #879 -- brightness_samples shape (mirror zod BrightnessSamplesSchema):
/// interval_s is a positive number; values is an array of numbers in [0,255].
fn validate_brightness_samples(v: &Value) -> Result<(), AppError> {
    let obj = v
        .as_object()
        .ok_or_else(|| schema_invalid("metadata.brightness_samples must be an object".into()))?;
    match obj.get("interval_s").and_then(Value::as_f64) {
        Some(n) if n > 0.0 => {}
        _ => {
            return Err(schema_invalid(
                "metadata.brightness_samples.interval_s must be a positive number".into(),
            ))
        }
    }
    match obj.get("values") {
        Some(Value::Array(a))
            if a.iter()
                .all(|x| matches!(x.as_f64(), Some(n) if (0.0..=255.0).contains(&n))) => {}
        _ => {
            return Err(schema_invalid(
                "metadata.brightness_samples.values must be an array of numbers in [0,255]".into(),
            ))
        }
    }
    Ok(())
}

fn validate_metadata_for_write(payload: &Value) -> Result<(), AppError> {
    fn schema_err(msg: impl Into<String>) -> AppError {
        AppError::new("parse.schema_invalid", msg).with_default_hint()
    }
    fn boundary_err(msg: impl Into<String>) -> AppError {
        AppError::new("validation.boundary_invalid", msg).with_default_hint()
    }

    let obj = payload
        .as_object()
        .ok_or_else(|| schema_err("metadata must be a JSON object"))?;

    // Required non-empty string fields (mirror MetadataSchema).
    for key in ["source", "source_duration_display", "detected_at"] {
        match obj.get(key).and_then(Value::as_str) {
            Some(s) if !s.is_empty() => {}
            _ => {
                return Err(schema_err(format!(
                    "metadata.{key} must be a non-empty string"
                )))
            }
        }
    }
    match obj.get("source_duration").and_then(Value::as_f64) {
        Some(d) if d > 0.0 => {}
        _ => {
            return Err(schema_err(
                "metadata.source_duration must be a positive number",
            ))
        }
    }
    if !obj
        .get("detection_params")
        .map(Value::is_object)
        .unwrap_or(false)
    {
        return Err(schema_err("metadata.detection_params must be an object"));
    }

    let matches = obj
        .get("matches")
        .and_then(Value::as_array)
        .ok_or_else(|| schema_err("metadata.matches must be an array"))?;
    let gaps = obj
        .get("gaps")
        .and_then(Value::as_array)
        .ok_or_else(|| schema_err("metadata.gaps must be an array"))?;

    // Match boundaries: finite numeric start/end with strict end > start.
    for (i, m) in matches.iter().enumerate() {
        let start = m.get("start_time").and_then(Value::as_f64);
        let end = m.get("end_time").and_then(Value::as_f64);
        if !matches!((start, end), (Some(s), Some(e)) if e > s) {
            return Err(boundary_err(format!(
                "match at index {i} has invalid boundaries (start_time/end_time must be finite numbers with end_time > start_time); got start_time={:?}, end_time={:?}",
                m.get("start_time"),
                m.get("end_time")
            )));
        }
    }

    // Gap boundaries: finite numeric start/end with end >= start (mirror GapSchema).
    for (i, g) in gaps.iter().enumerate() {
        let start = g.get("start_time").and_then(Value::as_f64);
        let end = g.get("end_time").and_then(Value::as_f64);
        if !matches!((start, end), (Some(s), Some(e)) if e >= s) {
            return Err(boundary_err(format!(
                "gap at index {i} has invalid boundaries (start_time/end_time must be finite numbers with end_time >= start_time); got start_time={:?}, end_time={:?}",
                g.get("start_time"),
                g.get("end_time")
            )));
        }
    }

    // #879 -- optional field shape validation (present only, mirror zod).
    if let Some(si) = obj.get("system_info") {
        validate_system_info(si)?;
    }
    if let Some(bs) = obj.get("brightness_samples") {
        validate_brightness_samples(bs)?;
    }
    if let Some(cr) = obj.get("capture_regions") {
        validate_capture_regions(cr)?;
    }
    if let Some(mr) = obj.get("minimap_regions") {
        validate_minimap_regions(mr)?;
    }

    Ok(())
}

fn apply_changes_sync(
    meta_path: &Path,
    payload: &Value,
    expected_mtime_ms: Option<u64>,
) -> Result<(), AppError> {
    // #814 -- validate the payload against the GUI reload contract before any
    // backup/write so apply_changes can never persist an unreadable
    // metadata.json (audit P1-2; codex adversarial-review rounds 1-2).
    validate_metadata_for_write(payload)?;

    // #514 — refuse to overwrite a file that has been modified externally
    // since the caller last loaded it. Target not existing is not a conflict
    // (treat as a fresh write).
    if let Some(expected) = expected_mtime_ms {
        if meta_path.exists() {
            let actual = file_mtime_ms(meta_path).ok_or_else(|| {
                AppError::new(
                    "io.read_failed",
                    format!("cannot read mtime of {}", meta_path.display()),
                )
                .with_default_hint()
            })?;
            if actual != expected {
                return Err(AppError::new(
                    "state.mtime_conflict",
                    format!(
                        "conflict: external modification detected ({} expected mtime {}, got {})",
                        meta_path.display(),
                        expected,
                        actual
                    ),
                )
                .with_default_hint());
            }
        }
    }

    let parent = meta_path.parent().ok_or_else(|| {
        AppError::new(
            "validation.path_invalid",
            format!("metadata path has no parent: {}", meta_path.display()),
        )
        .with_default_hint()
    })?;
    let original_path = parent.join("metadata.original.json");

    if meta_path.exists() && !original_path.exists() {
        fs::copy(meta_path, &original_path).map_err(|e| {
            AppError::new(
                "io.backup_failed",
                format!(
                    "failed to back up {} to {}: {}",
                    meta_path.display(),
                    original_path.display(),
                    e
                ),
            )
            .with_default_hint()
        })?;
    }

    write_metadata_atomic(meta_path, payload)
}

fn write_metadata_atomic(path: &Path, payload: &Value) -> Result<(), AppError> {
    let parent = path.parent().ok_or_else(|| {
        AppError::new(
            "validation.path_invalid",
            format!("metadata path has no parent: {}", path.display()),
        )
        .with_default_hint()
    })?;
    if !parent.exists() {
        fs::create_dir_all(parent).map_err(|e| {
            AppError::new(
                "io.write_failed",
                format!("create dir {} failed: {}", parent.display(), e),
            )
            .with_default_hint()
        })?;
    }
    let mut tmp_path = path.to_path_buf();
    let tmp_name = match path.file_name() {
        Some(n) => format!("{}.tmp", n.to_string_lossy()),
        None => {
            return Err(AppError::new(
                "validation.path_invalid",
                format!("metadata path has no file name: {}", path.display()),
            )
            .with_default_hint())
        }
    };
    tmp_path.set_file_name(tmp_name);

    let serialized = serde_json::to_string_pretty(payload).map_err(|e| {
        AppError::new(
            "parse.json_serialize_failed",
            format!("serialize failed: {}", e),
        )
        .with_default_hint()
    })?;
    fs::write(&tmp_path, serialized).map_err(|e| {
        AppError::new(
            "io.write_failed",
            format!("write tmp {} failed: {}", tmp_path.display(), e),
        )
        .with_default_hint()
    })?;
    if let Err(e) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(AppError::new(
            "io.write_failed",
            format!(
                "rename {} -> {} failed: {}",
                tmp_path.display(),
                path.display(),
                e
            ),
        )
        .with_default_hint());
    }
    Ok(())
}

/// #465 -- per-candidate thumbnail entry returned to the GUI.
///
/// `t_seconds` is the absolute timestamp (seconds from video start) where the
/// thumbnail was extracted; `file_path` is an absolute path to the cached
/// WebP file the frontend can read (via tauri_plugin_fs) or serve via the
/// video HTTP server in a later iteration.
#[derive(Debug, Serialize)]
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
async fn generate_match_thumbnails(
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
#[derive(Debug, Clone, Serialize)]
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
async fn extract_brightness_window(
    video_path: String,
    t_start: f64,
    t_end: f64,
    fps: f64,
) -> Result<BrightnessWindow, AppError> {
    extract_brightness_window_impl(video_path, t_start, t_end, fps).await
}

/// #523 -- tracker for long-running external processes (detecting /export
/// ffmpeg invocations). Phase 3 preview itself does not spawn persistent
/// children, but detecting (Phase 3) and export (Phase 4) will register
/// their children here so the Close-Requested handler can kill them before
/// exit.
///
/// #756 -- value type is [`TrackedChild`], which carries both the
/// `tokio::process::Child` and optional OS process-tree kill state.
///
/// Windows: every tracked CLI spawn (`start_detect` / `start_export` /
/// `start_minimap` / `detect_minimap_regions` / `start_indicators` /
/// `start_clips`) assigns a Job Object, so dropping it (including on app
/// crash / early return) fires `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`.
/// Unix: those spawns call `process_util::apply_process_group` and store the
/// PGID; `kill_tracked_processes` signals `-pgid`. Unlike the Windows Job
/// handle, the Unix group is not reaped automatically if the Tauri process
/// dies without calling `kill_tracked_processes` (documented limitation).
pub struct TrackedChild {
    pub child: tokio::process::Child,
    #[cfg(windows)]
    #[allow(dead_code)] // held purely for its Drop side effect
    pub job: Option<process_util::job_object::ProcessJob>,
    /// Unix process group ID when the child was spawned via
    /// `process_util::apply_process_group` (PGID == child PID). Cancelling
    /// sends `kill(-pgid, SIGKILL)` to reap ffmpeg descendants, mirroring the
    /// Windows Job Object above.
    #[cfg(unix)]
    pub process_group: Option<i32>,
}

impl TrackedChild {
    /// Wrap a freshly-spawned child with no Job Object association.
    /// Use this at spawn sites that have no descendants to reap (ffmpeg /
    /// ffprobe single invocations).
    pub fn no_job(child: tokio::process::Child) -> Self {
        Self {
            child,
            #[cfg(windows)]
            job: None,
            #[cfg(unix)]
            process_group: None,
        }
    }
}

type ProcessMap = Arc<Mutex<HashMap<Uuid, TrackedChild>>>;

static PROCESS_TRACKER: OnceLock<ProcessMap> = OnceLock::new();

fn process_tracker() -> &'static ProcessMap {
    PROCESS_TRACKER.get_or_init(|| Arc::new(Mutex::new(HashMap::new())))
}

/// Process-global cap on concurrent thumbnail ffmpeg jobs. Previously a fresh
/// Semaphore::new(4) was created inside generate_match_thumbnails on each invoke,
/// so N matches each spawned up to 4 ffmpeg => up to 4N concurrent (audit P2-21).
/// A single static semaphore bounds the whole screen to 4 at a time.
static THUMBNAIL_SEMAPHORE: OnceLock<Semaphore> = OnceLock::new();

fn thumbnail_semaphore() -> &'static Semaphore {
    THUMBNAIL_SEMAPHORE.get_or_init(|| Semaphore::new(4))
}

/// #523 -- report whether any child process is currently being tracked.
/// Called by the frontend when it receives a `close-requested` event so it
/// can decide whether to show the confirm modal or let the window close.
#[tauri::command]
async fn is_process_running() -> bool {
    let tracker = process_tracker();
    let guard = tracker.lock().await;
    !guard.is_empty()
}

/// Convert a child PID to a process-group ID only when it is safe to signal.
#[cfg(unix)]
fn process_group_id_from_pid(pid: u32) -> Option<i32> {
    i32::try_from(pid).ok().filter(|&p| p > 1)
}

/// PGID of a child spawned with `process_util::apply_process_group`.
#[cfg(unix)]
fn unix_process_group_of_child(child: &tokio::process::Child) -> Option<i32> {
    child.id().and_then(process_group_id_from_pid)
}

/// Signal the process group created by `process_util::apply_process_group`.
/// Best-effort: an already-exited group (`ESRCH`) is ignored. PGIDs 0/1 and
/// negative values are rejected because `kill(0, ...)` targets our own group
/// and `kill(-1, ...)` targets every process of the user.
#[cfg(unix)]
fn kill_process_group(pgid: i32) {
    if pgid <= 1 {
        return;
    }
    // SAFETY: a negative pid directs kill(2) at the process group whose PGID
    // is `pgid`. The group is created by the child at spawn time
    // (`process_group(0)`), so it cannot alias the parent process group.
    let _ = unsafe { libc::kill(-pgid, libc::SIGKILL) };
}

/// Best-effort cleanup for a child spawned with `apply_process_group` when a
/// fallible step fails before `track_child` registers it.
///
/// Without this, an early `?` between spawn and tracking would leave the
/// process (and on Unix its process group) running untracked: the normal
/// cancel path only sees entries in `PROCESS_TRACKER`.
async fn abandon_spawned_child(mut child: tokio::process::Child) {
    #[cfg(unix)]
    if let Some(pgid) = unix_process_group_of_child(&child) {
        kill_process_group(pgid);
    }
    let _ = child.kill().await;
}

/// #523 -- kill every tracked child. Returns the number of processes that
/// were alive at kill time. Best-effort -- already-dead children are silently
/// skipped so partial kills don't block the exit flow.
///
/// #756 -- for entries whose [`TrackedChild`] carries a `Job` (all tracked
/// CLI spawns), `child.kill().await` terminates the direct child (Python CLI)
/// and the implicit drop of the Job at the end of the loop iteration fires
/// `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, terminating every ffmpeg descendant
/// the Python CLI had spawned.
///
/// On Unix the counterpart is the process group: tracked CLI spawns call
/// `process_util::apply_process_group`, so signalling `-pgid` before the
/// direct kill reaps Python + ffmpeg descendants. This group kill only runs
/// from `kill_tracked_processes` (cancel / close flow), not automatically on
/// an app crash.
#[tauri::command]
async fn kill_tracked_processes() -> Result<u32, AppError> {
    let tracker = process_tracker();
    let mut guard = tracker.lock().await;
    let count = guard.len() as u32;
    for (_, mut tracked) in guard.drain() {
        #[cfg(unix)]
        if let Some(pgid) = tracked.process_group {
            kill_process_group(pgid);
        }
        // Kill the direct child first; the Job handle drop below (when
        // `tracked` goes out of scope at the end of this loop iteration)
        // reaps the descendant tree on Windows. Doing both is intentional
        // belt-and-suspenders: `child.kill()` is platform-portable and
        // also handles the non-Windows case where `job` is absent.
        let _ = tracked.child.kill().await;
    }
    Ok(count)
}

/// #523 -- explicit app exit, used after the user confirms they want to
/// terminate a running process. `on_window_event` always calls
/// `prevent_close`, so the frontend must drive the actual exit through this
/// command once it has finished cleanup.
///
/// #465 review: WebView2 / Chromium の cleanup race を緩和するため、各
/// webview window の `WindowEvent::Destroyed` を oneshot で待ってから
/// `app.exit(0)` を呼ぶ。何もしないと shutdown 時に
///   `[ERROR:ui\gfx\win\window_impl.cc] Failed to unregister class
///    Chrome_WidgetWin_0. Error = 1412`
/// が stderr に出る (Error 1412 = ERROR_CLASS_DOES_NOT_EXIST、Chromium の
/// window class registration が既に消えている race)。`destroy()` で
/// `on_window_event` の `prevent_close` を bypass し、Tauri レベルの
/// `Destroyed` を確認してから exit する。
///
/// **限界**: Tauri レベルの `Destroyed` は WebView2 内部の window class
/// unregister 完了より先に fire するため、これを待っても 1412 を完全に
/// は防げない (Chromium 内部の race は依然残る)。ただし固定 sleep より
/// 厳密で、destroy 後の最低保証になる。500ms timeout fallback で永久
/// 待ちは回避する。
#[tauri::command]
async fn force_exit_app(app: tauri::AppHandle) {
    use std::sync::{Arc, Mutex};
    use tokio::sync::oneshot;

    let windows: Vec<_> = app.webview_windows().into_values().collect();
    if windows.is_empty() {
        app.exit(0);
        return;
    }

    let mut signals = Vec::with_capacity(windows.len());
    for window in &windows {
        let (tx, rx) = oneshot::channel::<()>();
        // `on_window_event` callback may be re-invoked, so wrap the sender
        // in `Option<Arc<Mutex>>` and `take()` it on first Destroyed.
        let tx = Arc::new(Mutex::new(Some(tx)));
        let tx_clone = Arc::clone(&tx);
        window.on_window_event(move |event| {
            if matches!(event, tauri::WindowEvent::Destroyed) {
                if let Ok(mut guard) = tx_clone.lock() {
                    if let Some(sender) = guard.take() {
                        let _ = sender.send(());
                    }
                }
            }
        });
        signals.push(rx);
    }

    for window in &windows {
        let _ = window.destroy();
    }

    // 500ms timeout で hang 回避。通常は数 ms 以内に Destroyed が fire する。
    let _ = tokio::time::timeout(std::time::Duration::from_millis(500), join_all(signals)).await;

    app.exit(0);
}

/// #466 -- progress event emitted on channel `export-progress`. One event
/// per ffmpeg `out_time_ms` line during encoding, plus a terminal
/// `stage="done"` on success or `stage="error"` on failure.
///
/// #591 -- a `stage="fallback"` event is emitted exactly once when a GPU
/// encoder (NVENC / QSV / AMF) initialisation fails and the export
/// retries with libx264. `fallback_from` carries a human-readable trace
/// (e.g. `"h264_nvenc -> libx264"`) for the frontend notice.
#[derive(Debug, serde::Serialize, Clone)]
pub struct ExportProgress {
    pub match_index: u32,
    pub percent: f64,
    pub stage: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fallback_from: Option<String>,
}

/// #466 review #4: 出力先の親ディレクトリが存在することを検証する。
///
/// 以前は `start_export` 内で `create_dir_all` を呼んでいたが、ユーザーが
/// タイポしたパスに静かにディレクトリツリーが作られて混乱を招くため、
/// 明示拒否に変更した。実行時は CLI (export / minimap) が mkdir(parents=True) で作成する。
///
/// `output_path` がルート / 親なし (file_name only など) の場合は no-op で
/// Ok を返す (現在のディレクトリを意味すると解釈)。
///
/// `start_export` subprocess 経路に移行後、本関数の呼び出し元は tests のみ。
/// #[cfg(test)] で test ビルドのみに限定し dead_code 警告を抑止。
#[cfg(test)]
fn validate_output_parent_exists(output_path: &Path) -> Result<(), AppError> {
    if let Some(parent) = output_path.parent() {
        if !parent.as_os_str().is_empty() && !parent.exists() {
            return Err(AppError::new(
                "io.file_not_found",
                format!("output directory does not exist: {}", parent.display()),
            )
            .with_default_hint());
        }
    }
    Ok(())
}

/// Linux の `xdg-open` に渡す前に path を絶対 canonical path へ解決する。
///
/// `xdg-open` は相対 path の先頭 `-` を option として解釈し、`:` を含む
/// 相対 path を URI scheme として扱う実装があるため、絶対 canonical path
/// に正規化してから渡す。
#[cfg(target_os = "linux")]
fn resolve_linux_open_target(path: &str) -> Result<PathBuf, AppError> {
    fs::canonicalize(path).map_err(|e| {
        AppError::new(
            "io.read_failed",
            format!("failed to resolve path for xdg-open ({}): {}", path, e),
        )
        .with_default_hint()
    })
}

/// `open_folder_in_explorer` の path 検証ロジックを spawn から分離した
/// 単体テスト用ヘルパ。
///
/// - 存在しない path は明示エラー
/// - Windows / Linux 以外では unsupported エラー
/// - 上記をパスしたら Ok (caller は spawn を試みる)
fn validate_open_folder_request(path: &str) -> Result<(), AppError> {
    if explorer_path_too_long(path) {
        return Err(AppError::new(
            "io.path_too_long",
            "フォルダのパスが長すぎてエクスプローラーで開けません。",
        )
        .with_hint("エクスプローラーで直接開くか、保存先を短いパスにしてください"));
    }
    if !Path::new(path).exists() {
        return Err(AppError::new(
            "io.file_not_found",
            format!("フォルダが見つかりません（{}）。", path),
        )
        .with_hint("保存先のフォルダが移動・削除されていないか確認してください"));
    }
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    {
        return Err(AppError::new(
            "platform.unsupported",
            "open_folder_in_explorer is only supported on Windows and Linux",
        )
        .with_default_hint());
    }
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    {
        Ok(())
    }
}

/// `path` をプラットフォーム固有のファイルマネージャ (Windows: explorer.exe /
/// Linux: xdg-open) で開く。
///
/// 旧実装は `tauri-plugin-shell` の `open` を使っていたが、`shell:allow-open`
/// permission の default scope が URL (`mailto:` / `tel:` / `https?://`) しか
/// 許可せず、ローカル path は `Scoped command argument failed regex
/// validation` で reject される。`open` の scope を path 許可に拡張する代わ
/// りに、Windows の `explorer.exe` を直接 spawn する独自 command を用意して
/// 確実に動かす (#545 review、2026-04-25)。なお #742 で `tauri-plugin-shell`
/// 移行を中止し、未使用の同プラグイン依存および `shell:*` 権限も撤去済み。
///
/// **#727 (2026-05-13) / #742**: 元 `std::process::Command` から
/// `tokio::process::Command` に切り替え、lib.rs 内全 spawn site を
/// `tokio::process::Command` で統一維持する (一覧は
/// `docs/process-tree-orphan-audit.md` を参照)。
///
/// **apply_no_window 非適用**: explorer.exe は Win32 GUI subsystem アプリで
/// そもそも console window を生成しないため、`process_util::apply_no_window`
/// (= CREATE_NO_WINDOW flag) の purpose (windows_subsystem="windows" 親で
/// release 時の console 割当抑止) と一致しない。本関数は `process_util/mod.rs`
/// adoption test (`lib_rs_applies_apply_no_window_at_all_spawn_sites`) の検査
/// 対象外として扱う。
///
/// **PROCESS_TRACKER 非登録**: explorer.exe はユーザーの file manager UI
/// であり、本 app が close されても残るべき。`track_child` を呼ばないことで
/// `kill_tracked_processes` (CloseRequested flow #523) の影響を受けない。
///
/// Windows は explorer.exe、Linux は xdg-open (xdg-utils) で分岐する
/// (macOS は未対応)。
/// `explorer.exe` に渡すパスを Windows の区切り (`\`) に正規化する。
/// `/` 区切りのまま渡すと explorer が別の場所 (例: ドキュメント) を開くことがある。
/// エラーにならないので気付きにくい (ae-eval3 M4)。
fn explorer_path(path: &str) -> String {
    path.replace('/', "\\")
}

/// `explorer.exe` に渡す引数 (常に二重引用符で囲む)。
/// カンマを含み空白を含まないパス (`a,b`) は explorer が区切りと解釈して
/// ドキュメントを開くため、/ 区切りだけでなく引用符も必要 (ae-eval4 N9)。
fn explorer_arg(path: &str) -> String {
    format!("\"{}\"", explorer_path(path))
}

/// Explorer のコマンドラインで開けない長さか (ae-eval5 gui-flows-04)。
/// MAX_PATH (260) を超えると explorer は別の場所 (ドキュメント) を開いてしまう。
fn explorer_path_too_long(path: &str) -> bool {
    explorer_path(path).encode_utf16().count() > 259
}
#[tauri::command]
async fn open_folder_in_explorer(path: String) -> Result<(), AppError> {
    validate_open_folder_request(&path)?;

    #[cfg(target_os = "windows")]
    {
        // #727 / #742 -- spawn explorer.exe via tokio::process::Command for
        // parity with all other spawn sites in lib.rs (see
        // docs/process-tree-orphan-audit.md). The returned Child is dropped
        // immediately: explorer.exe is the user's file manager UI and should
        // outlive this Tauri app; Windows has no zombie process model so
        // the drop is safe.
        tokio::process::Command::new("explorer.exe")
            .raw_arg(explorer_arg(&path))
            .spawn()
            .map_err(|e| {
                AppError::new(
                    "subprocess.spawn_failed",
                    format!("failed to launch explorer: {}", e),
                )
                .with_default_hint()
            })?;
    }

    #[cfg(target_os = "linux")]
    {
        let resolved = resolve_linux_open_target(&path)?;
        let mut child = tokio::process::Command::new("xdg-open")
            .arg(&resolved)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| {
                AppError::new(
                    "subprocess.spawn_failed",
                    format!("failed to launch xdg-open (install xdg-utils): {}", e),
                )
                .with_default_hint()
            })?;
        // Reap the short-lived launcher in the background so it does not
        // remain as a zombie under the Tauri process (Unix has zombies).
        tokio::spawn(async move {
            match child.wait().await {
                Ok(status) if !status.success() => {
                    eprintln!("warning: xdg-open exited with status: {}", status);
                }
                Err(e) => eprintln!("warning: xdg-open wait failed: {}", e),
                _ => {}
            }
        });
    }

    Ok(())
}

/// #466 -- insert a spawned ffmpeg child into the global PROCESS_TRACKER so
/// the CloseRequested flow (#523) can kill it on app exit. Returns the UUID
/// used as the map key; the caller must pass it back to `untrack_child` on
/// process completion.
///
/// #756 -- the value type is now [`TrackedChild`] (child + optional OS
/// process-tree kill state). Callers that don't need tree-kill protection
/// should pass `TrackedChild::no_job(child)` (tests / single-process callers).
async fn track_child(tracked: TrackedChild) -> Uuid {
    let tracker = process_tracker();
    let mut guard = tracker.lock().await;
    let id = Uuid::new_v4();
    guard.insert(id, tracked);
    id
}

/// #466 -- remove a tracked child from PROCESS_TRACKER. Returns the child
/// so the caller can still `.wait()` / `.kill()` it outside the tracker
/// lock. Returns None if the entry was already drained (e.g. by
/// `kill_tracked_processes`).
///
/// #756 -- discards the Job Object handle (if any) when extracting the
/// child. On the **happy path** (process completed normally and we now
/// want to `.wait()` it) the Python CLI has already exited, so the Job is
/// empty and dropping the handle is a no-op. On the **cancellation path**
/// `untrack_child` returns `None` because `kill_tracked_processes` has
/// already drained the tracker (dropping both the child and the Job),
/// fire-ing tree kill via `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`.
async fn untrack_child(id: Uuid) -> Option<tokio::process::Child> {
    let tracker = process_tracker();
    let mut guard = tracker.lock().await;
    guard.remove(&id).map(|tracked| tracked.child)
}

/// #466 -- parse a single ffmpeg `-progress` line. ffmpeg emits key=value
/// lines once per second (out_time, out_time_ms, speed, bitrate, ...) and
/// a terminal `progress=end` or `progress=continue`. We only care about
/// `out_time_ms` (for the percent bar) and `progress=end` (for the terminal
/// event). Returns None for every other key.
///
/// Task 12 で `run_ffmpeg_export_attempt` を削除後、呼び出し元は tests のみ。
/// #[cfg(test)] で test ビルドのみに限定し dead_code 警告を抑止。
#[cfg(test)]
fn parse_progress_line(line: &str) -> Option<ProgressSignal> {
    let line = line.trim();
    if let Some(rest) = line.strip_prefix("out_time_ms=") {
        rest.trim()
            .parse::<i64>()
            .ok()
            .map(ProgressSignal::OutTimeMs)
    } else if let Some(rest) = line.strip_prefix("out_time_us=") {
        // Newer ffmpeg builds emit out_time_us instead of out_time_ms even
        // though the unit is still microseconds. Accept both so we don't
        // miss progress on future releases.
        rest.trim()
            .parse::<i64>()
            .ok()
            .map(ProgressSignal::OutTimeMs)
    } else if line == "progress=end" {
        Some(ProgressSignal::End)
    } else {
        None
    }
}

/// #466 -- internal enum for parsed progress lines.
///
/// Task 12 で `run_ffmpeg_export_attempt` を削除後、参照元は tests のみ。
/// #[cfg(test)] で test ビルドのみに限定し dead_code 警告を抑止。
#[cfg(test)]
#[derive(Debug, PartialEq)]
enum ProgressSignal {
    /// ffmpeg's `out_time_ms` is actually in microseconds (the name is a
    /// historical artifact). Caller must divide by 1_000_000 to get seconds.
    OutTimeMs(i64),
    End,
}

/// #466 -- keep the last `max_bytes` bytes of `buf` as a UTF-8 lossy
/// string. Used so the error message returned to the frontend stays
/// bounded even if ffmpeg dumps pages of diagnostics.
///
/// Task 12 で `run_ffmpeg_export_attempt` を削除後、呼び出し元は tests のみ。
/// #[cfg(test)] で test ビルドのみに限定し dead_code 警告を抑止。
#[cfg(test)]
fn tail_string(buf: &[u8], max_bytes: usize) -> String {
    let start = buf.len().saturating_sub(max_bytes);
    String::from_utf8_lossy(&buf[start..]).trim().to_string()
}

/// Append `chunk` to a rolling `tail` buffer, keeping at most ~`max_tail`
/// trailing bytes. Used by `drain_to_bounded_tail` (the start_detect /
/// start_export stderr drains) so a chatty child can't grow the buffer without
/// bound while still preserving the most recent output for the error message
/// (audit P2-15). Drains only when the buffer exceeds `max_tail * 2`, amortising
/// the shift cost.
fn append_bounded_tail(tail: &mut Vec<u8>, chunk: &[u8], max_tail: usize) {
    tail.extend_from_slice(chunk);
    if tail.len() > max_tail * 2 {
        let drop = tail.len() - max_tail;
        tail.drain(0..drop);
    }
}

/// Drain an async reader (a child's stderr) into a bounded tail, reading in
/// fixed-size chunks so the buffer stays bounded even when the child emits a
/// huge newline-free run or carriage-return-only progress (e.g. ffmpeg `\r`).
/// The earlier newline-delimited read accumulated a whole "line" before
/// bounding, so a newline-free stream could grow unbounded before EOF
/// (audit #837 codex review). Returns at most ~`max_tail` trailing bytes.
async fn drain_to_bounded_tail<R>(reader: R, max_tail: usize) -> Vec<u8>
where
    R: tokio::io::AsyncRead + Unpin,
{
    use tokio::io::AsyncReadExt;
    let mut reader = reader;
    let mut tail: Vec<u8> = Vec::with_capacity(max_tail.saturating_mul(2).max(1));
    let mut chunk = [0u8; 1024];
    loop {
        match reader.read(&mut chunk).await {
            Ok(0) => break,
            Ok(n) => append_bounded_tail(&mut tail, &chunk[..n], max_tail),
            Err(_) => break,
        }
    }
    tail
}

/// #569 -- detect command parameters surfaced from the GUI's drop screen.
///
/// All fields are optional so the frontend can pass only the controls
/// the user adjusted; missing values are translated into "use the CLI
/// default" by leaving the corresponding `--option` off the argv.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectParams {
    pub blackout_threshold: Option<f64>,
    pub min_blackout_duration: Option<f64>,
    pub min_match_duration: Option<f64>,
    pub workers: Option<u32>,
    pub no_audio: Option<bool>,
    pub no_cache: Option<bool>,
    /// `Some(true)` -> `--gpu`, `Some(false)` -> `--no-gpu`, `None` -> auto.
    pub gpu: Option<bool>,
    pub gpu_vendor: Option<String>,
    /// #1136 -- `Some(true)` -> `--masked` (chat-overlay masked recordings).
    /// Any other value leaves the flag off the argv so the CLI default
    /// (standard detection + zero-blackout masked fallback) applies.
    pub masked: Option<bool>,
    /// #1136 -- `Some(true)` -> `--vtuber` (inset game-area stream layouts).
    /// Mutually exclusive with `masked` (CLI exit 5); `start_detect` rejects
    /// the pair before spawning so a caller that bypasses the frontend's
    /// single-choice radio cannot reach the subprocess.
    pub vtuber: Option<bool>,
    /// #1141 -- KO / ASSIST 検出の統合。CLI の既定は **ON** なので、
    /// `Some(false)` -> `--no-indicators`、`Some(true)` -> `--indicators`、
    /// `None` は「CLI 既定に任せる」で flag を載せない。frontend は常に
    /// boolean を送るため、GUI 経由ではどちらかが必ず明示される。
    pub indicators: Option<bool>,
}

/// #569 -- one progress event emitted on channel `detect-progress`.
///
/// The shape mirrors the CLI's JSON-line schema (see
/// `allaganeye/detection/progress_emitter.py`).  Optional fields are
/// `None` when the CLI omitted them from the wire payload (the emitter
/// drops `None`-valued extras at the source so the frontend doesn't
/// have to disambiguate `null` vs absent).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct DetectProgress {
    pub phase: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completed: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub elapsed_s: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub eta_s: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blackout_frames: Option<u64>,
    /// On the terminal `phase="done"` event the CLI sets this to the
    /// path of the freshly-written metadata.json so the frontend can
    /// `load_metadata` it without deriving the path itself.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metadata_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub matches: Option<u64>,
    /// Free-form context (e.g. CLI stderr tail on `phase="error"`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// Probing phase: video duration in seconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_s: Option<f64>,
    /// Probing phase: video width in pixels.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    /// Probing phase: video height in pixels.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    /// Probing phase: video frame rate.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fps: Option<f64>,
    /// Probing phase: video codec (h264 / hevc / ...).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub codec: Option<String>,
    /// `chunk_dispatch` phase: number of decode chunks pending.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chunks: Option<u32>,
    /// `cache_hit` phase: number of boundaries restored from cache.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub boundaries: Option<u32>,
    /// `start` phase: source video path (echoes the request).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// #813 -- detect run identifier echoed back to the frontend on every
    /// event so the listener can fence out stragglers from a previous
    /// (cancelled) run. The CLI never emits this; `start_detect` injects it
    /// via `stamp_run_id` on every `detect-progress` emit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
}

/// #569 -- terminal payload returned to the frontend when detect finishes.
///
/// The frontend reads `metadata_path` and calls `load_metadata` to populate
/// the complete screen.
#[derive(Debug, Clone, Serialize)]
pub struct DetectResult {
    pub metadata_path: String,
    pub matches: u64,
}

/// #648 -- truncate `line` to at most `max_chars` Unicode chars and escape
/// non-printable control characters (except `\t` / `\n` / `\r`) as `\xNN`
/// so they don't inject terminal escape sequences into stderr.
fn truncate_and_escape(line: &str, max_chars: usize) -> String {
    line.chars()
        .take(max_chars)
        .map(|c| match c {
            '\t' | '\n' | '\r' => c.to_string(),
            c if (c as u32) < 0x20 => format!("\\x{:02X}", c as u32),
            c => c.to_string(),
        })
        .collect()
}

/// #569 -- pure parser for one JSON-lines progress event.  Returns
/// `None` for blank lines or lines that fail to deserialize so a stray
/// stdout write from the CLI doesn't break the overall stream.
///
/// #648 -- malformed JSON (non-empty / non-whitespace lines that fail to
/// deserialize) は silent skip ではなく `eprintln!` で warn 出力するよう
/// 拡張済。空行 / 空白のみ行 (LF flush 等で発生) は引き続き silent skip。
/// public signature は変えていない (戻り値も呼び出し側も既存通り)。
fn parse_detect_progress_line(line: &str) -> Option<DetectProgress> {
    parse_detect_progress_line_with_warn(line, |msg| eprintln!("{}", msg))
}

/// #648 -- testable variant: takes a `on_warn` closure to capture warn
/// output, so cargo test can assert on the warning content without
/// touching the real stderr stream. Production wrapper above passes
/// `eprintln!`.
fn parse_detect_progress_line_with_warn(
    line: &str,
    mut on_warn: impl FnMut(&str),
) -> Option<DetectProgress> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    match serde_json::from_str(trimmed) {
        Ok(p) => Some(p),
        Err(_) => {
            let escaped = truncate_and_escape(trimmed, 64);
            on_warn(&format!(
                "[parse_detect_progress_line] malformed JSON (len={}): \"{}\"",
                trimmed.len(),
                escaped,
            ));
            None
        }
    }
}

/// #646 -- how to invoke the `allaganeye` CLI from Rust.
///
/// Wraps the executable plus any prefix arguments (e.g. `-m allaganeye`
/// when the executable is `python`) plus an optional working directory
/// (e.g. the worktree root for the `python -m` fallback so the
/// development checkout's `allaganeye/` package is on `sys.path`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllaganeyeCommand {
    pub program: String,
    pub prefix_args: Vec<String>,
    pub cwd: Option<PathBuf>,
}

/// #569 / #646 -- resolve how to invoke the `allaganeye` CLI.
///
/// Resolution order:
/// 1. `ALLAGANEYE_BIN` env var (override / escape hatch). Single
///    executable path, no prefix args, no cwd.
/// 2. `<bundle_resource_dir>/allaganeye.bat` (Portable ZIP production
///    path, #615). Resource dir is the directory the Tauri bundle
///    extracted to; we look for the same `allaganeye.bat` the ZIP
///    layout ships with.
/// 3. `python -m allaganeye` fallback so `npm run tauri dev` works
///    in a fresh worktree without `pip install -e .` and without
///    setting `ALLAGANEYE_BIN`. `cwd` is the nearest ancestor of
///    `current_dir()` that contains `pyproject.toml`, ensuring the
///    worktree's `allaganeye/` package is the first match on
///    `sys.path[0]` (cwd injected by Python `-m`).
fn resolve_allaganeye_command(app: &tauri::AppHandle) -> AllaganeyeCommand {
    if let Some(cmd) = resolve_from_env(std::env::var("ALLAGANEYE_BIN").ok()) {
        return cmd;
    }
    if let Ok(resource_dir) = app.path().resource_dir() {
        if let Some(cmd) = resolve_from_resource_dir(&resource_dir) {
            return cmd;
        }
    }
    resolve_python_fallback(find_worktree_root(std::env::current_dir().ok()))
}

/// Test helper: resolve from the `ALLAGANEYE_BIN` env var value (if any).
/// Returns `None` for missing / empty env var so the caller can fall
/// through to the next stage.
fn resolve_from_env(env_value: Option<String>) -> Option<AllaganeyeCommand> {
    let path = env_value?;
    if path.is_empty() {
        return None;
    }
    Some(AllaganeyeCommand {
        program: path,
        prefix_args: vec![],
        cwd: None,
    })
}

/// Test helper: resolve from a Tauri bundle resource directory by
/// looking for `allaganeye.bat`. Returns `None` when the bat is
/// absent so dev builds fall through to the python fallback.
fn resolve_from_resource_dir(resource_dir: &Path) -> Option<AllaganeyeCommand> {
    let bat = resource_dir.join("allaganeye.bat");
    if bat.exists() {
        Some(AllaganeyeCommand {
            program: bat.to_string_lossy().to_string(),
            prefix_args: vec![],
            cwd: None,
        })
    } else {
        None
    }
}

/// Windows ships `python.exe`; Debian/Ubuntu only provide `python3`.
#[cfg(target_os = "windows")]
const PYTHON_FALLBACK_PROGRAM: &str = "python";
#[cfg(not(target_os = "windows"))]
const PYTHON_FALLBACK_PROGRAM: &str = "python3";

/// Test helper: build the `python -m allaganeye` (Windows) /
/// `python3 -m allaganeye` (Unix) fallback command.
/// `cwd` is whatever the caller decided is the worktree root (or
/// `None` if no anchor was found, in which case Python's import
/// machinery still finds globally-installed packages).
fn resolve_python_fallback(cwd: Option<PathBuf>) -> AllaganeyeCommand {
    AllaganeyeCommand {
        program: PYTHON_FALLBACK_PROGRAM.to_string(),
        prefix_args: vec!["-m".to_string(), "allaganeye".to_string()],
        cwd,
    }
}

/// Test helper: walk the ancestors of `start` looking for the
/// directory that holds `pyproject.toml`. Returns `None` for
/// missing `start` or no anchor in the chain (e.g. when invoked
/// outside the worktree, in which case the python fallback runs
/// without `cwd` override).
fn find_worktree_root(start: Option<PathBuf>) -> Option<PathBuf> {
    let start = start?;
    for ancestor in start.ancestors() {
        if ancestor.join("pyproject.toml").exists() {
            return Some(ancestor.to_path_buf());
        }
    }
    None
}

/// #813 -- stamp the active detect run's id onto a progress event before
/// emitting it. Centralises the injection so every `detect-progress` emit
/// in `start_detect` carries the run id and the frontend can drop
/// stragglers from a previous run (audit P1-1).
fn stamp_run_id(mut progress: DetectProgress, run_id: &str) -> DetectProgress {
    progress.run_id = Some(run_id.to_string());
    progress
}

/// #813 (iterate-review #4) -- the single sink for `detect-progress` events
/// out of `start_detect`. Routing every emit through here guarantees the run
/// id is stamped exactly once, so a future emit path can't silently bypass
/// the frontend's run-id fence (the same "new code path forgets a required
/// wiring step" failure class that bit detection cache keys). Do NOT call
/// `app.emit("detect-progress", ...)` directly -- always use this.
fn emit_detect_progress(app: &tauri::AppHandle, run_id: &str, progress: DetectProgress) {
    let _ = app.emit("detect-progress", stamp_run_id(progress, run_id));
}

/// #569 -- assemble argv for `allaganeye detect --progress-format json`.
/// Pulled out of `start_detect` so unit tests can pin flag ordering and
/// the plumbing of optional `DetectParams` -> CLI flags without spawning
/// a subprocess.
fn detect_command_args(video_path: &str, output_dir: &str, params: &DetectParams) -> Vec<String> {
    let mut args: Vec<String> = vec![
        "detect".to_string(),
        video_path.to_string(),
        "-o".to_string(),
        output_dir.to_string(),
        "--progress-format".to_string(),
        "json".to_string(),
    ];
    if let Some(v) = params.blackout_threshold {
        args.push("--blackout-threshold".to_string());
        args.push(format!("{v}"));
    }
    if let Some(v) = params.min_blackout_duration {
        args.push("--min-blackout-duration".to_string());
        args.push(format!("{v}"));
    }
    if let Some(v) = params.min_match_duration {
        args.push("--min-match-duration".to_string());
        args.push(format!("{v}"));
    }
    if let Some(v) = params.workers {
        args.push("--workers".to_string());
        args.push(format!("{v}"));
    }
    if params.no_audio.unwrap_or(false) {
        args.push("--no-audio".to_string());
    }
    if params.no_cache.unwrap_or(false) {
        args.push("--no-cache".to_string());
    }
    match params.gpu {
        Some(true) => args.push("--gpu".to_string()),
        Some(false) => args.push("--no-gpu".to_string()),
        None => {}
    }
    if let Some(vendor) = params.gpu_vendor.as_deref() {
        if !vendor.is_empty() {
            args.push("--gpu-vendor".to_string());
            args.push(vendor.to_string());
        }
    }
    // #1136 -- 検知経路。`standard` では両方 omit なので、`--gpu-vendor` まで
    // の argv は #1136 以前と 1 バイトも変わらない (unit test で pin)。
    if params.masked.unwrap_or(false) {
        args.push("--masked".to_string());
    }
    if params.vtuber.unwrap_or(false) {
        args.push("--vtuber".to_string());
    }
    // #1141 -- KO / ASSIST 検出の統合。CLI の既定は ON なので、OFF を選んだ
    // ときだけ `--no-indicators` を載せる (`None` は CLI 既定 = ON に任せる)。
    match params.indicators {
        Some(true) => args.push("--indicators".to_string()),
        Some(false) => args.push("--no-indicators".to_string()),
        None => {}
    }
    args
}

/// #1136 -- 検知経路の排他検証。`--masked` と `--vtuber` は CLI で相互排他
/// (同時指定は exit 5) なので、subprocess を起動する前に Rust 側で拒否する。
///
/// フロントエンドは 3 値 radio (`detectionPath`) なので両方を送る経路は無いが、
/// `start_detect` は Tauri command として直接 invoke できるため、frontend の型に
/// 依存しない fail-closed を Rust 側にも置く (多層防御)。argv 組み立てと同じく
/// 純関数にして unit test で pin する。
fn detect_params_conflict(params: &DetectParams) -> Option<AppError> {
    if params.masked == Some(true) && params.vtuber == Some(true) {
        return Some(
            AppError::new(
                "validation.detection_path_conflict",
                "masked and vtuber are mutually exclusive",
            )
            .with_default_hint(),
        );
    }
    None
}

/// #569 -- spawn `allaganeye detect --progress-format json` and stream
/// progress events to the frontend.
///
/// The child is registered with [`process_tracker`] so the
/// `CloseRequested` window-close flow (#523) and the user-pressed cancel
/// button on the detecting screen (#813) can kill it.  On cancel the
/// frontend invokes `kill_tracked_processes`, which drains the tracker and
/// drops this child's Job handle (tree-killing the Python CLI + ffmpeg
/// descendants, #756); the `untrack_child` below then returns `None`, so we
/// emit a `cancelled` event and return `subprocess.cancelled`.
#[tauri::command]
async fn start_detect(
    app: tauri::AppHandle,
    video_path: String,
    output_dir: String,
    params: DetectParams,
    run_id: String,
) -> Result<DetectResult, AppError> {
    // #1136 -- 引数検証は副作用 (output dir 作成 / spawn) より前に済ませる。
    if let Some(err) = detect_params_conflict(&params) {
        return Err(err);
    }
    let video = PathBuf::from(&video_path);
    if !video.exists() {
        return Err(AppError::new(
            "io.file_not_found",
            format!("video file not found: {}", video.display()),
        )
        .with_default_hint());
    }
    let output_buf = PathBuf::from(&output_dir);
    if let Err(e) = fs::create_dir_all(&output_buf) {
        return Err(AppError::new(
            "io.write_failed",
            format!("create output dir failed ({}): {}", output_buf.display(), e),
        )
        .with_default_hint());
    }

    let cmd_spec = resolve_allaganeye_command(&app);
    let detect_args = detect_command_args(&video_path, &output_dir, &params);

    let mut cmd = tokio::process::Command::new(&cmd_spec.program);
    for a in &cmd_spec.prefix_args {
        cmd.arg(a);
    }
    for a in &detect_args {
        cmd.arg(a);
    }
    // #646 review Round 4 補足 #8 -- cwd は `python -m allaganeye`
    // fallback のみで `Some(...)` になり、`find_worktree_root` で見つけた
    // worktree root を anchor して `sys.path[0]` 経由で `allaganeye` パッケージ
    // を import 可能にするためだけに設定する。Python 側 (allaganeye/ 配下)
    // は video_path / output_dir を絶対 path で受けるため現状は cwd 非依存
    // で動く。将来 Python 側で cwd-relative path 解決を追加する場合は、
    // 本 fallback のときだけ cwd が worktree root になり挙動が静かに変わる
    // 可能性があるので注意。env / bundle 経路では `cwd = None` なので
    // OS デフォルト cwd で起動する。
    if let Some(cwd) = &cmd_spec.cwd {
        cmd.current_dir(cwd);
    }
    // #656 -- Windows の Python は default で `sys.stdout.encoding=cp932`
    // になるため、日本語含む path を JSON-line stream に乗せて出力すると
    // Rust 側 (UTF-8 前提の reader) で decode 失敗する。`PYTHONIOENCODING`
    // を `utf-8:replace` に固定して CLI 側 stdout/stderr を UTF-8 強制し、
    // encode 不能 byte は U+FFFD で置換する (PR #657 Python 側
    // `errors="replace"` と対称)。
    cmd.env("PYTHONIOENCODING", "utf-8:replace");
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    process_util::apply_no_window(&mut cmd);
    process_util::apply_process_group(&mut cmd);

    // #646 -- spawn failure messages need to surface the resolved
    // program (e.g. "python -m allaganeye") so the GUI error display
    // can hint at which stage of the resolution chain failed.
    let resolved_label = if cmd_spec.prefix_args.is_empty() {
        cmd_spec.program.clone()
    } else {
        format!("{} {}", cmd_spec.program, cmd_spec.prefix_args.join(" "))
    };
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("spawn allaganeye failed ({}): {}", resolved_label, e))?;
    let stdout = match child.stdout.take() {
        Some(stdout) => stdout,
        None => {
            abandon_spawned_child(child).await;
            return Err("failed to capture allaganeye stdout".to_string().into());
        }
    };
    let stderr = match child.stderr.take() {
        Some(stderr) => stderr,
        None => {
            abandon_spawned_child(child).await;
            return Err("failed to capture allaganeye stderr".to_string().into());
        }
    };

    // #756 -- attach Windows Job Object so cancelling detect reaps the
    // Python CLI plus the N ffmpeg children spawned by the GPU detector
    // (`gpu_detector.py`). On non-Windows this is a no-op (`job = None`).
    // Failure to create/assign the Job is downgraded to a warning: detect
    // proceeds without tree-kill protection rather than failing outright,
    // matching the existing `apply_no_window` defensive posture.
    #[cfg(windows)]
    let job: Option<process_util::job_object::ProcessJob> = {
        match process_util::job_object::ProcessJob::new() {
            Ok(j) => {
                if let Some(raw) = child.raw_handle() {
                    if let Err(e) = j.assign(raw) {
                        eprintln!(
                            "warning: AssignProcessToJobObject failed: {} \
                             (detect descendants may be orphaned on cancel)",
                            e
                        );
                    }
                } else {
                    // #756 review #2: surface unexpected None so a tokio
                    // contract change does not silently disable tree kill.
                    eprintln!(
                        "warning: child.raw_handle() returned None for detect \
                         spawn (detect descendants may be orphaned on cancel)"
                    );
                }
                Some(j)
            }
            Err(e) => {
                eprintln!(
                    "warning: CreateJobObject failed: {} \
                     (detect descendants may be orphaned on cancel)",
                    e
                );
                None
            }
        }
    };
    #[cfg(unix)]
    let process_group = unix_process_group_of_child(&child);
    let tracked_id = track_child(TrackedChild {
        child,
        #[cfg(windows)]
        job,
        #[cfg(unix)]
        process_group,
    })
    .await;

    // Stderr drains in parallel into a bounded tail buffer so the OS
    // pipe doesn't fill up if the CLI is chatty under -v / verbose.
    // #656 -- avoid `lines()` for the same UTF-8 強制 reason as stdout
    // above. The tail is exposed only when the child exits non-zero, so
    // line semantics are not load-bearing -- we just need the trailing
    // bytes intact for the GUI error display.
    // #838 -- drain in fixed-size chunks via the shared bounded helper
    // (not a newline-delimited accumulator) so the tail stays bounded even
    // for newline-free / CR-only child output (e.g. ffmpeg progress). The
    // earlier inline read_until loop only bounded after a whole line, so a
    // newline-free run could grow without limit before EOF. This converges
    // start_detect with start_export (#837) on drain_to_bounded_tail.
    let stderr_handle = tokio::spawn(async move { drain_to_bounded_tail(stderr, 2048).await });

    let mut metadata_path: Option<String> = None;
    let mut total_matches: u64 = 0;
    // #656 -- `AsyncBufReadExt::lines()` returns `String` and therefore
    // imposes strict UTF-8 decoding on the Python child's stdout. On
    // Windows the child's `sys.stdout.encoding` defaults to cp932 (or any
    // ANSI code page), so a JSON-line stream containing 日本語 path bytes
    // would kill the reader with `InvalidData`. We read raw bytes per
    // newline and apply `String::from_utf8_lossy` so any stray non-UTF-8
    // byte becomes U+FFFD instead of aborting the stream. `PYTHONIOENCODING
    // = utf-8:replace` set above is the primary fix; this is the defensive layer.
    let mut reader = BufReader::new(stdout);
    let mut line_buf: Vec<u8> = Vec::with_capacity(1024);

    loop {
        line_buf.clear();
        match reader.read_until(b'\n', &mut line_buf).await {
            Ok(0) => break,
            Ok(_) => {
                while matches!(line_buf.last(), Some(b'\n') | Some(b'\r')) {
                    line_buf.pop();
                }
                let line = String::from_utf8_lossy(&line_buf);
                if let Some(progress) = parse_detect_progress_line(&line) {
                    if progress.phase == "done" {
                        if let Some(ref p) = progress.metadata_path {
                            metadata_path = Some(p.clone());
                        }
                        if let Some(m) = progress.matches {
                            total_matches = m;
                        }
                    }
                    emit_detect_progress(&app, &run_id, progress);
                }
            }
            Err(e) => {
                // stdout pipe hiccup -- still try to wait the child so
                // we don't leak a zombie.  The error path below sets the
                // error event.
                let msg = format!("stdout read error: {e}");
                emit_detect_progress(
                    &app,
                    &run_id,
                    DetectProgress {
                        phase: "error".to_string(),
                        message: Some(msg.clone()),
                        ..Default::default()
                    },
                );
                break;
            }
        }
    }

    let mut child = match untrack_child(tracked_id).await {
        Some(c) => c,
        None => {
            // Drained by `kill_tracked_processes` -- treat as user cancel.
            emit_detect_progress(
                &app,
                &run_id,
                DetectProgress {
                    phase: "cancelled".to_string(),
                    ..Default::default()
                },
            );
            return Err(
                AppError::new("subprocess.cancelled", "detect cancelled").with_default_hint()
            );
        }
    };

    let status = child
        .wait()
        .await
        .map_err(|e| format!("wait allaganeye failed: {e}"))?;
    let stderr_tail = stderr_handle.await.unwrap_or_default();

    if !status.success() {
        let tail = String::from_utf8_lossy(&stderr_tail).trim().to_string();
        let msg = if tail.is_empty() {
            format!("allaganeye exited with status {:?}", status.code())
        } else {
            format!(
                "allaganeye exited with status {:?}: {}",
                status.code(),
                tail
            )
        };
        emit_detect_progress(
            &app,
            &run_id,
            DetectProgress {
                phase: "error".to_string(),
                message: Some(msg.clone()),
                ..Default::default()
            },
        );
        return Err(AppError::new("subprocess.exit_failed", msg).with_default_hint());
    }

    let metadata_path = metadata_path.ok_or_else(|| {
        AppError::new(
            "internal.error",
            "detect completed but no metadata_path was emitted",
        )
        .with_default_hint()
    })?;

    Ok(DetectResult {
        metadata_path,
        matches: total_matches,
    })
}

/// #614 -- Returns the install-directory log path (`<install_dir>/logs`) so the
/// frontend ErrorModal can show the user where crash logs are written.
#[tauri::command]
fn get_log_dir() -> Result<String, AppError> {
    logging::log_dir()
        .map(|p| p.to_string_lossy().to_string())
        .map_err(|e| {
            AppError::new(
                "path.install_dir_unresolved",
                format!("could not resolve log dir: {}", e),
            )
            .with_default_hint()
        })
}

/// #614 -- Dev-only command that triggers a panic. Used by the frontend smoke
/// test (DevTools console: `await window.__aeInvoke('dev_force_panic')`) to
/// verify the panic hook + ErrorModal end-to-end. Symbol is absent in release
/// builds.
///
/// Must be `async`: a sync `tauri::command` runs through an `extern "C"`
/// boundary that does not allow unwinding, so a panic inside a sync command
/// triggers a secondary "panic in a function that cannot unwind" abort that
/// kills the process before the frontend can render the ErrorModal. async
/// commands run on the tokio runtime which catches the panic at the task
/// boundary, letting the WebView keep running.
#[cfg(debug_assertions)]
#[tauri::command]
async fn dev_force_panic() -> Result<(), AppError> {
    panic!("dev_force_panic invoked from frontend");
}

/// #669 -- Snapshot of `probe_environment_info` output. Sent to the frontend
/// where `formatSystemInfo()` (`gui/src/lib/systemInfo.ts`) renders it as the
/// `## 環境情報` section of the Markdown body that the ErrorModal
/// `[Issue 本文をコピー]` button writes to the clipboard. Combined with
/// `metadata.system_info` GPU vendor data at render time.
///
/// Snake-case field names match the existing `metadata.system_info` JSON
/// convention (see `gui/src/types/metadata.generated.ts::SystemInfo`).
///
/// Why a separate Tauri probe: the original spec/plan assumed
/// `metadata.system_info` already contained OS/CPU/Memory/Disk; in reality
/// the Python side only writes 3 GPU fields there (#669 plan revision).
#[derive(Debug, Clone, serde::Serialize)]
pub struct EnvironmentProbe {
    pub allaganeye_version: String,
    pub os_name: String,
    pub cpu_info: String,
    pub memory_total_gb: Option<f64>,
    pub disk_free_gb: Option<f64>,
    pub disk_total_gb: Option<f64>,
    pub disk_drive: Option<String>,
}

/// #669 -- Probes OS / CPU / Memory / Disk info via the `sysinfo` crate so
/// the ErrorModal `[Issue 本文をコピー]` button can fill the `bug_report.yml`
/// `## 環境情報` Markdown section with values matching the form's placeholder
/// format (`allaganeye 0.2.0 (Windows 11) / CPU: ... / Memory: ... GB`).
///
/// Disk metrics come from the disk that contains the install dir
/// (`<exe-parent>`). When that disk cannot be matched, all `disk_*` fields
/// are `None` (graceful — the caller renders a partial `environment` block).
///
/// Always succeeds (returns the struct directly, never `Result`); individual
/// optional fields fall back to `None` rather than failing the whole probe.
#[tauri::command]
fn probe_environment_info() -> EnvironmentProbe {
    probe_environment_info_inner()
}

/// Pure inner function (no Tauri wrapping) for unit testing.
fn probe_environment_info_inner() -> EnvironmentProbe {
    use sysinfo::{CpuRefreshKind, Disks, MemoryRefreshKind, RefreshKind, System};

    let allaganeye_version = env!("CARGO_PKG_VERSION").to_string();

    // OS name: prefer long_os_version() ("Microsoft Windows 11 ..."), then
    // fall back to "<name> <version>", then to std::env::consts::OS.
    let os_name = match System::long_os_version().ok() {
        Some(s) if !s.trim().is_empty() => s.trim().to_string(),
        _ => match (System::name().ok(), System::os_version().ok()) {
            (Some(n), Some(v)) => format!("{} {}", n.trim(), v.trim()).trim().to_string(),
            (Some(n), None) => n.trim().to_string(),
            _ => std::env::consts::OS.to_string(),
        },
    };

    // CPU + Memory (sysinfo 0.40+ returns Result; treat probe failure as unknown)
    let mut sys = System::new_with_specifics(
        RefreshKind::nothing()
            .with_cpu(CpuRefreshKind::nothing())
            .with_memory(MemoryRefreshKind::nothing().with_ram()),
    )
    .ok();
    let (logical, cpu_brand, total_mem_bytes) = if let Some(sys) = sys.as_mut() {
        sys.refresh_cpu_list(CpuRefreshKind::nothing());
        sys.refresh_memory();
        let cpus = sys.cpus();
        (
            cpus.len(),
            cpus.first().map(|c| c.brand().trim().to_string()),
            sys.total_memory(),
        )
    } else {
        (0, None, 0)
    };
    let physical = System::physical_core_count().ok();
    let cpu_info = match cpu_brand.as_deref() {
        Some(brand) if !brand.is_empty() => match physical {
            Some(p) if p != logical && logical > 0 => format!("{} ({}C/{}T)", brand, p, logical),
            _ if logical > 0 => format!("{} ({}T)", brand, logical),
            _ => brand.to_string(),
        },
        _ if logical > 0 => format!("{} threads", logical),
        _ => "(unknown CPU)".to_string(),
    };

    let memory_total_gb = if total_mem_bytes > 0 {
        Some(bytes_to_gb(total_mem_bytes))
    } else {
        None
    };

    // Disk: pick the disk whose mount_point is the longest prefix of the install dir
    let install_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(std::path::Path::to_path_buf));
    let disks = Disks::new_with_refreshed_list().ok();

    let (disk_free_gb, disk_total_gb, disk_drive) = match (install_dir, disks.as_ref()) {
        (Some(install), Some(disks)) => {
            let best = disks
                .iter()
                .filter(|d| install.starts_with(d.mount_point()))
                .max_by_key(|d| d.mount_point().as_os_str().len());
            match best {
                Some(d) => (
                    Some(bytes_to_gb(d.available_space())),
                    Some(bytes_to_gb(d.total_space())),
                    Some(strip_trailing_separator(&d.mount_point().to_string_lossy())),
                ),
                None => (None, None, None),
            }
        }
        _ => (None, None, None),
    };

    EnvironmentProbe {
        allaganeye_version,
        os_name,
        cpu_info,
        memory_total_gb,
        disk_free_gb,
        disk_total_gb,
        disk_drive,
    }
}

#[inline]
fn bytes_to_gb(bytes: u64) -> f64 {
    (bytes as f64) / (1024.0 * 1024.0 * 1024.0)
}

/// Strip a trailing `/` or `\` from a path string. Used for disk_drive so the
/// frontend can render `"E:"` (matching `bug_report.yml` placeholder `on E:`)
/// instead of the OS-native `"E:\\"`.
fn strip_trailing_separator(s: &str) -> String {
    let trimmed = s.trim_end_matches(['\\', '/']);
    if trimmed.is_empty() {
        s.to_string()
    } else {
        trimmed.to_string()
    }
}

/// #669 -- Returns the tail of the install-dir log file
/// (`<install_dir>/logs/error-YYYYMMDD.log`). Falls back to previous day's log
/// if today's is missing or empty. Returns `""` when neither today nor
/// yesterday has a log (not an error).
///
/// Used by the frontend ErrorModal's `[Issue 本文をコピー]` button to fill
/// the `## ログファイル (末尾抜粋)` section of the Markdown body it writes
/// to the clipboard.
#[tauri::command]
fn read_error_log_tail(line_count: usize) -> Result<String, AppError> {
    let log_dir = logging::log_dir().map_err(|e| {
        AppError::new(
            "path.install_dir_unresolved",
            format!("could not resolve log dir: {}", e),
        )
        .with_default_hint()
    })?;
    read_error_log_tail_inner(&log_dir, line_count)
}

/// Defense-in-depth upper bound for `read_error_log_tail`'s `line_count`
/// argument. The only current caller (`ErrorModal.tsx::LOG_TAIL_LINE_COUNT`)
/// hardcodes 300, so this cap is unreachable today, but it prevents future
/// callers (or a malicious extension reaching the Tauri IPC) from triggering
/// an allocation panic via `VecDeque::with_capacity(usize::MAX)`. The chosen
/// ceiling (10000) is far above any practical "log tail" use case yet small
/// enough to fit comfortably in memory.
const MAX_TAIL_LINES: usize = 10000;

/// Pure inner function for unit testing without log_dir() side effects. Tries
/// today's log first, then falls back to yesterday's. Returns `""` when both
/// are missing or empty (not an error). `line_count == 0` short-circuits to
/// `""` (avoids unbounded growth of the tail buffer); `line_count` greater
/// than `MAX_TAIL_LINES` is silently capped.
fn read_error_log_tail_inner(
    log_dir: &std::path::Path,
    line_count: usize,
) -> Result<String, AppError> {
    use std::collections::VecDeque;
    use std::io::{BufRead, BufReader};

    if line_count == 0 {
        return Ok(String::new());
    }
    // #669 -- /iterate-review Round 2 #2: defense-in-depth cap to avoid
    // `VecDeque::with_capacity(usize::MAX)` allocation panic if a future
    // caller forgets to bound the input.
    let line_count = line_count.min(MAX_TAIL_LINES);

    let today = logging::current_ymd_compact();
    let yesterday = logging::ymd_compact_yesterday();

    for date in [today, yesterday].iter() {
        let path = log_dir.join(format!("error-{}.log", date));
        if !path.exists() {
            continue;
        }
        let file = std::fs::File::open(&path).map_err(|e| {
            AppError::new("io.read_failed", format!("read log failed: {}", e)).with_default_hint()
        })?;
        let reader = BufReader::new(file);
        let mut tail: VecDeque<String> = VecDeque::with_capacity(line_count);
        for line in reader.lines() {
            let line = line.map_err(|e| {
                AppError::new("io.read_failed", format!("read line failed: {}", e))
                    .with_default_hint()
            })?;
            if tail.len() == line_count {
                tail.pop_front();
            }
            tail.push_back(line);
        }
        if !tail.is_empty() {
            let joined: Vec<String> = tail.into_iter().collect();
            return Ok(joined.join("\n"));
        }
        // empty file → try next date
    }
    Ok(String::new())
}

/// #761 -- Encoder slot returned from Python `allaganeye encoder-slots`.
///
/// `encoder_kind` is the title-cased enum variant name (`"Nvenc"`,
/// `"Libx264"`, `"Qsv"`, `"Amf"`) that the frontend renders as the
/// encoder badge ("NVENC x3" etc.).
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct EncoderSlotJson {
    pub slot_index: u32,
    pub encoder_kind: String,
    pub display_label: String,
}

/// #761 -- Request shape for `enumerate_h264_encoders`. Frontend supplies
/// the metadata.json `system_info` slice.
#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnumerateEncodersRequest {
    pub vendors: Vec<String>,
    pub preference: Vec<String>,
    pub gpu_models: Vec<String>,
}

/// #761 -- Spawn `python -m allaganeye encoder-slots --vendors=... \
/// --preference=... --gpu-models=...` and parse the JSON array on stdout.
///
/// Codex review #2: enforce `PYTHONIOENCODING=utf-8:replace` to match
/// `start_detect` cp932 mitigation pattern.
#[tauri::command]
async fn enumerate_h264_encoders(
    app: tauri::AppHandle,
    req: EnumerateEncodersRequest,
) -> Result<Vec<EncoderSlotJson>, AppError> {
    let cmd_spec = resolve_allaganeye_command(&app);
    let mut cmd = tokio::process::Command::new(&cmd_spec.program);
    for a in &cmd_spec.prefix_args {
        cmd.arg(a);
    }
    cmd.arg("encoder-slots")
        .arg("--vendors")
        .arg(req.vendors.join(","))
        .arg("--preference")
        .arg(req.preference.join(","))
        .arg("--gpu-models")
        .arg(req.gpu_models.join(","))
        .env("PYTHONIOENCODING", "utf-8:replace")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(cwd) = &cmd_spec.cwd {
        cmd.current_dir(cwd);
    }
    process_util::apply_no_window(&mut cmd);

    let output = cmd.output().await.map_err(|e| {
        AppError::new(
            "subprocess.spawn_failed",
            format!("encoder-slots spawn: {}", e),
        )
        .with_default_hint()
    })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();
        return Err(AppError::new(
            "subprocess.exit_failed",
            format!("encoder-slots exit {}: {}", output.status, stderr),
        )
        .with_default_hint());
    }
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    serde_json::from_str::<Vec<EncoderSlotJson>>(&stdout).map_err(|e| {
        AppError::new(
            "subprocess.parse_failed",
            format!("encoder-slots stdout parse: {} (raw={})", e, stdout),
        )
        .with_default_hint()
    })
}

/// #761 -- Discriminated union of JSON-line events emitted by
/// `python -m allaganeye export --json`. See spec section 5.
#[derive(Debug, serde::Deserialize)]
#[serde(tag = "type")]
pub enum WireEvent {
    #[serde(rename = "progress")]
    Progress {
        match_index: u32,
        percent: f64,
        stage: String,
    },
    #[serde(rename = "fallback")]
    Fallback {
        match_index: u32,
        fallback_from: String,
        fallback_to: String,
        message: String,
    },
    #[serde(rename = "result")]
    Result {
        match_index: u32,
        output_path: String,
        duration_ms: u64,
        encoder_used: String,
    },
    #[serde(rename = "error")]
    Error {
        match_index: u32,
        error_kind: String,
        error_message: String,
        error_hint: Option<String>,
    },
    #[serde(rename = "summary")]
    Summary {
        success: u32,
        failure: u32,
        skipped: u32,
        cancelled: bool,
    },
    #[serde(other)]
    Unknown,
}

/// #761 -- Parse one ndjson line into `WireEvent`. `None` for empty / malformed.
fn parse_wire_event(line: &str) -> Option<WireEvent> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    serde_json::from_str(trimmed).ok()
}

/// 計画段階の `{"type":"error","message":"..."}` 行 (match_index なし) を拾う。
/// export / minimap / clips の `--json` は `AllaganEyeError` をこの形で 1 行出す
/// (ae-eval6 runner-04)。per-clip の error 行 (match_index 付き) は対象外。
fn parse_planning_error_message(line: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(line.trim()).ok()?;
    if value.get("type")?.as_str()? != "error" {
        return None;
    }
    if value.get("match_index").is_some() {
        return None;
    }
    value.get("message")?.as_str().map(|s| s.to_string())
}

/// #761 -- Request shape for `start_export` Tauri command.
#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartExportRequest {
    /// Full metadata JSON content (in-memory edited state). Passed via
    /// stdin to Python so sample mode (filePath=null) + unsaved edits
    /// are supported.
    pub metadata_json: serde_json::Value,
    pub output_dir: String,
    pub codec: String, // "copy" | "h264"
    pub name_pattern: String,
    pub excluded_indexes: Vec<u32>,
}

/// #893 -- Request payload for the `start_minimap` Tauri command.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartMinimapRequest {
    pub metadata_path: String,
    pub region: String,
    pub output_dir: String,
    pub name_pattern: String,
    #[serde(default)]
    pub excluded_indexes: Vec<u32>,
    #[serde(default)]
    pub expected_mtime_ms: Option<u64>,
    /// #893 R2 (Codex HIGH): explicit overwrite intent flag.
    /// When `true` (post-ConflictModal path), the CAS guard is bypassed
    /// deliberately. When `false` (default), an absent `expected_mtime_ms`
    /// is a caller bug / version skew and the guard rejects it fail-closed.
    #[serde(default)]
    pub overwrite: bool,
}

/// #893 -- Pixel region for a minimap crop proposal.
#[derive(serde::Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct RegionPx {
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
}

/// #893 -- Single proposal returned by `detect_minimap_regions`.
#[derive(serde::Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct MinimapProposal {
    pub match_index: u32,
    pub region: Option<RegionPx>,
    pub confidence: f64,
    pub scattered: bool,
}

/// #893 -- Request payload for `detect_minimap_regions`.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectMinimapRequest {
    pub metadata_path: String,
    #[serde(default)]
    pub excluded_indexes: Vec<u32>,
}

/// #893 -- Parse a single stdout line from the CLI proposal mode.
/// Returns `Some(MinimapProposal)` only when `type == "proposal"`.
fn parse_proposal_line(line: &str) -> Option<MinimapProposal> {
    let v: serde_json::Value = serde_json::from_str(line).ok()?;
    if v.get("type")?.as_str()? != "proposal" {
        return None;
    }
    let region = match v.get("region") {
        Some(r) if r.is_object() => Some(RegionPx {
            x: r.get("x")?.as_i64()?,
            y: r.get("y")?.as_i64()?,
            w: r.get("w")?.as_i64()?,
            h: r.get("h")?.as_i64()?,
        }),
        _ => None,
    };
    Some(MinimapProposal {
        match_index: v.get("match_index")?.as_u64()? as u32,
        region,
        confidence: v.get("confidence").and_then(|c| c.as_f64()).unwrap_or(0.0),
        scattered: v
            .get("scattered")
            .and_then(|s| s.as_bool())
            .unwrap_or(false),
    })
}

/// #893 R2 (Codex HIGH): the minimap CROP write-back must never run unguarded
/// by accident. Require an expected mtime UNLESS the caller explicitly opted
/// into overwrite (the post-ConflictModal path). A None mtime without overwrite
/// is a caller bug / version skew, not a deliberate overwrite -> fail closed.
fn minimap_write_guard(req: &StartMinimapRequest) -> Result<(), AppError> {
    if !req.overwrite && req.expected_mtime_ms.is_none() {
        return Err(AppError::new(
            "state.mtime_required",
            "minimap crop requires an expected mtime unless overwrite is set (refusing an unguarded write-back)",
        )
        .with_default_hint());
    }
    Ok(())
}

/// #1193: true when `path` is an absolute path on the host platform.
///
/// - Windows: `<drive>:\...` or a UNC `\\server\share\...`. A bare drive
///   (`E:`), a drive-relative root (`\x`) or a relative path (`x` / `.\x` /
///   `..\x`) is rejected.
/// - POSIX: a leading `/` (relative paths are rejected).
///
/// A relative output dir would otherwise resolve against the spawned CLI's
/// process CWD, and `ffmpeg -y` could overwrite silently. The TS side
/// (`isAbsoluteOutputPath`) is a platform-agnostic early guard; this function
/// is the authoritative host-platform check right before spawn.
fn is_absolute_output_dir(path: &str) -> bool {
    if path.is_empty() {
        return false;
    }
    #[cfg(not(windows))]
    {
        return path.starts_with('/');
    }
    #[cfg(windows)]
    {
        // Strip the extended-length prefix so `\\?\E:\x` is treated as `E:\x`.
        let stripped = path
            .strip_prefix("\\\\?\\UNC\\")
            .map(|rest| format!("\\\\{}", rest))
            .or_else(|| path.strip_prefix("\\\\?\\").map(str::to_string))
            .unwrap_or_else(|| path.to_string());
        let normalized = stripped.replace('/', "\\");
        if normalized.is_empty() {
            return false;
        }
        // UNC: `\\server\share\...`
        if let Some(rest) = normalized.strip_prefix("\\\\") {
            let mut parts = rest.splitn(2, '\\');
            let server = parts.next().unwrap_or("");
            let share = parts.next().unwrap_or("");
            return !server.is_empty() && !share.is_empty();
        }
        // Drive-absolute: `<letter>:\...`
        let bytes = normalized.as_bytes();
        bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\'
    }
}

/// #1193: reject a non-absolute output dir before the CLI spawns ffmpeg so the
/// value can never resolve against the process CWD.
fn require_absolute_output_dir(output_dir: &str) -> Result<(), AppError> {
    if is_absolute_output_dir(output_dir) {
        Ok(())
    } else {
        Err(AppError::new(
            "validation.path_not_absolute",
            "出力先は絶対パスで指定してください (相対パスはアプリの作業フォルダ基準で解決されます)",
        )
        .with_default_hint())
    }
}

/// #893 -- Build the positional + option argv for `allaganeye minimap`.
/// Factored out for unit-testability (mirrors the export argv-builder pattern).
fn build_minimap_argv(req: &StartMinimapRequest) -> Result<Vec<String>, AppError> {
    // #1193: reject a non-absolute output dir before the CLI spawns ffmpeg, so
    // the value can never resolve against the process CWD. Kept inside the
    // argv builder so its unit tests pin the guard to the command's arg path.
    require_absolute_output_dir(&req.output_dir)?;
    let mut argv = vec![
        "minimap".to_string(),
        req.metadata_path.clone(),
        "--json".to_string(),
        "--region".to_string(),
        req.region.clone(),
        "--output-dir".to_string(),
        req.output_dir.clone(),
        "--name-pattern".to_string(),
        req.name_pattern.clone(),
    ];
    // #893 R2: only pass --expected-mtime when NOT overwriting. When overwrite=true,
    // omitting the flag tells the Python CLI to skip its CAS check (deliberate
    // overwrite). Combined with minimap_write_guard, when !overwrite the mtime is
    // always Some (guard rejected None), so --expected-mtime is always emitted.
    if !req.overwrite {
        if let Some(m) = req.expected_mtime_ms {
            argv.push("--expected-mtime".to_string());
            argv.push(m.to_string());
        }
    }
    if !req.excluded_indexes.is_empty() {
        let joined = req
            .excluded_indexes
            .iter()
            .map(|i| i.to_string())
            .collect::<Vec<_>>()
            .join(",");
        argv.push("--exclude".to_string());
        argv.push(joined);
    }
    Ok(argv)
}

/// #761 -- Aggregate returned to frontend after Python exits.
#[derive(Debug, serde::Serialize)]
pub struct ExportSummary {
    pub success: u32,
    pub failure: u32,
    pub skipped: u32,
    pub cancelled: bool,
}

/// #761 -- Build the argv for `allaganeye export --stdin …`.
/// #1193: validates the (absolute) output dir before the CLI spawns ffmpeg.
fn build_export_argv(req: &StartExportRequest) -> Result<Vec<String>, AppError> {
    require_absolute_output_dir(&req.output_dir)?;
    let mut argv = vec![
        "export".to_string(),
        "--stdin".to_string(),
        "--json".to_string(),
        "--output-dir".to_string(),
        req.output_dir.clone(),
        "--codec".to_string(),
        req.codec.clone(),
        "--name-pattern".to_string(),
        req.name_pattern.clone(),
    ];
    let exclude = req
        .excluded_indexes
        .iter()
        .map(|i| i.to_string())
        .collect::<Vec<_>>()
        .join(",");
    if !exclude.is_empty() {
        argv.push("--exclude".to_string());
        argv.push(exclude);
    }
    Ok(argv)
}

#[tauri::command]
async fn start_export(
    app: tauri::AppHandle,
    req: StartExportRequest,
) -> Result<ExportSummary, AppError> {
    // Serialize before spawn: a serialization error must not leave a spawned
    // child untracked, and this avoids doing fallible work after spawn.
    let serialized_metadata = serde_json::to_vec(&req.metadata_json).map_err(|e| {
        AppError::new(
            "subprocess.serialize_failed",
            format!("metadata serialize: {}", e),
        )
        .with_default_hint()
    })?;
    let cmd_spec = resolve_allaganeye_command(&app);
    let mut cmd = tokio::process::Command::new(&cmd_spec.program);
    for arg in &cmd_spec.prefix_args {
        cmd.arg(arg);
    }
    // #1193: build_export_argv validates the (absolute) output dir before spawn.
    for a in build_export_argv(&req)? {
        cmd.arg(a);
    }
    if let Some(cwd) = &cmd_spec.cwd {
        cmd.current_dir(cwd);
    }
    cmd.env("PYTHONIOENCODING", "utf-8:replace")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    process_util::apply_no_window(&mut cmd);
    process_util::apply_process_group(&mut cmd);

    let mut child = cmd.spawn().map_err(|e| {
        AppError::new(
            "subprocess.spawn_failed",
            format!("start_export spawn: {}", e),
        )
        .with_default_hint()
    })?;

    // Write metadata JSON to stdin, then close. Any failure here happens
    // before `track_child`; abort the spawned child (and Unix process group)
    // explicitly so a broken pipe doesn't leave an untracked process behind.
    {
        let mut stdin = match child.stdin.take() {
            Some(stdin) => stdin,
            None => {
                abandon_spawned_child(child).await;
                return Err(AppError::new(
                    "subprocess.stdin_unavailable",
                    "stdin missing on spawn",
                )
                .with_default_hint());
            }
        };
        use tokio::io::AsyncWriteExt;
        if let Err(e) = stdin.write_all(&serialized_metadata).await {
            drop(stdin);
            abandon_spawned_child(child).await;
            return Err(AppError::new(
                "subprocess.stdin_write_failed",
                format!("metadata stdin write: {}", e),
            )
            .with_default_hint());
        }
        // stdin dropped here -> EOF to Python
    }

    // #837 (P2-16) -- take stdout/stderr from the child BEFORE tracking. The old
    // code took stdout *after* track_child by locking the tracker map and
    // unwrapping `get_mut(&tracked_id)`, which panicked if a concurrent
    // kill_tracked_processes drained the entry between track and the lock (a
    // normal cancel surfaced as an "internal error"). Taking the pipes up front
    // removes the post-track lookup entirely (mirrors start_detect).
    use tokio::io::{AsyncBufReadExt, BufReader};
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    // #837 (P2-15) -- drain stderr into a bounded tail in parallel so a chatty
    // child can't fill the OS pipe and block (export hang), and a crash's
    // traceback survives for the error message. start_export previously piped
    // stderr but never read it (asymmetric with start_detect).
    let stderr_handle = stderr.map(|stderr| {
        // #837 -- drain in fixed-size chunks (not newline-delimited) so the tail
        // stays bounded even for newline-free / CR-only child output (codex review).
        tokio::spawn(async move { drain_to_bounded_tail(stderr, 2048).await })
    });

    // Track via PROCESS_TRACKER. Export spawns a single Python process
    // (which itself spawns N ffmpeg children). Use Job Object on Windows
    // (same as start_detect) so cancelling export reliably reaps all
    // ffmpeg descendants. Failure to create/assign the Job is downgraded
    // to a warning (export proceeds without tree-kill protection).
    #[cfg(windows)]
    let job: Option<process_util::job_object::ProcessJob> = {
        match process_util::job_object::ProcessJob::new() {
            Ok(j) => {
                if let Some(raw) = child.raw_handle() {
                    if let Err(e) = j.assign(raw) {
                        eprintln!(
                            "warning: AssignProcessToJobObject failed: {} \
                             (export descendants may be orphaned on cancel)",
                            e
                        );
                    }
                } else {
                    eprintln!(
                        "warning: child.raw_handle() returned None for export \
                         spawn (export descendants may be orphaned on cancel)"
                    );
                }
                Some(j)
            }
            Err(e) => {
                eprintln!(
                    "warning: CreateJobObject failed: {} \
                     (export descendants may be orphaned on cancel)",
                    e
                );
                None
            }
        }
    };
    #[cfg(unix)]
    let process_group = unix_process_group_of_child(&child);
    let tracked = TrackedChild {
        child,
        #[cfg(windows)]
        job,
        #[cfg(unix)]
        process_group,
    };
    let tracked_id = track_child(tracked).await;

    let mut summary_capture: Option<ExportSummary> = None;
    let mut planning_error: Option<String> = None;
    if let Some(stdout) = stdout {
        // #761 / #656 -- defensive byte-level read with lossy UTF-8 decode
        // to mirror start_detect's pattern. PYTHONIOENCODING=utf-8:replace
        // (above) is the primary guarantee; this defensive layer catches the
        // case where the env var fails to apply (e.g. exotic Python launcher).
        let mut reader = BufReader::new(stdout);
        let mut line_buf: Vec<u8> = Vec::with_capacity(1024);

        loop {
            line_buf.clear();
            match reader.read_until(b'\n', &mut line_buf).await {
                Ok(0) => break,
                Ok(_) => {
                    while matches!(line_buf.last(), Some(b'\n') | Some(b'\r')) {
                        line_buf.pop();
                    }
                    let line = String::from_utf8_lossy(&line_buf);
                    if planning_error.is_none() {
                        planning_error = parse_planning_error_message(&line);
                    }
                    match parse_wire_event(&line) {
                        Some(WireEvent::Progress {
                            match_index,
                            percent,
                            stage,
                        }) => {
                            let _ = app.emit(
                                "export-progress",
                                ExportProgress {
                                    match_index,
                                    percent,
                                    stage,
                                    message: None,
                                    fallback_from: None,
                                },
                            );
                        }
                        Some(WireEvent::Fallback {
                            match_index,
                            fallback_from,
                            fallback_to,
                            message,
                        }) => {
                            let _ = app.emit(
                                "export-progress",
                                ExportProgress {
                                    match_index,
                                    percent: 0.0,
                                    stage: "fallback".to_string(),
                                    message: Some(message),
                                    fallback_from: Some(format!(
                                        "{} -> {}",
                                        fallback_from, fallback_to
                                    )),
                                },
                            );
                        }
                        Some(WireEvent::Result { match_index, .. }) => {
                            let _ = app.emit(
                                "export-progress",
                                ExportProgress {
                                    match_index,
                                    percent: 100.0,
                                    stage: "done".to_string(),
                                    message: None,
                                    fallback_from: None,
                                },
                            );
                        }
                        Some(WireEvent::Error {
                            match_index,
                            error_kind: _,
                            error_message,
                            error_hint,
                        }) => {
                            let _ = app.emit(
                                "export-progress",
                                ExportProgress {
                                    match_index,
                                    percent: 0.0,
                                    stage: "error".to_string(),
                                    message: Some(if let Some(hint) = error_hint {
                                        format!("{} ({})", error_message, hint)
                                    } else {
                                        error_message
                                    }),
                                    fallback_from: None,
                                },
                            );
                        }
                        Some(WireEvent::Summary {
                            success,
                            failure,
                            skipped,
                            cancelled,
                        }) => {
                            summary_capture = Some(ExportSummary {
                                success,
                                failure,
                                skipped,
                                cancelled,
                            });
                        }
                        Some(WireEvent::Unknown) | None => {
                            // forward-compat: ignore unknown / non-JSON lines
                        }
                    }
                }
                Err(_) => break,
            }
        }
    }

    let mut child = match untrack_child(tracked_id).await {
        Some(c) => c,
        None => {
            return Ok(ExportSummary {
                success: 0,
                failure: 0,
                skipped: 0,
                cancelled: true,
            });
        }
    };
    let status = child.wait().await.map_err(|e| {
        AppError::new(
            "subprocess.wait_failed",
            format!("python subprocess wait: {}", e),
        )
        .with_default_hint()
    })?;

    // #837 (P2-15) -- join the stderr drain and keep the bounded tail for the
    // error path below. On the normal-exit and error paths this reaps the task.
    // On the cancel path (untrack_child returned None, early return above) the
    // JoinHandle was dropped; the task then terminates on its own when the
    // killed child closes its stderr pipe (detached, not awaited -- same as
    // start_detect's cancel early-return).
    let stderr_tail = match stderr_handle {
        Some(h) => h.await.unwrap_or_default(),
        None => Vec::new(),
    };

    if let Some(summary) = summary_capture {
        return Ok(summary);
    }

    // summary_capture is None — Python exited without emitting a summary line.
    // In practice, Python's export_matches always emits a summary line via
    // WireWriter even for empty queues (see allaganeye/commands/export.py
    // where summary is emitted in --json mode regardless of filtered list size).
    // This fallback path is defensive against:
    // - Python crash before reaching the summary emit
    // - stdout pipe broken / buffer not flushed (uncommon)
    // - extreme races (cancellation between last result and summary emit)
    if status.success() {
        // Exit 0 + no summary = Python normal exit with no output (unlikely but defensive).
        // Treat as zero-work success, NOT cancelled (avoids false CANCEL_CONFIRMED on
        // empty-include / all-excluded scenarios).
        eprintln!(
            "[start_export] WARNING: Python subprocess exited cleanly without summary line; \
             returning zero-work success. Inspect Python stdout flushing if this recurs."
        );
        return Ok(ExportSummary {
            success: 0,
            failure: 0,
            skipped: 0,
            cancelled: false,
        });
    }

    // Non-zero exit + no summary = Python crashed (or planning error). Surface the
    // CLI's error line / stderr tail so the GUI shows the reason and hint
    // (ae-eval6 runner-04).
    Err(cli_exit_error(
        "export",
        status.code(),
        planning_error.as_deref(),
        &stderr_tail,
    ))
}

/// #893 -- Launch `allaganeye minimap <path> --json …` as a child process and
/// stream `minimap-progress` events to the frontend until the process exits.
/// Metadata is passed by path (not stdin), so the command works with on-disk
/// metadata.json without loading the full JSON into Rust memory.
/// CLI exit 6 (CAS mtime conflict) is mapped to `AppError("state.mtime_conflict")`
/// so the frontend can reuse `ConflictModal` (#514 pattern).
#[tauri::command]
async fn start_minimap(
    app: tauri::AppHandle,
    req: StartMinimapRequest,
) -> Result<ExportSummary, AppError> {
    // #893 R2 (Codex HIGH): guard FIRST — no subprocess is ever spawned for an
    // unguarded write-back. Must be before resolve_allaganeye_command / any spawn.
    minimap_write_guard(&req)?;
    let cmd_spec = resolve_allaganeye_command(&app);
    let mut cmd = tokio::process::Command::new(&cmd_spec.program);
    for arg in &cmd_spec.prefix_args {
        cmd.arg(arg);
    }
    for a in build_minimap_argv(&req)? {
        cmd.arg(a);
    }
    if let Some(cwd) = &cmd_spec.cwd {
        cmd.current_dir(cwd);
    }
    cmd.env("PYTHONIOENCODING", "utf-8:replace")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    process_util::apply_no_window(&mut cmd);
    process_util::apply_process_group(&mut cmd);

    let mut child = cmd.spawn().map_err(|e| {
        AppError::new(
            "subprocess.spawn_failed",
            format!("start_minimap spawn: {}", e),
        )
        .with_default_hint()
    })?;

    // #837 (P2-16) -- take stdout/stderr from the child BEFORE tracking. The old
    // code took stdout *after* track_child by locking the tracker map and
    // unwrapping `get_mut(&tracked_id)`, which panicked if a concurrent
    // kill_tracked_processes drained the entry between track and the lock (a
    // normal cancel surfaced as an "internal error"). Taking the pipes up front
    // removes the post-track lookup entirely (mirrors start_detect / start_export).
    use tokio::io::{AsyncBufReadExt, BufReader};
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    // #837 (P2-15) -- drain stderr into a bounded tail in parallel so a chatty
    // child can't fill the OS pipe and block (minimap hang), and a crash's
    // traceback survives for the error message.
    let stderr_handle = stderr.map(|stderr| {
        // drain in fixed-size chunks (not newline-delimited) so the tail
        // stays bounded even for newline-free / CR-only child output.
        tokio::spawn(async move { drain_to_bounded_tail(stderr, 2048).await })
    });

    // Track via PROCESS_TRACKER. Minimap spawns a single Python process
    // (which itself spawns N ffmpeg children). Use Job Object on Windows
    // so cancelling minimap reliably reaps all ffmpeg descendants.
    // Failure to create/assign the Job is downgraded to a warning
    // (minimap proceeds without tree-kill protection).
    #[cfg(windows)]
    let job: Option<process_util::job_object::ProcessJob> = {
        match process_util::job_object::ProcessJob::new() {
            Ok(j) => {
                if let Some(raw) = child.raw_handle() {
                    if let Err(e) = j.assign(raw) {
                        eprintln!(
                            "warning: AssignProcessToJobObject failed: {} \
                             (minimap descendants may be orphaned on cancel)",
                            e
                        );
                    }
                } else {
                    eprintln!(
                        "warning: child.raw_handle() returned None for minimap \
                         spawn (minimap descendants may be orphaned on cancel)"
                    );
                }
                Some(j)
            }
            Err(e) => {
                eprintln!(
                    "warning: CreateJobObject failed: {} \
                     (minimap descendants may be orphaned on cancel)",
                    e
                );
                None
            }
        }
    };
    #[cfg(unix)]
    let process_group = unix_process_group_of_child(&child);
    let tracked = TrackedChild {
        child,
        #[cfg(windows)]
        job,
        #[cfg(unix)]
        process_group,
    };
    let tracked_id = track_child(tracked).await;

    let mut summary_capture: Option<ExportSummary> = None;
    let mut planning_error: Option<String> = None;
    if let Some(stdout) = stdout {
        // #761 / #656 -- defensive byte-level read with lossy UTF-8 decode
        // to mirror start_detect / start_export pattern. PYTHONIOENCODING=utf-8:replace
        // (above) is the primary guarantee; this defensive layer catches the
        // case where the env var fails to apply (e.g. exotic Python launcher).
        let mut reader = BufReader::new(stdout);
        let mut line_buf: Vec<u8> = Vec::with_capacity(1024);

        loop {
            line_buf.clear();
            match reader.read_until(b'\n', &mut line_buf).await {
                Ok(0) => break,
                Ok(_) => {
                    while matches!(line_buf.last(), Some(b'\n') | Some(b'\r')) {
                        line_buf.pop();
                    }
                    let line = String::from_utf8_lossy(&line_buf);
                    if planning_error.is_none() {
                        planning_error = parse_planning_error_message(&line);
                    }
                    match parse_wire_event(&line) {
                        Some(WireEvent::Progress {
                            match_index,
                            percent,
                            stage,
                        }) => {
                            let _ = app.emit(
                                "minimap-progress",
                                ExportProgress {
                                    match_index,
                                    percent,
                                    stage,
                                    message: None,
                                    fallback_from: None,
                                },
                            );
                        }
                        Some(WireEvent::Fallback {
                            match_index,
                            fallback_from,
                            fallback_to,
                            message,
                        }) => {
                            let _ = app.emit(
                                "minimap-progress",
                                ExportProgress {
                                    match_index,
                                    percent: 0.0,
                                    stage: "fallback".to_string(),
                                    message: Some(message),
                                    fallback_from: Some(format!(
                                        "{} -> {}",
                                        fallback_from, fallback_to
                                    )),
                                },
                            );
                        }
                        Some(WireEvent::Result { match_index, .. }) => {
                            let _ = app.emit(
                                "minimap-progress",
                                ExportProgress {
                                    match_index,
                                    percent: 100.0,
                                    stage: "done".to_string(),
                                    message: None,
                                    fallback_from: None,
                                },
                            );
                        }
                        Some(WireEvent::Error {
                            match_index,
                            error_kind: _,
                            error_message,
                            error_hint,
                        }) => {
                            let _ = app.emit(
                                "minimap-progress",
                                ExportProgress {
                                    match_index,
                                    percent: 0.0,
                                    stage: "error".to_string(),
                                    message: Some(if let Some(hint) = error_hint {
                                        format!("{} ({})", error_message, hint)
                                    } else {
                                        error_message
                                    }),
                                    fallback_from: None,
                                },
                            );
                        }
                        Some(WireEvent::Summary {
                            success,
                            failure,
                            skipped,
                            cancelled,
                        }) => {
                            summary_capture = Some(ExportSummary {
                                success,
                                failure,
                                skipped,
                                cancelled,
                            });
                        }
                        Some(WireEvent::Unknown) | None => {
                            // forward-compat: ignore unknown / non-JSON lines
                        }
                    }
                }
                Err(_) => break,
            }
        }
    }

    let mut child = match untrack_child(tracked_id).await {
        Some(c) => c,
        None => {
            return Ok(ExportSummary {
                success: 0,
                failure: 0,
                skipped: 0,
                cancelled: true,
            });
        }
    };
    let status = child.wait().await.map_err(|e| {
        AppError::new(
            "subprocess.wait_failed",
            format!("python subprocess wait: {}", e),
        )
        .with_default_hint()
    })?;

    // #837 (P2-15) -- join the stderr drain and keep the bounded tail for the
    // error path below. On the normal-exit and error paths this reaps the task.
    // On the cancel path (untrack_child returned None, early return above) the
    // JoinHandle was dropped; the task then terminates on its own when the
    // killed child closes its stderr pipe (detached, not awaited).
    let stderr_tail = match stderr_handle {
        Some(h) => h.await.unwrap_or_default(),
        None => Vec::new(),
    };

    // #893 -- CAS conflict from the CLI (exit 6) maps to the #514 conflict
    // AppError the apply() path uses, so the GUI reuses ConflictModal. A
    // conflict emits no summary line; do NOT treat any summary as success.
    if status.code() == Some(6) {
        return Err(AppError::new(
            "state.mtime_conflict",
            "conflict: metadata.json was modified externally during minimap write",
        )
        .with_default_hint());
    }

    if let Some(summary) = summary_capture {
        return Ok(summary);
    }

    // summary_capture is None — Python exited without emitting a summary line.
    // This fallback path is defensive against:
    // - Python crash before reaching the summary emit
    // - stdout pipe broken / buffer not flushed (uncommon)
    // - extreme races (cancellation between last result and summary emit)
    if status.success() {
        // Exit 0 + no summary = Python normal exit with no output (unlikely but defensive).
        // Treat as zero-work success, NOT cancelled.
        eprintln!(
            "[start_minimap] WARNING: Python subprocess exited cleanly without summary line; \
             returning zero-work success. Inspect Python stdout flushing if this recurs."
        );
        return Ok(ExportSummary {
            success: 0,
            failure: 0,
            skipped: 0,
            cancelled: false,
        });
    }

    // Non-zero exit + no summary = Python crashed (or planning error). Surface the
    // CLI's error line / stderr tail so the GUI shows the reason and hint
    // (ae-eval6 runner-04).
    Err(cli_exit_error(
        "minimap",
        status.code(),
        planning_error.as_deref(),
        &stderr_tail,
    ))
}

/// #893 -- Launch `allaganeye minimap <path> --json` in proposal mode (no
/// `--region`) and aggregate the `{"type":"proposal",…}` stdout lines into a
/// `Vec<MinimapProposal>`.  Read-only; does NOT emit progress events.
/// Exit codes 0 and 4 are both treated as success (CLI exits 4 in proposal
/// mode because it cannot auto-confirm without a region).
#[tauri::command]
async fn detect_minimap_regions(
    app: tauri::AppHandle,
    req: DetectMinimapRequest,
) -> Result<Vec<MinimapProposal>, AppError> {
    let cmd_spec = resolve_allaganeye_command(&app);
    let mut cmd = tokio::process::Command::new(&cmd_spec.program);
    for arg in &cmd_spec.prefix_args {
        cmd.arg(arg);
    }
    cmd.arg("minimap").arg(&req.metadata_path).arg("--json");
    if !req.excluded_indexes.is_empty() {
        let joined = req
            .excluded_indexes
            .iter()
            .map(|i| i.to_string())
            .collect::<Vec<_>>()
            .join(",");
        cmd.arg("--exclude").arg(joined);
    }
    if let Some(cwd) = &cmd_spec.cwd {
        cmd.current_dir(cwd);
    }
    cmd.env("PYTHONIOENCODING", "utf-8:replace")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    process_util::apply_no_window(&mut cmd);
    process_util::apply_process_group(&mut cmd);

    let mut child = cmd.spawn().map_err(|e| {
        AppError::new(
            "subprocess.spawn_failed",
            format!("detect_minimap_regions spawn: {}", e),
        )
        .with_default_hint()
    })?;

    // Take pipes before tracking (mirrors start_detect / start_minimap).
    use tokio::io::{AsyncBufReadExt, BufReader};
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    // Drain stderr to a bounded tail so a chatty child can't stall the pipe.
    let stderr_handle =
        stderr.map(|stderr| tokio::spawn(async move { drain_to_bounded_tail(stderr, 2048).await }));

    // Proposal mode spawns ffmpeg `-ss` decode children per match → tree-kill.
    #[cfg(windows)]
    let job: Option<process_util::job_object::ProcessJob> = {
        match process_util::job_object::ProcessJob::new() {
            Ok(j) => {
                if let Some(raw) = child.raw_handle() {
                    if let Err(e) = j.assign(raw) {
                        eprintln!(
                            "warning: AssignProcessToJobObject failed: {} \
                             (detect_minimap_regions descendants may be orphaned on cancel)",
                            e
                        );
                    }
                } else {
                    eprintln!(
                        "warning: child.raw_handle() returned None for detect_minimap_regions \
                         (descendants may be orphaned on cancel)"
                    );
                }
                Some(j)
            }
            Err(e) => {
                eprintln!(
                    "warning: CreateJobObject failed: {} \
                     (detect_minimap_regions descendants may be orphaned on cancel)",
                    e
                );
                None
            }
        }
    };
    #[cfg(unix)]
    let process_group = unix_process_group_of_child(&child);
    let tracked = TrackedChild {
        child,
        #[cfg(windows)]
        job,
        #[cfg(unix)]
        process_group,
    };
    let tracked_id = track_child(tracked).await;

    let mut proposals: Vec<MinimapProposal> = Vec::new();
    if let Some(stdout) = stdout {
        let mut reader = BufReader::new(stdout);
        let mut line_buf: Vec<u8> = Vec::with_capacity(1024);
        loop {
            line_buf.clear();
            match reader.read_until(b'\n', &mut line_buf).await {
                Ok(0) => break,
                Ok(_) => {
                    while matches!(line_buf.last(), Some(b'\n') | Some(b'\r')) {
                        line_buf.pop();
                    }
                    let line = String::from_utf8_lossy(&line_buf);
                    if let Some(p) = parse_proposal_line(&line) {
                        proposals.push(p);
                    }
                }
                Err(_) => break,
            }
        }
    }

    let mut child = match untrack_child(tracked_id).await {
        Some(c) => c,
        None => {
            return Err(
                AppError::new("subprocess.cancelled", "minimap detect cancelled")
                    .with_default_hint(),
            );
        }
    };
    let status = child.wait().await.map_err(|e| {
        AppError::new(
            "subprocess.wait_failed",
            format!("detect_minimap_regions wait: {}", e),
        )
        .with_default_hint()
    })?;

    let stderr_tail = match stderr_handle {
        Some(h) => h.await.unwrap_or_default(),
        None => Vec::new(),
    };

    // Exit 4 = CLI proposal-mode normal exit (cannot auto-confirm without --region).
    // Exit 0 = also success (crop mode). Anything else is an error.
    //
    // Why exit 4 is unambiguously safe to treat as success (#893 Round 1 F4):
    // resolve_match_regions (Python areamap.py) can raise a bare ImportError
    // (opencv missing -> propagates uncaught through the proposal-mode block,
    // which catches only AllaganEyeError -> CLI exit 1) or VideoProcessingError
    // (an AllaganEyeError -> exit 3). Neither is exit 4. Exit 4 is emitted solely
    // by the proposal-mode control flow in minimap.py AFTER resolve_match_regions
    // returns, so a proposal-mode exit 4 means proposals produced (possibly zero),
    // no crash. Any non-{0,4} exit is treated as an error below.
    let code = status.code();
    if code == Some(0) || code == Some(4) {
        return Ok(proposals);
    }

    let tail = String::from_utf8_lossy(&stderr_tail).trim().to_string();
    let detail = if tail.is_empty() {
        format!(
            "python minimap subprocess exited unexpectedly (status: {:?})",
            code
        )
    } else {
        format!(
            "python minimap subprocess exited unexpectedly (status: {:?}): {}",
            code, tail
        )
    };
    Err(AppError::new("subprocess.exit_failed", detail).with_default_hint())
}

/// #1106 -- Request payload for the `start_indicators` Tauri command.
///
/// `write` は CLI の `--write/--no-write` (default: write) に対応するので
/// `Option<bool>` にし、`Some(false)` のときだけ `--no-write` を渡す
/// (`None` = CLI 既定の write をそのまま使う)。`region` は自動キャリブレーションが
/// 失敗したときの fallback (`X,Y,W,H` ピクセル) で、CLI 側では `--region` と
/// `--recalibrate` が排他 (同時指定は exit 5)。
#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartIndicatorsRequest {
    pub metadata_path: String,
    #[serde(default)]
    pub output_path: Option<String>,
    #[serde(default)]
    pub interval: Option<f64>,
    #[serde(default)]
    pub recalibrate: Option<bool>,
    #[serde(default)]
    pub write: Option<bool>,
    #[serde(default)]
    pub expected_mtime: Option<i64>,
    #[serde(default)]
    pub region: Option<[f64; 4]>,
}

/// #1106 -- `indicator_layout` (metadata.json に永続化されるのと同じ形)。
///
/// `anchor_x` / `anchor_y` はフレーム幅・高さで正規化したアンカー位置、`scale` は
/// 1080p 参照レイアウトに対する倍率、`support` は合意に寄与したフレーム数、
/// `source` は `"anchor"` (自動解決) / `"user"` (`--region` 由来) のいずれか。
#[derive(Debug, serde::Serialize, serde::Deserialize, Clone)]
pub struct IndicatorLayoutPayload {
    pub anchor_x: f64,
    pub anchor_y: f64,
    pub scale: f64,
    pub support: u32,
    pub confidence: f64,
    pub source: String,
}

/// #1106 / #127 -- KO / ASSIST の 1 区間 (`schemas/metadata.schema.json` の
/// `$defs/HighlightEvent`)。`timestamp` / `end` は元録画先頭からの絶対秒で、
/// `match_index` は区間開始が属する試合の index (どの試合にも入らない場合は null)。
/// `evidence` は自由 object (`samples` など)。GUI は `signal_id` だけを見て、
/// 未知の値は描画しない (docs/superpowers/specs/2026-11-16-l4-event-output-format-design.md)。
#[derive(Debug, serde::Serialize, serde::Deserialize, Clone)]
pub struct IndicatorEventPayload {
    pub signal_id: String,
    pub timestamp: f64,
    pub end: f64,
    pub score: f64,
    pub evidence: serde_json::Value,
    pub match_index: Option<u32>,
}

/// #1106 -- `start_indicators` の戻り値 (CLI `--json` 最終行 `complete` の本体)。
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct IndicatorsResult {
    /// CLI が解決した metadata.json のパス。
    pub metadata: String,
    pub layout: IndicatorLayoutPayload,
    /// 自動キャリブレーションをやり直したか (キャッシュ再利用 / `--region` では false)。
    pub recalibrated: bool,
    pub events: Vec<IndicatorEventPayload>,
    /// `indicator_layout` を metadata.json へ書き戻したか (`--no-write` では false)。
    pub wrote_metadata: bool,
}

/// #1106 -- `{"type":"progress"}` 行。`phase` は `calibrating` / `scanning`。
/// `scanning` では layout (走査開始直後の 1 行) か processed_s / total_s
/// (30 秒ごと) のどちらかが入る。frontend へは minimap-progress と同じく
/// snake_case のまま emit する。
#[derive(Debug, serde::Serialize, serde::Deserialize, Clone)]
pub struct IndicatorsProgress {
    pub phase: String,
    #[serde(default)]
    pub layout: Option<IndicatorLayoutPayload>,
    #[serde(default)]
    pub processed_s: Option<f64>,
    #[serde(default)]
    pub total_s: Option<f64>,
    /// #1140 -- 推定残り秒。CLI (`allaganeye indicators`) が実測から計算する SSoT で、
    /// GUI は表示するだけ。`--json` の古い出力には無いので Option。
    #[serde(default)]
    pub eta_s: Option<f64>,
}

/// #1106 -- `allaganeye indicators --json` の stdout 1 行の分類結果。
#[derive(Debug)]
pub enum IndicatorsLine {
    Progress(IndicatorsProgress),
    Complete(IndicatorsResult),
    /// `{"type":"error"}` 行。CLI はこの行を出したあと非 0 で exit する。
    Error {
        message: String,
    },
    /// 空行 / malformed JSON / 未知の type (forward-compat)。
    Ignore,
}

/// #1106 -- Parse one stdout line from `allaganeye indicators --json`.
///
/// 空行・malformed・未知 type はすべて `IndicatorsLine::Ignore` にする
/// (start_minimap の `parse_wire_event` と同じく silently skip し、途中の
/// 雑多な出力で走査を止めない)。
fn parse_indicators_line(line: &str) -> IndicatorsLine {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return IndicatorsLine::Ignore;
    }
    let value: serde_json::Value = match serde_json::from_str(trimmed) {
        Ok(v) => v,
        Err(_) => return IndicatorsLine::Ignore,
    };
    match value.get("type").and_then(|t| t.as_str()) {
        Some("progress") => match serde_json::from_value::<IndicatorsProgress>(value) {
            Ok(p) => IndicatorsLine::Progress(p),
            Err(_) => IndicatorsLine::Ignore,
        },
        Some("complete") => match serde_json::from_value::<IndicatorsResult>(value) {
            Ok(r) => IndicatorsLine::Complete(r),
            Err(_) => IndicatorsLine::Ignore,
        },
        Some("error") => match value.get("message").and_then(|m| m.as_str()) {
            Some(message) => IndicatorsLine::Error {
                message: message.to_string(),
            },
            None => IndicatorsLine::Ignore,
        },
        _ => IndicatorsLine::Ignore,
    }
}

/// #1106 -- Build the argv for `allaganeye indicators`.
///
/// spawn を伴わずに検証できるよう pure 関数に切り出す (build_minimap_argv と
/// 同じ方針)。`--json` は常に付ける (この command は JSON Lines を 1 行ずつ
/// parse する前提)。
fn build_indicators_argv(req: &StartIndicatorsRequest) -> Vec<String> {
    let mut argv = vec![
        "indicators".to_string(),
        req.metadata_path.clone(),
        "--json".to_string(),
    ];
    if let Some(output) = &req.output_path {
        argv.push("-o".to_string());
        argv.push(output.clone());
    }
    if let Some(interval) = req.interval {
        argv.push("--interval".to_string());
        argv.push(format!("{}", interval));
    }
    if req.recalibrate == Some(true) {
        argv.push("--recalibrate".to_string());
    }
    if req.write == Some(false) {
        argv.push("--no-write".to_string());
    }
    if let Some(mtime) = req.expected_mtime {
        argv.push("--expected-mtime".to_string());
        argv.push(mtime.to_string());
    }
    if let Some(region) = req.region {
        argv.push("--region".to_string());
        argv.push(format!(
            "{},{},{},{}",
            region[0], region[1], region[2], region[3]
        ));
    }
    argv
}

/// #1106 -- CLI の exit code を AppError に写す (spawn 後の失敗経路)。
///
/// - exit 6 (metadata mtime CAS 衝突) → `state.mtime_conflict`
///   (書き戻し系 command 共通の ConflictModal を GUI が再利用できる)
/// - exit 5 (オプション値不正) → `validation.range_invalid`
/// - exit 130 (Ctrl+C / kill による中断) → `subprocess.cancelled`
/// - exit 4 (レイアウト解決失敗) とその他 → `subprocess.exit_failed`
///   (既存 code に detection 失敗専用のものがないため、CLI が出した
///   `{"type":"error"}` 行の message を detail に載せて伝える)
fn indicators_exit_error(
    code: Option<i32>,
    cli_error: Option<&str>,
    stderr_tail: &[u8],
) -> AppError {
    if code == Some(6) {
        return AppError::new(
            "state.mtime_conflict",
            "conflict: metadata.json was modified externally during indicators write",
        )
        .with_default_hint();
    }
    let tail = String::from_utf8_lossy(stderr_tail).trim().to_string();
    let detail = match (cli_error, tail.is_empty()) {
        (Some(message), true) => message.to_string(),
        (Some(message), false) => format!("{}: {}", message, tail),
        (None, true) => format!(
            "python indicators subprocess exited unexpectedly (status: {:?})",
            code
        ),
        (None, false) => format!(
            "python indicators subprocess exited unexpectedly (status: {:?}): {}",
            code, tail
        ),
    };
    match code {
        Some(5) => AppError::new("validation.range_invalid", detail).with_default_hint(),
        // exit 130 = Ctrl+C / kill による中断。CLI は `{"type":"error","message":"cancelled"}`
        // 行も出すが、ユーザー操作による中断として `subprocess.cancelled` に写す
        // (この code は hint を持たない: UI 側で「キャンセルされました」を出す)。
        Some(130) => AppError::new("subprocess.cancelled", detail).with_default_hint(),
        _ => AppError::new("subprocess.exit_failed", detail).with_default_hint(),
    }
}

/// #1106 -- Launch `allaganeye indicators <path> --json …` as a child process
/// and stream `indicators-progress` events to the frontend until the process
/// exits, then return the final `complete` payload.
///
/// metadata はパス渡し (stdin 不使用) なので、GUI 側で metadata 全体を Rust に
/// 持ち上げる必要がない (start_minimap と同じ経路)。CLI exit 6 / 5 の写像は
/// `indicators_exit_error` を参照。
#[tauri::command]
async fn start_indicators(
    app: tauri::AppHandle,
    req: StartIndicatorsRequest,
) -> Result<IndicatorsResult, AppError> {
    let cmd_spec = resolve_allaganeye_command(&app);
    let mut cmd = tokio::process::Command::new(&cmd_spec.program);
    for arg in &cmd_spec.prefix_args {
        cmd.arg(arg);
    }
    for a in build_indicators_argv(&req) {
        cmd.arg(a);
    }
    if let Some(cwd) = &cmd_spec.cwd {
        cmd.current_dir(cwd);
    }
    cmd.env("PYTHONIOENCODING", "utf-8:replace")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    process_util::apply_no_window(&mut cmd);
    process_util::apply_process_group(&mut cmd);

    let mut child = cmd.spawn().map_err(|e| {
        AppError::new(
            "subprocess.spawn_failed",
            format!("start_indicators spawn: {}", e),
        )
        .with_default_hint()
    })?;

    // #837 (P2-16) -- start_minimap と同じ順序: track より前に pipe を取る。
    use tokio::io::{AsyncBufReadExt, BufReader};
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    // #837 (P2-15) -- stderr は bounded tail へ並行 drain する (chatty な child で
    // OS pipe が詰まらないようにし、異常終了時の traceback を error detail に残す)。
    let stderr_handle =
        stderr.map(|stderr| tokio::spawn(async move { drain_to_bounded_tail(stderr, 2048).await }));

    // indicators は Python から ffmpeg の rawvideo パイプを 1 本だけ起動する
    // (match 単位の並列 encode はしない)。それでもキャンセル時に孫 ffmpeg を
    // 取りこぼさないよう minimap と同じ Job Object で束ねる。
    #[cfg(windows)]
    let job: Option<process_util::job_object::ProcessJob> = {
        match process_util::job_object::ProcessJob::new() {
            Ok(j) => {
                if let Some(raw) = child.raw_handle() {
                    if let Err(e) = j.assign(raw) {
                        eprintln!(
                            "warning: AssignProcessToJobObject failed: {} \
                             (indicators descendants may be orphaned on cancel)",
                            e
                        );
                    }
                } else {
                    eprintln!(
                        "warning: child.raw_handle() returned None for indicators \
                         spawn (indicators descendants may be orphaned on cancel)"
                    );
                }
                Some(j)
            }
            Err(e) => {
                eprintln!(
                    "warning: CreateJobObject failed: {} \
                     (indicators descendants may be orphaned on cancel)",
                    e
                );
                None
            }
        }
    };
    #[cfg(unix)]
    let process_group = unix_process_group_of_child(&child);
    let tracked = TrackedChild {
        child,
        #[cfg(windows)]
        job,
        #[cfg(unix)]
        process_group,
    };
    let tracked_id = track_child(tracked).await;

    let mut complete_capture: Option<IndicatorsResult> = None;
    let mut cli_error: Option<String> = None;
    if let Some(stdout) = stdout {
        // #656 -- PYTHONIOENCODING=utf-8:replace を primary の保証とし、ここでも
        // lossy UTF-8 で decode する defensive 層を重ねる (start_minimap と同じ)。
        let mut reader = BufReader::new(stdout);
        let mut line_buf: Vec<u8> = Vec::with_capacity(1024);

        loop {
            line_buf.clear();
            match reader.read_until(b'\n', &mut line_buf).await {
                Ok(0) => break,
                Ok(_) => {
                    while matches!(line_buf.last(), Some(b'\n') | Some(b'\r')) {
                        line_buf.pop();
                    }
                    let line = String::from_utf8_lossy(&line_buf);
                    match parse_indicators_line(&line) {
                        IndicatorsLine::Progress(p) => {
                            let _ = app.emit("indicators-progress", p);
                        }
                        IndicatorsLine::Complete(r) => complete_capture = Some(r),
                        IndicatorsLine::Error { message } => cli_error = Some(message),
                        IndicatorsLine::Ignore => {
                            // forward-compat: 空行 / malformed / 未知 type は捨てる
                        }
                    }
                }
                Err(_) => break,
            }
        }
    }

    let mut child = match untrack_child(tracked_id).await {
        Some(c) => c,
        None => {
            return Err(
                AppError::new("subprocess.cancelled", "indicators cancelled").with_default_hint(),
            );
        }
    };
    let status = child.wait().await.map_err(|e| {
        AppError::new(
            "subprocess.wait_failed",
            format!("start_indicators wait: {}", e),
        )
        .with_default_hint()
    })?;

    let stderr_tail = match stderr_handle {
        Some(h) => h.await.unwrap_or_default(),
        None => Vec::new(),
    };

    if status.success() {
        // Python は --json で必ず最後に complete 行を出す。ここに来るのは出力が
        // truncate された / pipe が壊れた等の異常系で、exit 0 を「完了」と返すと
        // 空の events を成功として扱ってしまうため明示的に失敗にする。
        return complete_capture.ok_or_else(|| {
            AppError::new(
                "subprocess.exit_failed",
                "python indicators subprocess exited cleanly without emitting a complete line",
            )
            .with_default_hint()
        });
    }

    Err(indicators_exit_error(
        status.code(),
        cli_error.as_deref(),
        &stderr_tail,
    ))
}

/// #1131 -- Request payload for the `start_clips` Tauri command.
///
/// `pre` / `post` / `gap` / `codec` / `name_pattern` は CLI 既定に委ねるとき
/// `None` にする (GUI が値を入れたときだけ argv に載せる)。`event_indexes` は
/// **1 始まりの `events[]` 位置**で、GUI の「選択した 1 件だけ切り抜く」を担う
/// (空 = 全クリップ)。`overwrite` は既定 false で、既存クリップがあると CLI が
/// exit 5 で拒否する (無確認の truncate を防ぐ)。
#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartClipsRequest {
    pub metadata_path: String,
    #[serde(default)]
    pub output_dir: Option<String>,
    #[serde(default)]
    pub pre: Option<f64>,
    #[serde(default)]
    pub post: Option<f64>,
    #[serde(default)]
    pub gap: Option<f64>,
    #[serde(default)]
    pub codec: Option<String>,
    #[serde(default)]
    pub name_pattern: Option<String>,
    #[serde(default)]
    pub rank: Option<bool>,
    /// CLI `--top N` (implies `--rank`). 上位 N **場面**を 1 回で切り抜く。
    #[serde(default)]
    pub top: Option<u32>,
    #[serde(default)]
    pub event_indexes: Vec<u32>,
    #[serde(default)]
    pub overwrite: bool,
    /// CLI `--expected-mtime` (read-time CAS)。GUI が load 時の mtime を渡し、
    /// `--event-index` の位置が古いまま実行されるのを防ぐ。
    #[serde(default)]
    pub expected_mtime: Option<i64>,
}

/// #1131 -- `allaganeye clips --json` の stdout 1 行の分類結果。
///
/// `progress` / `result` / `fallback` / `summary` は `export` と同じ wire 形状
/// ([`WireEvent`]) なのでそのまま共有する。計画段階の失敗だけは
/// `{"type":"error","message":"..."}` (match_index を持たない) なので、
/// [`WireEvent::Error`] では deserialize できず、専用の variant で受ける
/// (これを取りこぼすと GUI には exit code だけが届き、`events` が無い等の
/// 理由が消える)。
#[derive(Debug)]
pub enum ClipsLine {
    Event(WireEvent),
    /// 計画段階の失敗 (exit 2 / 5 の直前に 1 行だけ出る)。
    PlanningError {
        message: String,
    },
    /// 空行 / malformed JSON / 未知の type (forward-compat)。
    Ignore,
}

/// #1131 -- Parse one stdout line from `allaganeye clips --json`.
fn parse_clips_line(line: &str) -> ClipsLine {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return ClipsLine::Ignore;
    }
    let value: serde_json::Value = match serde_json::from_str(trimmed) {
        Ok(v) => v,
        Err(_) => return ClipsLine::Ignore,
    };
    if value.get("type").and_then(|t| t.as_str()) == Some("error") {
        // 計画段階の error 行は `message` だけを持つ。per-clip の error 行は
        // `match_index` / `error_message` を持つので下の WireEvent 側で受ける。
        if let Some(message) = value.get("message").and_then(|m| m.as_str()) {
            return ClipsLine::PlanningError {
                message: message.to_string(),
            };
        }
    }
    match serde_json::from_value::<WireEvent>(value) {
        Ok(event) => ClipsLine::Event(event),
        Err(_) => ClipsLine::Ignore,
    }
}

/// #1131 -- Build the argv for `allaganeye clips`.
///
/// spawn を伴わずに検証できるよう pure 関数に切り出す (build_indicators_argv と
/// 同じ方針)。`--json` は常に付ける (JSON Lines を 1 行ずつ parse する前提)。
fn build_clips_argv(req: &StartClipsRequest) -> Vec<String> {
    let mut argv = vec![
        "clips".to_string(),
        req.metadata_path.clone(),
        "--json".to_string(),
    ];
    if let Some(output_dir) = &req.output_dir {
        argv.push("--output-dir".to_string());
        argv.push(output_dir.clone());
    }
    for (flag, value) in [("--pre", req.pre), ("--post", req.post), ("--gap", req.gap)] {
        if let Some(seconds) = value {
            argv.push(flag.to_string());
            argv.push(format!("{}", seconds));
        }
    }
    if let Some(codec) = &req.codec {
        argv.push("--codec".to_string());
        argv.push(codec.clone());
    }
    if let Some(pattern) = &req.name_pattern {
        argv.push("--name-pattern".to_string());
        argv.push(pattern.clone());
    }
    if req.rank == Some(true) || req.top.is_some() {
        argv.push("--rank".to_string());
    }
    if let Some(top) = req.top {
        argv.push("--top".to_string());
        argv.push(top.to_string());
    }
    for index in &req.event_indexes {
        argv.push("--event-index".to_string());
        argv.push(index.to_string());
    }
    if let Some(mtime) = req.expected_mtime {
        argv.push("--expected-mtime".to_string());
        argv.push(mtime.to_string());
    }
    if req.overwrite {
        argv.push("--overwrite".to_string());
    }
    argv
}

/// #1131 -- `start_clips` の戻り値。`summary` 相当の件数に加えて、実際に
/// 書き出したクリップの絶対パスを返す (GUI が「どこに出たか」を出すため)。
#[derive(Debug, serde::Serialize)]
pub struct ClipsResult {
    pub success: u32,
    pub failure: u32,
    pub skipped: u32,
    pub cancelled: bool,
    pub output_paths: Vec<String>,
}

/// #1131 -- CLI の exit code を AppError に写す (spawn 後の失敗経路)。
///
/// - exit 6 (metadata.json の read-time CAS 不一致 = 読み取り前に外部変更) →
///   `state.mtime_conflict` (GUI は候補を読み直して再クリックを促す)
/// - exit 5 (オプション値不正) → `validation.range_invalid` (message に CLI の理由文がそのまま入る)
/// - exit 5 で既存出力の拒否 (`clip output(s) already exist`) → `io.already_exists` + 上書き/出力先変更の日本語 hint (#1229 R6 / 2-4)
/// - exit 130 (Ctrl+C / kill による中断) → `subprocess.cancelled`
/// - exit 2 (metadata 不在 / `events` 無し / source 不在) とその他 →
///   `subprocess.exit_failed` (CLI の `{"type":"error"}` 行の message を
///   detail に載せるので、`allaganeye indicators` を先に実行する等の
///   案内は GUI にそのまま届く)
fn name_pattern_error(detail: &str) -> Option<AppError> {
    let message = if detail.contains("--name-pattern must stay inside") {
        "名前パターンが出力フォルダの外（またはフォルダ自身）を指しています。"
    } else if detail.contains("--name-pattern would overwrite the source video") {
        "名前パターンが元の動画と同じファイルを指しています。"
    } else if detail.contains("duplicate output filenames")
        || detail.contains("maps two matches onto the same output file")
    {
        "複数の試合が同じファイル名に書き出されます。"
    } else if detail.contains("hardlink") {
        "書き出し先が元の動画と同じファイル（ハードリンク）を指しています。"
    } else if detail.contains("invalid Windows filename") || detail.contains("reserved device name")
    {
        "名前パターンに Windows で使えない名前が含まれています。"
    } else if detail.contains("produced an unusable output path") {
        "名前パターンから出力パスを作れませんでした。"
    } else {
        return None;
    };
    Some(
        AppError::new("validation.path_invalid", message).with_hint(
            "名前パターンと保存先を確認してください（書き出し先の外や元の動画と同じファイルには書けません）",
        ),
    )
}

fn cli_exit_error(
    program: &str,
    code: Option<i32>,
    cli_error: Option<&str>,
    stderr_tail: &[u8],
) -> AppError {
    let tail = String::from_utf8_lossy(stderr_tail).trim().to_string();
    // ae-eval7 gf7-02: CLI 自身の error 行があるときは stderr の "Error: ..." を
    // 連結しない (同じ英文が 2 回並ぶのを防ぐ)。
    let detail = match cli_error {
        Some(message) => message.to_string(),
        None if tail.is_empty() => format!(
            "python {} subprocess exited unexpectedly (status: {:?})",
            program, code
        ),
        None => format!(
            "python {} subprocess exited unexpectedly (status: {:?}): {}",
            program, code, tail
        ),
    };
    match code {
        // 読み取り前に metadata.json が外部変更された (--expected-mtime CAS)。
        Some(6) => AppError::new("state.mtime_conflict", detail).with_default_hint(),
        Some(5) => {
            // #1229 R6 / 2-4: 既存出力の拒否 (exit 5) は「数値が範囲外」ではないので、
            // 専用 code + 日本語 hint に写す (CLI 自身の文言で判定する。OS の
            // "Cannot create a file when that file already exists." を拾わない)。
            if detail.contains("clip output(s) already exist") {
                let count = detail
                    .split_whitespace()
                    .next()
                    .and_then(|s| s.parse::<usize>().ok())
                    .unwrap_or(0);
                let example = detail
                    .split("(e.g. ")
                    .nth(1)
                    .and_then(|s| s.split(");").next())
                    .unwrap_or("");
                let message = if example.is_empty() {
                    "既存のクリップがあります。".to_string()
                } else {
                    format!("既存のクリップが {} 件あります（例: {}）。", count, example)
                };
                return AppError::new("io.already_exists", message).with_hint(
                    "[上書きして切り抜く] で置き換えるか、既存のファイルを移動・削除してください",
                );
            }
            if detail.contains("cannot create output directory") {
                let target = detail
                    .strip_prefix("cannot create output directory ")
                    .unwrap_or("")
                    .split(": [")
                    .next()
                    .unwrap_or("")
                    .trim();
                if detail.contains("path is too long") {
                    let message = if target.is_empty() {
                        "出力フォルダのパスが長すぎます。".to_string()
                    } else {
                        format!("出力フォルダのパスが長すぎます（{}）。", target)
                    };
                    return AppError::new("io.path_too_long", message)
                        .with_hint("保存先を短いパスにしてください");
                }
                if detail.contains("invalid characters") {
                    let message = if target.is_empty() {
                        "出力フォルダのパスに Windows で使えない文字が含まれています。".to_string()
                    } else {
                        format!(
                            "出力フォルダのパスに Windows で使えない文字が含まれています（{}）。",
                            target
                        )
                    };
                    return AppError::new("validation.path_invalid", message)
                        .with_hint("保存先の名前を確認してください");
                }
                let message = if target.is_empty() {
                    "出力フォルダを作成できませんでした。".to_string()
                } else {
                    format!("出力フォルダを作成できませんでした（{}）。", target)
                };
                return AppError::new("io.write_failed", message).with_hint(
                    "出力先に同名のファイルがないか、書き込み権限があるか確認してください",
                );
            }
            if let Some(err) = name_pattern_error(&detail) {
                return err;
            }
            if program == "minimap" && detail.contains("--region") {
                return AppError::new("validation.range_invalid", detail).with_default_hint();
            }
            // export / minimap の exit 5 は名前パターン・保存先の拒否が中心。
            // 「数値が範囲外」の hint を付けない (ae-eval7 gf7-02 / ADV-03)。
            if program == "export" || program == "minimap" {
                return AppError::new("validation.path_invalid", detail)
                    .with_hint("名前パターンと保存先を確認してください");
            }
            AppError::new("validation.range_invalid", detail).with_default_hint()
        }
        Some(130) => AppError::new("subprocess.cancelled", detail).with_default_hint(),
        _ => AppError::new("subprocess.exit_failed", detail).with_default_hint(),
    }
}

fn clips_exit_error(code: Option<i32>, cli_error: Option<&str>, stderr_tail: &[u8]) -> AppError {
    cli_exit_error("clips", code, cli_error, stderr_tail)
}

/// 判断点 2 (a): `--event-index` は `--rank` / `--top` と併用可 (同じ N の
/// 計画から、そのイベントを含むクリップを rank 番号のまま 1 本切る)。
/// `--window` との排他は CLI が exit 5 で拒否する。
fn validate_start_clips_request(req: &StartClipsRequest) -> Result<(), AppError> {
    let _ = req;
    Ok(())
}

/// #1131 -- Launch `allaganeye clips <path> --json ...` and stream
/// `clips-progress` events to the frontend until the process exits, then
/// return the aggregate (counts + written paths).
///
/// metadata はパス渡し (stdin 不使用) なので、GUI 側で metadata 全体を Rust に
/// 持ち上げる必要がない (start_indicators と同じ経路)。`--json` の wire 形状は
/// `export` と同一なので `WireEvent` / `ExportProgress` を再利用する。
#[tauri::command]
async fn start_clips(
    app: tauri::AppHandle,
    req: StartClipsRequest,
) -> Result<ClipsResult, AppError> {
    validate_start_clips_request(&req)?;
    let cmd_spec = resolve_allaganeye_command(&app);
    let mut cmd = tokio::process::Command::new(&cmd_spec.program);
    for arg in &cmd_spec.prefix_args {
        cmd.arg(arg);
    }
    for a in build_clips_argv(&req) {
        cmd.arg(a);
    }
    if let Some(cwd) = &cmd_spec.cwd {
        cmd.current_dir(cwd);
    }
    cmd.env("PYTHONIOENCODING", "utf-8:replace")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    process_util::apply_no_window(&mut cmd);
    process_util::apply_process_group(&mut cmd);

    let mut child = cmd.spawn().map_err(|e| {
        AppError::new(
            "subprocess.spawn_failed",
            format!("start_clips spawn: {}", e),
        )
        .with_default_hint()
    })?;

    // #837 (P2-16) -- start_minimap / start_indicators と同じ順序: pipe を track 前に取る。
    use tokio::io::{AsyncBufReadExt, BufReader};
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let stderr_handle =
        stderr.map(|stderr| tokio::spawn(async move { drain_to_bounded_tail(stderr, 2048).await }));

    // clips は Python が N 本の ffmpeg を並列 spawn する (export と同じ)。
    // キャンセル時に孫 ffmpeg を取りこぼさないよう Job Object で束ねる。
    #[cfg(windows)]
    let job: Option<process_util::job_object::ProcessJob> = {
        match process_util::job_object::ProcessJob::new() {
            Ok(j) => {
                if let Some(raw) = child.raw_handle() {
                    if let Err(e) = j.assign(raw) {
                        eprintln!(
                            "warning: AssignProcessToJobObject failed: {} \
                             (clips descendants may be orphaned on cancel)",
                            e
                        );
                    }
                } else {
                    eprintln!(
                        "warning: child.raw_handle() returned None for clips \
                         spawn (clips descendants may be orphaned on cancel)"
                    );
                }
                Some(j)
            }
            Err(e) => {
                eprintln!(
                    "warning: CreateJobObject failed: {} \
                     (clips descendants may be orphaned on cancel)",
                    e
                );
                None
            }
        }
    };
    #[cfg(unix)]
    let process_group = unix_process_group_of_child(&child);
    let tracked = TrackedChild {
        child,
        #[cfg(windows)]
        job,
        #[cfg(unix)]
        process_group,
    };
    let tracked_id = track_child(tracked).await;

    let mut summary: Option<(u32, u32, u32, bool)> = None;
    let mut output_paths: Vec<String> = Vec::new();
    let mut cli_error: Option<String> = None;
    if let Some(stdout) = stdout {
        // #656 -- PYTHONIOENCODING=utf-8:replace を primary の保証とし、ここでも
        // lossy UTF-8 で decode する defensive 層を重ねる (start_export と同じ)。
        let mut reader = BufReader::new(stdout);
        let mut line_buf: Vec<u8> = Vec::with_capacity(1024);

        loop {
            line_buf.clear();
            match reader.read_until(b'\n', &mut line_buf).await {
                Ok(0) => break,
                Ok(_) => {
                    while matches!(line_buf.last(), Some(b'\n') | Some(b'\r')) {
                        line_buf.pop();
                    }
                    let line = String::from_utf8_lossy(&line_buf);
                    match parse_clips_line(&line) {
                        ClipsLine::Event(WireEvent::Progress {
                            match_index,
                            percent,
                            stage,
                        }) => {
                            let _ = app.emit(
                                "clips-progress",
                                ExportProgress {
                                    match_index,
                                    percent,
                                    stage,
                                    message: None,
                                    fallback_from: None,
                                },
                            );
                        }
                        ClipsLine::Event(WireEvent::Fallback {
                            match_index,
                            fallback_from,
                            fallback_to,
                            message,
                        }) => {
                            let _ = app.emit(
                                "clips-progress",
                                ExportProgress {
                                    match_index,
                                    percent: 0.0,
                                    stage: "fallback".to_string(),
                                    message: Some(message),
                                    fallback_from: Some(format!(
                                        "{} -> {}",
                                        fallback_from, fallback_to
                                    )),
                                },
                            );
                        }
                        ClipsLine::Event(WireEvent::Result {
                            match_index,
                            output_path,
                            ..
                        }) => {
                            output_paths.push(output_path);
                            let _ = app.emit(
                                "clips-progress",
                                ExportProgress {
                                    match_index,
                                    percent: 100.0,
                                    stage: "done".to_string(),
                                    message: None,
                                    fallback_from: None,
                                },
                            );
                        }
                        ClipsLine::Event(WireEvent::Error {
                            match_index,
                            error_kind: _,
                            error_message,
                            error_hint,
                        }) => {
                            let _ = app.emit(
                                "clips-progress",
                                ExportProgress {
                                    match_index,
                                    percent: 0.0,
                                    stage: "error".to_string(),
                                    message: Some(if let Some(hint) = error_hint {
                                        format!("{} ({})", error_message, hint)
                                    } else {
                                        error_message
                                    }),
                                    fallback_from: None,
                                },
                            );
                        }
                        ClipsLine::Event(WireEvent::Summary {
                            success,
                            failure,
                            skipped,
                            cancelled,
                        }) => {
                            summary = Some((success, failure, skipped, cancelled));
                        }
                        ClipsLine::Event(WireEvent::Unknown) | ClipsLine::Ignore => {
                            // forward-compat: 空行 / malformed / 未知 type は捨てる
                        }
                        ClipsLine::PlanningError { message } => cli_error = Some(message),
                    }
                }
                Err(_) => break,
            }
        }
    }

    let mut child = match untrack_child(tracked_id).await {
        Some(c) => c,
        None => {
            return Err(
                AppError::new("subprocess.cancelled", "clips cancelled").with_default_hint()
            );
        }
    };
    let status = child.wait().await.map_err(|e| {
        AppError::new("subprocess.wait_failed", format!("start_clips wait: {}", e))
            .with_default_hint()
    })?;

    let stderr_tail = match stderr_handle {
        Some(h) => h.await.unwrap_or_default(),
        None => Vec::new(),
    };

    if let Some((success, failure, skipped, cancelled)) = summary {
        return Ok(ClipsResult {
            success,
            failure,
            skipped,
            cancelled,
            output_paths,
        });
    }

    if status.success() {
        // Python は `--json` で必ず summary 行を出す (0 件でも)。ここに来るのは
        // 出力が truncate された等の異常系。
        return Err(AppError::new(
            "subprocess.exit_failed",
            "python clips subprocess exited cleanly without emitting a summary line",
        )
        .with_default_hint());
    }

    Err(clips_exit_error(
        status.code(),
        cli_error.as_deref(),
        &stderr_tail,
    ))
}

pub fn run() {
    // #614 -- Rotate stale panic logs (>7 days) and detect unclean shutdown
    // from the previous session, BEFORE the Tauri builder runs so the
    // restart-detected event is queued before any frontend listener attaches.
    match logging::rotate_old_logs(7) {
        Ok(removed) => eprintln!("[startup] rotated {} stale log(s)", removed),
        Err(e) => eprintln!("[startup] warning: failed to rotate old logs: {}", e),
    }
    let restart_panic_msg = logging::detect_panic_from_previous_session();
    eprintln!(
        "[startup] previous-session panic detected: {}",
        restart_panic_msg.is_some()
    );

    // #668 -- Integrity check (release builds only). The check itself runs
    // synchronously here so the result is captured for the setup hook to
    // emit after the webview is ready. Debug builds always get None so
    // `npm run tauri dev` works without a built payload.
    //
    // PR #702 review #3: use a runtime `cfg!()` guard rather than a
    // compile-time `#[cfg(...)]` so clippy on debug builds still considers
    // every integrity item "used" (the call site is a real expression in
    // both branches). Compiler optimises the dead branch out in debug.
    let integrity_failure: Option<integrity::IntegrityErrorPayload> = if cfg!(not(debug_assertions))
    {
        integrity::check_install_dir()
    } else {
        None
    };
    eprintln!(
        "[startup] integrity-check failure: {}",
        integrity_failure.is_some()
    );

    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_fs::init())
        .setup(move |app| {
            // #614 -- Install panic hook now that we have an AppHandle for
            // best-effort emit. File log is the source of truth (panic emit
            // may not arrive if WebView2 has died).
            error::install_panic_hook(Some(app.handle().clone()));

            // #614 -- If the previous session crashed within the last 60s,
            // emit a warning event after webview is ready (small delay).
            if let Some(panic_line) = restart_panic_msg.clone() {
                let app_handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
                    let _ = app_handle.emit("panic-from-previous-session", panic_line);
                });
            }

            // #668 -- emit integrity-error after the webview has had a
            // chance to attach its listener (same 150ms idiom as the
            // panic-from-previous-session emit above).
            if let Some(payload) = integrity_failure.clone() {
                let app_handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
                    let _ = app_handle.emit("integrity-error", payload);
                });
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            // #523 -- intercept every CloseRequested. The frontend inspects
            // tracked processes on receipt: if none are running it calls
            // `force_exit_app` immediately; otherwise it surfaces the
            // ConfirmExitModal and drives kill + exit on confirm.
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.emit("close-requested", ());
            }
        });

    // #614: dev-only `dev_force_panic` is gated by `#[cfg(debug_assertions)]`.
    // `tauri::generate_handler!` does not accept `#[cfg]` attributes on its
    // arguments, so we build the handler list twice and pick at compile time.
    #[cfg(debug_assertions)]
    let builder = builder.invoke_handler(tauri::generate_handler![
        enumerate_h264_encoders,
        start_export,
        start_minimap,
        detect_minimap_regions,
        start_indicators,
        start_clips,
        load_metadata,
        get_metadata_mtime,
        apply_changes,
        save_draft,
        load_draft,
        clear_draft,
        restore_from_original,
        check_backup_exists,
        register_video,
        probe_video,
        generate_match_thumbnails,
        extract_brightness_window,
        is_process_running,
        kill_tracked_processes,
        force_exit_app,
        open_folder_in_explorer,
        start_detect,
        read_recent,
        add_recent,
        clear_recent,
        get_log_dir,
        read_error_log_tail,
        probe_environment_info,
        dev_force_panic,
    ]);
    #[cfg(not(debug_assertions))]
    let builder = builder.invoke_handler(tauri::generate_handler![
        enumerate_h264_encoders,
        start_export,
        start_minimap,
        detect_minimap_regions,
        start_indicators,
        start_clips,
        load_metadata,
        get_metadata_mtime,
        apply_changes,
        save_draft,
        load_draft,
        clear_draft,
        restore_from_original,
        check_backup_exists,
        register_video,
        probe_video,
        generate_match_thumbnails,
        extract_brightness_window,
        is_process_running,
        kill_tracked_processes,
        force_exit_app,
        open_folder_in_explorer,
        start_detect,
        read_recent,
        add_recent,
        clear_recent,
        get_log_dir,
        read_error_log_tail,
        probe_environment_info,
    ]);

    builder
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;
    use tempfile::TempDir;

    /// Serialize tests that share the process-global `PROCESS_TRACKER`.
    static PROCESS_TRACKER_TEST_MUTEX: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    /// #814 -- a fully valid metadata payload satisfying
    /// `validate_metadata_for_write`. Tests start from this and tweak one field
    /// to exercise a specific concern (boundary / mtime / backup).
    fn valid_metadata_payload() -> Value {
        json!({
            "source": "C:/videos/test.mkv",
            "source_duration": 600.0,
            "source_duration_display": "10:00",
            "detected_at": "2026-04-27T00:00:00Z",
            "detection_params": {
                "sample_interval": 2.0,
                "blackout_threshold": 15.0,
                "min_match_duration": 300.0,
                "min_blackout_duration": 3.0,
                "no_audio": false,
                "use_gpu": null,
                "workers": null
            },
            "matches": [{
                "index": 1,
                "start_time": 0.0,
                "end_time": 100.0,
                "start_display": "00:00",
                "end_display": "01:40",
                "duration": 100.0,
                "duration_display": "1m40s",
                "type": "fl_match",
                "output_file": "match_001.mp4"
            }],
            "gaps": []
        })
    }

    #[test]
    fn write_validation_accepts_valid_capture_regions() {
        let mut p = valid_metadata_payload();
        p["capture_regions"] = json!({
            "coarse": {"x": 0.0, "y": 0.0, "w": 1.0, "h": 1.0, "confidence": 1.0, "source": "full_frame"},
            "segments": [{"time_range": [0.0, 100.0], "region": {"x": 0.1, "y": 0.1, "w": 0.5, "h": 0.5, "confidence": 0.9, "source": "scorebar"}}],
            "fallback_reason": null
        });
        assert!(validate_metadata_for_write(&p).is_ok());
    }

    #[test]
    fn write_validation_rejects_capture_region_coord_out_of_range() {
        let mut p = valid_metadata_payload();
        p["capture_regions"] = json!({
            "coarse": {"x": 1.5, "y": 0.0, "w": 1.0, "h": 1.0, "confidence": 1.0, "source": "full_frame"},
            "segments": [],
            "fallback_reason": null
        });
        let err = validate_metadata_for_write(&p).unwrap_err();
        assert_eq!(err.code, "parse.schema_invalid");
    }

    #[test]
    fn write_validation_rejects_capture_region_empty_source() {
        let mut p = valid_metadata_payload();
        p["capture_regions"] = json!({
            "coarse": {"x": 0.0, "y": 0.0, "w": 1.0, "h": 1.0, "confidence": 1.0, "source": ""},
            "segments": [],
            "fallback_reason": null
        });
        assert_eq!(
            validate_metadata_for_write(&p).unwrap_err().code,
            "parse.schema_invalid"
        );
    }

    #[test]
    fn write_validation_rejects_segment_time_range_wrong_len() {
        let mut p = valid_metadata_payload();
        p["capture_regions"] = json!({
            "coarse": {"x": 0.0, "y": 0.0, "w": 1.0, "h": 1.0, "confidence": 1.0, "source": "full_frame"},
            "segments": [{"time_range": [0.0], "region": {"x": 0.1, "y": 0.1, "w": 0.5, "h": 0.5, "confidence": 0.9, "source": "scorebar"}}],
            "fallback_reason": null
        });
        assert_eq!(
            validate_metadata_for_write(&p).unwrap_err().code,
            "parse.schema_invalid"
        );
    }

    #[test]
    fn write_validation_accepts_valid_minimap_regions() {
        let mut p = valid_metadata_payload();
        p["minimap_regions"] = json!([
            {"match_index": 1, "region": {"x": 0.8, "y": 0.8, "w": 0.15, "h": 0.15, "confidence": 1.0, "source": "user"}},
            {"match_index": 2.0, "region": {"x": 0.8, "y": 0.8, "w": 0.15, "h": 0.15, "confidence": 1.0, "source": "user"}}
        ]);
        assert!(validate_metadata_for_write(&p).is_ok());
    }

    #[test]
    fn write_validation_rejects_minimap_match_index_below_one() {
        let mut p = valid_metadata_payload();
        p["minimap_regions"] = json!([
            {"match_index": 0, "region": {"x": 0.8, "y": 0.8, "w": 0.15, "h": 0.15, "confidence": 1.0, "source": "user"}}
        ]);
        assert_eq!(
            validate_metadata_for_write(&p).unwrap_err().code,
            "parse.schema_invalid"
        );
    }

    #[test]
    fn write_validation_capture_regions_absent_is_ok() {
        let p = valid_metadata_payload();
        assert!(validate_metadata_for_write(&p).is_ok());
    }

    #[test]
    fn write_validation_rejects_capture_regions_missing_fallback_reason() {
        // Mirrors zod: fallback_reason is a REQUIRED (nullable) key; absent must
        // reject so we never persist a blob GUI zod would refuse to reload (#879).
        let mut p = valid_metadata_payload();
        p["capture_regions"] = json!({
            "coarse": {"x": 0.0, "y": 0.0, "w": 1.0, "h": 1.0, "confidence": 1.0, "source": "full_frame"},
            "segments": []
        });
        assert_eq!(
            validate_metadata_for_write(&p).unwrap_err().code,
            "parse.schema_invalid"
        );
    }

    #[test]
    fn write_validation_rejects_minimap_match_index_non_integer() {
        // match_index mirrors z.number().int(): 1.5 must reject (fract != 0), #879.
        let mut p = valid_metadata_payload();
        p["minimap_regions"] = json!([
            {"match_index": 1.5, "region": {"x": 0.8, "y": 0.8, "w": 0.15, "h": 0.15, "confidence": 1.0, "source": "user"}}
        ]);
        assert_eq!(
            validate_metadata_for_write(&p).unwrap_err().code,
            "parse.schema_invalid"
        );
    }

    #[test]
    fn write_validation_accepts_valid_system_info() {
        let mut p = valid_metadata_payload();
        p["system_info"] = json!({
            "gpu_vendors_available": ["nvidia"],
            "gpu_vendor_used": "nvidia",
            "vendor_preference": ["nvidia", "amd", "intel"],
            "gpu": ["NVIDIA RTX 5090 (32GB VRAM)"]
        });
        assert!(validate_metadata_for_write(&p).is_ok());
    }

    #[test]
    fn write_validation_accepts_system_info_null_vendor_used_no_gpu() {
        let mut p = valid_metadata_payload();
        p["system_info"] = json!({
            "gpu_vendors_available": [],
            "gpu_vendor_used": null,
            "vendor_preference": ["nvidia"]
        });
        assert!(validate_metadata_for_write(&p).is_ok());
    }

    #[test]
    fn write_validation_rejects_system_info_nonstring_vendor() {
        let mut p = valid_metadata_payload();
        p["system_info"] = json!({
            "gpu_vendors_available": [1],
            "gpu_vendor_used": null,
            "vendor_preference": []
        });
        assert_eq!(
            validate_metadata_for_write(&p).unwrap_err().code,
            "parse.schema_invalid"
        );
    }

    #[test]
    fn write_validation_rejects_system_info_missing_vendor_used_key() {
        let mut p = valid_metadata_payload();
        p["system_info"] = json!({
            "gpu_vendors_available": [],
            "vendor_preference": []
        });
        assert_eq!(
            validate_metadata_for_write(&p).unwrap_err().code,
            "parse.schema_invalid"
        );
    }

    #[test]
    fn write_validation_accepts_valid_brightness_samples() {
        let mut p = valid_metadata_payload();
        p["brightness_samples"] = json!({"interval_s": 2.0, "values": [0.0, 128.0, 255.0]});
        assert!(validate_metadata_for_write(&p).is_ok());
    }

    #[test]
    fn write_validation_rejects_brightness_samples_nonpositive_interval() {
        let mut p = valid_metadata_payload();
        p["brightness_samples"] = json!({"interval_s": 0.0, "values": [1.0]});
        assert_eq!(
            validate_metadata_for_write(&p).unwrap_err().code,
            "parse.schema_invalid"
        );
    }

    #[test]
    fn write_validation_rejects_brightness_samples_value_out_of_range() {
        let mut p = valid_metadata_payload();
        p["brightness_samples"] = json!({"interval_s": 2.0, "values": [300.0]});
        assert_eq!(
            validate_metadata_for_write(&p).unwrap_err().code,
            "parse.schema_invalid"
        );
    }

    #[test]
    fn atomic_write_creates_target() {
        let tmp = TempDir::new().unwrap();
        let target = tmp.path().join("metadata.json");
        let payload = json!({"source": "a.mkv", "matches": []});
        write_metadata_atomic(&target, &payload).unwrap();
        assert!(target.exists());
        let roundtrip: Value = serde_json::from_str(&fs::read_to_string(&target).unwrap()).unwrap();
        assert_eq!(roundtrip, payload);
        // no stray .tmp
        assert!(!tmp.path().join("metadata.json.tmp").exists());
    }

    #[test]
    fn atomic_write_overwrites_existing() {
        let tmp = TempDir::new().unwrap();
        let target = tmp.path().join("metadata.json");
        fs::write(&target, "{\"old\": true}").unwrap();
        let payload = json!({"new": true});
        write_metadata_atomic(&target, &payload).unwrap();
        let roundtrip: Value = serde_json::from_str(&fs::read_to_string(&target).unwrap()).unwrap();
        assert_eq!(roundtrip, payload);
    }

    // #814 -- write-boundary guard: end_time must be strictly > start_time so
    // a boundary the zod schema would reject on reload never reaches disk.
    #[test]
    fn apply_changes_rejects_end_before_start() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let mut p = valid_metadata_payload();
        p["matches"][0]["start_time"] = json!(900.0);
        p["matches"][0]["end_time"] = json!(100.0);
        let err = apply_changes_sync(&meta, &p, None).unwrap_err();
        assert_eq!(err.code, "validation.boundary_invalid");
        // nothing is written when the guard rejects
        assert!(!meta.exists());
    }

    #[test]
    fn apply_changes_rejects_zero_duration_boundary() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let mut p = valid_metadata_payload();
        p["matches"][0]["start_time"] = json!(500.0);
        p["matches"][0]["end_time"] = json!(500.0);
        let err = apply_changes_sync(&meta, &p, None).unwrap_err();
        assert_eq!(err.code, "validation.boundary_invalid");
        assert!(!meta.exists());
    }

    #[test]
    fn apply_changes_accepts_valid_boundaries() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let p = valid_metadata_payload();
        apply_changes_sync(&meta, &p, None).expect("valid boundaries accepted");
        assert!(meta.exists());
    }

    #[test]
    fn apply_changes_rejects_match_missing_start_time() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let mut p = valid_metadata_payload();
        p["matches"][0]
            .as_object_mut()
            .unwrap()
            .remove("start_time");
        let err = apply_changes_sync(&meta, &p, None).unwrap_err();
        assert_eq!(err.code, "validation.boundary_invalid");
        assert!(!meta.exists());
    }

    #[test]
    fn apply_changes_rejects_match_missing_end_time() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let mut p = valid_metadata_payload();
        p["matches"][0].as_object_mut().unwrap().remove("end_time");
        let err = apply_changes_sync(&meta, &p, None).unwrap_err();
        assert_eq!(err.code, "validation.boundary_invalid");
        assert!(!meta.exists());
    }

    #[test]
    fn apply_changes_rejects_match_non_numeric_boundary() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let mut p = valid_metadata_payload();
        p["matches"][0]["start_time"] = json!("0");
        p["matches"][0]["end_time"] = json!("100");
        let err = apply_changes_sync(&meta, &p, None).unwrap_err();
        assert_eq!(err.code, "validation.boundary_invalid");
        assert!(!meta.exists());
    }

    #[test]
    fn apply_changes_rejects_inverted_gap() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let mut p = valid_metadata_payload();
        p["gaps"] = json!([{ "start_time": 200.0, "end_time": 100.0 }]);
        let err = apply_changes_sync(&meta, &p, None).unwrap_err();
        assert_eq!(err.code, "validation.boundary_invalid");
        assert!(!meta.exists());
    }

    #[test]
    fn apply_changes_accepts_zero_duration_gap() {
        // GapSchema is lenient (end >= start); a zero-length gap is valid.
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let mut p = valid_metadata_payload();
        p["gaps"] = json!([{ "start_time": 100.0, "end_time": 100.0 }]);
        apply_changes_sync(&meta, &p, None).expect("zero-duration gap accepted");
        assert!(meta.exists());
    }

    #[test]
    fn apply_changes_rejects_missing_matches_array() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let mut p = valid_metadata_payload();
        p.as_object_mut().unwrap().remove("matches");
        let err = apply_changes_sync(&meta, &p, None).unwrap_err();
        assert_eq!(err.code, "parse.schema_invalid");
        assert!(!meta.exists());
    }

    #[test]
    fn apply_changes_rejects_missing_gaps_array() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let mut p = valid_metadata_payload();
        p.as_object_mut().unwrap().remove("gaps");
        let err = apply_changes_sync(&meta, &p, None).unwrap_err();
        assert_eq!(err.code, "parse.schema_invalid");
        assert!(!meta.exists());
    }

    #[test]
    fn apply_changes_rejects_missing_required_top_level_field() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let mut p = valid_metadata_payload();
        p.as_object_mut().unwrap().remove("source");
        let err = apply_changes_sync(&meta, &p, None).unwrap_err();
        assert_eq!(err.code, "parse.schema_invalid");
        assert!(!meta.exists());
    }

    #[test]
    fn apply_changes_rejects_non_object_payload() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let err = apply_changes_sync(&meta, &json!([1, 2, 3]), None).unwrap_err();
        assert_eq!(err.code, "parse.schema_invalid");
        assert!(!meta.exists());
    }

    #[test]
    fn apply_changes_creates_backup_on_first_call() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let backup = tmp.path().join("metadata.original.json");
        let original = valid_metadata_payload();
        fs::write(&meta, serde_json::to_string_pretty(&original).unwrap()).unwrap();

        let mut edited = valid_metadata_payload();
        edited["matches"][0]["end_time"] = json!(200.0);
        apply_changes_sync(&meta, &edited, None).unwrap();

        assert!(backup.exists());
        let backup_value: Value =
            serde_json::from_str(&fs::read_to_string(&backup).unwrap()).unwrap();
        assert_eq!(backup_value, original);
        let current: Value = serde_json::from_str(&fs::read_to_string(&meta).unwrap()).unwrap();
        assert_eq!(current, edited);
    }

    #[test]
    fn apply_changes_preserves_backup_across_subsequent_calls() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let backup = tmp.path().join("metadata.original.json");
        let original = valid_metadata_payload();
        fs::write(&meta, serde_json::to_string_pretty(&original).unwrap()).unwrap();

        let mut p2 = valid_metadata_payload();
        p2["source_duration_display"] = json!("10:02");
        let mut p3 = valid_metadata_payload();
        p3["source_duration_display"] = json!("10:03");
        let mut p4 = valid_metadata_payload();
        p4["source_duration_display"] = json!("10:04");
        apply_changes_sync(&meta, &p2, None).unwrap();
        apply_changes_sync(&meta, &p3, None).unwrap();
        apply_changes_sync(&meta, &p4, None).unwrap();

        // backup stays the very first snapshot
        let backup_value: Value =
            serde_json::from_str(&fs::read_to_string(&backup).unwrap()).unwrap();
        assert_eq!(backup_value, original);
        let current: Value = serde_json::from_str(&fs::read_to_string(&meta).unwrap()).unwrap();
        assert_eq!(current, p4);
    }

    #[test]
    fn apply_changes_skips_backup_when_target_missing() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let backup = tmp.path().join("metadata.original.json");
        // No pre-existing metadata.json
        apply_changes_sync(&meta, &valid_metadata_payload(), None).unwrap();
        assert!(meta.exists());
        // No backup created because there was nothing to back up
        assert!(!backup.exists());
    }

    #[test]
    fn restore_from_original_succeeds_when_backup_exists() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let backup = tmp.path().join("metadata.original.json");

        let pristine = json!({"source": "a.mkv", "matches": [{"m": 1}]});
        fs::write(&backup, serde_json::to_string_pretty(&pristine).unwrap()).unwrap();

        let dirty = json!({"source": "a.mkv", "matches": [{"m": 1, "edited": true}]});
        fs::write(&meta, serde_json::to_string_pretty(&dirty).unwrap()).unwrap();

        restore_from_original_sync(&meta).unwrap();

        let current: Value = serde_json::from_str(&fs::read_to_string(&meta).unwrap()).unwrap();
        assert_eq!(current, pristine);
    }

    #[test]
    fn restore_from_original_fails_when_no_backup() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        fs::write(&meta, r#"{"ok":true}"#).unwrap();

        let err = restore_from_original_sync(&meta).unwrap_err();
        assert!(err.message.contains("no backup to restore"));
    }

    #[test]
    fn restore_preserves_backup_file_after_successful_restore() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let backup = tmp.path().join("metadata.original.json");
        let pristine = json!({"v": "original"});
        fs::write(&backup, serde_json::to_string_pretty(&pristine).unwrap()).unwrap();
        fs::write(&meta, r#"{"v":"dirty"}"#).unwrap();

        restore_from_original_sync(&meta).unwrap();

        // backup should still be present (restore is a read-only fetch)
        assert!(backup.exists());
        let backup_value: Value =
            serde_json::from_str(&fs::read_to_string(&backup).unwrap()).unwrap();
        assert_eq!(backup_value, pristine);
    }

    #[test]
    fn check_backup_exists_returns_false_when_absent() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        // not calling the async fn directly — probe via same logic
        let parent = meta.parent().unwrap();
        assert!(!parent.join("metadata.original.json").exists());
    }

    #[test]
    fn check_backup_exists_returns_true_when_present() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let backup = tmp.path().join("metadata.original.json");
        fs::write(&backup, r#"{}"#).unwrap();
        assert!(backup.exists());
        let parent = meta.parent().unwrap();
        assert!(parent.join("metadata.original.json").exists());
    }

    // #571 — recent.json history persistence.

    fn make_recent_entry(path: &str, file_name: &str) -> RecentEntry {
        RecentEntry {
            path: path.to_string(),
            file_name: file_name.to_string(),
            size_bytes: 1024,
            mtime_ms: 1_700_000_000_000,
            added_at_ms: 1_700_000_000_000,
        }
    }

    #[test]
    fn read_recent_returns_empty_when_file_missing() {
        let tmp = TempDir::new().unwrap();
        let recent = tmp.path().join("recent.json");
        let list = read_recent_sync(&recent);
        assert!(list.is_empty());
    }

    #[test]
    fn read_recent_returns_empty_when_file_is_corrupt_json() {
        // A garbled file should not block the drop screen — corrupt history is
        // treated as "no history" so the user can still drop a new video.
        let tmp = TempDir::new().unwrap();
        let recent = tmp.path().join("recent.json");
        fs::write(&recent, "this is not json {[").unwrap();
        let list = read_recent_sync(&recent);
        assert!(list.is_empty());
    }

    #[test]
    fn add_recent_creates_file_and_returns_single_entry() {
        let tmp = TempDir::new().unwrap();
        let recent = tmp.path().join("recent.json");
        let entry = make_recent_entry("E:\\videos\\a.mkv", "a.mkv");
        let list = add_recent_sync(&recent, entry.clone()).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0], entry);
        // Persisted to disk.
        let on_disk = read_recent_sync(&recent);
        assert_eq!(on_disk, list);
    }

    #[test]
    fn add_recent_dedups_same_path_case_insensitive() {
        // Windows treats `E:\videos\a.mkv` and `e:\Videos\A.mkv` as the same
        // file. The second add must collapse into one entry — and the new
        // metadata (mtime / addedAt) must win because the user just touched
        // the file.
        let tmp = TempDir::new().unwrap();
        let recent = tmp.path().join("recent.json");
        add_recent_sync(&recent, make_recent_entry("E:\\videos\\a.mkv", "a.mkv")).unwrap();
        let mut second = make_recent_entry("e:\\Videos\\A.mkv", "A.mkv");
        second.added_at_ms = 1_800_000_000_000;
        let list = add_recent_sync(&recent, second.clone()).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].added_at_ms, 1_800_000_000_000);
        assert_eq!(list[0].path, "e:\\Videos\\A.mkv");
    }

    #[test]
    fn add_recent_dedups_same_path_with_mixed_separators() {
        // PR #655 review (Item 1): the Tauri dialog hands us `\` while D&D
        // fixtures and the CLI handoff can produce `/`. Both forms refer to
        // the same Windows file, so dedup must collapse them. Without
        // separator normalization the second add silently produces a
        // 2-entry list where `read_recent` returns the same recording twice.
        let tmp = TempDir::new().unwrap();
        let recent = tmp.path().join("recent.json");
        add_recent_sync(&recent, make_recent_entry("E:\\videos\\a.mkv", "a.mkv")).unwrap();
        let mut second = make_recent_entry("E:/Videos/A.mkv", "A.mkv");
        second.added_at_ms = 1_800_000_000_000;
        let list = add_recent_sync(&recent, second.clone()).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].added_at_ms, 1_800_000_000_000);
        // The new entry's original separators are preserved on disk —
        // only the key was normalized for comparison.
        assert_eq!(list[0].path, "E:/Videos/A.mkv");
    }

    #[test]
    fn normalize_path_key_collapses_case_and_separator() {
        // Pinning the helper directly so a future refactor can't silently
        // drop one of the two normalizations.
        assert_eq!(
            normalize_path_key("E:\\videos\\a.mkv"),
            normalize_path_key("e:/Videos/A.mkv"),
        );
        assert_eq!(
            normalize_path_key("C:/path/with/forward.mkv"),
            "c:\\path\\with\\forward.mkv",
        );
    }

    #[test]
    fn add_recent_moves_existing_entry_to_top() {
        // Re-adding an existing path must move it to position 0 even when
        // there are intervening entries — the user just selected it again
        // and expects to see it at the top of the list.
        let tmp = TempDir::new().unwrap();
        let recent = tmp.path().join("recent.json");
        add_recent_sync(&recent, make_recent_entry("E:\\a.mkv", "a.mkv")).unwrap();
        add_recent_sync(&recent, make_recent_entry("E:\\b.mkv", "b.mkv")).unwrap();
        add_recent_sync(&recent, make_recent_entry("E:\\c.mkv", "c.mkv")).unwrap();
        // Re-add `a.mkv` — it should jump from position 2 to position 0.
        let list = add_recent_sync(&recent, make_recent_entry("E:\\a.mkv", "a.mkv")).unwrap();
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].path, "E:\\a.mkv");
        assert_eq!(list[1].path, "E:\\c.mkv");
        assert_eq!(list[2].path, "E:\\b.mkv");
    }

    #[test]
    fn add_recent_truncates_to_limit() {
        // Inserting RECENT_LIMIT+5 distinct paths must keep exactly RECENT_LIMIT
        // entries with the most recent at position 0 and the oldest at the
        // bottom — the eldest 5 fall off the end.
        let tmp = TempDir::new().unwrap();
        let recent = tmp.path().join("recent.json");
        for i in 0..(RECENT_LIMIT as u32 + 5) {
            let p = format!("E:\\video_{:02}.mkv", i);
            let n = format!("video_{:02}.mkv", i);
            add_recent_sync(&recent, make_recent_entry(&p, &n)).unwrap();
        }
        let list = read_recent_sync(&recent);
        assert_eq!(list.len(), RECENT_LIMIT);
        // Newest first.
        assert_eq!(
            list[0].path,
            format!("E:\\video_{:02}.mkv", RECENT_LIMIT + 4)
        );
        // Oldest still kept (5 fell off the bottom).
        assert_eq!(list[RECENT_LIMIT - 1].path, "E:\\video_05.mkv");
    }

    #[test]
    fn add_recent_creates_parent_dir_when_missing() {
        // Fresh install: ~/.allaganeye/ doesn't exist yet. add_recent must
        // create it so the very first drop doesn't error out.
        let tmp = TempDir::new().unwrap();
        let recent = tmp.path().join(".allaganeye").join("recent.json");
        assert!(!recent.parent().unwrap().exists());
        add_recent_sync(&recent, make_recent_entry("E:\\a.mkv", "a.mkv")).unwrap();
        assert!(recent.exists());
    }

    #[test]
    fn clear_recent_removes_existing_file() {
        let tmp = TempDir::new().unwrap();
        let recent = tmp.path().join("recent.json");
        add_recent_sync(&recent, make_recent_entry("E:\\a.mkv", "a.mkv")).unwrap();
        assert!(recent.exists());
        clear_recent_sync(&recent).unwrap();
        assert!(!recent.exists());
    }

    #[test]
    fn clear_recent_succeeds_when_file_missing() {
        // Idempotent — a fresh install has no recent.json, calling clear must
        // not blow up.
        let tmp = TempDir::new().unwrap();
        let recent = tmp.path().join("recent.json");
        assert!(!recent.exists());
        clear_recent_sync(&recent).unwrap();
    }

    #[test]
    fn add_recent_no_stray_tmp_file() {
        // The atomic-rename helper must clean up the .tmp sidecar on success
        // (mirrors the metadata.json invariant).
        let tmp = TempDir::new().unwrap();
        let recent = tmp.path().join("recent.json");
        add_recent_sync(&recent, make_recent_entry("E:\\a.mkv", "a.mkv")).unwrap();
        assert!(!tmp.path().join("recent.json.tmp").exists());
    }

    #[test]
    fn prune_missing_drops_entries_whose_files_are_gone() {
        // PR #655 Round 2: replaces the old `with_existence` flag-based
        // approach. Entries whose backing file is gone must be removed
        // from the returned list (they'll also be persisted out by
        // `read_recent` on the next call).
        let tmp = TempDir::new().unwrap();
        let real_path = tmp.path().join("real.mkv");
        fs::write(&real_path, b"x").unwrap();
        let real_str = real_path.to_string_lossy().into_owned();
        let entries = vec![
            RecentEntry {
                path: real_str.clone(),
                file_name: "real.mkv".into(),
                size_bytes: 1,
                mtime_ms: 1,
                added_at_ms: 1,
            },
            RecentEntry {
                path: tmp.path().join("ghost.mkv").to_string_lossy().into_owned(),
                file_name: "ghost.mkv".into(),
                size_bytes: 1,
                mtime_ms: 1,
                added_at_ms: 1,
            },
        ];
        let pruned = prune_missing(entries);
        assert_eq!(pruned.len(), 1);
        assert_eq!(pruned[0].file_name, "real.mkv");
    }

    #[test]
    fn add_recent_with_prune_drops_stale_siblings_after_insert() {
        // PR #655 Round 4 regression: dragging in a fresh video while the
        // list already had an entry pointing at a moved/deleted file used
        // to leave the stale entry visible (the pre-fix `add_recent`
        // command went through the un-pruning `add_recent_sync` only).
        let tmp = TempDir::new().unwrap();
        let recent = tmp.path().join("recent.json");

        // Pre-populate with a "ghost" — its backing file does not exist.
        let ghost_path = tmp.path().join("ghost.mkv").to_string_lossy().into_owned();
        add_recent_sync(&recent, make_recent_entry(&ghost_path, "ghost.mkv")).unwrap();
        assert_eq!(read_recent_sync(&recent).len(), 1);

        // Now add a real file via the prune-aware wrapper.
        let real_path = tmp.path().join("real.mkv");
        fs::write(&real_path, b"x").unwrap();
        let real_str = real_path.to_string_lossy().into_owned();
        let result =
            add_recent_with_prune(&recent, make_recent_entry(&real_str, "real.mkv")).unwrap();

        // Ghost dropped, only the real entry remains, persisted and in-memory.
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].file_name, "real.mkv");
        let on_disk = read_recent_sync(&recent);
        assert_eq!(on_disk, result);
    }

    #[test]
    fn add_recent_with_prune_preserves_just_inserted_entry() {
        // Belt-and-suspenders: the just-inserted entry is exists-checked
        // upstream by `add_recent`, but make sure `prune_missing` doesn't
        // over-eagerly drop it when the wrapper runs.
        let tmp = TempDir::new().unwrap();
        let recent = tmp.path().join("recent.json");
        let real_path = tmp.path().join("only.mkv");
        fs::write(&real_path, b"x").unwrap();
        let real_str = real_path.to_string_lossy().into_owned();
        let result =
            add_recent_with_prune(&recent, make_recent_entry(&real_str, "only.mkv")).unwrap();
        assert_eq!(result.len(), 1);
        assert_eq!(result[0].file_name, "only.mkv");
    }

    #[test]
    fn prune_missing_keeps_all_when_every_file_exists() {
        let tmp = TempDir::new().unwrap();
        let a = tmp.path().join("a.mkv");
        let b = tmp.path().join("b.mkv");
        fs::write(&a, b"x").unwrap();
        fs::write(&b, b"x").unwrap();
        let entries = vec![
            RecentEntry {
                path: a.to_string_lossy().into_owned(),
                file_name: "a.mkv".into(),
                size_bytes: 1,
                mtime_ms: 1,
                added_at_ms: 1,
            },
            RecentEntry {
                path: b.to_string_lossy().into_owned(),
                file_name: "b.mkv".into(),
                size_bytes: 1,
                mtime_ms: 1,
                added_at_ms: 1,
            },
        ];
        assert_eq!(prune_missing(entries).len(), 2);
    }

    // PR #655 Round 2: Windows `\\?\` extended-length prefix strip — the
    // recent-list `add_recent` and (TS-side) export output-dir picker
    // both saw the prefix leak through into displayed paths.

    #[test]
    fn strip_extended_path_prefix_strips_drive_form() {
        assert_eq!(
            strip_extended_path_prefix("\\\\?\\E:\\videos\\a.mkv"),
            "E:\\videos\\a.mkv",
        );
    }

    #[test]
    fn strip_extended_path_prefix_strips_unc_form() {
        assert_eq!(
            strip_extended_path_prefix("\\\\?\\UNC\\server\\share\\a.mkv"),
            "\\\\server\\share\\a.mkv",
        );
    }

    #[test]
    fn strip_extended_path_prefix_passes_through_when_absent() {
        assert_eq!(
            strip_extended_path_prefix("E:\\videos\\a.mkv"),
            "E:\\videos\\a.mkv",
        );
        assert_eq!(
            strip_extended_path_prefix("/home/user/a.mkv"),
            "/home/user/a.mkv",
        );
    }

    #[test]
    fn load_metadata_returns_error_when_file_missing() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let err = load_metadata_sync(&meta).unwrap_err();
        assert!(err.message.contains("metadata file not found"));
    }

    #[test]
    fn load_metadata_returns_error_on_invalid_json() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        fs::write(&meta, r#"{"source": "a.mkv", invalid"#).unwrap();
        let err = load_metadata_sync(&meta).unwrap_err();
        assert!(err.message.contains("invalid JSON"));
    }

    #[test]
    fn load_metadata_returns_ok_on_valid_json() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let payload = json!({"source": "a.mkv", "matches": []});
        fs::write(&meta, serde_json::to_string_pretty(&payload).unwrap()).unwrap();
        let value = load_metadata_sync(&meta).unwrap();
        assert_eq!(value, payload);
    }

    #[test]
    fn load_metadata_rejects_non_object_root() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        // Valid JSON but root is an array — Python side's read_metadata also rejects this.
        fs::write(&meta, r#"["not", "an", "object"]"#).unwrap();
        let err = load_metadata_sync(&meta).unwrap_err();
        assert!(err.message.contains("must be a JSON object"));
    }

    // #834 (P2-19) -- strip_bom 純関数の単体。先頭 BOM のみ除去、それ以外は素通し。
    #[test]
    fn strip_bom_removes_leading_bom_only() {
        assert_eq!(strip_bom("\u{FEFF}{}"), "{}");
        assert_eq!(strip_bom("{}"), "{}");
        assert_eq!(strip_bom("a\u{FEFF}b"), "a\u{FEFF}b");
    }

    // #834 (P2-19) -- UTF-8 BOM 付き metadata.json が load できる (audit P2-19)。
    #[test]
    fn load_metadata_accepts_utf8_bom() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let body = "\u{FEFF}{\"source\":\"a.mkv\",\"matches\":[]}";
        std::fs::write(&meta, body.as_bytes()).unwrap();
        let value = load_metadata_sync(&meta).expect("BOM-prefixed metadata.json should load");
        assert_eq!(value.get("source").and_then(|v| v.as_str()), Some("a.mkv"));
    }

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

    // #514 — mtime-based exclusive control for apply_changes.

    #[test]
    fn apply_changes_succeeds_when_expected_mtime_matches() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        fs::write(&meta, r#"{"v":1}"#).unwrap();
        let current = file_mtime_ms(&meta).expect("mtime exists for newly written file");

        let p = valid_metadata_payload();
        apply_changes_sync(&meta, &p, Some(current)).unwrap();

        let after: Value = serde_json::from_str(&fs::read_to_string(&meta).unwrap()).unwrap();
        assert_eq!(after, p);
    }

    #[test]
    fn apply_changes_returns_conflict_when_expected_mtime_mismatches() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        fs::write(&meta, r#"{"v":1}"#).unwrap();
        // An obviously stale mtime — `1 ms after epoch` is decades before any
        // real-world file write, so the comparison is deterministic.
        let stale: u64 = 1;

        let err = apply_changes_sync(&meta, &valid_metadata_payload(), Some(stale)).unwrap_err();
        assert!(
            err.message.starts_with("conflict:"),
            "unexpected error: {err}"
        );

        // Conflict must not overwrite the file.
        let current: Value = serde_json::from_str(&fs::read_to_string(&meta).unwrap()).unwrap();
        assert_eq!(current, json!({"v": 1}));
    }

    #[test]
    fn apply_changes_skips_check_when_expected_mtime_is_none() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        fs::write(&meta, r#"{"v":1}"#).unwrap();

        // None → check is bypassed even though the file already exists.
        let p = valid_metadata_payload();
        apply_changes_sync(&meta, &p, None).unwrap();
        let after: Value = serde_json::from_str(&fs::read_to_string(&meta).unwrap()).unwrap();
        assert_eq!(after, p);
    }

    #[test]
    fn apply_changes_skips_check_when_target_missing() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        // First write: no existing file to conflict against, so expected_mtime
        // must not block the write.
        apply_changes_sync(&meta, &valid_metadata_payload(), Some(12345)).unwrap();
        assert!(meta.exists());
    }

    #[test]
    fn file_mtime_ms_returns_none_for_missing_file() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("missing.json");
        assert!(file_mtime_ms(&meta).is_none());
    }

    #[test]
    fn file_mtime_ms_returns_some_for_existing_file() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        fs::write(&meta, r#"{}"#).unwrap();
        assert!(file_mtime_ms(&meta).is_some());
    }

    /// Integration test: simulate an external process writing the file after
    /// GUI load. The fresh mtime must differ from the cached one, and
    /// `apply_changes_sync` must refuse the stale handle with a conflict error
    /// while leaving the external write intact. Review指摘 3 (#514 再見直し).
    #[test]
    fn apply_changes_detects_conflict_after_real_external_write() {
        use std::thread::sleep;
        use std::time::Duration;

        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        fs::write(&meta, r#"{"v":1}"#).unwrap();
        let initial_mtime = file_mtime_ms(&meta).expect("initial mtime");

        // Simulate an external writer (another process) replacing the file.
        // 20ms sleep comfortably exceeds NTFS (100ns) / ext4 (ns) / APFS (ns)
        // mtime resolutions so the second write produces a strictly newer
        // timestamp. macOS HFS+ (1s granularity) is out of CI scope.
        sleep(Duration::from_millis(20));
        fs::write(&meta, r#"{"external":true}"#).unwrap();
        let after_external = file_mtime_ms(&meta).expect("post-external mtime");
        assert!(
            after_external > initial_mtime,
            "external write must advance mtime ({after_external} > {initial_mtime})",
        );

        // apply_changes_sync with the stale initial mtime must refuse the write.
        let err =
            apply_changes_sync(&meta, &valid_metadata_payload(), Some(initial_mtime)).unwrap_err();
        assert!(
            err.message.starts_with("conflict:"),
            "unexpected error: {err}"
        );

        // File still reflects the external write (not overwritten).
        let current: Value = serde_json::from_str(&fs::read_to_string(&meta).unwrap()).unwrap();
        assert_eq!(current, json!({"external": true}));
    }

    /// Integration test: consecutive applies must rotate the mtime correctly.
    /// After apply 1, the caller holds a fresh mtime; apply 2 with that fresh
    /// mtime succeeds, and a subsequent apply with the original stale mtime
    /// must fail. This detects the regression where a GUI self-write would
    /// immediately conflict on its own next apply. Review指摘 3 (#514 再見直し).
    #[test]
    fn consecutive_applies_rotate_mtime_correctly() {
        use std::thread::sleep;
        use std::time::Duration;

        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        fs::write(&meta, r#"{"v":1}"#).unwrap();
        let m1 = file_mtime_ms(&meta).unwrap();

        let mut p2 = valid_metadata_payload();
        p2["source_duration_display"] = json!("10:02");
        let mut p3 = valid_metadata_payload();
        p3["source_duration_display"] = json!("10:03");
        let mut p4 = valid_metadata_payload();
        p4["source_duration_display"] = json!("10:04");

        sleep(Duration::from_millis(20));
        apply_changes_sync(&meta, &p2, Some(m1)).unwrap();
        let m2 = file_mtime_ms(&meta).unwrap();
        assert!(m2 > m1, "mtime must advance after apply ({m2} > {m1})");

        sleep(Duration::from_millis(20));
        apply_changes_sync(&meta, &p3, Some(m2)).unwrap();
        let m3 = file_mtime_ms(&meta).unwrap();
        assert!(m3 > m2, "mtime must advance again ({m3} > {m2})");

        // The original m1 is now stale — attempting to apply with it must fail
        // (regression guard: prevents accepting pre-first-apply handles).
        let err = apply_changes_sync(&meta, &p4, Some(m1)).unwrap_err();
        assert!(
            err.message.starts_with("conflict:"),
            "unexpected error: {err}"
        );
    }

    // #517 — draft auto-save tests.

    #[test]
    fn save_draft_creates_sibling_draft_file() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let draft_file = tmp.path().join("metadata.draft.json");
        let draft = json!({"source": "a.mkv", "matches": []});

        save_draft_sync(&meta, &draft).unwrap();

        assert!(draft_file.exists());
        let roundtrip: Value =
            serde_json::from_str(&fs::read_to_string(&draft_file).unwrap()).unwrap();
        assert_eq!(roundtrip, draft);
    }

    #[test]
    fn save_draft_overwrites_existing_draft() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let draft_file = tmp.path().join("metadata.draft.json");
        fs::write(&draft_file, r#"{"old": true}"#).unwrap();

        let new_draft = json!({"new": true});
        save_draft_sync(&meta, &new_draft).unwrap();

        let roundtrip: Value =
            serde_json::from_str(&fs::read_to_string(&draft_file).unwrap()).unwrap();
        assert_eq!(roundtrip, new_draft);
    }

    #[test]
    fn load_draft_returns_none_when_file_missing() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let result = load_draft_sync(&meta).unwrap();
        assert!(result.is_none());
    }

    #[test]
    fn load_draft_returns_parsed_value_when_present() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let draft_file = tmp.path().join("metadata.draft.json");
        let draft = json!({"source": "a.mkv", "matches": [{"m": 1}]});
        fs::write(&draft_file, serde_json::to_string_pretty(&draft).unwrap()).unwrap();

        let result = load_draft_sync(&meta).unwrap();
        assert_eq!(result, Some(draft));
    }

    #[test]
    fn load_draft_returns_err_on_invalid_json() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let draft_file = tmp.path().join("metadata.draft.json");
        fs::write(&draft_file, r#"{"broken": invalid"#).unwrap();

        let err = load_draft_sync(&meta).unwrap_err();
        assert!(err.message.contains("invalid JSON in draft"));
    }

    #[test]
    fn clear_draft_removes_existing_file() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let draft_file = tmp.path().join("metadata.draft.json");
        fs::write(&draft_file, r#"{}"#).unwrap();
        assert!(draft_file.exists());

        clear_draft_sync(&meta).unwrap();
        assert!(!draft_file.exists());
    }

    #[test]
    fn clear_draft_is_noop_when_file_missing() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        // No draft on disk — should still succeed.
        clear_draft_sync(&meta).unwrap();
    }

    #[test]
    fn save_and_load_draft_roundtrip() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let draft = json!({"source": "a.mkv", "matches": [{"index": 1}]});

        save_draft_sync(&meta, &draft).unwrap();
        let loaded = load_draft_sync(&meta).unwrap();
        assert_eq!(loaded, Some(draft));
    }

    #[test]
    fn draft_lives_alongside_metadata_not_backup() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let backup = tmp.path().join("metadata.original.json");
        let draft_file = tmp.path().join("metadata.draft.json");

        save_draft_sync(&meta, &json!({"m": 1})).unwrap();

        assert!(draft_file.exists());
        // Draft must not touch the backup file.
        assert!(!backup.exists());
    }

    /// Review 指摘 F3: save_draft must complete correctly even when a stale
    /// `metadata.draft.json.tmp` is left over from a previous crash. This
    /// pins the atomic-write contract for the draft file: the rename is not
    /// blocked by pre-existing tmp artifacts and the final file reflects the
    /// new payload regardless of prior state.
    #[test]
    fn save_draft_succeeds_when_stale_tmp_file_exists() {
        let tmp = TempDir::new().unwrap();
        let meta = tmp.path().join("metadata.json");
        let draft_file = tmp.path().join("metadata.draft.json");
        let tmp_file = tmp.path().join("metadata.draft.json.tmp");
        // Simulate a crash that left a stale .tmp file behind.
        fs::write(&tmp_file, r#"{"corrupt": true}"#).unwrap();
        assert!(tmp_file.exists());

        let draft = json!({"source": "a.mkv", "matches": []});
        save_draft_sync(&meta, &draft).unwrap();

        // Final file must have the new content regardless of prior .tmp state.
        assert!(draft_file.exists());
        let roundtrip: Value =
            serde_json::from_str(&fs::read_to_string(&draft_file).unwrap()).unwrap();
        assert_eq!(roundtrip, draft);
    }

    /// #465 -- a non-existent path must be rejected before any token is
    /// minted or the server is touched.
    #[test]
    fn register_video_rejects_missing_file() {
        let tmp = TempDir::new().unwrap();
        let missing = tmp.path().join("does_not_exist.mp4");
        let err = validate_video_path(&missing).unwrap_err();
        assert!(
            err.message.contains("not found"),
            "expected 'not found' in error, got: {}",
            err
        );
    }

    /// #465 -- directories are not valid video sources; we only allow
    /// regular files. This prevents a caller from accidentally registering
    /// a folder and serving its contents.
    #[test]
    fn register_video_rejects_directory() {
        let tmp = TempDir::new().unwrap();
        let err = validate_video_path(tmp.path()).unwrap_err();
        assert!(
            err.message.contains("not a regular file"),
            "expected 'not a regular file' in error, got: {}",
            err
        );
    }

    /// #465 -- accepting a regular file returns a canonicalized absolute
    /// path suitable for the token map.
    #[test]
    fn validate_video_path_accepts_regular_file() {
        let tmp = TempDir::new().unwrap();
        let video = tmp.path().join("clip.mp4");
        fs::write(&video, b"fake mp4 bytes").unwrap();
        let canonical = validate_video_path(&video).unwrap();
        assert!(canonical.is_absolute());
        assert!(canonical.exists());
    }

    /// #465 -- two consecutive registrations must yield distinct tokens and
    /// leave both entries in the map.
    #[test]
    fn register_video_returns_distinct_tokens_for_two_registrations() {
        let tmp = TempDir::new().unwrap();
        let a = tmp.path().join("a.mp4");
        let b = tmp.path().join("b.mp4");
        fs::write(&a, b"aaa").unwrap();
        fs::write(&b, b"bbb").unwrap();

        let mut tokens: HashMap<Uuid, PathBuf> = HashMap::new();
        let token_a = register_video_sync(&a, &mut tokens);
        let token_b = register_video_sync(&b, &mut tokens);

        assert_ne!(token_a, token_b, "tokens must be distinct");
        assert_eq!(tokens.len(), 2);
        assert_eq!(tokens.get(&token_a).unwrap(), &a);
        assert_eq!(tokens.get(&token_b).unwrap(), &b);
    }

    /// #465 -- registering the same file twice also yields distinct tokens
    /// (each registration is an independent handle; no deduplication).
    #[test]
    fn register_video_same_file_twice_yields_distinct_tokens() {
        let tmp = TempDir::new().unwrap();
        let video = tmp.path().join("clip.mp4");
        fs::write(&video, b"same file").unwrap();

        let mut tokens: HashMap<Uuid, PathBuf> = HashMap::new();
        let t1 = register_video_sync(&video, &mut tokens);
        let t2 = register_video_sync(&video, &mut tokens);

        assert_ne!(t1, t2);
        assert_eq!(tokens.len(), 2);
        assert_eq!(tokens.get(&t1).unwrap(), &video);
        assert_eq!(tokens.get(&t2).unwrap(), &video);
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

    // #465 review (B): probe_video の frame rate parser

    #[test]
    fn parse_frame_rate_str_handles_simple_ratio() {
        assert!((parse_frame_rate_str(Some("60/1")).unwrap() - 60.0).abs() < 1e-9);
        assert!((parse_frame_rate_str(Some("30/1")).unwrap() - 30.0).abs() < 1e-9);
    }

    #[test]
    fn parse_frame_rate_str_handles_ntsc_ratio() {
        // 60000/1001 ≒ 59.94
        let fps = parse_frame_rate_str(Some("60000/1001")).unwrap();
        assert!((fps - 59.94).abs() < 1e-2);
    }

    #[test]
    fn parse_frame_rate_str_returns_none_for_zero_denominator() {
        assert_eq!(parse_frame_rate_str(Some("60/0")), None);
    }

    #[test]
    fn parse_frame_rate_str_returns_none_for_zero_numerator() {
        // 0 fps は invalid (>0 でない)
        assert_eq!(parse_frame_rate_str(Some("0/1")), None);
    }

    #[test]
    fn parse_frame_rate_str_returns_none_for_malformed() {
        assert_eq!(parse_frame_rate_str(Some("garbage")), None);
        assert_eq!(parse_frame_rate_str(Some("60")), None); // no slash
        assert_eq!(parse_frame_rate_str(Some("a/b")), None);
        assert_eq!(parse_frame_rate_str(None), None);
    }

    /// #465 review (B): `probe_video_with` を inject 可能な ffprobe path で
    /// 起動し、JSON 出力のパース → VideoProbeInfo マッピングを検証する。
    /// 実 ffprobe の代わりに stdout に固定 JSON を出すスクリプト
    /// (Windows なので cmd.exe + echo or python -c) を用意するのは複雑な
    /// ので、ここでは ffprobe が無いケース (spawn 失敗 → エラー) のみを
    /// 確認する。frame rate / JSON parse のロジックは parse_frame_rate_str
    /// + serde_json の組み合わせとしてカバー済み。
    #[tokio::test]
    async fn probe_video_with_returns_error_when_ffprobe_missing() {
        let tmp = TempDir::new().unwrap();
        let video = tmp.path().join("dummy.mp4");
        std::fs::write(&video, b"not a real video").unwrap();
        let result = probe_video_with(&video, "this-binary-does-not-exist").await;
        assert!(result.is_err());
        let err = result.unwrap_err();
        assert!(
            err.message.contains("ffprobe spawn failed") || err.message.contains("ffprobe failed"),
            "unexpected error: {}",
            err
        );
    }

    /// ExportProgress::fallback_from が serde で正しく往復する。
    #[test]
    fn export_progress_fallback_from_serde_roundtrip() {
        let progress = ExportProgress {
            match_index: 1,
            percent: 0.0,
            stage: "fallback".to_string(),
            message: Some("NVENC failed".to_string()),
            fallback_from: Some("h264_nvenc -> libx264".to_string()),
        };
        let json = serde_json::to_string(&progress).expect("serialize");
        assert!(json.contains("\"fallback_from\":\"h264_nvenc -> libx264\""));
        assert!(json.contains("\"stage\":\"fallback\""));
    }

    /// fallback_from が None のときは JSON にフィールドが出ない (skip_serializing_if)。
    #[test]
    fn export_progress_omits_fallback_from_when_none() {
        let progress = ExportProgress {
            match_index: 2,
            percent: 50.0,
            stage: "encoding".to_string(),
            message: None,
            fallback_from: None,
        };
        let json = serde_json::to_string(&progress).expect("serialize");
        assert!(!json.contains("fallback_from"));
        assert!(!json.contains("message"));
    }

    /// #466 review #4: 出力先親ディレクトリが存在しなければエラー。
    /// 本 validator の契約: 存在しない親を持つパスを渡すと
    /// 「does not exist」エラーを返す（実行時は CLI が mkdir する）。
    #[test]
    fn validate_output_parent_exists_rejects_missing_parent() {
        let tmp = TempDir::new().unwrap();
        let nested = tmp.path().join("nope").join("clip.mp4");
        let err = validate_output_parent_exists(&nested).unwrap_err();
        assert!(err.message.contains("does not exist"), "got: {}", err);
    }

    /// #466 review #4: 親ディレクトリが存在すれば Ok。
    #[test]
    fn validate_output_parent_exists_accepts_existing_parent() {
        let tmp = TempDir::new().unwrap();
        let target = tmp.path().join("clip.mp4");
        validate_output_parent_exists(&target).unwrap();
    }

    /// #466 review #4: 親なしパス (filename だけ) は Ok (現在のディレクトリ)。
    #[test]
    fn validate_output_parent_exists_accepts_bare_filename() {
        validate_output_parent_exists(Path::new("clip.mp4")).unwrap();
    }

    /// #545 review #6: 存在しないパスを渡したら明示エラー (explorer 起動前に
    /// validate)。spawn を含まない validator の単体テスト。
    #[test]
    fn validate_open_folder_request_rejects_missing_path() {
        let tmp = TempDir::new().unwrap();
        let bogus = tmp.path().join("does-not-exist");
        let err = validate_open_folder_request(&bogus.to_string_lossy()).unwrap_err();
        assert!(err.message.contains("見つかりません"), "got: {}", err);
        assert!(
            err.hint.as_deref().unwrap_or("").contains("移動・削除"),
            "got: {:?}",
            err.hint
        );
    }

    /// #545 review #6: 存在するディレクトリは accept (Windows のみ Ok、
    /// 非 Windows は unsupported エラー)。spawn 副作用なしで分岐確認。
    #[test]
    #[cfg(target_os = "windows")]
    fn validate_open_folder_request_accepts_existing_dir_on_windows() {
        let tmp = TempDir::new().unwrap();
        validate_open_folder_request(&tmp.path().to_string_lossy()).unwrap();
    }

    /// Linux では xdg-open で開けるため、実在 path を accept する。
    #[test]
    #[cfg(target_os = "linux")]
    fn validate_open_folder_request_accepts_existing_dir_on_linux() {
        let tmp = TempDir::new().unwrap();
        validate_open_folder_request(&tmp.path().to_string_lossy()).unwrap();
    }

    /// Windows / Linux 以外では従来どおり unsupported エラーを返す。
    #[test]
    #[cfg(not(any(target_os = "windows", target_os = "linux")))]
    fn validate_open_folder_request_returns_unsupported_on_non_windows_non_linux() {
        let tmp = TempDir::new().unwrap();
        let err = validate_open_folder_request(&tmp.path().to_string_lossy()).unwrap_err();
        assert!(err.message.contains("Windows"), "got: {}", err);
    }

    /// ae-eval3 M4: `explorer.exe` に `/` 区切りのパスを渡すと別の場所
    /// (ドキュメント) が開く。Windows 区切りへ正規化する。
    #[test]
    fn explorer_path_converts_forward_slashes() {
        assert_eq!(explorer_path("E:/tmp/out/clips"), "E:\\tmp\\out\\clips");
        assert_eq!(explorer_path("E:\\tmp\\out"), "E:\\tmp\\out");
    }

    #[test]
    fn explorer_path_too_long_uses_utf16_units() {
        assert!(!explorer_path_too_long(&"a".repeat(259)));
        assert!(explorer_path_too_long(&"a".repeat(260)));
        assert!(explorer_path_too_long(&"\u{1f600}".repeat(130)));
    }

    #[test]
    fn explorer_arg_always_quotes_comma_paths() {
        assert_eq!(explorer_arg("E:/tmp/a,b/clips"), "\"E:\\tmp\\a,b\\clips\"");
    }

    /// ae-eval6 gui-flows-04: 長すぎるパスの拒否は日本語で hint を返す。
    #[test]
    fn validate_open_folder_request_long_path_is_japanese_with_hint() {
        let long = format!("C:\\{}", "a".repeat(300));
        let err = validate_open_folder_request(&long).unwrap_err();
        assert_eq!(err.code, "io.path_too_long");
        assert!(
            err.message.contains("パスが長すぎて"),
            "got: {}",
            err.message
        );
        assert!(err
            .hint
            .as_deref()
            .unwrap_or("")
            .contains("エクスプローラー"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn resolve_linux_open_target_canonicalizes_symlink() {
        use std::os::unix::fs::symlink;
        let tmp = TempDir::new().unwrap();
        let target = tmp.path().join("real-dir");
        fs::create_dir_all(&target).unwrap();
        let link = tmp.path().join("-colon:dir");
        symlink(&target, &link).unwrap();

        let resolved = resolve_linux_open_target(&link.to_string_lossy()).unwrap();
        assert!(resolved.is_absolute());
        assert_eq!(resolved, fs::canonicalize(&target).unwrap());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn resolve_linux_open_target_rejects_missing_path() {
        let tmp = TempDir::new().unwrap();
        let missing = tmp.path().join("does-not-exist");
        let err = resolve_linux_open_target(&missing.to_string_lossy()).unwrap_err();
        assert_eq!(err.code, "io.read_failed");
    }

    /// #545 mystifying-ptolemy-d112b5 review (2026-04-25): track_child →
    /// untrack_child の往復で正しく Some が返ること。`start_export` の
    /// happy-path cleanup の core ロジック。
    ///
    /// Windows 用 dummy プロセスとして `cmd /c rem` を spawn (即終了 no-op)、
    /// 非 Windows は `true` を spawn する。spawn 直後に track → untrack して
    /// Some を確認、最後に kill して残留を防ぐ。
    #[tokio::test]
    async fn track_child_then_untrack_returns_some() {
        let _tracker_test_lock = PROCESS_TRACKER_TEST_MUTEX.lock().await;
        // PROCESS_TRACKER は process-global の OnceCell なので、別 test の
        // 残留を念のため drain。失敗しても無害。
        let _ = kill_tracked_processes().await;

        let mut spawn = if cfg!(target_os = "windows") {
            tokio::process::Command::new("cmd")
        } else {
            tokio::process::Command::new("true")
        };
        if cfg!(target_os = "windows") {
            spawn.args(["/c", "rem"]);
        }
        let child = spawn.spawn().expect("spawn dummy child failed");

        let id = track_child(TrackedChild::no_job(child)).await;
        let recovered = untrack_child(id).await;
        assert!(
            recovered.is_some(),
            "untrack_child should return Some right after track"
        );
        // recovered Child は drop で OS 側に handle が返るが、念のため明示
        // wait しておく (zombie 防止)。
        if let Some(mut c) = recovered {
            let _ = c.wait().await;
        }
    }

    /// #545 mystifying-ptolemy-d112b5 review (2026-04-25): track_child のあと
    /// `kill_tracked_processes` が drain した場合、untrack_child は None を
    /// 返す。`start_export` の cancel 検出 (`untrack` 結果が None なら
    /// 既に kill された = 中断) のセマンティクス確認。
    #[tokio::test]
    async fn untrack_child_after_kill_tracked_returns_none() {
        let _tracker_test_lock = PROCESS_TRACKER_TEST_MUTEX.lock().await;
        // 別 test の残留があれば drain。
        let _ = kill_tracked_processes().await;

        let mut spawn = if cfg!(target_os = "windows") {
            tokio::process::Command::new("cmd")
        } else {
            tokio::process::Command::new("true")
        };
        if cfg!(target_os = "windows") {
            spawn.args(["/c", "rem"]);
        }
        let child = spawn.spawn().expect("spawn dummy child failed");

        let id = track_child(TrackedChild::no_job(child)).await;
        // kill_tracked_processes が tracker を drain して全 child を kill する
        let _killed = kill_tracked_processes().await.unwrap();
        let recovered = untrack_child(id).await;
        assert!(
            recovered.is_none(),
            "untrack_child should return None after kill_tracked_processes drained the tracker"
        );
    }

    #[cfg(unix)]
    #[test]
    fn process_group_id_from_pid_rejects_unsafe_pids() {
        assert_eq!(process_group_id_from_pid(0), None);
        assert_eq!(process_group_id_from_pid(1), None);
        assert_eq!(process_group_id_from_pid(2), Some(2));
        assert_eq!(process_group_id_from_pid(u32::MAX), None);
    }

    /// Calling `kill_process_group` with an unsafe PGID must be a no-op; if the
    /// guard regresses this test process terminates and the test fails.
    #[cfg(unix)]
    #[test]
    fn kill_process_group_ignores_unsafe_pgid() {
        kill_process_group(0);
        kill_process_group(1);
        kill_process_group(-1);
        kill_process_group(i32::MIN);
    }

    #[cfg(target_os = "linux")]
    struct KillProcessGroupOnDrop(i32);

    #[cfg(target_os = "linux")]
    impl Drop for KillProcessGroupOnDrop {
        fn drop(&mut self) {
            if self.0 > 1 {
                let _ = unsafe { libc::kill(-self.0, libc::SIGKILL) };
            }
        }
    }

    #[cfg(target_os = "linux")]
    fn unix_process_is_alive(pid: i32) -> bool {
        if unsafe { libc::kill(pid, 0) } != 0 {
            return false;
        }
        match fs::read_to_string(format!("/proc/{pid}/stat")) {
            Ok(stat) => {
                let state = stat
                    .rsplit_once(')')
                    .and_then(|(_, rest)| rest.trim_start().chars().next());
                state != Some('Z')
            }
            Err(_) => false,
        }
    }

    /// Cancelling must reap not only the direct child but also its descendants
    /// (Python CLI -> ffmpeg), matching the Windows Job Object behavior.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn kill_tracked_processes_reaps_unix_descendants() {
        let _tracker_test_lock = PROCESS_TRACKER_TEST_MUTEX.lock().await;
        let _ = kill_tracked_processes().await;
        let tmp = TempDir::new().unwrap();
        let pid_file = tmp.path().join("grandchild.pid");
        let script = format!("sleep 60 & echo $! > '{}'; wait", pid_file.display());
        let mut cmd = tokio::process::Command::new("sh");
        cmd.arg("-c")
            .arg(script)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        process_util::apply_process_group(&mut cmd);
        let child = cmd.spawn().expect("spawn sh");
        let pgid = child.id().expect("child id") as i32;
        let _process_group_guard = KillProcessGroupOnDrop(pgid);
        let mut grandchild_pid = None;
        for _ in 0..100 {
            if let Ok(raw) = fs::read_to_string(&pid_file) {
                if let Ok(pid) = raw.trim().parse::<i32>() {
                    grandchild_pid = Some(pid);
                    break;
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        let grandchild = grandchild_pid.expect("grandchild pid file");
        assert!(
            unix_process_is_alive(grandchild),
            "grandchild should start alive"
        );
        let tracked = TrackedChild {
            child,
            #[cfg(windows)]
            job: None,
            #[cfg(unix)]
            process_group: Some(pgid),
        };
        let _id = track_child(tracked).await;
        assert_eq!(kill_tracked_processes().await.unwrap(), 1);
        let mut dead = false;
        for _ in 0..100 {
            if !unix_process_is_alive(grandchild) {
                dead = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        if !dead {
            let _ = unsafe { libc::kill(-pgid, libc::SIGKILL) };
        }
        assert!(
            dead,
            "grandchild {} should be reaped with the process group",
            grandchild
        );
    }

    /// A failure between `spawn` and `track_child` (e.g. stdin write EPIPE in
    /// `start_export`) must still reap the Unix process group via
    /// `abandon_spawned_child`; otherwise the orphaned CLI/ffmpeg keeps running.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn abandon_spawned_child_kills_unix_process_group() {
        let tmp = TempDir::new().unwrap();
        let pid_file = tmp.path().join("grandchild.pid");
        let script = format!("sleep 60 & echo $! > '{}'; wait", pid_file.display());
        let mut cmd = tokio::process::Command::new("sh");
        cmd.arg("-c")
            .arg(script)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        process_util::apply_process_group(&mut cmd);
        let child = cmd.spawn().expect("spawn sh");
        let pgid = child.id().expect("child id") as i32;
        let _process_group_guard = KillProcessGroupOnDrop(pgid);
        let mut grandchild_pid = None;
        for _ in 0..100 {
            if let Ok(raw) = fs::read_to_string(&pid_file) {
                if let Ok(pid) = raw.trim().parse::<i32>() {
                    grandchild_pid = Some(pid);
                    break;
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        let grandchild = grandchild_pid.expect("grandchild pid file");
        assert!(unix_process_is_alive(grandchild));

        abandon_spawned_child(child).await;

        let mut dead = false;
        for _ in 0..100 {
            if !unix_process_is_alive(grandchild) {
                dead = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert!(
            dead,
            "grandchild {} should be reaped when abandoning a spawned child",
            grandchild
        );
    }

    /// #466 -- `out_time_ms=` (actually microseconds per the ffmpeg
    /// `-progress` contract) parses to the numeric value. Leading/trailing
    /// whitespace and a trailing `\r` (Windows line endings) are handled.
    #[test]
    fn parse_progress_line_accepts_out_time_ms() {
        assert_eq!(
            parse_progress_line("out_time_ms=1500000"),
            Some(ProgressSignal::OutTimeMs(1_500_000))
        );
        assert_eq!(
            parse_progress_line("  out_time_ms=42  "),
            Some(ProgressSignal::OutTimeMs(42))
        );
        // Newer ffmpeg builds use out_time_us
        assert_eq!(
            parse_progress_line("out_time_us=2000000"),
            Some(ProgressSignal::OutTimeMs(2_000_000))
        );
    }

    /// #466 -- `progress=end` is the terminal signal; everything else
    /// (bitrate, speed, fps, ...) must return None so we don't emit noise.
    #[test]
    fn parse_progress_line_detects_end_and_ignores_others() {
        assert_eq!(
            parse_progress_line("progress=end"),
            Some(ProgressSignal::End)
        );
        assert_eq!(parse_progress_line("progress=continue"), None);
        assert_eq!(parse_progress_line("bitrate=512.0kbits/s"), None);
        assert_eq!(parse_progress_line("speed=1.5x"), None);
        assert_eq!(parse_progress_line(""), None);
        assert_eq!(parse_progress_line("random unrelated line"), None);
    }

    /// #466 -- `tail_string` must bound the returned length at `max_bytes`.
    /// Exercising with a string larger than the bound ensures we always
    /// drop the oldest bytes, never the newest (the tail is what matters
    /// for error diagnostics).
    #[test]
    fn tail_string_respects_max_bytes() {
        let big: Vec<u8> = (0..5000).map(|i| b'a' + (i % 26) as u8).collect();
        let tail = tail_string(&big, 100);
        assert!(tail.len() <= 100, "tail too long: {}", tail.len());
        assert!(tail.ends_with(big[big.len() - 1] as char), "tail lost end");
    }

    /// #466 -- `tail_string` returns the whole buffer when it already fits
    /// under the limit, with leading/trailing whitespace trimmed.
    #[test]
    fn tail_string_returns_whole_buffer_when_small() {
        let buf = b"  short message\n";
        assert_eq!(tail_string(buf, 2048), "short message");
    }

    // #837 (P2-15) -- bounded tail accumulator。max_tail*2 を超えたら末尾
    // max_tail バイト程度まで切り詰める (start_export の stderr drain が
    // 大量出力でも有界に保つことを pin。発火する側 = drain の cap を観測)。
    #[test]
    fn append_bounded_tail_caps_to_about_max() {
        let mut tail: Vec<u8> = Vec::new();
        for _ in 0..10 {
            append_bounded_tail(&mut tail, &vec![b'x'; 1000], 2048);
        }
        assert!(
            tail.len() <= 4096,
            "tail must stay bounded, got {}",
            tail.len()
        );
        assert!(
            tail.len() >= 2048,
            "tail should retain trailing bytes, got {}",
            tail.len()
        );
    }

    #[test]
    fn append_bounded_tail_keeps_small_buffer_intact() {
        let mut tail: Vec<u8> = Vec::new();
        append_bounded_tail(&mut tail, b"short", 2048);
        assert_eq!(tail, b"short");
    }

    // #837 codex review -- the stderr drain must bound memory for newline-free
    // and CR-only (ffmpeg progress) streams, not just newline-delimited output.
    #[tokio::test]
    async fn drain_to_bounded_tail_bounds_newline_free_stream() {
        let huge = vec![b'x'; 100_000]; // no '\n' anywhere
        let tail = drain_to_bounded_tail(&huge[..], 2048).await;
        assert!(
            tail.len() <= 4096,
            "tail must stay bounded, got {}",
            tail.len()
        );
        assert!(
            tail.len() >= 2048,
            "tail should retain trailing bytes, got {}",
            tail.len()
        );
        assert!(tail.iter().all(|&b| b == b'x'));
    }

    #[tokio::test]
    async fn drain_to_bounded_tail_bounds_cr_only_progress() {
        // ffmpeg-style '\r'-delimited progress, no '\n'
        let mut data: Vec<u8> = Vec::new();
        for i in 0..5000 {
            data.extend_from_slice(format!("frame={i}\r").as_bytes());
        }
        let tail = drain_to_bounded_tail(&data[..], 2048).await;
        assert!(
            tail.len() <= 4096,
            "tail must stay bounded, got {}",
            tail.len()
        );
        assert!(
            tail.ends_with(b"frame=4999\r"),
            "most recent progress retained"
        );
    }

    // #838 anti-regression guard -- start_detect must delegate its stderr drain
    // to the bounded helper `drain_to_bounded_tail` (same as start_export, #837),
    // not re-introduce an inline `read_until`-based accumulator that only bounds
    // after a whole line and so grows without limit on newline-free / CR-only
    // streams. The drain runs inside a `#[tauri::command]` that spawns a real
    // subprocess and is not unit-testable in isolation; the boundedness behavior
    // itself is covered by `drain_to_bounded_tail_bounds_*` above. This guard pins
    // the wiring and fires (RED) if the delegation is removed.
    //
    // codex #838 adversarial review (rounds 1-2): scope the assertion to the
    // `let stderr_handle =` initializer LINE (code only -- any trailing `//`
    // comment is stripped), not the whole start_detect body. A whole-body scan
    // false-greens when the helper name appears in a comment/string while the
    // stderr task regresses to an inline read_until drain (including via an
    // aliased pipe such as `let p = stderr; BufReader::new(p)`, which dodges a
    // `BufReader::new(stderr)` substring check). The initializer line must BE the
    // bounded delegation expression. (Idios-approved approach A; a syn AST check
    // was the considered-heavier alternative.)
    #[test]
    fn spawn_error_paths_abandon_untracked_children() {
        let src = include_str!("lib.rs");
        for func in ["async fn start_detect(", "async fn start_export("] {
            let start = src
                .find(func)
                .unwrap_or_else(|| panic!("`{func}` must exist"));
            let rest = &src[start + func.len()..];
            let end = rest.find("\nasync fn ").unwrap_or(rest.len());
            let body = &rest[..end];
            assert!(
                body.contains("abandon_spawned_child"),
                "`{func}` must clean up a spawned-but-untracked child on pre-track errors"
            );
        }

        // Serialization must happen before spawn so a serialization error can
        // never leave a child running untracked.
        let start = src
            .find("async fn start_export(")
            .expect("start_export must exist");
        let rest = &src[start + "async fn start_export(".len()..];
        let end = rest.find("\nasync fn ").unwrap_or(rest.len());
        let body = &rest[..end];
        let serialize = body
            .find("serde_json::to_vec(&req.metadata_json)")
            .expect("start_export must serialize metadata");
        let spawn = body.find("cmd.spawn()").expect("start_export must spawn");
        assert!(
            serialize < spawn,
            "start_export must serialize metadata before spawning the child"
        );
    }

    #[test]
    fn start_detect_delegates_stderr_drain_to_bounded_helper() {
        let src = include_str!("lib.rs");
        let start = src
            .find("async fn start_detect(")
            .expect("start_detect must exist");
        let rest = &src[start + "async fn start_detect(".len()..];
        let end = rest
            .find("\nasync fn ")
            .expect("a function must follow start_detect");
        let body = &rest[..end];

        // The `let stderr_handle = ...;` initializer, code portion only: drop any
        // trailing `// comment` so a crafted comment on this line cannot satisfy
        // the check. start_detect's stdout reader is a separate `let mut reader`
        // binding, so scoping to `let stderr_handle` isolates the stderr drain.
        let init_start = body
            .find("let stderr_handle")
            .expect("start_detect must bind stderr_handle");
        let init_line_end = body[init_start..]
            .find('\n')
            .map(|i| init_start + i)
            .unwrap_or(body.len());
        let init_code = body[init_start..init_line_end]
            .split("//")
            .next()
            .unwrap_or("");

        // Positive: the initializer IS the bounded-helper delegation expression
        // (the full `(stderr, 2048).await` call cannot be produced by prose, and
        // a regressed inline drain pushes the spawn body onto later lines so this
        // single-line check no longer matches).
        assert!(
            init_code.contains("drain_to_bounded_tail(stderr, 2048).await"),
            "start_detect's stderr_handle must be the bounded delegation \
             tokio::spawn(async move {{ drain_to_bounded_tail(stderr, 2048).await }}) \
             (#838); a regressed inline read_until drain grows unbounded on \
             newline-free / CR-only streams. Got: {init_code:?}"
        );
        // Negative: the bounded delegation needs no read_until; its presence on
        // the stderr_handle initializer line means an inline accumulator returned.
        assert!(
            !init_code.contains("read_until"),
            "start_detect's stderr_handle initializer must not use read_until \
             (#838 inline drain regression); delegate to drain_to_bounded_tail. \
             Got: {init_code:?}"
        );
    }

    // -- #813 run-id stamping (越境イベント遮断) ---------------------------

    #[test]
    fn stamp_run_id_sets_field() {
        let p = DetectProgress {
            phase: "scan".to_string(),
            ..Default::default()
        };
        let stamped = stamp_run_id(p, "run-abc");
        assert_eq!(stamped.run_id.as_deref(), Some("run-abc"));
    }

    #[test]
    fn stamp_run_id_serializes_into_payload() {
        let stamped = stamp_run_id(
            DetectProgress {
                phase: "done".to_string(),
                ..Default::default()
            },
            "run-xyz",
        );
        let json = serde_json::to_string(&stamped).expect("serialize");
        assert!(
            json.contains("\"run_id\":\"run-xyz\""),
            "run_id missing from emitted payload: {json}"
        );
    }

    #[test]
    fn detect_progress_omits_run_id_when_unset() {
        // skip_serializing_if pin: 未 stamp の event は run_id を wire に
        // 載せない (forward-compat、CLI が将来 run_id を持たない前提)。
        let p = DetectProgress {
            phase: "scan".to_string(),
            ..Default::default()
        };
        let json = serde_json::to_string(&p).expect("serialize");
        assert!(!json.contains("run_id"), "run_id leaked when unset: {json}");
    }

    // -- #569 detect progress streaming -----------------------------------

    #[test]
    fn parse_detect_progress_line_handles_basic_event() {
        let line = r#"{"phase":"scan","completed":12,"total":100,"elapsed_s":1.25}"#;
        let parsed = parse_detect_progress_line(line).expect("should parse");
        assert_eq!(parsed.phase, "scan");
        assert_eq!(parsed.completed, Some(12));
        assert_eq!(parsed.total, Some(100));
        assert_eq!(parsed.elapsed_s, Some(1.25));
    }

    #[test]
    fn parse_detect_progress_line_handles_done_with_metadata_path() {
        let line = r#"{"phase":"done","metadata_path":"C:/out/metadata.json","matches":3,"elapsed_s":42.5}"#;
        let parsed = parse_detect_progress_line(line).expect("should parse");
        assert_eq!(parsed.phase, "done");
        assert_eq!(
            parsed.metadata_path.as_deref(),
            Some("C:/out/metadata.json")
        );
        assert_eq!(parsed.matches, Some(3));
    }

    #[test]
    fn parse_detect_progress_line_returns_none_for_blank_line() {
        assert!(parse_detect_progress_line("").is_none());
        assert!(parse_detect_progress_line("   \n").is_none());
    }

    #[test]
    fn parse_detect_progress_line_returns_none_for_non_json() {
        assert!(parse_detect_progress_line("Probing: video.mkv").is_none());
        assert!(parse_detect_progress_line("not even close").is_none());
    }

    #[test]
    fn parse_detect_progress_line_ignores_unknown_extra_fields() {
        // Unknown extras must not abort parsing -- the CLI is allowed to
        // grow new optional fields without breaking the GUI.
        let line = r#"{"phase":"scan","completed":1,"total":2,"future_field":"hello"}"#;
        let parsed = parse_detect_progress_line(line).expect("should parse");
        assert_eq!(parsed.phase, "scan");
    }

    #[test]
    fn parse_detect_progress_line_handles_probing_metadata() {
        let line = r#"{"phase":"probing","duration_s":600.0,"width":1920,"height":1080,"fps":60.0,"codec":"h264","elapsed_s":0.4}"#;
        let parsed = parse_detect_progress_line(line).expect("should parse");
        assert_eq!(parsed.phase, "probing");
        assert_eq!(parsed.duration_s, Some(600.0));
        assert_eq!(parsed.width, Some(1920));
        assert_eq!(parsed.fps, Some(60.0));
        assert_eq!(parsed.codec.as_deref(), Some("h264"));
    }

    // -- #648 truncate_and_escape (parse_detect_progress_line warn 出力前処理)

    #[test]
    fn truncate_and_escape_empty_returns_empty() {
        assert_eq!(truncate_and_escape("", 64), "");
    }

    #[test]
    fn truncate_and_escape_zero_max_returns_empty() {
        assert_eq!(truncate_and_escape("hello", 0), "");
    }

    #[test]
    fn truncate_and_escape_short_ascii_returned_verbatim() {
        assert_eq!(truncate_and_escape("hello", 64), "hello");
    }

    #[test]
    fn truncate_and_escape_truncates_long_input_at_char_boundary() {
        let long = "a".repeat(128);
        assert_eq!(truncate_and_escape(&long, 64).chars().count(), 64);
    }

    #[test]
    fn truncate_and_escape_preserves_tab_newline_cr() {
        assert_eq!(truncate_and_escape("a\tb\nc\rd", 64), "a\tb\nc\rd");
    }

    #[test]
    fn truncate_and_escape_escapes_other_control_chars() {
        assert_eq!(truncate_and_escape("a\x01b", 64), "a\\x01b");
        assert_eq!(truncate_and_escape("a\x1Fb", 64), "a\\x1Fb");
    }

    #[test]
    fn truncate_and_escape_handles_multibyte_char_boundary() {
        // "まったく" は 4 chars (各 3 bytes UTF-8 = 12 bytes)。
        // max_chars=3 で 3 chars 取得・byte boundary で panic しないことを確認。
        assert_eq!(truncate_and_escape("まったく", 3).chars().count(), 3);
    }

    // -- #648 parse_detect_progress_line_with_warn (DI variant)

    #[test]
    fn parse_with_warn_empty_line_no_warn() {
        let mut warns: Vec<String> = Vec::new();
        let result = parse_detect_progress_line_with_warn("", |m| warns.push(m.to_string()));
        assert!(result.is_none());
        assert!(warns.is_empty());
    }

    #[test]
    fn parse_with_warn_whitespace_only_no_warn() {
        let mut warns: Vec<String> = Vec::new();
        let result = parse_detect_progress_line_with_warn("   \n", |m| warns.push(m.to_string()));
        assert!(result.is_none());
        assert!(warns.is_empty());
    }

    #[test]
    fn parse_with_warn_valid_json_no_warn() {
        let mut warns: Vec<String> = Vec::new();
        let line = r#"{"phase":"scan","completed":12,"total":100,"elapsed_s":1.25}"#;
        let result = parse_detect_progress_line_with_warn(line, |m| warns.push(m.to_string()));
        assert!(result.is_some());
        assert!(warns.is_empty());
    }

    #[test]
    fn parse_with_warn_malformed_json_emits_warn() {
        let mut warns: Vec<String> = Vec::new();
        let result =
            parse_detect_progress_line_with_warn("not json", |m| warns.push(m.to_string()));
        assert!(result.is_none());
        assert_eq!(warns.len(), 1);
        assert!(warns[0].contains("malformed JSON"));
        assert!(warns[0].contains("\"not json\""));
        assert!(warns[0].contains("len=8"));
    }

    #[test]
    fn parse_with_warn_long_malformed_json_truncated_and_escaped() {
        let mut warns: Vec<String> = Vec::new();
        // 67 chars (63 x + 制御文字 \x01 + 3 y) を作り、64 char truncate と
        // \x01 → \\x01 escape の両方が warn message に現れることを確認する
        let line = format!("{}{}", "x".repeat(63), "\x01yyy");
        let result = parse_detect_progress_line_with_warn(&line, |m| warns.push(m.to_string()));
        assert!(result.is_none());
        assert_eq!(warns.len(), 1);
        // 64 char truncate (\x01 escape の 4 char を含む、x 63 + control の 1 char = 64 char、escape は format 後に 4 char に膨れる)
        // よって warn message 内には `\\x01` が現れる
        assert!(
            warns[0].contains("\\x01"),
            "expected escaped control char in warn message: {}",
            warns[0]
        );
        // 元 len は 67 (63 + 4)
        assert!(
            warns[0].contains(&format!("len={}", line.len())),
            "expected original length in warn message: {}",
            warns[0]
        );
    }

    #[test]
    fn detect_command_args_includes_required_flags() {
        let args = detect_command_args(
            "C:/videos/in.mkv",
            "C:/out/run-01",
            &DetectParams::default(),
        );
        assert_eq!(args[0], "detect");
        assert_eq!(args[1], "C:/videos/in.mkv");
        assert_eq!(args[2], "-o");
        assert_eq!(args[3], "C:/out/run-01");
        assert!(args.iter().any(|a| a == "--progress-format"));
        assert!(args.iter().any(|a| a == "json"));
    }

    #[test]
    fn detect_command_args_omits_optional_flags_when_unset() {
        let args = detect_command_args("in.mkv", "out", &DetectParams::default());
        let joined = args.join(" ");
        assert!(!joined.contains("--blackout-threshold"));
        assert!(!joined.contains("--no-audio"));
        assert!(!joined.contains("--no-cache"));
        assert!(!joined.contains("--gpu"));
        assert!(!joined.contains("--no-gpu"));
        assert!(!joined.contains("--workers"));
        assert!(!joined.contains("--indicators"));
        assert!(!joined.contains("--min-blackout-duration"));
        assert!(!joined.contains("--min-match-duration"));
    }

    /// #1141 -- KO / ASSIST 統合。`Some(true)` -> `--indicators`、
    /// `Some(false)` -> `--no-indicators`、`None` -> どちらも載せない。
    #[test]
    fn detect_command_args_translates_indicators_tristate() {
        let args_on = detect_command_args(
            "in.mkv",
            "out",
            &DetectParams {
                indicators: Some(true),
                ..Default::default()
            },
        );
        assert!(args_on.iter().any(|a| a == "--indicators"));

        // #1141: CLI の既定は ON なので、OFF は明示的に `--no-indicators` を送る。
        let args_off = detect_command_args(
            "in.mkv",
            "out",
            &DetectParams {
                indicators: Some(false),
                ..Default::default()
            },
        );
        assert!(args_off.iter().any(|a| a == "--no-indicators"));
        assert!(!args_off.iter().any(|a| a == "--indicators"));

        // `None` は CLI 既定 (= ON) に任せるので、どちらの flag も載せない。
        let args_auto = detect_command_args("in.mkv", "out", &DetectParams::default());
        assert!(!args_auto.iter().any(|a| a == "--no-indicators"));
        assert!(!args_auto.iter().any(|a| a == "--indicators"));
    }

    #[test]
    fn detect_command_args_emits_blackout_threshold_when_provided() {
        let args = detect_command_args(
            "in.mkv",
            "out",
            &DetectParams {
                blackout_threshold: Some(20.0),
                ..Default::default()
            },
        );
        let idx = args
            .iter()
            .position(|a| a == "--blackout-threshold")
            .expect("flag missing");
        assert_eq!(args[idx + 1], "20");
    }

    // -- #1255 / #1256 duration controls ------------------------------

    #[test]
    fn detect_command_args_emits_duration_controls_when_provided() {
        let args = detect_command_args(
            "in.mkv",
            "out",
            &DetectParams {
                min_blackout_duration: Some(0.5),
                min_match_duration: Some(60.0),
                ..Default::default()
            },
        );
        let min_blackout = args
            .iter()
            .position(|a| a == "--min-blackout-duration")
            .expect("min-blackout-duration flag missing");
        assert_eq!(args[min_blackout + 1], "0.5");
        let min_match = args
            .iter()
            .position(|a| a == "--min-match-duration")
            .expect("min-match-duration flag missing");
        assert_eq!(args[min_match + 1], "60");
    }

    #[test]
    fn detect_params_deserializes_camel_case_duration_controls() {
        let params: DetectParams = serde_json::from_value(json!({
            "minBlackoutDuration": 0.5,
            "minMatchDuration": 60.0,
        }))
        .expect("frontend payload should deserialize");
        assert_eq!(params.min_blackout_duration, Some(0.5));
        assert_eq!(params.min_match_duration, Some(60.0));
    }

    #[test]
    fn detect_command_args_translates_gpu_tristate() {
        // Some(true) -> --gpu
        let args_on = detect_command_args(
            "in.mkv",
            "out",
            &DetectParams {
                gpu: Some(true),
                ..Default::default()
            },
        );
        assert!(args_on.iter().any(|a| a == "--gpu"));
        assert!(!args_on.iter().any(|a| a == "--no-gpu"));

        // Some(false) -> --no-gpu
        let args_off = detect_command_args(
            "in.mkv",
            "out",
            &DetectParams {
                gpu: Some(false),
                ..Default::default()
            },
        );
        assert!(args_off.iter().any(|a| a == "--no-gpu"));
        assert!(!args_off.iter().any(|a| a == "--gpu"));

        // None -> neither flag (CLI auto-selects)
        let args_auto = detect_command_args("in.mkv", "out", &DetectParams::default());
        assert!(!args_auto.iter().any(|a| a == "--gpu" || a == "--no-gpu"));
    }

    #[test]
    fn detect_command_args_emits_no_audio_only_when_true() {
        let args_on = detect_command_args(
            "in.mkv",
            "out",
            &DetectParams {
                no_audio: Some(true),
                ..Default::default()
            },
        );
        assert!(args_on.iter().any(|a| a == "--no-audio"));

        let args_off = detect_command_args(
            "in.mkv",
            "out",
            &DetectParams {
                no_audio: Some(false),
                ..Default::default()
            },
        );
        assert!(!args_off.iter().any(|a| a == "--no-audio"));
    }

    #[test]
    fn detect_command_args_includes_workers_when_provided() {
        let args = detect_command_args(
            "in.mkv",
            "out",
            &DetectParams {
                workers: Some(8),
                ..Default::default()
            },
        );
        let idx = args
            .iter()
            .position(|a| a == "--workers")
            .expect("flag missing");
        assert_eq!(args[idx + 1], "8");
    }

    #[test]
    fn detect_command_args_includes_gpu_vendor_when_provided() {
        let args = detect_command_args(
            "in.mkv",
            "out",
            &DetectParams {
                gpu_vendor: Some("nvidia".to_string()),
                ..Default::default()
            },
        );
        let idx = args
            .iter()
            .position(|a| a == "--gpu-vendor")
            .expect("flag missing");
        assert_eq!(args[idx + 1], "nvidia");
    }

    #[test]
    fn detect_command_args_skips_empty_gpu_vendor() {
        let args = detect_command_args(
            "in.mkv",
            "out",
            &DetectParams {
                gpu_vendor: Some(String::new()),
                ..Default::default()
            },
        );
        assert!(!args.iter().any(|a| a == "--gpu-vendor"));
    }

    // -- #1136 detection path (--masked / --vtuber) -----------------------

    /// #1136 -- 「標準」経路 (`masked` / `vtuber` とも未指定) の argv が
    /// #1136 以前と完全一致すること。差分が 1 要素でも出たら (完了条件
    /// 「1 バイトも変わらない」) この assert が落ちる。
    #[test]
    fn detect_command_args_omits_both_for_standard() {
        let args = detect_command_args("in.mkv", "out", &DetectParams::default());
        assert_eq!(
            args,
            vec!["detect", "in.mkv", "-o", "out", "--progress-format", "json",]
        );
    }

    #[test]
    fn detect_command_args_emits_masked_only_when_true() {
        let args_on = detect_command_args(
            "in.mkv",
            "out",
            &DetectParams {
                masked: Some(true),
                ..Default::default()
            },
        );
        assert!(args_on.iter().any(|a| a == "--masked"));
        assert!(!args_on.iter().any(|a| a == "--vtuber"));
        assert_eq!(args_on.last().map(String::as_str), Some("--masked"));

        // `Some(false)` は「標準」と同じ (flag を載せない)。
        let args_off = detect_command_args(
            "in.mkv",
            "out",
            &DetectParams {
                masked: Some(false),
                ..Default::default()
            },
        );
        assert!(!args_off.iter().any(|a| a == "--masked"));
        assert_eq!(
            args_off,
            detect_command_args("in.mkv", "out", &DetectParams::default())
        );
    }

    #[test]
    fn detect_command_args_emits_vtuber_only_when_true() {
        let args_on = detect_command_args(
            "in.mkv",
            "out",
            &DetectParams {
                vtuber: Some(true),
                ..Default::default()
            },
        );
        assert!(args_on.iter().any(|a| a == "--vtuber"));
        assert!(!args_on.iter().any(|a| a == "--masked"));

        let args_off = detect_command_args(
            "in.mkv",
            "out",
            &DetectParams {
                vtuber: Some(false),
                ..Default::default()
            },
        );
        assert!(!args_off.iter().any(|a| a == "--vtuber"));
    }

    /// #1136 -- `--masked` と `--vtuber` の同時指定は Rust 側で拒否する
    /// (CLI の exit 5 に到達する前に、frontend の型に依存せずに止める)。
    #[test]
    fn detect_params_conflict_rejects_masked_and_vtuber() {
        let err = detect_params_conflict(&DetectParams {
            masked: Some(true),
            vtuber: Some(true),
            ..Default::default()
        })
        .expect("both flags must be rejected");
        assert_eq!(err.code, "validation.detection_path_conflict");
        assert!(err.hint.is_some(), "conflict must carry the default hint");
    }

    /// 単独選択と「未指定 = 標準」は通す (過剰拒否しないことの pin)。
    #[test]
    fn detect_params_conflict_allows_single_or_no_path() {
        for params in [
            DetectParams::default(),
            DetectParams {
                masked: Some(true),
                ..Default::default()
            },
            DetectParams {
                vtuber: Some(true),
                ..Default::default()
            },
            // `Some(false)` は flag を載せない = 標準と同じなので衝突しない。
            DetectParams {
                masked: Some(false),
                vtuber: Some(true),
                ..Default::default()
            },
        ] {
            assert!(
                detect_params_conflict(&params).is_none(),
                "unexpected conflict for {:?}",
                params
            );
        }
    }

    // -- #646 resolve_allaganeye_command parts -----------------------------

    /// Custom path via env var wins.
    #[test]
    fn resolve_from_env_returns_path_when_set() {
        let cmd = resolve_from_env(Some("C:/custom/path/allaganeye.exe".to_string()))
            .expect("non-empty env should resolve");
        assert_eq!(cmd.program, "C:/custom/path/allaganeye.exe");
        assert!(cmd.prefix_args.is_empty());
        assert!(cmd.cwd.is_none());
    }

    /// Empty / missing env var falls through (returns None) so the
    /// caller can move on to the next resolution stage.
    #[test]
    fn resolve_from_env_returns_none_for_empty_or_missing() {
        assert!(resolve_from_env(None).is_none());
        assert!(resolve_from_env(Some(String::new())).is_none());
    }

    /// Bundle resource dir resolves to `<dir>/allaganeye.bat` when the
    /// bat exists. Mirrors the Portable ZIP layout produced by #615.
    #[test]
    fn resolve_from_resource_dir_picks_bundled_bat() {
        let tmp = TempDir::new().unwrap();
        let bat = tmp.path().join("allaganeye.bat");
        fs::write(&bat, "@echo off\r\n").unwrap();

        let cmd = resolve_from_resource_dir(tmp.path()).expect("bat present should resolve");
        assert_eq!(cmd.program, bat.to_string_lossy().to_string());
        assert!(cmd.prefix_args.is_empty());
        assert!(cmd.cwd.is_none());
    }

    /// Resource dir without the bat returns None (dev / non-bundled
    /// build) so the python fallback runs.
    #[test]
    fn resolve_from_resource_dir_returns_none_when_missing() {
        let tmp = TempDir::new().unwrap();
        assert!(resolve_from_resource_dir(tmp.path()).is_none());
    }

    /// Python fallback always builds `python/python3 -m allaganeye` regardless
    /// of cwd. Windows ships `python.exe`; Debian/Ubuntu only has `python3`.
    #[test]
    fn resolve_python_fallback_uses_minus_m_allaganeye() {
        let cmd = resolve_python_fallback(None);
        #[cfg(target_os = "windows")]
        assert_eq!(cmd.program, "python");
        #[cfg(not(target_os = "windows"))]
        assert_eq!(cmd.program, "python3");
        assert_eq!(
            cmd.prefix_args,
            vec!["-m".to_string(), "allaganeye".to_string()]
        );
        assert!(cmd.cwd.is_none());

        let tmp = TempDir::new().unwrap();
        let cmd = resolve_python_fallback(Some(tmp.path().to_path_buf()));
        assert_eq!(cmd.cwd.as_deref(), Some(tmp.path()));
    }

    /// `find_worktree_root` walks ancestors looking for the directory
    /// that holds `pyproject.toml`. The dev fallback uses this to
    /// anchor `cwd` so `python -m allaganeye` finds the worktree's
    /// `allaganeye/` package.
    #[test]
    fn find_worktree_root_locates_pyproject_anchor() {
        let tmp = TempDir::new().unwrap();
        // Layout: <root>/pyproject.toml + <root>/sub/<deeper>
        fs::write(tmp.path().join("pyproject.toml"), b"").unwrap();
        let deeper = tmp.path().join("sub").join("deeper");
        fs::create_dir_all(&deeper).unwrap();

        let canonical_root = fs::canonicalize(tmp.path()).unwrap();
        let canonical_deeper = fs::canonicalize(&deeper).unwrap();

        let found = find_worktree_root(Some(canonical_deeper)).expect("anchor should be found");
        let canonical_found = fs::canonicalize(&found).unwrap();
        assert_eq!(canonical_found, canonical_root);
    }

    /// `find_worktree_root` returns None when no anchor exists in the
    /// ancestor chain (callers fall back to a cwd-less command spec).
    #[test]
    fn find_worktree_root_returns_none_without_anchor() {
        let tmp = TempDir::new().unwrap();
        // Bare directory with no pyproject.toml at any ancestor.
        let nested = tmp.path().join("a").join("b");
        fs::create_dir_all(&nested).unwrap();
        // Note: the test process's parent ancestors might still contain
        // a real `pyproject.toml` (e.g. when run from inside this repo)
        // so we rely on the helper's None branch via Option::None
        // input instead of trusting tmp ancestry.
        assert!(find_worktree_root(None).is_none());
    }

    #[test]
    fn detect_progress_skips_none_fields_in_json_serde() {
        // Reuse the wire format in case some integration consumer
        // round-trips the struct via JSON instead of the Tauri event
        // bridge -- skip_serializing_if must drop None entries so we
        // mirror the Python side's compact format.
        let progress = DetectProgress {
            phase: "scan".to_string(),
            completed: Some(1),
            total: Some(10),
            ..Default::default()
        };
        let serialized = serde_json::to_string(&progress).unwrap();
        assert!(serialized.contains("\"phase\":\"scan\""));
        assert!(serialized.contains("\"completed\":1"));
        assert!(!serialized.contains("metadata_path"));
        assert!(!serialized.contains("\"matches\""));
        assert!(!serialized.contains("\"message\""));
    }

    /// #656 review Round 1 摘出 #3 -- detect 経路 stdout reader
    /// (`start_detect` 内 `read_until` + 改行 trim + `from_utf8_lossy`)
    /// の core logic を bytes 入力で再現し、invalid UTF-8 byte は U+FFFD
    /// に置換され、CRLF は両方 trim されることを確認する。production
    /// code は inline (関数抽出未) のため同型ロジックを test 内で再構築。
    #[tokio::test]
    async fn stdout_decode_replaces_invalid_utf8_and_trims_crlf() {
        // 0x83, 0x84 は単独で UTF-8 invalid (continuation byte 領域)。
        // cp932 では multi-byte の前半 byte で日本語 path に頻出する。
        let raw: &[u8] = &[
            b'h', b'i', 0x83, 0x84, b'\n', b'b', b'y', b'e', b'\r', b'\n',
        ];
        let mut reader = BufReader::new(raw);
        let mut buf: Vec<u8> = Vec::new();

        // line 1: invalid byte は from_utf8_lossy で U+FFFD に置換
        let n = reader.read_until(b'\n', &mut buf).await.unwrap();
        assert!(n > 0);
        while matches!(buf.last(), Some(b'\n') | Some(b'\r')) {
            buf.pop();
        }
        let line = String::from_utf8_lossy(&buf);
        assert_eq!(line, "hi\u{FFFD}\u{FFFD}");

        // line 2: CRLF (\r\n) は while ループで両方 pop
        buf.clear();
        let n = reader.read_until(b'\n', &mut buf).await.unwrap();
        assert!(n > 0);
        while matches!(buf.last(), Some(b'\n') | Some(b'\r')) {
            buf.pop();
        }
        let line = String::from_utf8_lossy(&buf);
        assert_eq!(line, "bye");

        // EOF: read_until returns Ok(0)
        buf.clear();
        let n = reader.read_until(b'\n', &mut buf).await.unwrap();
        assert_eq!(n, 0);
    }

    // ----------------------------------------------------------------
    // #669 -- read_error_log_tail
    // ----------------------------------------------------------------

    #[test]
    fn read_error_log_tail_returns_last_n_lines() {
        use std::io::Write;
        let tmp = TempDir::new().expect("tempdir");
        let log_dir = tmp.path();
        let date = logging::current_ymd_compact();
        let log_path = log_dir.join(format!("error-{}.log", date));
        {
            let mut f = std::fs::File::create(&log_path).unwrap();
            for i in 0..500 {
                writeln!(f, "line {}", i).unwrap();
            }
        }
        let result = read_error_log_tail_inner(log_dir, 300).unwrap();
        let lines: Vec<&str> = result.lines().collect();
        assert_eq!(lines.len(), 300);
        assert_eq!(lines[0], "line 200");
        assert_eq!(lines[299], "line 499");
    }

    #[test]
    fn read_error_log_tail_returns_full_log_when_shorter_than_count() {
        use std::io::Write;
        let tmp = TempDir::new().expect("tempdir");
        let log_dir = tmp.path();
        let date = logging::current_ymd_compact();
        let log_path = log_dir.join(format!("error-{}.log", date));
        {
            let mut f = std::fs::File::create(&log_path).unwrap();
            for i in 0..50 {
                writeln!(f, "line {}", i).unwrap();
            }
        }
        let result = read_error_log_tail_inner(log_dir, 300).unwrap();
        let lines: Vec<&str> = result.lines().collect();
        assert_eq!(lines.len(), 50);
        assert_eq!(lines[0], "line 0");
        assert_eq!(lines[49], "line 49");
    }

    #[test]
    fn read_error_log_tail_falls_back_to_previous_day() {
        use std::io::Write;
        let tmp = TempDir::new().expect("tempdir");
        let log_dir = tmp.path();
        let yesterday = logging::ymd_compact_yesterday();
        let log_path = log_dir.join(format!("error-{}.log", yesterday));
        {
            let mut f = std::fs::File::create(&log_path).unwrap();
            writeln!(f, "yesterday line").unwrap();
        }
        // 当日 log は存在しない → 前日 log にフォールバック
        let result = read_error_log_tail_inner(log_dir, 300).unwrap();
        assert!(result.contains("yesterday line"));
    }

    #[test]
    fn read_error_log_tail_skips_empty_today_to_yesterday() {
        use std::io::Write;
        let tmp = TempDir::new().expect("tempdir");
        let log_dir = tmp.path();
        // 当日 log は空 (0 byte)
        let today = logging::current_ymd_compact();
        std::fs::File::create(log_dir.join(format!("error-{}.log", today))).unwrap();
        // 前日 log は内容あり
        let yesterday = logging::ymd_compact_yesterday();
        {
            let mut f =
                std::fs::File::create(log_dir.join(format!("error-{}.log", yesterday))).unwrap();
            writeln!(f, "yesterday line").unwrap();
        }
        let result = read_error_log_tail_inner(log_dir, 300).unwrap();
        assert!(result.contains("yesterday line"));
    }

    #[test]
    fn read_error_log_tail_returns_empty_for_missing_log() {
        let tmp = TempDir::new().expect("tempdir");
        let log_dir = tmp.path();
        // 当日も前日も log なし → 空文字列 (エラーでなく)
        let result = read_error_log_tail_inner(log_dir, 300).unwrap();
        assert_eq!(result, "");
    }

    // ----------------------------------------------------------------
    // #669 -- probe_environment_info
    // ----------------------------------------------------------------

    #[test]
    fn probe_environment_info_returns_non_empty_basics() {
        let probe = probe_environment_info_inner();
        assert_eq!(probe.allaganeye_version, env!("CARGO_PKG_VERSION"));
        assert!(!probe.os_name.is_empty(), "os_name should be non-empty");
        assert!(!probe.cpu_info.is_empty(), "cpu_info should be non-empty");
        // memory_total_gb は実機 (CI / dev) では必ず >0 になるはず
        assert!(
            probe.memory_total_gb.is_some_and(|m| m > 0.0),
            "memory_total_gb should be Some(>0.0), got {:?}",
            probe.memory_total_gb
        );
    }

    #[test]
    fn probe_environment_info_cpu_info_contains_thread_count() {
        let probe = probe_environment_info_inner();
        // cpu_info は "<brand> (<N>C/<M>T)" or "<brand> (<N>T)" or "<N> threads" format
        assert!(
            probe.cpu_info.contains('T') || probe.cpu_info.contains("threads"),
            "cpu_info should mention thread count, got '{}'",
            probe.cpu_info
        );
    }

    #[test]
    fn probe_environment_info_serializes_with_snake_case_keys() {
        // Frontend (TS) expects snake_case (matches metadata.generated.ts SystemInfo pattern)
        let probe = EnvironmentProbe {
            allaganeye_version: "0.2.0".to_string(),
            os_name: "Test OS 11".to_string(),
            cpu_info: "Test CPU (16C/32T)".to_string(),
            memory_total_gb: Some(64.0),
            disk_free_gb: Some(100.0),
            disk_total_gb: Some(500.0),
            disk_drive: Some("E:".to_string()),
        };
        let json = serde_json::to_value(&probe).unwrap();
        assert_eq!(json["allaganeye_version"], "0.2.0");
        assert_eq!(json["os_name"], "Test OS 11");
        assert_eq!(json["cpu_info"], "Test CPU (16C/32T)");
        assert_eq!(json["memory_total_gb"], 64.0);
        assert_eq!(json["disk_drive"], "E:");
    }

    #[test]
    fn probe_environment_info_disk_drive_strips_trailing_separator() {
        // Windows sysinfo の mount_point は "C:\\" 形式。disk_drive は trailing
        // separator なし ("C:") であること (bug_report.yml placeholder の "on E:" 形式)。
        // Linux のルートマウント "/" はこれ以上 strip すると空文字列になるため
        // そのまま "/" を表示ラベルとして残す。
        let probe = probe_environment_info_inner();
        if let Some(drive) = probe.disk_drive {
            if drive != "/" {
                assert!(
                    !drive.ends_with('\\') && !drive.ends_with('/'),
                    "disk_drive should not end with separator, got '{}'",
                    drive
                );
            }
        }
    }

    #[test]
    fn strip_trailing_separator_keeps_root_and_trims_windows_mounts() {
        assert_eq!(strip_trailing_separator("/"), "/");
        assert_eq!(strip_trailing_separator("C:\\"), "C:");
        assert_eq!(strip_trailing_separator("/home"), "/home");
        assert_eq!(strip_trailing_separator(""), "");
    }

    #[test]
    fn read_error_log_tail_zero_lines_returns_empty() {
        use std::io::Write;
        let tmp = TempDir::new().expect("tempdir");
        let log_dir = tmp.path();
        let date = logging::current_ymd_compact();
        let log_path = log_dir.join(format!("error-{}.log", date));
        {
            let mut f = std::fs::File::create(&log_path).unwrap();
            writeln!(f, "line").unwrap();
        }
        // line_count=0 を要求された場合は空文字列を返す (loop 暴走防止)
        let result = read_error_log_tail_inner(log_dir, 0).unwrap();
        assert_eq!(result, "");
    }

    #[test]
    fn read_error_log_tail_caps_at_max_tail_lines() {
        // /iterate-review Round 2 #2: line_count が MAX_TAIL_LINES (10000) を
        // 超えても allocation panic せず、ファイル全行 (実際は MAX 以下) を
        // 返すことを確認 (defense-in-depth)。
        use std::io::Write;
        let tmp = TempDir::new().expect("tempdir");
        let log_dir = tmp.path();
        let date = logging::current_ymd_compact();
        let log_path = log_dir.join(format!("error-{}.log", date));
        {
            let mut f = std::fs::File::create(&log_path).unwrap();
            // 500 行のみ書く (MAX=10000 より少ない、cap 適用 path を確認しつつ
            // 全行返却を assert)
            for i in 0..500 {
                writeln!(f, "line {}", i).unwrap();
            }
        }
        // 巨大な line_count を渡しても panic せず 500 行返る (= ファイル全体)
        let result = read_error_log_tail_inner(log_dir, usize::MAX).unwrap();
        let lines: Vec<&str> = result.lines().collect();
        assert_eq!(lines.len(), 500);
        assert_eq!(lines[0], "line 0");
        assert_eq!(lines[499], "line 499");
    }
}

#[cfg(test)]
mod enumerate_h264_encoders_tests {
    use super::*;

    #[test]
    fn parses_python_json_array_output() {
        let raw = r#"[
            {"slot_index": 0, "encoder_kind": "Nvenc", "display_label": "NVENC #1"},
            {"slot_index": 1, "encoder_kind": "Nvenc", "display_label": "NVENC #2"}
        ]"#;
        let parsed: Vec<EncoderSlotJson> = serde_json::from_str(raw).unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].encoder_kind, "Nvenc");
    }

    #[test]
    fn empty_array_is_valid() {
        let raw = r#"[]"#;
        let parsed: Vec<EncoderSlotJson> = serde_json::from_str(raw).unwrap();
        assert!(parsed.is_empty());
    }
}

#[cfg(test)]
mod start_export_wire_tests {
    use super::*;

    #[test]
    fn parses_progress_line() {
        let line = r#"{"type":"progress","match_index":2,"percent":33.5,"stage":"encoding"}"#;
        let ev = parse_wire_event(line).expect("parse");
        match ev {
            WireEvent::Progress {
                match_index,
                percent,
                stage,
            } => {
                assert_eq!(match_index, 2);
                assert!((percent - 33.5).abs() < 0.001);
                assert_eq!(stage, "encoding");
            }
            _ => panic!("expected Progress"),
        }
    }

    #[test]
    fn parses_summary_line() {
        let line = r#"{"type":"summary","success":3,"failure":1,"skipped":0,"cancelled":false}"#;
        let ev = parse_wire_event(line).expect("parse");
        match ev {
            WireEvent::Summary {
                success,
                failure,
                skipped,
                cancelled,
            } => {
                assert_eq!(success, 3);
                assert_eq!(failure, 1);
                assert_eq!(skipped, 0);
                assert!(!cancelled);
            }
            _ => panic!("expected Summary"),
        }
    }

    #[test]
    fn ignores_unknown_type() {
        let line = r#"{"type":"future_unknown","extra":"foo"}"#;
        assert!(matches!(parse_wire_event(line), Some(WireEvent::Unknown)));
    }

    #[test]
    fn ignores_malformed_json() {
        assert!(parse_wire_event("not json {").is_none());
    }

    #[test]
    fn ignores_empty_line() {
        assert!(parse_wire_event("").is_none());
    }

    // -- #893 build_minimap_argv tests ----------------------------------------

    // `build_*_argv` now validates against the host platform (#1193), so the
    // "absolute output dir" fixtures differ between Windows and POSIX runs.
    #[cfg(windows)]
    const TEST_ABS_OUT_DIR: &str = "C:/out";
    #[cfg(not(windows))]
    const TEST_ABS_OUT_DIR: &str = "/tmp/out";

    #[test]
    fn minimap_argv_includes_region_and_expected_mtime() {
        let req = StartMinimapRequest {
            metadata_path: "C:/x/metadata.json".into(),
            region: "10,20,300,400".into(),
            output_dir: TEST_ABS_OUT_DIR.into(),
            name_pattern: "{idx:03}_{type}_{start}_minimap.mp4".into(),
            excluded_indexes: vec![2, 3],
            expected_mtime_ms: Some(1_700_000_000_000),
            overwrite: false,
        };
        let argv = build_minimap_argv(&req).expect("absolute output dir");
        assert!(argv.contains(&"minimap".to_string()));
        assert!(argv.contains(&"C:/x/metadata.json".to_string()));
        assert!(argv.contains(&"--json".to_string()));
        assert!(argv
            .windows(2)
            .any(|w| w[0] == "--region" && w[1] == "10,20,300,400"));
        assert!(argv
            .windows(2)
            .any(|w| w[0] == "--expected-mtime" && w[1] == "1700000000000"));
        assert!(argv
            .windows(2)
            .any(|w| w[0] == "--exclude" && w[1] == "2,3"));
    }

    #[test]
    fn minimap_argv_rejects_non_absolute_output_dir() {
        // #1193: the guard lives in build_minimap_argv, so deleting it there
        // fails this test (and the command must call the builder to spawn).
        let req = StartMinimapRequest {
            metadata_path: "m.json".into(),
            region: "0,0,16,16".into(),
            output_dir: "out".into(),
            name_pattern: "p.mp4".into(),
            excluded_indexes: vec![],
            expected_mtime_ms: Some(1),
            overwrite: false,
        };
        let err = build_minimap_argv(&req).expect_err("relative output dir must reject");
        assert_eq!(err.code, "validation.path_not_absolute");
    }

    #[test]
    fn export_argv_rejects_non_absolute_output_dir() {
        // #1193: the guard lives in build_export_argv.
        let req = StartExportRequest {
            metadata_json: serde_json::json!({}),
            output_dir: "E:".into(),
            codec: "copy".into(),
            name_pattern: "m.mp4".into(),
            excluded_indexes: vec![],
        };
        let err = build_export_argv(&req).expect_err("drive-relative output dir must reject");
        assert_eq!(err.code, "validation.path_not_absolute");
    }

    #[test]
    fn export_argv_includes_output_dir_and_exclude() {
        let req = StartExportRequest {
            metadata_json: serde_json::json!({}),
            output_dir: TEST_ABS_OUT_DIR.into(),
            codec: "h264".into(),
            name_pattern: "m.mp4".into(),
            excluded_indexes: vec![1, 2],
        };
        let argv = build_export_argv(&req).expect("absolute output dir");
        assert!(argv
            .windows(2)
            .any(|w| w[0] == "--output-dir" && w[1] == TEST_ABS_OUT_DIR));
        assert!(argv
            .windows(2)
            .any(|w| w[0] == "--exclude" && w[1] == "1,2"));
    }

    /// overwrite=true with a stale mtime: --expected-mtime must be ABSENT
    /// (the guard already accepted the call; Python skips CAS = deliberate overwrite).
    #[test]
    fn minimap_argv_omits_expected_mtime_when_overwrite() {
        let req = StartMinimapRequest {
            metadata_path: "m.json".into(),
            region: "0,0,16,16".into(),
            output_dir: TEST_ABS_OUT_DIR.into(),
            name_pattern: "p.mp4".into(),
            excluded_indexes: vec![],
            expected_mtime_ms: None,
            overwrite: true,
        };
        let argv = build_minimap_argv(&req).expect("absolute output dir");
        assert!(!argv.iter().any(|a| a == "--expected-mtime"));
        assert!(!argv.iter().any(|a| a == "--exclude"));
    }

    /// overwrite=true drops --expected-mtime even when a stale mtime is present.
    #[test]
    fn minimap_argv_overwrite_true_drops_expected_mtime_even_with_mtime_present() {
        let req = StartMinimapRequest {
            metadata_path: "m.json".into(),
            region: "0,0,16,16".into(),
            output_dir: TEST_ABS_OUT_DIR.into(),
            name_pattern: "p.mp4".into(),
            excluded_indexes: vec![],
            expected_mtime_ms: Some(123),
            overwrite: true,
        };
        let argv = build_minimap_argv(&req).expect("absolute output dir");
        assert!(
            !argv.iter().any(|a| a == "--expected-mtime"),
            "overwrite=true must suppress --expected-mtime regardless of expected_mtime_ms"
        );
    }

    // -- #893 minimap_write_guard tests (Codex R2 HIGH) -----------------------

    #[test]
    fn minimap_write_guard_rejects_missing_mtime_without_overwrite() {
        // Case A: !overwrite + None mtime -> Err (the dangerous accidental path)
        let req_a = StartMinimapRequest {
            metadata_path: "m.json".into(),
            region: "0,0,16,16".into(),
            output_dir: "o".into(),
            name_pattern: "p.mp4".into(),
            excluded_indexes: vec![],
            expected_mtime_ms: None,
            overwrite: false,
        };
        let err =
            minimap_write_guard(&req_a).expect_err("should reject None mtime without overwrite");
        assert_eq!(
            err.code, "state.mtime_required",
            "error code must be state.mtime_required, got: {}",
            err.code
        );

        // Case B: !overwrite + Some(mtime) -> Ok (normal guarded path)
        let req_b = StartMinimapRequest {
            metadata_path: "m.json".into(),
            region: "0,0,16,16".into(),
            output_dir: "o".into(),
            name_pattern: "p.mp4".into(),
            excluded_indexes: vec![],
            expected_mtime_ms: Some(1_700_000_000_000),
            overwrite: false,
        };
        minimap_write_guard(&req_b).expect("!overwrite + Some(mtime) must pass guard");

        // Case C: overwrite=true + None mtime -> Ok (deliberate overwrite, no mtime needed)
        let req_c = StartMinimapRequest {
            metadata_path: "m.json".into(),
            region: "0,0,16,16".into(),
            output_dir: "o".into(),
            name_pattern: "p.mp4".into(),
            excluded_indexes: vec![],
            expected_mtime_ms: None,
            overwrite: true,
        };
        minimap_write_guard(&req_c).expect("overwrite=true + None mtime must pass guard");

        // Case D: overwrite=true + Some(mtime) -> Ok (also fine; overwrite wins)
        let req_d = StartMinimapRequest {
            metadata_path: "m.json".into(),
            region: "0,0,16,16".into(),
            output_dir: "o".into(),
            name_pattern: "p.mp4".into(),
            excluded_indexes: vec![],
            expected_mtime_ms: Some(42),
            overwrite: true,
        };
        minimap_write_guard(&req_d).expect("overwrite=true + Some(mtime) must pass guard");
    }

    // -- #1193 absolute output dir guard -------------------------------------

    #[test]
    fn is_absolute_output_dir_accepts_platform_absolute() {
        #[cfg(windows)]
        {
            assert!(is_absolute_output_dir("E:\\videos"));
            assert!(is_absolute_output_dir("E:/videos"));
            assert!(is_absolute_output_dir("C:\\"));
            assert!(is_absolute_output_dir("\\\\server\\share\\x"));
            assert!(is_absolute_output_dir("\\\\?\\E:\\x"));
            assert!(is_absolute_output_dir("\\\\?\\UNC\\server\\share\\x"));
        }
        #[cfg(not(windows))]
        {
            assert!(is_absolute_output_dir("/tmp/out"));
            assert!(is_absolute_output_dir("/"));
        }
    }

    #[test]
    fn is_absolute_output_dir_rejects_relative_and_drive_relative() {
        assert!(!is_absolute_output_dir("E:"));
        assert!(!is_absolute_output_dir("E:x"));
        assert!(!is_absolute_output_dir("\\x"));
        assert!(!is_absolute_output_dir("x"));
        assert!(!is_absolute_output_dir(".\\x"));
        assert!(!is_absolute_output_dir("..\\x"));
        assert!(!is_absolute_output_dir(""));
        assert!(!is_absolute_output_dir("\\\\server"));
        // Windows drive / UNC forms are relative on POSIX (no leading '/').
        #[cfg(not(windows))]
        {
            assert!(!is_absolute_output_dir("E:\\videos"));
            assert!(!is_absolute_output_dir("\\\\server\\share\\x"));
        }
    }

    #[test]
    fn require_absolute_output_dir_rejects_non_absolute() {
        #[cfg(windows)]
        require_absolute_output_dir("E:\\videos").expect("absolute must pass");
        #[cfg(not(windows))]
        require_absolute_output_dir("/tmp/out").expect("absolute must pass");
        let err = require_absolute_output_dir("E:").expect_err("bare drive must reject");
        assert_eq!(err.code, "validation.path_not_absolute");
    }

    // -- #893 parse_proposal_line tests ----------------------------------------

    #[test]
    fn parse_proposal_line_reads_region_fields() {
        let line = r#"{"type":"proposal","match_index":2,"region":{"x":19,"y":22,"w":288,"h":216},"confidence":0.9,"scattered":false}"#;
        let p = parse_proposal_line(line).expect("parsed");
        assert_eq!(p.match_index, 2);
        let r = p.region.expect("region");
        assert_eq!((r.x, r.y, r.w, r.h), (19, 22, 288, 216));
        assert_eq!(p.confidence, 0.9);
        assert_eq!(p.scattered, false);
    }

    #[test]
    fn parse_proposal_line_null_region() {
        let line = r#"{"type":"proposal","match_index":3,"region":null,"confidence":0.0,"scattered":false}"#;
        let p = parse_proposal_line(line).expect("parsed");
        assert!(p.region.is_none());
    }

    #[test]
    fn parse_proposal_line_ignores_non_proposal() {
        assert!(parse_proposal_line(r#"{"type":"summary","success":1}"#).is_none());
    }
}

#[cfg(test)]
mod start_indicators_tests {
    use super::*;

    fn base_request() -> StartIndicatorsRequest {
        StartIndicatorsRequest {
            metadata_path: "C:/x/metadata.json".into(),
            output_path: None,
            interval: None,
            recalibrate: None,
            write: None,
            expected_mtime: None,
            region: None,
        }
    }

    // -- build_indicators_argv ------------------------------------------------

    /// 既定リクエストは `indicators <path> --json` だけを渡す
    /// (未指定 option は CLI 既定に委ねる)。
    #[test]
    fn argv_minimal_passes_only_json() {
        let argv = build_indicators_argv(&base_request());
        let args: Vec<&str> = argv.iter().map(String::as_str).collect();
        assert_eq!(args, vec!["indicators", "C:/x/metadata.json", "--json"]);
    }

    /// 全 option 指定時に CLI のフラグ名・値の対応が崩れていないことを pin する。
    #[test]
    fn argv_emits_every_option_when_present() {
        let req = StartIndicatorsRequest {
            metadata_path: "m.json".into(),
            output_path: Some("events.json".into()),
            interval: Some(0.05),
            recalibrate: Some(true),
            write: Some(false),
            expected_mtime: Some(1_700_000_000_000),
            region: Some([10.0, 20.0, 300.0, 400.0]),
        };
        let argv = build_indicators_argv(&req);
        assert!(argv
            .windows(2)
            .any(|w| w[0] == "-o" && w[1] == "events.json"));
        assert!(argv
            .windows(2)
            .any(|w| w[0] == "--interval" && w[1] == "0.05"));
        assert!(argv.contains(&"--recalibrate".to_string()));
        assert!(argv.contains(&"--no-write".to_string()));
        assert!(argv
            .windows(2)
            .any(|w| w[0] == "--expected-mtime" && w[1] == "1700000000000"));
        assert!(argv
            .windows(2)
            .any(|w| w[0] == "--region" && w[1] == "10,20,300,400"));
    }

    /// `write: Some(true)` は CLI 既定なので `--no-write` を出さない
    /// (`--write` というフラグは CLI に存在しない)。
    #[test]
    fn argv_write_true_omits_no_write_flag() {
        let mut req = base_request();
        req.write = Some(true);
        let argv = build_indicators_argv(&req);
        assert!(!argv.iter().any(|a| a == "--no-write"));
        assert!(!argv.iter().any(|a| a == "--write"));
    }

    /// `recalibrate: Some(false)` はフラグを出さない。
    #[test]
    fn argv_recalibrate_false_omits_flag() {
        let mut req = base_request();
        req.recalibrate = Some(false);
        let argv = build_indicators_argv(&req);
        assert!(!argv.iter().any(|a| a == "--recalibrate"));
    }

    /// 整数値の region / interval は `10.0` ではなく `10` として渡す
    /// (Python 側は float として受けるので値は同じ、argv を短く保つ)。
    #[test]
    fn argv_formats_integral_floats_without_decimal_point() {
        let mut req = base_request();
        req.region = Some([0.0, 0.0, 1920.0, 64.0]);
        req.interval = Some(1.0);
        let argv = build_indicators_argv(&req);
        assert!(argv
            .windows(2)
            .any(|w| w[0] == "--region" && w[1] == "0,0,1920,64"));
        assert!(argv.windows(2).any(|w| w[0] == "--interval" && w[1] == "1"));
    }

    // -- parse_indicators_line ------------------------------------------------

    #[test]
    fn parses_calibrating_progress_line() {
        let line = r#"{"type":"progress","phase":"calibrating"}"#;
        match parse_indicators_line(line) {
            IndicatorsLine::Progress(p) => {
                assert_eq!(p.phase, "calibrating");
                assert!(p.layout.is_none());
                assert!(p.processed_s.is_none());
                assert!(p.total_s.is_none());
            }
            other => panic!("expected Progress, got {:?}", other),
        }
    }

    #[test]
    fn parses_scanning_progress_line_with_layout() {
        let line = r#"{"type":"progress","phase":"scanning","layout":{"anchor_x":0.0729,"anchor_y":0.0648,"scale":1.0,"support":6,"confidence":0.92,"source":"anchor"}}"#;
        match parse_indicators_line(line) {
            IndicatorsLine::Progress(p) => {
                assert_eq!(p.phase, "scanning");
                let layout = p.layout.expect("layout");
                assert!((layout.anchor_x - 0.0729).abs() < 1e-9);
                assert!((layout.anchor_y - 0.0648).abs() < 1e-9);
                assert_eq!(layout.support, 6);
                assert!((layout.confidence - 0.92).abs() < 1e-9);
                assert_eq!(layout.source, "anchor");
                assert!(p.processed_s.is_none());
            }
            other => panic!("expected Progress, got {:?}", other),
        }
    }

    #[test]
    fn parses_scanning_progress_line_with_counters() {
        let line = r#"{"type":"progress","phase":"scanning","processed_s":30.0,"total_s":944.0}"#;
        match parse_indicators_line(line) {
            IndicatorsLine::Progress(p) => {
                assert_eq!(p.phase, "scanning");
                assert!(p.layout.is_none());
                assert!((p.processed_s.expect("processed_s") - 30.0).abs() < 1e-9);
                assert!((p.total_s.expect("total_s") - 944.0).abs() < 1e-9);
            }
            other => panic!("expected Progress, got {:?}", other),
        }
    }

    #[test]
    fn parses_complete_line() {
        let line = r#"{"type":"complete","metadata":"C:/x/metadata.json","layout":{"anchor_x":0.07,"anchor_y":0.06,"scale":1.0,"support":6,"confidence":0.9,"source":"user"},"recalibrated":true,"events":[{"signal_id":"ko_indicator","timestamp":12.3,"end":13.0,"score":0.88,"evidence":{"samples":3},"match_index":1},{"signal_id":"assist_indicator","timestamp":40.0,"end":40.5,"score":0.71,"evidence":{"samples":2},"match_index":null}],"wrote_metadata":false}"#;
        match parse_indicators_line(line) {
            IndicatorsLine::Complete(r) => {
                assert_eq!(r.metadata, "C:/x/metadata.json");
                assert_eq!(r.layout.source, "user");
                assert!(r.recalibrated);
                assert!(!r.wrote_metadata);
                assert_eq!(r.events.len(), 2);
                assert_eq!(r.events[0].signal_id, "ko_indicator");
                assert_eq!(r.events[0].evidence["samples"], 3);
                assert_eq!(r.events[0].timestamp, 12.3);
                assert_eq!(r.events[0].match_index, Some(1));
                assert!(r.events[1].match_index.is_none());
            }
            other => panic!("expected Complete, got {:?}", other),
        }
    }

    #[test]
    fn parses_error_line() {
        let line = r#"{"type":"error","message":"indicator layout could not be resolved"}"#;
        match parse_indicators_line(line) {
            IndicatorsLine::Error { message } => {
                assert_eq!(message, "indicator layout could not be resolved");
            }
            other => panic!("expected Error, got {:?}", other),
        }
    }

    #[test]
    fn ignores_malformed_json() {
        assert!(matches!(
            parse_indicators_line("not json {"),
            IndicatorsLine::Ignore
        ));
    }

    #[test]
    fn ignores_empty_and_whitespace_only_lines() {
        assert!(matches!(parse_indicators_line(""), IndicatorsLine::Ignore));
        assert!(matches!(
            parse_indicators_line("   \t "),
            IndicatorsLine::Ignore
        ));
    }

    #[test]
    fn ignores_unknown_type() {
        assert!(matches!(
            parse_indicators_line(r#"{"type":"future_unknown","extra":1}"#),
            IndicatorsLine::Ignore
        ));
    }

    /// `progress` でも必須の `phase` が欠けていれば Ignore (parse 失敗を
    /// 握り潰して走査を続ける)。
    #[test]
    fn ignores_progress_without_phase() {
        assert!(matches!(
            parse_indicators_line(r#"{"type":"progress","processed_s":10.0}"#),
            IndicatorsLine::Ignore
        ));
    }

    /// `complete` の layout / events が欠けていれば Ignore (frontend に
    /// 半端な payload を返さない)。
    #[test]
    fn ignores_complete_without_layout() {
        assert!(matches!(
            parse_indicators_line(r#"{"type":"complete","metadata":"m.json"}"#),
            IndicatorsLine::Ignore
        ));
    }

    // -- indicators_exit_error ------------------------------------------------

    #[test]
    fn exit_6_maps_to_mtime_conflict() {
        let err = indicators_exit_error(Some(6), Some("changed on disk"), b"");
        assert_eq!(err.code, "state.mtime_conflict");
        assert!(err.hint.is_some());
    }

    #[test]
    fn exit_5_maps_to_validation_range_invalid() {
        let err = indicators_exit_error(Some(5), Some("--interval must be >= 0.05s"), b"");
        assert_eq!(err.code, "validation.range_invalid");
        assert!(err.message.contains("--interval"));
    }

    /// exit 4 (レイアウト解決失敗) は専用 code がないため exit_failed に載せ、
    /// CLI の error message を失わない。
    #[test]
    fn exit_4_keeps_cli_error_message() {
        let err = indicators_exit_error(Some(4), Some("layout unresolved"), b"");
        assert_eq!(err.code, "subprocess.exit_failed");
        assert!(err.message.contains("layout unresolved"));
    }

    /// CLI の error 行が無い場合は stderr tail を detail に残す。
    #[test]
    fn exit_without_cli_error_falls_back_to_stderr_tail() {
        let err = indicators_exit_error(Some(3), None, b"ffmpeg: boom");
        assert_eq!(err.code, "subprocess.exit_failed");
        assert!(err.message.contains("status: Some(3)"));
        assert!(err.message.contains("ffmpeg: boom"));
    }

    /// exit 130 (Ctrl+C / kill) は中断として `subprocess.cancelled` に写す。
    /// CLI は `{"type":"error","message":"cancelled"}` 行も出すので、message には
    /// その文言を保つ (hint は None のまま = UI 側で「キャンセルされました」)。
    #[test]
    fn exit_130_maps_to_cancelled() {
        let err = indicators_exit_error(Some(130), Some("cancelled"), b"");
        assert_eq!(err.code, "subprocess.cancelled");
        assert!(err.message.contains("cancelled"));
        assert!(err.hint.is_none());
    }

    /// CLI の error 行も stderr も無い 130 でも code は cancelled のまま。
    #[test]
    fn exit_130_without_detail_still_maps_to_cancelled() {
        let err = indicators_exit_error(Some(130), None, b"");
        assert_eq!(err.code, "subprocess.cancelled");
        assert!(err.message.contains("status: Some(130)"));
    }
}

#[cfg(test)]
mod start_clips_tests {
    use super::*;

    fn base_request() -> StartClipsRequest {
        StartClipsRequest {
            metadata_path: "C:/x/metadata.json".into(),
            output_dir: None,
            pre: None,
            post: None,
            gap: None,
            codec: None,
            name_pattern: None,
            rank: None,
            top: None,
            event_indexes: Vec::new(),
            overwrite: false,
            expected_mtime: None,
        }
    }

    // -- request deserialization (frontend contract) ---------------------------

    /// frontend が送る camelCase payload をそのまま受ける。未指定の
    /// `eventIndexes` / `overwrite` は既定 (全クリップ / 上書きしない) になる。
    #[test]
    fn request_deserializes_camel_case_with_defaults() {
        let req: StartClipsRequest =
            serde_json::from_str(r#"{"metadataPath":"C:/x/metadata.json"}"#).expect("deserialize");
        assert_eq!(req.metadata_path, "C:/x/metadata.json");
        assert!(req.output_dir.is_none());
        assert!(req.event_indexes.is_empty());
        assert!(req.rank.is_none());
        assert!(req.top.is_none());
        assert!(!req.overwrite);
    }

    #[test]
    fn request_deserializes_event_indexes_and_overwrite() {
        let req: StartClipsRequest = serde_json::from_str(
            r#"{"metadataPath":"m.json","eventIndexes":[2,5],"overwrite":true,"pre":3.5,"codec":"h264","expectedMtime":1700000000123}"#,
        )
        .expect("deserialize");
        assert_eq!(req.event_indexes, vec![2, 5]);
        assert!(req.overwrite);
        assert_eq!(req.pre, Some(3.5));
        assert_eq!(req.codec.as_deref(), Some("h264"));
        assert_eq!(req.expected_mtime, Some(1_700_000_000_123));
    }

    // -- build_clips_argv -----------------------------------------------------

    /// 既定リクエストは `clips <path> --json` だけを渡す
    /// (未指定 option は CLI 既定 = pre 10 / post 10 / gap 5 / copy に委ねる)。
    #[test]
    fn argv_minimal_passes_only_json() {
        let argv = build_clips_argv(&base_request());
        let args: Vec<&str> = argv.iter().map(String::as_str).collect();
        assert_eq!(args, vec!["clips", "C:/x/metadata.json", "--json"]);
    }

    /// 全 option 指定時に CLI のフラグ名・値の対応が崩れていないことを pin する。
    #[test]
    fn argv_emits_every_option_when_present() {
        let req = StartClipsRequest {
            metadata_path: "m.json".into(),
            output_dir: Some("C:/out".into()),
            pre: Some(3.0),
            post: Some(4.0),
            gap: Some(2.0),
            codec: Some("h264".into()),
            name_pattern: Some("clip_{idx:03}.mp4".into()),
            rank: None,
            top: None,
            event_indexes: vec![7],
            overwrite: true,
            expected_mtime: Some(1_700_000_000_123),
        };
        let argv = build_clips_argv(&req);
        assert!(argv
            .windows(2)
            .any(|w| w[0] == "--output-dir" && w[1] == "C:/out"));
        assert!(argv.windows(2).any(|w| w[0] == "--pre" && w[1] == "3"));
        assert!(argv.windows(2).any(|w| w[0] == "--post" && w[1] == "4"));
        assert!(argv.windows(2).any(|w| w[0] == "--gap" && w[1] == "2"));
        assert!(argv.windows(2).any(|w| w[0] == "--codec" && w[1] == "h264"));
        assert!(argv
            .windows(2)
            .any(|w| w[0] == "--name-pattern" && w[1] == "clip_{idx:03}.mp4"));
        assert!(argv
            .windows(2)
            .any(|w| w[0] == "--event-index" && w[1] == "7"));
        assert!(argv.contains(&"--overwrite".to_string()));
        assert!(argv
            .windows(2)
            .any(|w| w[0] == "--expected-mtime" && w[1] == "1700000000123"));
    }

    /// `--rank` / `--top N` が CLI のフラグ名・値にそのまま対応することを pin する。
    #[test]
    fn argv_emits_rank_and_top() {
        let mut req = base_request();
        req.rank = Some(true);
        req.top = Some(3);
        let argv = build_clips_argv(&req);
        assert!(argv.iter().any(|a| a == "--rank"));
        assert!(argv.windows(2).any(|w| w[0] == "--top" && w[1] == "3"));
    }

    /// `--top` は `--rank` を含意する (rank 未指定でも `--rank` を出す)。
    #[test]
    fn argv_top_implies_rank() {
        let mut req = base_request();
        req.top = Some(2);
        let argv = build_clips_argv(&req);
        assert!(argv.iter().any(|a| a == "--rank"));
        assert!(argv.windows(2).any(|w| w[0] == "--top" && w[1] == "2"));
    }

    /// `rank: Some(false)` 単独では CLI の順位付けを有効にしない。
    #[test]
    fn argv_rank_false_alone_omits_rank() {
        let mut req = base_request();
        req.rank = Some(false);
        let argv = build_clips_argv(&req);
        assert!(!argv.iter().any(|a| a == "--rank"));
        assert!(!argv.iter().any(|a| a == "--top"));
    }

    /// `--event-index` は索引ごとに 1 回ずつ出す (CLI 側は repeatable)。
    #[test]
    fn argv_repeats_event_index_flag_per_index() {
        let mut req = base_request();
        req.event_indexes = vec![1, 4, 9];
        let argv = build_clips_argv(&req);
        let flags = argv.iter().filter(|a| *a == "--event-index").count();
        assert_eq!(flags, 3);
        assert!(argv
            .windows(2)
            .any(|w| w[0] == "--event-index" && w[1] == "9"));
    }

    /// `overwrite: false` (既定) はフラグを出さない = CLI が既存出力を拒否する。
    #[test]
    fn argv_omits_overwrite_by_default() {
        let argv = build_clips_argv(&base_request());
        assert!(!argv.iter().any(|a| a == "--overwrite"));
    }

    /// 整数値の秒数は `3.0` ではなく `3` として渡す
    /// (Python 側は float で受けるので値は同じ、argv を短く保つ)。
    #[test]
    fn argv_formats_integral_seconds_without_decimal_point() {
        let mut req = base_request();
        req.pre = Some(10.0);
        req.post = Some(0.0);
        let argv = build_clips_argv(&req);
        assert!(argv.windows(2).any(|w| w[0] == "--pre" && w[1] == "10"));
        assert!(argv.windows(2).any(|w| w[0] == "--post" && w[1] == "0"));
    }

    // -- parse_clips_line -----------------------------------------------------

    #[test]
    fn parses_progress_line_as_wire_event() {
        let line = r#"{"type":"progress","match_index":1,"percent":42.5,"stage":"encoding"}"#;
        match parse_clips_line(line) {
            ClipsLine::Event(WireEvent::Progress {
                match_index,
                percent,
                stage,
            }) => {
                assert_eq!(match_index, 1);
                assert!((percent - 42.5).abs() < 1e-9);
                assert_eq!(stage, "encoding");
            }
            other => panic!("expected Progress, got {:?}", other),
        }
    }

    #[test]
    fn parses_result_line_with_output_path() {
        let line = r#"{"type":"result","match_index":1,"output_path":"C:/out/clip_001_ko_00-03-10.mp4","duration_ms":1200,"encoder_used":"copy"}"#;
        match parse_clips_line(line) {
            ClipsLine::Event(WireEvent::Result {
                match_index,
                output_path,
                ..
            }) => {
                assert_eq!(match_index, 1);
                assert_eq!(output_path, "C:/out/clip_001_ko_00-03-10.mp4");
            }
            other => panic!("expected Result, got {:?}", other),
        }
    }

    #[test]
    fn parses_summary_line() {
        let line = r#"{"type":"summary","success":1,"failure":0,"skipped":0,"cancelled":false}"#;
        match parse_clips_line(line) {
            ClipsLine::Event(WireEvent::Summary {
                success,
                failure,
                skipped,
                cancelled,
            }) => {
                assert_eq!((success, failure, skipped, cancelled), (1, 0, 0, false));
            }
            other => panic!("expected Summary, got {:?}", other),
        }
    }

    /// 計画段階の error 行 (`match_index` を持たない) は planning error として
    /// 受ける。ここで取りこぼすと GUI には exit code しか届かず、
    /// 「events が無い」等の理由が消える (#1131)。
    #[test]
    fn parses_planning_error_line() {
        let line = r#"{"type":"error","message":"no events; run allaganeye indicators first"}"#;
        match parse_clips_line(line) {
            ClipsLine::PlanningError { message } => {
                assert!(message.contains("run allaganeye indicators first"));
            }
            other => panic!("expected PlanningError, got {:?}", other),
        }
    }

    /// per-clip の error 行は `match_index` を持つので WireEvent 側で受ける。
    #[test]
    fn parses_per_clip_error_line_as_wire_event() {
        let line = r#"{"type":"error","match_index":2,"error_kind":"encoder","error_message":"boom","error_hint":null}"#;
        match parse_clips_line(line) {
            ClipsLine::Event(WireEvent::Error {
                match_index,
                error_message,
                ..
            }) => {
                assert_eq!(match_index, 2);
                assert_eq!(error_message, "boom");
            }
            other => panic!("expected Error event, got {:?}", other),
        }
    }

    #[test]
    fn ignores_empty_malformed_and_unknown_lines() {
        assert!(matches!(parse_clips_line(""), ClipsLine::Ignore));
        assert!(matches!(parse_clips_line("  \t "), ClipsLine::Ignore));
        assert!(matches!(parse_clips_line("not json {"), ClipsLine::Ignore));
        // 未知 type は serde の `#[serde(other)]` で `WireEvent::Unknown` になり、
        // 読み手 (start_clips のループ) が Ignore と同じく捨てる (forward-compat)。
        assert!(matches!(
            parse_clips_line(r#"{"type":"future_unknown","extra":1}"#),
            ClipsLine::Event(WireEvent::Unknown)
        ));
    }

    // -- clips_exit_error -----------------------------------------------------

    #[test]
    fn exit_5_maps_to_validation_range_invalid() {
        let err = clips_exit_error(Some(5), Some("--pre must be >= 0, got -1"), b"");
        assert_eq!(err.code, "validation.range_invalid");
        assert!(err.message.contains("--pre"));
        assert!(err.hint.is_some());
    }

    #[test]
    fn exit_5_already_exists_maps_to_io_already_exists() {
        // #1229 R6 / 2-4: 既存出力の拒否を「数値が範囲外」と誤案内しない。
        let err = clips_exit_error(
            Some(5),
            Some("1 clip output(s) already exist; pass --overwrite"),
            b"",
        );
        assert_eq!(err.code, "io.already_exists");
        assert!(err.hint.as_deref().unwrap_or("").contains("上書き"));
        assert!(!err.hint.as_deref().unwrap_or("").contains('⬦'));
    }

    /// ae-eval3 2-4: OS の "... already exists." を CLI の既存出力拒否と
    /// 取り違えない (英語版 Windows で上書き再実行を繰り返す経路を閉じる)。
    #[test]
    fn exit_5_os_file_exists_message_is_not_io_already_exists() {
        let err = clips_exit_error(
            Some(5),
            Some("Cannot create a file when that file already exists."),
            b"",
        );
        assert_eq!(err.code, "validation.range_invalid");
    }

    #[test]
    fn exit_5_already_exists_message_is_japanese_with_count_and_example() {
        let err = clips_exit_error(
            Some(5),
            Some("2 clip output(s) already exist (e.g. C:/out/clip_001.mp4); pass --overwrite"),
            b"",
        );
        assert_eq!(err.code, "io.already_exists");
        assert!(err.message.contains("2 件"));
        assert!(err.message.contains("C:/out/clip_001.mp4"));
    }

    #[test]
    fn exit_5_cannot_create_output_directory_maps_to_write_failed() {
        let err = clips_exit_error(
            Some(5),
            Some("cannot create output directory C:/out: [WinError 183] Cannot create a file"),
            b"",
        );
        assert_eq!(err.code, "io.write_failed");
        assert!(err.message.contains("出力フォルダ"));
        assert!(err.message.contains("C:/out"));
        assert_ne!(err.hint.as_deref(), Some(err.message.as_str()));
    }

    #[test]
    fn start_clips_validation_allows_rank_with_event_index() {
        let mut req = base_request();
        req.rank = Some(true);
        req.event_indexes = vec![3];
        validate_start_clips_request(&req).unwrap();
    }

    #[test]
    fn start_clips_validation_allows_top_with_event_index() {
        let mut req = base_request();
        req.top = Some(2);
        req.event_indexes = vec![3];
        validate_start_clips_request(&req).unwrap();
    }

    /// exit 2 (metadata 不在 / `events` 無し) は専用 code がないため
    /// exit_failed に載せ、CLI の案内文 (indicators を先に実行する等) を失わない。
    #[test]
    fn exit_2_keeps_cli_error_message() {
        let err = clips_exit_error(
            Some(2),
            Some("metadata.json has no events; run allaganeye indicators first"),
            b"",
        );
        assert_eq!(err.code, "subprocess.exit_failed");
        assert!(err.message.contains("run allaganeye indicators first"));
    }

    #[test]
    fn exit_130_maps_to_cancelled() {
        let err = clips_exit_error(Some(130), Some("cancelled"), b"");
        assert_eq!(err.code, "subprocess.cancelled");
        assert!(err.hint.is_none());
    }

    /// exit 6 = `--expected-mtime` の read-time CAS 不一致。GUI は
    /// ConflictModal 系の code として扱えるよう mtime_conflict に写す。
    #[test]
    fn exit_6_maps_to_mtime_conflict() {
        let err = clips_exit_error(Some(6), Some("metadata.json changed on disk"), b"");
        assert_eq!(err.code, "state.mtime_conflict");
        assert!(err.message.contains("changed on disk"));
        assert!(err.hint.is_some());
    }

    #[test]
    fn exit_without_cli_error_falls_back_to_stderr_tail() {
        let err = clips_exit_error(Some(1), None, b"ffmpeg: boom");
        assert_eq!(err.code, "subprocess.exit_failed");
        assert!(err.message.contains("status: Some(1)"));
        assert!(err.message.contains("ffmpeg: boom"));
    }

    /// ae-eval6 runner-04: export / minimap の計画段階 error 行を読む。
    #[test]
    fn parses_planning_error_message_without_match_index() {
        let line = r#"{"type":"error","message":"cannot create output directory C:/out"}"#;
        assert_eq!(
            parse_planning_error_message(line).as_deref(),
            Some("cannot create output directory C:/out")
        );
        // per-clip の error 行は対象外
        let per_clip =
            r#"{"type":"error","match_index":1,"error_kind":"x","error_message":"boom"}"#;
        assert_eq!(parse_planning_error_message(per_clip), None);
        assert_eq!(parse_planning_error_message("not json"), None);
    }

    #[test]
    fn export_name_pattern_rejection_is_path_invalid_not_numeric_hint() {
        for program in ["export", "minimap"] {
            let err = cli_exit_error(
                program,
                Some(5),
                Some("--name-pattern must stay inside the output directory: 'esc/src.mp4' resolves to C:/src.mp4"),
                b"Error: --name-pattern must stay inside the output directory: 'esc/src.mp4' resolves to C:/src.mp4\n",
            );
            assert_eq!(err.code, "validation.path_invalid");
            assert!(err.message.contains("名前パターン"));
            assert!(!err.message.contains("Error: --name-pattern"));
            let hint = err.hint.as_deref().unwrap_or("");
            assert!(!hint.contains("数値"));
            assert!(hint.contains("名前パターン"));
        }
    }

    #[test]
    fn mkdir_path_too_long_maps_to_io_path_too_long() {
        for program in ["export", "clips", "minimap"] {
            let err = cli_exit_error(
                program,
                Some(5),
                Some("cannot create output directory E:/x: [WinError 206] name too long (path is too long; shorten the output directory path)"),
                b"",
            );
            assert_eq!(err.code, "io.path_too_long");
            assert!(err.message.contains("出力フォルダのパスが長すぎます"));
            assert!(err.hint.as_deref().unwrap_or("").contains("短いパス"));
        }
    }

    #[test]
    fn mkdir_invalid_characters_maps_to_path_invalid() {
        let err = cli_exit_error(
            "export",
            Some(5),
            Some("cannot create output directory E:/a<b: [WinError 123] syntax (path contains invalid characters for Windows file names)"),
            b"",
        );
        assert_eq!(err.code, "validation.path_invalid");
        assert!(err.message.contains("使えない文字"));
    }

    #[test]
    fn minimap_region_exit_5_stays_validation_range_invalid() {
        let err = cli_exit_error(
            "minimap",
            Some(5),
            Some("--region width must be >= 16, got 8"),
            b"",
        );
        assert_eq!(err.code, "validation.range_invalid");
    }

    #[test]
    fn export_and_minimap_mkdir_error_is_japanese_write_failed() {
        let cli_error = "cannot create output directory C:/out: [WinError 5] Access is denied";
        for program in ["export", "minimap"] {
            let err = cli_exit_error(program, Some(5), Some(cli_error), b"");
            assert_eq!(err.code, "io.write_failed");
            assert!(err.message.contains("出力フォルダを作成できませんでした"));
            assert!(err.message.contains("C:/out"));
            assert!(err.hint.as_deref().unwrap_or("").contains("確認"));
        }
    }

    #[test]
    fn export_failure_without_cli_error_names_export() {
        let err = cli_exit_error("export", Some(1), None, b"boom");
        assert_eq!(err.code, "subprocess.exit_failed");
        assert!(err.message.contains("python export subprocess"));
    }
}
