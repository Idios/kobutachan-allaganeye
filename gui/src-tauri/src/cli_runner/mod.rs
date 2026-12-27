use std::path::{Path, PathBuf};

use tauri::Manager;

use crate::error::AppError;

pub(crate) mod clips;
pub(crate) mod detect;
pub(crate) mod export;
pub(crate) mod indicators;
pub(crate) mod minimap;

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
    pub hint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fallback_from: Option<String>,
}

/// #646 -- how to invoke the `allaganeye` CLI from Rust.
///
/// Wraps the executable plus optional prefix arguments and working directory
/// (currently empty/`None` for all native Rust CLI resolution stages).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllaganeyeCommand {
    pub program: String,
    pub prefix_args: Vec<String>,
    pub cwd: Option<PathBuf>,
}

/// Native Rust CLI binary filename (`allaganeye.exe` on Windows, `allaganeye` on Unix).
#[cfg(target_os = "windows")]
const RUST_CLI_BINARY_NAME: &str = "allaganeye.exe";
#[cfg(not(target_os = "windows"))]
const RUST_CLI_BINARY_NAME: &str = "allaganeye";

/// #569 / #646 / #1277 -- resolve how to invoke the `allaganeye` CLI.
///
/// Resolution order (PR 3-7: native Rust CLI primary):
/// 1. `ALLAGANEYE_BIN` env var (override / escape hatch). Single
///    executable path, no prefix args, no cwd.
/// 2. `<exe_dir>/allaganeye(.exe)` — sibling native Rust CLI next to
///    `allaganeye-gui(.exe)` (Portable ZIP v0.5.0, staged WSL2 E2E dir,
///    and Cargo `target/{debug,release}/`).
/// 3. `<bundle_resource_dir>/allaganeye(.exe)` or `<bundle_resource_dir>/allaganeye.bat`
///    (Tauri bundle / legacy Portable ZIP layout, #615).
/// 4. `<workspace_root>/target/{release,debug}/allaganeye(.exe)` so
///    `npm run tauri dev` picks up the workspace Rust CLI build automatically.
/// 5. `allaganeye(.exe)` resolved via `PATH` (stage 5 fallback).
pub(crate) fn resolve_allaganeye_command(app: &tauri::AppHandle) -> AllaganeyeCommand {
    if let Some(cmd) = resolve_from_env(std::env::var("ALLAGANEYE_BIN").ok()) {
        return cmd;
    }
    if let Some(cmd) = resolve_from_exe_dir(std::env::current_exe().ok().as_deref()) {
        return cmd;
    }
    if let Ok(resource_dir) = app.path().resource_dir() {
        if let Some(cmd) = resolve_from_resource_dir(&resource_dir) {
            return cmd;
        }
    }
    if let Some(cmd) = resolve_from_workspace_target(std::env::current_dir().ok()) {
        return cmd;
    }
    resolve_path_fallback()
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

/// Test helper: resolve sibling native Rust CLI (`allaganeye(.exe)`) placed
/// beside the running GUI executable.
fn resolve_from_exe_dir(exe_path: Option<&Path>) -> Option<AllaganeyeCommand> {
    let exe_dir = exe_path?.parent()?;
    let cli = exe_dir.join(RUST_CLI_BINARY_NAME);
    if cli.is_file() {
        Some(AllaganeyeCommand {
            program: cli.to_string_lossy().to_string(),
            prefix_args: vec![],
            cwd: None,
        })
    } else {
        None
    }
}

/// Test helper: resolve from a Tauri bundle resource directory by checking
/// `<dir>/allaganeye(.exe)` first, then `<dir>/allaganeye.bat`.
fn resolve_from_resource_dir(resource_dir: &Path) -> Option<AllaganeyeCommand> {
    let native = resource_dir.join(RUST_CLI_BINARY_NAME);
    if native.is_file() {
        return Some(AllaganeyeCommand {
            program: native.to_string_lossy().to_string(),
            prefix_args: vec![],
            cwd: None,
        });
    }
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

/// Test helper: walk ancestors of `start` looking for a Cargo workspace root
/// (`Cargo.toml` + `crates/allaganeye-cli`) and resolve `target/{release,debug}/allaganeye(.exe)`.
fn resolve_from_workspace_target(start: Option<PathBuf>) -> Option<AllaganeyeCommand> {
    let start = start?;
    for ancestor in start.ancestors() {
        if ancestor.join("Cargo.toml").is_file() && ancestor.join("crates").is_dir() {
            for profile in ["release", "debug"] {
                let candidate = ancestor
                    .join("target")
                    .join(profile)
                    .join(RUST_CLI_BINARY_NAME);
                if candidate.is_file() {
                    return Some(AllaganeyeCommand {
                        program: candidate.to_string_lossy().to_string(),
                        prefix_args: vec![],
                        cwd: None,
                    });
                }
            }
            return None;
        }
    }
    None
}

/// Stage 5 fallback: resolve the native `allaganeye(.exe)` CLI via `PATH`.
fn resolve_path_fallback() -> AllaganeyeCommand {
    AllaganeyeCommand {
        program: RUST_CLI_BINARY_NAME.to_string(),
        prefix_args: vec![],
        cwd: None,
    }
}

/// #761 -- Discriminated union of JSON-line events emitted by
/// `allaganeye export --json`. See spec section 5.
#[derive(Debug, serde::Deserialize)]
#[serde(tag = "type")]
pub enum WireEvent {
    #[serde(rename = "progress")]
    Progress {
        match_index: u32,
        percent: f64,
        stage: String,
    },
    #[serde(rename = "partial")]
    Partial {
        match_index: u32,
        path: String,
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
pub(crate) fn parse_wire_event(line: &str) -> Option<WireEvent> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    serde_json::from_str(trimmed).ok()
}

/// 計画段階の `{"type":"error","message":"..."}` 行 (match_index なし) を拾う。
/// export / minimap / clips の `--json` は `AllaganEyeError` をこの形で 1 行出す
/// (ae-eval6 runner-04)。per-clip の error 行 (match_index 付き) は対象外。
pub(crate) fn parse_planning_error_message(line: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(line.trim()).ok()?;
    if value.get("type")?.as_str()? != "error" {
        return None;
    }
    if value.get("match_index").is_some() {
        return None;
    }
    value.get("message")?.as_str().map(|s| s.to_string())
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
pub(crate) fn is_absolute_output_dir(path: &str) -> bool {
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
pub(crate) fn require_absolute_output_dir(output_dir: &str) -> Result<(), AppError> {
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


/// #761 -- Aggregate returned to frontend after Python exits.
#[derive(Debug, serde::Serialize, specta::Type)]
pub struct ExportSummary {
    pub success: u32,
    pub failure: u32,
    pub skipped: u32,
    pub cancelled: bool,
}


/// Translate per-match / per-clip CLI `ExportError` payloads into concise Japanese
/// `message` and `hint` strings for GUI progress/failure displays.
pub(crate) fn format_wire_error(
    error_kind: &str,
    error_message: &str,
    error_hint: Option<&str>,
) -> (String, Option<String>) {
    let lower = error_message.to_lowercase();
    let hint_lower = error_hint.unwrap_or("").to_lowercase();
    match error_kind {
        "output.locked" => {
            if lower == "file is read-only" || lower.ends_with(": file is read-only") {
                (
                    format!("出力ファイルが読み取り専用のため上書きできません: {error_message}"),
                    Some("ファイルのプロパティで読み取り専用を解除してから再実行してください。".to_string()),
                )
            } else if lower == "target is a directory" || lower.ends_with(": target is a directory") {
                (
                    format!("出力先に同名のフォルダがあるため上書きできません: {error_message}"),
                    Some("別の出力名を指定するか、同名のフォルダを移動・削除してください。".to_string()),
                )
            } else if lower.contains("os error 32")
                || lower.contains("winerror 32")
                || lower.contains("in use")
                || lower.contains("being used")
                || error_message.contains("使用中")
                || hint_lower.contains("close the file")
            {
                (
                    format!("出力ファイルが別のアプリで使用中です: {error_message}"),
                    Some("再生中や編集中のアプリでファイルを閉じてから再実行してください。".to_string()),
                )
            } else {
                (
                    format!("出力ファイルを置き換えられません: {error_message}"),
                    Some("出力ファイルとフォルダの権限を確認してから再実行してください。".to_string()),
                )
            }
        }
        "output.temp_create_failed" => {
            if lower.starts_with("output file name is too long")
                || lower.contains("winerror 206")
                || lower.contains("os error 206")
                || error_message.contains("長すぎ")
            {
                (
                    format!("出力ファイル名が長すぎて一時ファイルを作成できません: {error_message}"),
                    Some("名前パターンや出力先フォルダ名を短くしてから再実行してください。".to_string()),
                )
            } else {
                (
                    format!("書き出し用の一時ファイルを作成できませんでした: {error_message}"),
                    Some("出力先フォルダが書き込み可能か、空き容量があるか確認してください。".to_string()),
                )
            }
        }
        "output.rename_failed" => (
            format!("書き出し完了後のファイル配置に失敗しました: {error_message}"),
            Some("出力先フォルダが書き込み可能で、同名ファイルが使用中でないか確認してください。".to_string()),
        ),
        "ffmpeg.not_found" => (
            format!("FFmpeg が見つかりませんでした: {error_message}"),
            Some("FFmpeg をインストールするか、ALLAGANEYE_FFMPEG を設定してください。".to_string()),
        ),
        "ffmpeg.spawn_failed" => (
            format!("FFmpeg の起動に失敗しました: {error_message}"),
            Some("FFmpeg の配置と実行権限を確認してください。".to_string()),
        ),
        "ffmpeg.exit_failed" => {
            let hint = if lower.contains("unknown encoder 'libx264'") {
                "同梱の LGPL 版 FFmpeg では libx264 を使えません。GPU ドライバを更新するか、無劣化 (copy) を試してください。"
            } else {
                "FFmpeg やコーデックの状態、または元動画が破損していないか確認してください。"
            };
            (
                format!("FFmpeg の書き出しに失敗しました: {error_message}"),
                Some(hint.to_string()),
            )
        }
        "config.invalid" => (
            format!("書き出し設定が無効です: {error_message}"),
            Some("コーデックやフィルタなどの設定を見直してください。".to_string()),
        ),
        "cancelled" => ("処理が中断されました。".to_string(), None),
        _ => (
            error_message.to_string(),
            error_hint.map(str::to_string),
        ),
    }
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
    let message = if detail.contains("--name-pattern must stay inside")
        || detail.contains("--digest-name must stay inside")
        || detail.contains("escapes output directory in concat list")
        || detail.contains("outside output directory")
    {
        "名前パターンまたはダイジェスト名が出力フォルダの外（またはフォルダ自身）を指しています。"
    } else if detail.contains("--name-pattern would overwrite the source video")
        || detail.contains("--digest-name would overwrite the source video")
    {
        "名前パターンまたはダイジェスト名が元の動画と同じファイルを指しています。"
    } else if detail.contains("duplicate output filenames")
        || detail.contains("maps two matches onto the same output file")
    {
        "複数の試合が同じファイル名に書き出されます。"
    } else if detail.contains("collides with an individual clip output filename") {
        "ダイジェストの出力ファイル名が個別クリップのファイル名と重複しています。"
    } else if detail.contains("two exported matches landed on the same file")
        || detail.contains("share one filesystem identity")
    {
        "複数の書き出し先が同じファイル（ハードリンク / 別名）を指しています。"
    } else if detail.contains("hardlink alias of the source video")
        || detail.contains("shares filesystem identity with the source video")
    {
        "書き出し先が元の動画と同じファイル（ハードリンク）を指しています。"
    } else if detail.contains("reserved temporary-file name") {
        "出力ファイル名が一時ファイル用の予約名と衝突しています。"
    } else if detail.contains("invalid Windows filename") || detail.contains("reserved device name")
    {
        "名前パターンまたはダイジェスト名に Windows で使えない名前が含まれています。"
    } else if detail.contains("newline/control character")
        || detail.contains("disallowed control character for concat list")
    {
        "出力ファイル名に改行や制御文字は使えません。"
    } else if detail.contains("must be a file name without path separators") {
        "ダイジェストのファイル名にはパス区切り文字（/ や \\）を含められません。"
    } else if detail.contains("must end with .mp4") {
        "ダイジェストのファイル名は空でない名前で .mp4 を付けて指定してください。"
    } else if detail.contains("--digest-name is too long") {
        "ダイジェストのファイル名が長すぎます。"
    } else if detail.contains("contains non-UTF-8 bytes") {
        "出力ファイル名に UTF-8 として扱えない文字が含まれています。"
    } else if detail.contains("produced an unusable output path") {
        "名前パターンまたはダイジェスト名から出力パスを作れませんでした。"
    } else {
        return None;
    };
    Some(
        AppError::new("validation.path_invalid", message).with_hint(
            "名前パターンと保存先を確認してください（書き出し先の外や元の動画と同じファイルには書けません）",
        ),
    )
}

pub(crate) fn cli_exit_error(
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


#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;
    use tokio::io::{AsyncBufReadExt, BufReader};

    /// ExportProgress::fallback_from が serde で正しく往復する。
    #[test]
    fn export_progress_fallback_from_serde_roundtrip() {
        let progress = ExportProgress {
            match_index: 1,
            percent: 0.0,
            stage: "fallback".to_string(),
            message: Some("NVENC failed".to_string()),
            hint: Some("ヒント".to_string()),
            fallback_from: Some("h264_nvenc -> libx264".to_string()),
        };
        let json = serde_json::to_string(&progress).expect("serialize");
        assert!(json.contains("\"fallback_from\":\"h264_nvenc -> libx264\""));
        assert!(json.contains("\"hint\":\"ヒント\""));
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
            hint: None,
            fallback_from: None,
        };
        let json = serde_json::to_string(&progress).expect("serialize");
        assert!(!json.contains("fallback_from"));
        assert!(!json.contains("hint"));
        assert!(!json.contains("message"));
    }


    #[test]
    fn spawn_error_paths_abandon_untracked_children() {
        let src_detect = include_str!("detect.rs");
        let src_export = include_str!("export.rs");
        for (func, src) in [
            ("async fn start_detect(", src_detect),
            ("async fn start_export(", src_export),
        ] {
            let start = src
                .find(func)
                .unwrap_or_else(|| panic!("`{func}` must exist"));
            let rest = &src[start + func.len()..];
            let end = rest.find("\n#[cfg(test)]").unwrap_or(rest.len());
            let body = &rest[..end];
            assert!(
                body.contains("abandon_spawned_child"),
                "`{func}` must clean up a spawned-but-untracked child on pre-track errors"
            );
        }

        // Serialization must happen before spawn so a serialization error can
        // never leave a child running untracked.
        let start = src_export
            .find("async fn start_export(")
            .expect("start_export must exist");
        let rest = &src_export[start + "async fn start_export(".len()..];
        let end = rest.find("\n#[cfg(test)]").unwrap_or(rest.len());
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

    /// Sibling native Rust CLI binary beside the GUI executable resolves first.
    #[test]
    fn resolve_from_exe_dir_picks_sibling_rust_cli_binary() {
        let tmp = TempDir::new().unwrap();
        let gui_exe = tmp.path().join("allaganeye-gui");
        assert!(resolve_from_exe_dir(Some(&gui_exe)).is_none());
        assert!(resolve_from_exe_dir(None).is_none());

        let cli_bin = tmp.path().join(RUST_CLI_BINARY_NAME);
        fs::write(&cli_bin, b"binary").unwrap();
        let cmd = resolve_from_exe_dir(Some(&gui_exe)).expect("sibling CLI should resolve");
        assert_eq!(cmd.program, cli_bin.to_string_lossy().to_string());
        assert!(cmd.prefix_args.is_empty());
        assert!(cmd.cwd.is_none());
    }

    /// Bundle resource dir prefers native Rust CLI binary over legacy `allaganeye.bat`,
    /// and falls back to `allaganeye.bat` when only the bat exists (#615 / #1277).
    #[test]
    fn resolve_from_resource_dir_picks_bundled_bat() {
        let tmp = TempDir::new().unwrap();
        let bat = tmp.path().join("allaganeye.bat");
        fs::write(&bat, "@echo off\r\n").unwrap();

        let cmd = resolve_from_resource_dir(tmp.path()).expect("bat present should resolve");
        assert_eq!(cmd.program, bat.to_string_lossy().to_string());
        assert!(cmd.prefix_args.is_empty());
        assert!(cmd.cwd.is_none());

        let native = tmp.path().join(RUST_CLI_BINARY_NAME);
        fs::write(&native, b"binary").unwrap();
        let cmd_native =
            resolve_from_resource_dir(tmp.path()).expect("native CLI preferred over bat");
        assert_eq!(cmd_native.program, native.to_string_lossy().to_string());
    }

    /// Workspace target resolver prefers release over debug and falls back to debug.
    #[test]
    fn resolve_from_workspace_target_prefers_release_then_debug() {
        let tmp = TempDir::new().unwrap();
        fs::write(tmp.path().join("Cargo.toml"), b"[workspace]\n").unwrap();
        fs::create_dir_all(tmp.path().join("crates/allaganeye-cli")).unwrap();
        let nested = tmp.path().join("gui/src-tauri");
        fs::create_dir_all(&nested).unwrap();

        assert!(resolve_from_workspace_target(Some(nested.clone())).is_none());
        assert!(resolve_from_workspace_target(None).is_none());

        let debug_dir = tmp.path().join("target").join("debug");
        fs::create_dir_all(&debug_dir).unwrap();
        let debug_bin = debug_dir.join(RUST_CLI_BINARY_NAME);
        fs::write(&debug_bin, b"debug").unwrap();
        let cmd_debug = resolve_from_workspace_target(Some(nested.clone()))
            .expect("debug CLI should resolve");
        assert_eq!(cmd_debug.program, debug_bin.to_string_lossy().to_string());

        let release_dir = tmp.path().join("target").join("release");
        fs::create_dir_all(&release_dir).unwrap();
        let release_bin = release_dir.join(RUST_CLI_BINARY_NAME);
        fs::write(&release_bin, b"release").unwrap();
        let cmd_release =
            resolve_from_workspace_target(Some(nested)).expect("release CLI preferred");
        assert_eq!(
            cmd_release.program,
            release_bin.to_string_lossy().to_string()
        );
    }

    /// Resource dir without the native CLI or bat returns None so the next
    /// resolution stage (workspace target or PATH fallback) runs.
    #[test]
    fn resolve_from_resource_dir_returns_none_when_missing() {
        let tmp = TempDir::new().unwrap();
        assert!(resolve_from_resource_dir(tmp.path()).is_none());
    }

    /// Stage 5 fallback resolves the native CLI binary name via `PATH`.
    #[test]
    fn resolve_path_fallback_uses_native_cli_binary_name() {
        let cmd = resolve_path_fallback();
        assert_eq!(cmd.program, RUST_CLI_BINARY_NAME);
        assert!(cmd.prefix_args.is_empty());
        assert!(cmd.cwd.is_none());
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
    fn parses_partial_line() {
        let line = r#"{"type":"partial","match_index":3,"path":"C:/out/.allaganeye-part.clip.012345abcdef.part.mp4"}"#;
        match parse_wire_event(line).expect("parse") {
            WireEvent::Partial { match_index, path } => {
                assert_eq!(match_index, 3);
                assert_eq!(
                    path,
                    "C:/out/.allaganeye-part.clip.012345abcdef.part.mp4"
                );
            }
            other => panic!("expected Partial, got {:?}", other),
        }
    }

    #[test]
    fn format_wire_error_localizes_all_known_kinds() {
        let (m, h) = format_wire_error("output.locked", "cannot replace a.mp4: file is read-only", None);
        assert!(m.contains("読み取り専用"));
        assert!(h.unwrap().contains("読み取り専用"));

        let (m, h) = format_wire_error("output.locked", "target is a directory", None);
        assert!(m.contains("フォルダ"));
        assert!(h.is_some());

        let (m, h) = format_wire_error("output.locked", "WinError 32 being used", None);
        assert!(m.contains("使用中"));
        assert!(h.unwrap().contains("閉じて"));

        let (m, h) = format_wire_error("output.locked", "access denied", None);
        assert!(m.contains("置き換え"));
        assert!(h.unwrap().contains("権限"));

        let (m, h) = format_wire_error("output.temp_create_failed", "output file name is too long", None);
        assert!(m.contains("長すぎて"));
        assert!(h.unwrap().contains("短く"));

        let (m, h) = format_wire_error(
            "output.locked",
            "cannot replace read-only_clip.mp4: プロセスはファイルにアクセスできません。別のプロセスが使用中です。 (os error 32)",
            Some("Close the file in other applications (or stop playback) and retry."),
        );
        assert!(m.contains("使用中") && h.unwrap().contains("閉じて"));

        let (m, _) = format_wire_error("output.temp_create_failed", "C:/too long/a: permission denied", None);
        assert!(m.contains("一時ファイル") && !m.contains("長すぎて"));
        let (m, _) = format_wire_error("output.temp_create_failed", "cannot create temp (os error 206): ファイル名が長すぎます", None);
        assert!(m.contains("長すぎて"));

        let (m, h) = format_wire_error("output.temp_create_failed", "permission denied", None);
        assert!(m.contains("一時ファイル"));
        assert!(h.is_some());

        let (m, h) = format_wire_error("output.rename_failed", "rename failed", None);
        assert!(m.contains("配置"));
        assert!(h.is_some());

        let (m, h) = format_wire_error("ffmpeg.not_found", "missing", None);
        assert!(m.contains("見つかりません"));
        assert!(h.unwrap().contains("ALLAGANEYE_FFMPEG"));

        let (m, h) = format_wire_error("ffmpeg.spawn_failed", "spawn err", None);
        assert!(m.contains("起動"));
        assert!(h.is_some());

        let (m, h) = format_wire_error("ffmpeg.exit_failed", "Unknown encoder 'libx264'", None);
        assert!(m.contains("FFmpeg の書き出しに失敗"));
        assert!(h.unwrap().contains("LGPL"));

        let (m, h) = format_wire_error("ffmpeg.exit_failed", "ffmpeg (copy) exited with 1", None);
        assert!(m.contains("copy"));
        assert!(h.unwrap().contains("コーデック"));

        let (m, h) = format_wire_error("config.invalid", "bad filter", None);
        assert!(m.contains("設定が無効"));
        assert!(h.is_some());

        let (m, h) = format_wire_error("cancelled", "export cancelled by user", None);
        assert!(m.contains("中断"));
        assert!(h.is_none());

        let (m, h) = format_wire_error("custom.unknown", "raw msg", Some("raw hint"));
        assert_eq!(m, "raw msg");
        assert_eq!(h.as_deref(), Some("raw hint"));
    }

    #[test]
    fn export_failure_without_cli_error_names_export() {
        let err = cli_exit_error("export", Some(1), None, b"boom");
        assert_eq!(err.code, "subprocess.exit_failed");
        assert!(err.message.contains("python export subprocess"));
    }

    #[test]
    fn digest_name_and_reserved_temp_rejections_map_to_japanese_path_invalid() {
        let cases = [
            ("--digest-name must stay inside the output directory: '..'", "出力フォルダの外"),
            ("--digest-name would overwrite the source video: 'src.mp4'", "元の動画と同じ"),
            ("--digest-name collides with an individual clip output filename: 'clip.mp4'", "重複"),
            ("--digest-name output x shares filesystem identity with the source video", "ハードリンク"),
            ("--name-pattern produced a reserved temporary-file name 'x'", "予約名"),
            ("--digest-name produced a reserved temporary-file name 'x'", "予約名"),
            ("--digest-name produced an invalid Windows filename 'CON.mp4'", "Windows"),
            ("--digest-name contains a newline/control character: 'a\\nb.mp4'", "改行や制御文字"),
            ("--digest-name must be a file name without path separators: 'a/b.mp4'", "パス区切り"),
            ("--digest-name must end with .mp4 and have a non-empty stem: 'x.mkv'", "空でない名前で .mp4"),
            ("--digest-name must end with .mp4 and have a non-empty stem: 'hardlink.mkv'", "空でない名前で .mp4"),
            ("--digest-name is too long (260 UTF-16 units)", "長すぎます"),
            ("--digest-name produced an unusable output path ''", "作れませんでした"),
            ("--name-pattern output x is a hardlink alias of the source video y", "元の動画と同じファイル（ハードリンク）"),
            ("two exported matches landed on the same file: a and b share one filesystem identity (dev=1, ino=2)", "複数の書き出し先が同じファイル"),
            ("clip path contains disallowed control character for concat list: 'a\\nb'", "改行や制御文字"),
            ("clip path is empty or escapes output directory in concat list: '../a.mp4'", "出力フォルダの外"),
            ("clip output path '/x/a.mp4' is outside output directory '/out'", "出力フォルダの外"),
            ("clip output path contains non-UTF-8 bytes: 'x'", "UTF-8"),
        ];
        for (detail, expected_substr) in cases {
            let err = cli_exit_error("clips", Some(5), Some(detail), b"");
            assert_eq!(err.code, "validation.path_invalid", "detail={detail}");
            assert!(
                err.message.contains(expected_substr),
                "detail={detail} message={}",
                err.message
            );
            assert!(err.hint.is_some());
        }
    }
}
