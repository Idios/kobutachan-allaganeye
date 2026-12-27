use std::path::{Path, PathBuf};
use std::sync::Arc;

use tauri::Emitter;

use super::{
    cli_exit_error, format_wire_error, is_absolute_output_dir, require_absolute_output_dir,
    resolve_allaganeye_command, ExportProgress, WireEvent,
};
use crate::error::AppError;
use crate::process_tracker::{
    cleanup_tracked_partials, clear_tracked_partial, drain_to_bounded_tail, drain_tracked_partials,
    new_reader_done, new_tracked_partials, register_tracked_partial, track_child, untrack_child,
    TrackedChild,
};
#[cfg(unix)]
use crate::process_tracker::unix_process_group_of_child;
use crate::process_util;

/// #1131 -- Request payload for the `start_clips` Tauri command.
///
/// `pre` / `post` / `gap` / `codec` / `name_pattern` は CLI 既定に委ねるとき
/// `None` にする (GUI が値を入れたときだけ argv に載せる)。`event_indexes` は
/// **1 始まりの `events[]` 位置**で、GUI の「選択した 1 件だけ切り抜く」を担う
/// (空 = 全クリップ)。`overwrite` は既定 false で、既存クリップがあると CLI が
/// exit 5 で拒否する (無確認の truncate を防ぐ)。
#[derive(Debug, serde::Deserialize, specta::Type)]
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
    pub resolution: Option<String>,
    #[serde(default)]
    pub fps: Option<String>,
    #[serde(default)]
    pub digest: Option<bool>,
    #[serde(default)]
    pub digest_order: Option<String>,
    #[serde(default)]
    pub digest_name: Option<String>,
    #[serde(default)]
    pub keep_clips: Option<bool>,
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
    if let Some(resolution) = &req.resolution {
        argv.push("--resolution".to_string());
        argv.push(resolution.clone());
    }
    if let Some(fps) = &req.fps {
        argv.push("--fps".to_string());
        argv.push(fps.clone());
    }
    if req.digest == Some(true) {
        argv.push("--digest".to_string());
    }
    if let Some(digest_order) = &req.digest_order {
        argv.push("--digest-order".to_string());
        argv.push(digest_order.clone());
    }
    if let Some(digest_name) = &req.digest_name {
        argv.push("--digest-name".to_string());
        argv.push(digest_name.clone());
    }
    if req.keep_clips == Some(true) {
        argv.push("--keep-clips".to_string());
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
#[derive(Debug, serde::Serialize, specta::Type)]
pub struct ClipsResult {
    pub success: u32,
    pub failure: u32,
    pub skipped: u32,
    pub cancelled: bool,
    pub output_paths: Vec<String>,
}


fn clips_output_dir_for_tracking(req: &StartClipsRequest, cwd: Option<&Path>) -> Option<PathBuf> {
    if let Some(dir) = &req.output_dir {
        return is_absolute_output_dir(dir).then(|| PathBuf::from(dir));
    }
    if req.metadata_path.is_empty() {
        return None;
    }
    let meta = Path::new(&req.metadata_path);
    let abs_meta = if meta.is_absolute() {
        meta.to_path_buf()
    } else {
        cwd?.join(meta)
    };
    abs_meta
        .is_absolute()
        .then(|| abs_meta.parent().filter(|p| !p.as_os_str().is_empty()).map(|p| p.join("clips")))
        .flatten()
}

fn clips_exit_error(code: Option<i32>, cli_error: Option<&str>, stderr_tail: &[u8]) -> AppError {
    cli_exit_error("clips", code, cli_error, stderr_tail)
}

/// 判断点 2 (a): `--event-index` は `--rank` / `--top` と併用可 (同じ N の
/// 計画から、そのイベントを含むクリップを rank 番号のまま 1 本切る)。
/// `--window` との排他は CLI が exit 5 で拒否する。
fn validate_start_clips_request(req: &StartClipsRequest) -> Result<(), AppError> {
    if let Some(dir) = &req.output_dir {
        require_absolute_output_dir(dir)?;
    }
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
pub async fn start_clips(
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
    cmd.stdin(std::process::Stdio::null())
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
    let partial_paths = new_tracked_partials();
    let allowed_dir = clips_output_dir_for_tracking(&req, cmd_spec.cwd.as_deref());
    let (reader_done_guard, reader_done_rx) = new_reader_done();
    let tracked = TrackedChild {
        child,
        #[cfg(windows)]
        job,
        #[cfg(unix)]
        process_group,
        partial_paths: Arc::clone(&partial_paths),
        reader_done: Some(reader_done_rx),
    };
    let tracked_id = track_child(tracked).await;

    let mut summary: Option<(u32, u32, u32, bool)> = None;
    let mut output_paths: Vec<String> = Vec::new();
    let mut cli_error: Option<String> = None;
    if let Some(stdout) = stdout {
        // #656 -- Native Rust CLI always emits UTF-8; keep lossy UTF-8 decoding
        // defensively in case a wrapper/legacy launcher emits non-UTF-8 bytes.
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
                                    hint: None,
                                    fallback_from: None,
                                },
                            );
                        }
                        ClipsLine::Event(WireEvent::Partial { match_index, path }) => {
                            if let Some(dir) = &allowed_dir {
                                register_tracked_partial(&partial_paths, match_index, &path, dir);
                            }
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
                                    hint: None,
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
                            clear_tracked_partial(&partial_paths, match_index);
                            output_paths.push(output_path);
                            let _ = app.emit(
                                "clips-progress",
                                ExportProgress {
                                    match_index,
                                    percent: 100.0,
                                    stage: "done".to_string(),
                                    message: None,
                                    hint: None,
                                    fallback_from: None,
                                },
                            );
                        }
                        ClipsLine::Event(WireEvent::Error {
                            match_index,
                            error_kind,
                            error_message,
                            error_hint,
                        }) => {
                            // Keep Stage 2 (match_index 0) partials tracked so `!status.success()`
                            // retries removing a locked `.part.txt` / `.part.mp4` on exit.
                            if match_index != 0 {
                                clear_tracked_partial(&partial_paths, match_index);
                            }
                            let (message, hint) = format_wire_error(
                                &error_kind,
                                &error_message,
                                error_hint.as_deref(),
                            );
                            let _ = app.emit(
                                "clips-progress",
                                ExportProgress {
                                    match_index,
                                    percent: 0.0,
                                    stage: "error".to_string(),
                                    message: Some(message),
                                    hint,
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

    drop(reader_done_guard);
    let mut child = match untrack_child(tracked_id).await {
        Some(c) => c,
        None => {
            cleanup_tracked_partials(drain_tracked_partials(&partial_paths)).await;
            return Err(
                AppError::new("subprocess.cancelled", "clips cancelled").with_default_hint()
            );
        }
    };
    let status = child.wait().await.map_err(|e| {
        AppError::new("subprocess.wait_failed", format!("start_clips wait: {}", e))
            .with_default_hint()
    })?;
    if !status.success() {
        cleanup_tracked_partials(drain_tracked_partials(&partial_paths)).await;
    }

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
            resolution: None,
            fps: None,
            digest: None,
            digest_order: None,
            digest_name: None,
            keep_clips: None,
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
            resolution: Some("1080x1920".into()),
            fps: Some("30".into()),
            digest: Some(true),
            digest_order: Some("score".into()),
            digest_name: Some("out_{resolution}.mp4".into()),
            keep_clips: Some(true),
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
            .any(|w| w[0] == "--resolution" && w[1] == "1080x1920"));
        assert!(argv.windows(2).any(|w| w[0] == "--fps" && w[1] == "30"));
        assert!(argv.contains(&"--digest".to_string()));
        assert!(argv
            .windows(2)
            .any(|w| w[0] == "--digest-order" && w[1] == "score"));
        assert!(argv
            .windows(2)
            .any(|w| w[0] == "--digest-name" && w[1] == "out_{resolution}.mp4"));
        assert!(argv.contains(&"--keep-clips".to_string()));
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
    fn parses_partial_line_as_wire_event() {
        let line = r#"{"type":"partial","match_index":2,"path":"C:/out/clips/.allaganeye-part.clip.012345abcdef.part.mp4"}"#;
        match parse_clips_line(line) {
            ClipsLine::Event(WireEvent::Partial { match_index, path }) => {
                assert_eq!(match_index, 2);
                assert!(path.ends_with(".allaganeye-part.clip.012345abcdef.part.mp4"));
            }
            other => panic!("expected Partial, got {:?}", other),
        }
    }

    #[test]
    fn clips_output_dir_for_tracking_validates_absolute_and_cwd() {
        let (abs_meta, abs_clips, abs_out, abs_cwd) = if cfg!(windows) {
            ("C:/x/metadata.json", "C:/x/clips", "D:/custom", "C:/work")
        } else {
            ("/x/metadata.json", "/x/clips", "/custom", "/work")
        };
        let mut req = base_request();
        req.metadata_path = abs_meta.into();
        assert_eq!(clips_output_dir_for_tracking(&req, None), Some(PathBuf::from(abs_clips)));
        req.output_dir = Some(abs_out.into());
        assert_eq!(clips_output_dir_for_tracking(&req, None), Some(PathBuf::from(abs_out)));
        req.output_dir = Some(String::new());
        assert_eq!(clips_output_dir_for_tracking(&req, None), None);
        assert_eq!(validate_start_clips_request(&req).unwrap_err().code, "validation.path_not_absolute");
        req.output_dir = Some("rel/out".into());
        assert_eq!(validate_start_clips_request(&req).unwrap_err().code, "validation.path_not_absolute");

        let mut rel = base_request();
        rel.metadata_path = "metadata.json".into();
        assert_eq!(clips_output_dir_for_tracking(&rel, None), None);
        assert_eq!(
            clips_output_dir_for_tracking(&rel, Some(Path::new(abs_cwd))),
            Some(Path::new(abs_cwd).join("clips"))
        );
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

    #[test]
    fn request_deserializes_digest_and_video_options_camel_case() {
        let minimal: StartClipsRequest =
            serde_json::from_str(r#"{"metadataPath":"m.json"}"#).expect("deserialize minimal");
        assert!(minimal.resolution.is_none());
        assert!(minimal.fps.is_none());
        assert!(minimal.digest.is_none());
        assert!(minimal.digest_order.is_none());
        assert!(minimal.digest_name.is_none());
        assert!(minimal.keep_clips.is_none());

        let full: StartClipsRequest = serde_json::from_str(
            r#"{"metadataPath":"m.json","resolution":"720p","fps":"60","digest":true,"digestOrder":"chronological","digestName":"d.mp4","keepClips":true}"#,
        )
        .expect("deserialize full");
        assert_eq!(full.resolution.as_deref(), Some("720p"));
        assert_eq!(full.fps.as_deref(), Some("60"));
        assert_eq!(full.digest, Some(true));
        assert_eq!(full.digest_order.as_deref(), Some("chronological"));
        assert_eq!(full.digest_name.as_deref(), Some("d.mp4"));
        assert_eq!(full.keep_clips, Some(true));
    }

    #[test]
    fn argv_omits_false_digest_and_keep_clips_flags_and_passes_exclusion_values() {
        let mut req = base_request();
        req.digest = Some(false);
        req.keep_clips = Some(false);
        req.digest_order = Some("score".into());
        req.digest_name = Some("d.mp4".into());
        let argv = build_clips_argv(&req);
        assert!(!argv.iter().any(|a| a == "--digest"));
        assert!(!argv.iter().any(|a| a == "--keep-clips"));
        // Pass through explicit values so CLI fail-closed exit 5 enforces exclusion rules.
        assert!(argv
            .windows(2)
            .any(|w| w[0] == "--digest-order" && w[1] == "score"));
        assert!(argv
            .windows(2)
            .any(|w| w[0] == "--digest-name" && w[1] == "d.mp4"));
    }

    #[test]
    fn parses_stage2_digest_wire_events_with_match_index_zero() {
        match parse_clips_line(
            r#"{"type":"progress","match_index":0,"percent":55.0,"stage":"concat"}"#,
        ) {
            ClipsLine::Event(WireEvent::Progress {
                match_index,
                percent,
                stage,
            }) => {
                assert_eq!(match_index, 0);
                assert!((percent - 55.0).abs() < 1e-9);
                assert_eq!(stage, "concat");
            }
            other => panic!("expected Progress, got {:?}", other),
        }
        match parse_clips_line(
            r#"{"type":"result","match_index":0,"output_path":"C:/out/digest.mp4","duration_ms":900,"encoder_used":"concat_copy"}"#,
        ) {
            ClipsLine::Event(WireEvent::Result {
                match_index,
                output_path,
                ..
            }) => {
                assert_eq!(match_index, 0);
                assert_eq!(output_path, "C:/out/digest.mp4");
            }
            other => panic!("expected Result, got {:?}", other),
        }
        match parse_clips_line(
            r#"{"type":"error","match_index":0,"error_kind":"output.locked","error_message":"locked","error_hint":null}"#,
        ) {
            ClipsLine::Event(WireEvent::Error {
                match_index,
                error_kind,
                error_message,
                ..
            }) => {
                assert_eq!(match_index, 0);
                assert_eq!(error_kind, "output.locked");
                assert_eq!(error_message, "locked");
            }
            other => panic!("expected Error, got {:?}", other),
        }
        for name in [
            ".allaganeye-part.digest-list.012345abcdef.part.txt",
            ".allaganeye-part.digest.012345abcdef.part.mp4",
        ] {
            let line = format!(
                r#"{{"type":"partial","match_index":0,"path":"C:/out/{}"}}"#,
                name
            );
            match parse_clips_line(&line) {
                ClipsLine::Event(WireEvent::Partial { match_index, path }) => {
                    assert_eq!(match_index, 0);
                    assert!(path.ends_with(name));
                }
                other => panic!("expected Partial, got {:?}", other),
            }
        }
    }

    #[tokio::test]
    async fn tracked_partials_delete_both_digest_list_and_mp4_under_match_index_zero() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let list_path = dir
            .path()
            .join(".allaganeye-part.digest-list.012345abcdef.part.txt");
        let mp4_path = dir
            .path()
            .join(".allaganeye-part.digest.012345abcdef.part.mp4");
        std::fs::write(&list_path, "file './seg.mp4'\n").expect("write list");
        std::fs::write(&mp4_path, b"partial").expect("write mp4");

        let partials = new_tracked_partials();
        assert!(register_tracked_partial(
            &partials,
            0,
            list_path.to_str().unwrap(),
            dir.path()
        ));
        assert!(register_tracked_partial(
            &partials,
            0,
            mp4_path.to_str().unwrap(),
            dir.path()
        ));

        let drained = drain_tracked_partials(&partials);
        assert_eq!(drained.len(), 2);
        cleanup_tracked_partials(drained).await;
        assert!(!list_path.exists());
        assert!(!mp4_path.exists());
    }
}
