use std::path::PathBuf;
use std::sync::Arc;

use tauri::Emitter;

use super::{
    cli_exit_error, format_wire_error, parse_planning_error_message, parse_wire_event,
    require_absolute_output_dir, resolve_allaganeye_command, ExportProgress, ExportSummary,
    WireEvent,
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

/// #893 -- Request payload for the `start_minimap` Tauri command.
#[derive(serde::Deserialize, specta::Type)]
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
#[derive(serde::Serialize, Clone, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RegionPx {
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
}

/// #893 -- Single proposal returned by `detect_minimap_regions`.
#[derive(serde::Serialize, Clone, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct MinimapProposal {
    pub match_index: u32,
    pub region: Option<RegionPx>,
    pub confidence: f64,
    pub scattered: bool,
}

/// #893 -- Request payload for `detect_minimap_regions`.
#[derive(serde::Deserialize, specta::Type)]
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


/// #893 -- Launch `allaganeye minimap <path> --json …` as a child process and
/// stream `minimap-progress` events to the frontend until the process exits.
/// Metadata is passed by path (not stdin), so the command works with on-disk
/// metadata.json without loading the full JSON into Rust memory.
/// CLI exit 6 (CAS mtime conflict) is mapped to `AppError("state.mtime_conflict")`
/// so the frontend can reuse `ConflictModal` (#514 pattern).
#[tauri::command]
pub async fn start_minimap(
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
    cmd.stdin(std::process::Stdio::null())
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
    let partial_paths = new_tracked_partials();
    let allowed_dir = PathBuf::from(&req.output_dir);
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

    let mut summary_capture: Option<ExportSummary> = None;
    let mut planning_error: Option<String> = None;
    if let Some(stdout) = stdout {
        // #761 / #656 -- Native Rust CLI always emits UTF-8; keep defensive
        // byte-level read with lossy UTF-8 decode for stray non-UTF-8 bytes.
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
                                    hint: None,
                                    fallback_from: None,
                                },
                            );
                        }
                        Some(WireEvent::Partial { match_index, path }) => {
                            register_tracked_partial(&partial_paths, match_index, &path, &allowed_dir);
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
                                    hint: None,
                                    fallback_from: Some(format!(
                                        "{} -> {}",
                                        fallback_from, fallback_to
                                    )),
                                },
                            );
                        }
                        Some(WireEvent::Result { match_index, .. }) => {
                            clear_tracked_partial(&partial_paths, match_index);
                            let _ = app.emit(
                                "minimap-progress",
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
                        Some(WireEvent::Error {
                            match_index,
                            error_kind,
                            error_message,
                            error_hint,
                        }) => {
                            clear_tracked_partial(&partial_paths, match_index);
                            let (message, hint) = format_wire_error(
                                &error_kind,
                                &error_message,
                                error_hint.as_deref(),
                            );
                            let _ = app.emit(
                                "minimap-progress",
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

    drop(reader_done_guard);
    let mut child = match untrack_child(tracked_id).await {
        Some(c) => c,
        None => {
            cleanup_tracked_partials(drain_tracked_partials(&partial_paths)).await;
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
    if !status.success() {
        cleanup_tracked_partials(drain_tracked_partials(&partial_paths)).await;
    }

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
pub async fn detect_minimap_regions(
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
    cmd.stdin(std::process::Stdio::null())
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
        partial_paths: new_tracked_partials(),
        reader_done: None,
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

#[cfg(test)]
mod tests {
    use super::*;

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
