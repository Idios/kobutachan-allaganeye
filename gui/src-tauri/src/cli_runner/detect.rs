use std::fs;
use std::path::PathBuf;
use std::process::Stdio;

use serde::{Deserialize, Serialize};
use tauri::Emitter;
use tokio::io::{AsyncBufReadExt, BufReader};

use super::resolve_allaganeye_command;
use crate::error::AppError;
use crate::process_tracker::{
    abandon_spawned_child, drain_to_bounded_tail, track_child, untrack_child, TrackedChild,
};
#[cfg(unix)]
use crate::process_tracker::unix_process_group_of_child;
use crate::process_util;

/// #569 -- detect command parameters surfaced from the GUI's drop screen.
///
/// All fields are optional so the frontend can pass only the controls
/// the user adjusted; missing values are translated into "use the CLI
/// default" by leaving the corresponding `--option` off the argv.
#[derive(Debug, Default, Deserialize, specta::Type)]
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
#[derive(Debug, Clone, Serialize, specta::Type)]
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
pub async fn start_detect(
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
    fn start_detect_delegates_stderr_drain_to_bounded_helper() {
        let src = include_str!("detect.rs");
        let start = src
            .find("async fn start_detect(")
            .expect("start_detect must exist");
        let rest = &src[start + "async fn start_detect(".len()..];
        let end = rest.find("\n#[cfg(test)]").unwrap_or(rest.len());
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
}
