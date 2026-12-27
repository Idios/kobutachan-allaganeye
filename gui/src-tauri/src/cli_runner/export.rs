use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;

use tauri::Emitter;

use super::{
    cli_exit_error, format_wire_error, parse_planning_error_message, parse_wire_event,
    require_absolute_output_dir, resolve_allaganeye_command, ExportProgress, ExportSummary,
    WireEvent,
};
use crate::error::AppError;
use crate::process_tracker::{
    abandon_spawned_child, cleanup_tracked_partials, clear_tracked_partial, drain_to_bounded_tail,
    drain_tracked_partials, new_reader_done, new_tracked_partials, register_tracked_partial,
    track_child, untrack_child, TrackedChild,
};
#[cfg(unix)]
use crate::process_tracker::unix_process_group_of_child;
use crate::process_util;

/// #761 -- Encoder slot returned from Python `allaganeye encoder-slots`.
///
/// `encoder_kind` is the title-cased enum variant name (`"Nvenc"`,
/// `"Libx264"`, `"Qsv"`, `"Amf"`) that the frontend renders as the
/// encoder badge ("NVENC x3" etc.).
#[derive(Debug, serde::Serialize, serde::Deserialize, specta::Type)]
pub struct EncoderSlotJson {
    pub slot_index: u32,
    pub encoder_kind: String,
    pub display_label: String,
}

/// #761 -- Request shape for `enumerate_h264_encoders`. Frontend supplies
/// the metadata.json `system_info` slice.
#[derive(Debug, serde::Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct EnumerateEncodersRequest {
    pub vendors: Vec<String>,
    pub preference: Vec<String>,
    pub gpu_models: Vec<String>,
}

/// #761 -- Spawn `allaganeye encoder-slots --vendors=... \
/// --preference=... --gpu-models=...` and parse the JSON array on stdout.
#[tauri::command]
pub async fn enumerate_h264_encoders(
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


/// #761 -- Request shape for `start_export` Tauri command.
#[derive(Debug, serde::Deserialize, specta::Type)]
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
pub async fn start_export(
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
    cmd.stdin(std::process::Stdio::piped())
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
                                "export-progress",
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
                                "export-progress",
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
                                "export-progress",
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
                                "export-progress",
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
mod export_argv_tests {
    use super::*;

    #[cfg(windows)]
    const TEST_ABS_OUT_DIR: &str = "C:/out";
    #[cfg(not(windows))]
    const TEST_ABS_OUT_DIR: &str = "/tmp/out";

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

}
