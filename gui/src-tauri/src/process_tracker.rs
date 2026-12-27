use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
#[cfg(target_os = "linux")]
use std::process::Stdio;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use allaganeye_core::export::paths::{os_path, resolve_for_check};
use allaganeye_core::export::pool::is_reserved_partial_filename;
use futures::future::join_all;
use tauri::Manager;
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::error::AppError;
#[cfg(any(windows, test))]
use crate::process_util;

/// Resolved `.allaganeye-part.*` temp path paired with its validated root directory
/// so delete-time checks can re-verify containment against symlink-swap TOCTOU.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct TrackedPartial {
    pub(crate) path: PathBuf,
    pub(crate) allowed_dir: PathBuf,
}

/// Active `.allaganeye-part.*` temp file paths announced by a running CLI process,
/// keyed by `match_index` so duplicate indexes do not overwrite one another.
pub(crate) type TrackedPartials = Arc<std::sync::Mutex<HashMap<u32, HashSet<TrackedPartial>>>>;

pub(crate) fn new_tracked_partials() -> TrackedPartials {
    Arc::new(std::sync::Mutex::new(HashMap::new()))
}

pub(crate) struct ReaderDoneGuard(tokio::sync::watch::Sender<bool>);

impl Drop for ReaderDoneGuard {
    fn drop(&mut self) {
        let _ = self.0.send(true);
    }
}

pub(crate) fn new_reader_done() -> (ReaderDoneGuard, tokio::sync::watch::Receiver<bool>) {
    let (tx, rx) = tokio::sync::watch::channel(false);
    (ReaderDoneGuard(tx), rx)
}

fn normalized_components(path: &Path, is_windows: bool) -> Vec<OsString> {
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

fn resolve_strictly_inside(candidate: &Path, allowed_dir: &Path) -> Option<(PathBuf, PathBuf)> {
    if allowed_dir.as_os_str().is_empty() || !allowed_dir.is_absolute() || !candidate.is_absolute()
    {
        return None;
    }
    if candidate.components().any(|c| matches!(c, Component::ParentDir)) {
        return None;
    }
    let cand_resolved = resolve_for_check(candidate);
    let dir_resolved = resolve_for_check(allowed_dir);
    if cand_resolved.components().any(|c| matches!(c, Component::ParentDir)) {
        return None;
    }
    let resolved_name = cand_resolved.file_name().and_then(|n| n.to_str())?;
    if !is_reserved_partial_filename(resolved_name) {
        return None;
    }
    let cand_comps = normalized_components(&cand_resolved, cfg!(windows));
    let dir_comps = normalized_components(&dir_resolved, cfg!(windows));
    (!dir_comps.is_empty()
        && cand_comps.len() > dir_comps.len()
        && cand_comps[..dir_comps.len()] == dir_comps[..])
        .then_some((cand_resolved, dir_resolved))
}

/// Register a CLI-announced temp path if and only if it is absolute without `..`,
/// matches the reserved `.allaganeye-part.*` namespace, is not an existing non-regular
/// entry, and resolves strictly inside `allowed_dir`.
pub(crate) fn register_tracked_partial(
    partials: &TrackedPartials,
    match_index: u32,
    raw_path: &str,
    allowed_dir: &Path,
) -> bool {
    if raw_path.is_empty() || raw_path.contains('\0') {
        return false;
    }
    let candidate = Path::new(raw_path);
    let Some(file_name) = candidate.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    if !is_reserved_partial_filename(file_name) {
        return false;
    }
    if let Ok(meta) = fs::symlink_metadata(os_path(candidate)) {
        if !meta.file_type().is_file() {
            return false;
        }
    }
    let Some((cand_resolved, dir_resolved)) = resolve_strictly_inside(candidate, allowed_dir)
    else {
        return false;
    };
    let mut guard = partials.lock().unwrap_or_else(|e| e.into_inner());
    guard.entry(match_index).or_default().insert(TrackedPartial {
        path: cand_resolved,
        allowed_dir: dir_resolved,
    });
    true
}

pub(crate) fn clear_tracked_partial(partials: &TrackedPartials, match_index: u32) {
    let mut guard = partials.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(set) = guard.get_mut(&match_index) {
        if set.len() <= 1 {
            guard.remove(&match_index);
        } else {
            // Preserve still-existing sibling entries when metadata has duplicate match indexes.
            set.retain(|entry| fs::symlink_metadata(os_path(&entry.path)).is_ok());
            if set.is_empty() {
                guard.remove(&match_index);
            }
        }
    }
}

pub(crate) fn drain_tracked_partials(partials: &TrackedPartials) -> Vec<TrackedPartial> {
    let mut guard = partials.lock().unwrap_or_else(|e| e.into_inner());
    guard.drain().flat_map(|(_, set)| set).collect()
}

enum RemoveAttempt {
    Removed,
    Gone,
    Refused,
    Retry,
}

fn is_retryable_remove_error(err: &io::Error) -> bool {
    #[cfg(windows)]
    {
        matches!(err.raw_os_error(), Some(5 | 32 | 33))
    }
    #[cfg(not(windows))]
    {
        err.kind() == io::ErrorKind::WouldBlock
    }
}

fn try_remove_tracked_partial_once(entry: &TrackedPartial) -> RemoveAttempt {
    let Some((cand_resolved, _)) = resolve_strictly_inside(&entry.path, &entry.allowed_dir) else {
        return RemoveAttempt::Refused;
    };
    let fs_path = os_path(&cand_resolved);
    match fs::symlink_metadata(&fs_path) {
        Ok(meta) if !meta.file_type().is_file() => return RemoveAttempt::Refused,
        Ok(_) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => return RemoveAttempt::Gone,
        Err(err) if is_retryable_remove_error(&err) => return RemoveAttempt::Retry,
        Err(_) => return RemoveAttempt::Refused,
    }
    match fs::remove_file(&fs_path) {
        Ok(()) => RemoveAttempt::Removed,
        Err(err) if err.kind() == io::ErrorKind::NotFound => RemoveAttempt::Gone,
        Err(err) if is_retryable_remove_error(&err) => RemoveAttempt::Retry,
        Err(_) => RemoveAttempt::Refused,
    }
}

/// Remove one tracked `.allaganeye-part.*` regular file with bounded retry so handles
/// released asynchronously after killing `ffmpeg` can finish closing. Containment,
/// reserved naming, and `symlink_metadata().is_file()` are re-checked on every attempt.
#[cfg(test)]
pub(crate) fn remove_tracked_partial_file(
    path: &Path,
    allowed_dir: &Path,
    max_retries: usize,
    retry_delay: Duration,
) -> bool {
    let entry = TrackedPartial {
        path: path.to_path_buf(),
        allowed_dir: allowed_dir.to_path_buf(),
    };
    for attempt in 0..=max_retries {
        match try_remove_tracked_partial_once(&entry) {
            RemoveAttempt::Removed => return true,
            RemoveAttempt::Gone | RemoveAttempt::Refused => return false,
            RemoveAttempt::Retry if attempt < max_retries => std::thread::sleep(retry_delay),
            RemoveAttempt::Retry => return false,
        }
    }
    false
}

pub(crate) async fn cleanup_tracked_partials(mut entries: Vec<TrackedPartial>) {
    if entries.is_empty() {
        return;
    }
    let _ = tokio::task::spawn_blocking(move || {
        let deadline = Instant::now() + Duration::from_millis(500);
        while !entries.is_empty() {
            entries.retain(|e| matches!(try_remove_tracked_partial_once(e), RemoveAttempt::Retry));
            if entries.is_empty() {
                break;
            }
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(50).min(deadline - now));
        }
    })
    .await;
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
    /// In-flight `.allaganeye-part.*` temp files emitted by the CLI process.
    pub partial_paths: TrackedPartials,
    /// Signaled once the stdout reader finishes parsing buffered `partial` events.
    pub reader_done: Option<tokio::sync::watch::Receiver<bool>>,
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
            partial_paths: new_tracked_partials(),
            reader_done: None,
        }
    }
}

type ProcessMap = Arc<Mutex<HashMap<Uuid, TrackedChild>>>;

static PROCESS_TRACKER: OnceLock<ProcessMap> = OnceLock::new();

fn process_tracker() -> &'static ProcessMap {
    PROCESS_TRACKER.get_or_init(|| Arc::new(Mutex::new(HashMap::new())))
}

/// #523 -- report whether any child process is currently being tracked.
/// Called by the frontend when it receives a `close-requested` event so it
/// can decide whether to show the confirm modal or let the window close.
#[tauri::command]
pub async fn is_process_running() -> bool {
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
pub(crate) fn unix_process_group_of_child(child: &tokio::process::Child) -> Option<i32> {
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
pub(crate) async fn abandon_spawned_child(mut child: tokio::process::Child) {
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
pub async fn kill_tracked_processes() -> Result<u32, AppError> {
    let drained: Vec<TrackedChild> = {
        let tracker = process_tracker();
        let mut guard = tracker.lock().await;
        guard.drain().map(|(_, tracked)| tracked).collect()
    };
    let count = drained.len() as u32;
    let mut all_partials: Vec<TrackedPartial> = Vec::new();
    for mut tracked in drained {
        #[cfg(unix)]
        if let Some(pgid) = tracked.process_group {
            kill_process_group(pgid);
        }
        // Kill the direct child and drop the Windows Job handle before waiting so
        // descendants terminate concurrently with `child.wait()`.
        let _ = tracked.child.kill().await;
        #[cfg(windows)]
        drop(tracked.job.take());
        let _ = tokio::time::timeout(Duration::from_millis(500), tracked.child.wait()).await;
        if let Some(mut rx) = tracked.reader_done.take() {
            let _ = tokio::time::timeout(Duration::from_millis(200), rx.wait_for(|d| *d)).await;
        }
        all_partials.extend(drain_tracked_partials(&tracked.partial_paths));
        drop(tracked);
    }
    cleanup_tracked_partials(all_partials).await;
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
pub async fn force_exit_app(app: tauri::AppHandle) {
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
pub async fn open_folder_in_explorer(path: String) -> Result<(), AppError> {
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
pub(crate) async fn track_child(tracked: TrackedChild) -> Uuid {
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
pub(crate) async fn untrack_child(id: Uuid) -> Option<tokio::process::Child> {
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
pub(crate) async fn drain_to_bounded_tail<R>(reader: R, max_tail: usize) -> Vec<u8>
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


#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    /// Serialize tests that share the process-global `PROCESS_TRACKER`.
    static PROCESS_TRACKER_TEST_MUTEX: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());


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
            partial_paths: new_tracked_partials(),
            reader_done: None,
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

    #[test]
    fn register_tracked_partial_validates_namespace_and_containment() {
        let tmp = TempDir::new().unwrap();
        let allowed = tmp.path().join("out");
        let nested = allowed.join("sub");
        let outside = tmp.path().join("outside");
        fs::create_dir_all(&nested).unwrap();
        fs::create_dir_all(&outside).unwrap();

        let partials = new_tracked_partials();
        let valid = allowed.join(".allaganeye-part.clip.012345abcdef.part.mp4");
        let valid_sub = nested.join(".allaganeye-part.clip.abcdef012345.part.mp4");
        let dup_a = allowed.join(".allaganeye-part.clip.111111111111.part.mp4");
        let dup_b = allowed.join(".allaganeye-part.clip.222222222222.part.mp4");
        fs::write(&dup_b, b"live-sibling").unwrap();
        let non_partial = allowed.join("completed.mp4");
        let escaped = outside.join(".allaganeye-part.clip.012345abcdef.part.mp4");
        let parent_inside = nested.join("..").join(".allaganeye-part.clip.012345abcdef.part.mp4");
        let traversal = allowed.join("..").join("outside").join(".allaganeye-part.clip.012345abcdef.part.mp4");

        assert!(register_tracked_partial(&partials, 1, &valid.to_string_lossy(), &allowed));
        assert!(register_tracked_partial(&partials, 2, &valid_sub.to_string_lossy(), &allowed));
        assert!(register_tracked_partial(&partials, 9, &dup_a.to_string_lossy(), &allowed));
        assert!(register_tracked_partial(&partials, 9, &dup_b.to_string_lossy(), &allowed));
        let nul_path = format!("{}\0x", valid.to_string_lossy());
        for (raw, dir) in [
            ("", allowed.as_path()),
            (nul_path.as_str(), allowed.as_path()),
            (".allaganeye-part.clip.012345abcdef.part.mp4", allowed.as_path()),
            (&valid.to_string_lossy(), Path::new("")),
            (&valid.to_string_lossy(), Path::new("relative/out")),
            (&non_partial.to_string_lossy(), allowed.as_path()),
            (&escaped.to_string_lossy(), allowed.as_path()),
            (&parent_inside.to_string_lossy(), allowed.as_path()),
            (&traversal.to_string_lossy(), allowed.as_path()),
        ] {
            assert!(!register_tracked_partial(&partials, 3, raw, dir), "should reject {raw:?} in {dir:?}");
        }
        #[cfg(unix)]
        {
            let link_in = allowed.join(".allaganeye-part.lnk.012345abcdef.part.mp4");
            let dangling = allowed.join(".allaganeye-part.dng.012345abcdef.part.mp4");
            std::os::unix::fs::symlink(&valid, &link_in).unwrap();
            std::os::unix::fs::symlink(allowed.join("missing.mp4"), &dangling).unwrap();
            assert!(!register_tracked_partial(&partials, 4, &link_in.to_string_lossy(), &allowed));
            assert!(!register_tracked_partial(&partials, 5, &dangling.to_string_lossy(), &allowed));
        }

        clear_tracked_partial(&partials, 1);
        clear_tracked_partial(&partials, 9);
        let remaining: HashSet<PathBuf> = drain_tracked_partials(&partials)
            .into_iter()
            .map(|e| e.path)
            .collect();
        assert_eq!(remaining, HashSet::from([resolve_for_check(&valid_sub), resolve_for_check(&dup_b)]));
    }

    #[test]
    fn remove_tracked_partial_file_refuses_non_regular_and_unmanaged_names() {
        let tmp = TempDir::new().unwrap();
        let allowed = tmp.path().join("allowed");
        let outside = tmp.path().join("outside");
        fs::create_dir_all(&allowed).unwrap();
        fs::create_dir_all(&outside).unwrap();
        let valid = allowed.join(".allaganeye-part.clip.012345abcdef.part.mp4");
        fs::write(&valid, b"temp").unwrap();
        assert!(remove_tracked_partial_file(&valid, &allowed, 0, Duration::from_millis(1)));
        assert!(!valid.exists());
        assert!(!remove_tracked_partial_file(&valid, &allowed, 0, Duration::from_millis(1)));

        let regular_mp4 = allowed.join("keep.mp4");
        let outside_part = outside.join(".allaganeye-part.clip.012345abcdef.part.mp4");
        let dir_path = allowed.join(".allaganeye-part.dir.012345abcdef.part.mp4");
        fs::write(&regular_mp4, b"keep").unwrap();
        fs::write(&outside_part, b"outside").unwrap();
        fs::create_dir(&dir_path).unwrap();
        for p in [&regular_mp4, &outside_part, &dir_path] {
            assert!(!remove_tracked_partial_file(p, &allowed, 0, Duration::from_millis(1)));
        }
        assert!(regular_mp4.exists() && outside_part.exists() && dir_path.is_dir());

        #[cfg(unix)]
        {
            let target = allowed.join("victim.mp4");
            fs::write(&target, b"keep-victim").unwrap();
            let link = allowed.join(".allaganeye-part.lnk.012345abcdef.part.mp4");
            std::os::unix::fs::symlink(&target, &link).unwrap();
            assert!(!remove_tracked_partial_file(&link, &allowed, 0, Duration::from_millis(1)));
            assert!(link.symlink_metadata().is_ok() && fs::read(&target).unwrap() == b"keep-victim");

            // Parent directory swapped to an outside symlink after registration (TOCTOU).
            let sub = allowed.join("sub");
            fs::create_dir(&sub).unwrap();
            let victim_out = outside.join(".allaganeye-part.swap.012345abcdef.part.mp4");
            fs::write(&victim_out, b"preserve").unwrap();
            fs::remove_dir(&sub).unwrap();
            std::os::unix::fs::symlink(&outside, &sub).unwrap();
            let swapped = sub.join(".allaganeye-part.swap.012345abcdef.part.mp4");
            assert!(!remove_tracked_partial_file(&swapped, &allowed, 0, Duration::from_millis(1)));
            assert_eq!(fs::read(&victim_out).unwrap(), b"preserve");
        }
    }

    #[tokio::test]
    async fn kill_tracked_processes_deletes_tracked_partials_only() {
        let _tracker_test_lock = PROCESS_TRACKER_TEST_MUTEX.lock().await;
        let _ = kill_tracked_processes().await;

        let tmp = TempDir::new().unwrap();
        let out_dir = tmp.path().join("out");
        fs::create_dir_all(&out_dir).unwrap();
        let tracked_partial = out_dir.join(".allaganeye-part.clip.012345abcdef.part.mp4");
        let decoy_partial = out_dir.join(".allaganeye-part.other.fedcba987654.part.mp4");
        let completed = out_dir.join("clip_001.mp4");
        fs::write(&tracked_partial, b"partial").unwrap();
        fs::write(&decoy_partial, b"decoy").unwrap();
        fs::write(&completed, b"done").unwrap();

        let mut spawn = if cfg!(target_os = "windows") {
            let mut c = tokio::process::Command::new("cmd");
            c.args(["/c", "ping", "-n", "30", "127.0.0.1"]);
            c
        } else {
            let mut c = tokio::process::Command::new("sleep");
            c.arg("30");
            c
        };
        spawn
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        let child = spawn.spawn().expect("spawn sleeper");
        let partials = new_tracked_partials();
        assert!(register_tracked_partial(
            &partials,
            1,
            &tracked_partial.to_string_lossy(),
            &out_dir
        ));
        let tracked = TrackedChild {
            child,
            #[cfg(windows)]
            job: None,
            #[cfg(unix)]
            process_group: None,
            partial_paths: partials,
            reader_done: None,
        };
        let _id = track_child(tracked).await;
        assert_eq!(kill_tracked_processes().await.unwrap(), 1);
        assert!(!tracked_partial.exists(), "tracked partial must be removed on cancel");
        assert!(decoy_partial.exists(), "untracked partial must be preserved");
        assert!(completed.exists(), "completed mp4 must be preserved");
    }

    #[cfg(windows)]
    #[test]
    fn remove_tracked_partial_respects_windows_sharing_violation() {
        use std::os::windows::fs::OpenOptionsExt;
        let tmp = TempDir::new().unwrap();
        let partial = tmp
            .path()
            .join(".allaganeye-part.clip.012345abcdef.part.mp4");
        fs::write(&partial, b"in-use").unwrap();
        // Omit FILE_SHARE_DELETE (0x4) to simulate an active ffmpeg writer.
        let handle = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(0x1 | 0x2)
            .open(&partial)
            .unwrap();
        assert!(
            !remove_tracked_partial_file(&partial, tmp.path(), 2, Duration::from_millis(10)),
            "in-use partial file must be protected by Windows sharing violation"
        );
        assert!(partial.exists());
        drop(handle);
        assert!(
            remove_tracked_partial_file(&partial, tmp.path(), 2, Duration::from_millis(10)),
            "released partial file should be deleted"
        );
        assert!(!partial.exists());
    }

}
