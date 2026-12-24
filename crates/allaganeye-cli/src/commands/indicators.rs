//! `allaganeye indicators` CLI command (#1106 item 9).
//!
//! Port of `allaganeye/commands/indicators.py`.

use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use allaganeye_core::detection::format::format_hms;
use allaganeye_core::detection::metadata_writer::{
    file_mtime_ms, read_metadata, resolve_source_path, write_metadata_atomic,
};
use allaganeye_core::error::{AllaganEyeError, ErrorKind, Result};
use allaganeye_core::highlights::scoring::DEFAULT_WINDOW_SECONDS;
use allaganeye_core::highlights::selection::highlight_payloads;
use allaganeye_core::video::probe::{probe_video, ProbeResult};
use serde_json::{json, Map, Value};

use crate::commands::indicator_stage::{
    detect_indicator_events, DetectStageOptions, IndicatorRun, StageNotice, DEFAULT_INTERVAL,
    INDICATOR_STATUS_DETECTED, MIN_INTERVAL, PROGRESS_STEP_SECONDS,
};
use crate::error_report::{install_cancel_flag, writeln_tolerant};

static STAGING_SEQ: AtomicU64 = AtomicU64::new(0);

/// Options for `allaganeye indicators`.
#[derive(Debug, Clone)]
pub struct IndicatorsOptions {
    pub metadata_path: PathBuf,
    pub output: Option<PathBuf>,
    pub json_mode: bool,
    pub interval: f64,
    pub recalibrate: bool,
    pub write: bool,
    pub expected_mtime: Option<i64>,
    pub region: Option<String>,
    pub gpu: bool,
}

impl Default for IndicatorsOptions {
    fn default() -> Self {
        Self {
            metadata_path: PathBuf::new(),
            output: None,
            json_mode: false,
            interval: DEFAULT_INTERVAL,
            recalibrate: false,
            write: true,
            expected_mtime: None,
            region: None,
            gpu: false,
        }
    }
}

/// JSON report body written to `-o` and emitted as the final `--json` `complete` line.
#[derive(Debug, Clone, PartialEq)]
pub struct IndicatorReport {
    pub layout: Value,
    pub events: Vec<Value>,
    pub metadata_path: PathBuf,
    pub recalibrated: bool,
}

impl IndicatorReport {
    pub fn to_payload(&self) -> Value {
        json!({
            "metadata": self.metadata_path.to_string_lossy(),
            "layout": self.layout,
            "recalibrated": self.recalibrated,
            "events": self.events,
        })
    }
}

/// Parse `--region X,Y,W,H` into four finite numbers (exit 5 on error).
pub fn parse_region_f64(value: Option<&str>) -> Result<Option<(f64, f64, f64, f64)>> {
    let Some(raw) = value else {
        return Ok(None);
    };
    let parts: Vec<&str> = raw.split(',').collect();
    if parts.len() != 4 {
        return Err(AllaganEyeError::config_validation(format!(
            "--region must be X,Y,W,H (4 comma-separated numbers), got '{raw}'"
        )));
    }
    let mut nums = [0.0f64; 4];
    for (i, part) in parts.iter().enumerate() {
        let v = part.trim().parse::<f64>().map_err(|_| {
            AllaganEyeError::config_validation(format!(
                "--region must contain numbers, got '{raw}'"
            ))
        })?;
        nums[i] = v;
    }
    Ok(Some((nums[0], nums[1], nums[2], nums[3])))
}

fn metadata_staging_path(metadata_path: &Path) -> PathBuf {
    let mut os = metadata_path.as_os_str().to_os_string();
    os.push(".tmp");
    PathBuf::from(os)
}

fn metadata_backup_path(metadata_path: &Path) -> PathBuf {
    metadata_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.join("metadata.original.json"))
        .unwrap_or_else(|| PathBuf::from("metadata.original.json"))
}

fn lexical_abspath(path: &Path) -> PathBuf {
    let base = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(path)
    };
    let mut out = PathBuf::new();
    for comp in base.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn same_path(left: &Path, right: &Path) -> bool {
    if let (Ok(cl), Ok(cr)) = (fs::canonicalize(left), fs::canonicalize(right)) {
        if cl == cr {
            return true;
        }
    }
    let al = lexical_abspath(left);
    let ar = lexical_abspath(right);
    if cfg!(windows) {
        if al.to_string_lossy().eq_ignore_ascii_case(&ar.to_string_lossy()) {
            return true;
        }
    } else if al == ar {
        return true;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let (Ok(ml), Ok(mr)) = (fs::metadata(left), fs::metadata(right)) {
            if ml.dev() == mr.dev() && ml.ino() == mr.ino() {
                return true;
            }
        }
    }
    false
}

/// Reject `-o` paths that alias protected inputs (metadata, source video, staging, GUI backup).
pub fn reject_output_aliasing_inputs(
    output: Option<&Path>,
    metadata_path: &Path,
    source: &Path,
) -> Result<()> {
    let Some(out_path) = output else {
        return Ok(());
    };
    if out_path.exists() && out_path.is_dir() {
        return Err(AllaganEyeError::config_validation(format!(
            "-o must be a file path, but {} is a directory",
            out_path.display()
        )));
    }
    let staging = metadata_staging_path(metadata_path);
    let backup = metadata_backup_path(metadata_path);
    let protected: [(&str, &Path); 4] = [
        ("metadata.json", metadata_path),
        ("source video", source),
        ("metadata write staging file", &staging),
        ("GUI restore backup", &backup),
    ];
    for (label, other) in protected {
        if same_path(out_path, other) {
            return Err(AllaganEyeError::config_validation(format!(
                "-o must not point at the {label} ({}); choose a separate output path",
                other.display()
            )));
        }
    }
    Ok(())
}

/// Reject `metadata.json.tmp` if it aliases the source video or GUI restore backup.
pub fn reject_staging_aliasing_protected(metadata_path: &Path, source: &Path) -> Result<()> {
    let staging = metadata_staging_path(metadata_path);
    let backup = metadata_backup_path(metadata_path);
    for (label, other) in [("source video", source), ("GUI restore backup", &backup)] {
        if same_path(&staging, other) {
            return Err(AllaganEyeError::config_validation(format!(
                "metadata write staging file {} points at the {label} ({}); remove it before writing metadata",
                staging.display(),
                other.display(),
            )));
        }
    }
    Ok(())
}

/// Default mtime CAS guard matching `allaganeye/commands/indicators.py:_guard_mtime`.
pub fn guard_mtime(metadata_path: &Path, expected_mtime: Option<i64>) -> Result<()> {
    let Some(expected) = expected_mtime else {
        return Ok(());
    };
    let current = file_mtime_ms(metadata_path)
        .map(|v| v as i64)
        .unwrap_or(-1);
    if current != expected {
        return Err(AllaganEyeError::metadata_conflict(format!(
            "metadata.json changed on disk (expected mtime {expected}, got {current}); re-run without --expected-mtime to accept the new file"
        )));
    }
    Ok(())
}

struct StagingGuard {
    path: Option<PathBuf>,
}

impl StagingGuard {
    fn create(output: &Path, payload: &Value) -> Result<Self> {
        let parent = output
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent).map_err(|e| {
            AllaganEyeError::general(format!(
                "Cannot prepare the report path {}: {e}",
                output.display()
            ))
        })?;
        let base_name = output
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("report.json");
        let pid = std::process::id();
        let mut last_err = None;
        for _ in 0..32 {
            let seq = STAGING_SEQ.fetch_add(1, Ordering::Relaxed);
            let candidate = parent.join(format!("{base_name}.{pid}.{seq}.tmp"));
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&candidate)
            {
                Ok(mut file) => {
                    let guard = Self {
                        path: Some(candidate),
                    };
                    let serialized = serde_json::to_string_pretty(payload)
                        .map_err(|e| AllaganEyeError::general(e.to_string()))?;
                    file.write_all(serialized.as_bytes())
                        .and_then(|()| file.write_all(b"\n"))
                        .map_err(|e| {
                            AllaganEyeError::general(format!(
                                "Cannot write the report to {}: {e}",
                                output.display()
                            ))
                        })?;
                    return Ok(guard);
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    last_err = Some(e);
                    continue;
                }
                Err(e) => {
                    return Err(AllaganEyeError::general(format!(
                        "Cannot prepare the report path {}: {e}",
                        output.display()
                    )));
                }
            }
        }
        Err(AllaganEyeError::general(format!(
            "Cannot prepare the report path {}: {}",
            output.display(),
            last_err
                .map(|e| e.to_string())
                .unwrap_or_else(|| "could not allocate staging file".into())
        )))
    }

    fn publish(mut self, output: &Path) -> Result<()> {
        let staging = self.path.take().expect("staging path present");
        if let Err(e) = fs::rename(&staging, output) {
            let _ = fs::remove_file(&staging);
            return Err(AllaganEyeError::general(format!(
                "Cannot write the report to {}: {e}",
                output.display()
            )));
        }
        Ok(())
    }
}

impl Drop for StagingGuard {
    fn drop(&mut self) {
        if let Some(p) = self.path.take() {
            let _ = fs::remove_file(p);
        }
    }
}

fn finite_non_bool_f64(v: Option<&Value>) -> Option<f64> {
    let val = v?;
    if val.is_boolean() {
        return None;
    }
    let f = val.as_f64()?;
    f.is_finite().then_some(f)
}

fn round2_key(ts: f64) -> i64 {
    (ts * 100.0).round_ties_even() as i64
}

/// Preserve user `clip_start` / `clip_end` overrides on matching `(signal_id, round(timestamp, 2))` (#1139).
pub fn with_clip_overrides(events: &[Value], previous: Option<&Value>) -> Vec<Value> {
    let Some(prev_arr) = previous.and_then(Value::as_array) else {
        return events.to_vec();
    };
    let mut saved: HashMap<(String, i64), (f64, f64)> = HashMap::new();
    for old in prev_arr {
        let Some(obj) = old.as_object() else {
            continue;
        };
        let Some(signal_id) = obj.get("signal_id").and_then(Value::as_str) else {
            continue;
        };
        let Some(ts) = finite_non_bool_f64(obj.get("timestamp")) else {
            continue;
        };
        let Some(cs) = finite_non_bool_f64(obj.get("clip_start")) else {
            continue;
        };
        let Some(ce) = finite_non_bool_f64(obj.get("clip_end")) else {
            continue;
        };
        if ce <= cs {
            continue;
        }
        saved.insert((signal_id.to_string(), round2_key(ts)), (cs, ce));
    }
    if saved.is_empty() {
        return events.to_vec();
    }
    events
        .iter()
        .map(|ev| {
            let Some(obj) = ev.as_object() else {
                return ev.clone();
            };
            let sig = obj
                .get("signal_id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let ts = finite_non_bool_f64(obj.get("timestamp")).unwrap_or(0.0);
            if let Some(&(cs, ce)) = saved.get(&(sig, round2_key(ts))) {
                let mut merged = obj.clone();
                merged.insert("clip_start".into(), json!(cs));
                merged.insert("clip_end".into(), json!(ce));
                Value::Object(merged)
            } else {
                ev.clone()
            }
        })
        .collect()
}

/// Format human-readable summary on stdout (`--json` skips this).
pub fn print_summary(
    out: &mut impl Write,
    report: &IndicatorReport,
    wrote_metadata: bool,
    output: Option<&Path>,
) {
    let ko = report
        .events
        .iter()
        .filter(|e| e.get("signal_id").and_then(Value::as_str) == Some("ko_indicator"))
        .count();
    let assist = report
        .events
        .iter()
        .filter(|e| e.get("signal_id").and_then(Value::as_str) == Some("assist_indicator"))
        .count();
    let _ = writeln_tolerant(
        out,
        &format!(
            "KO: {ko} / ASSIST: {assist} ({} intervals)",
            report.events.len()
        ),
    );
    for event in &report.events {
        let sig = event
            .get("signal_id")
            .and_then(Value::as_str)
            .unwrap_or("unknown");
        let label = match sig {
            "ko_indicator" => "KO",
            "assist_indicator" => "ASSIST",
            other => other,
        };
        let ts = event
            .get("timestamp")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let end = event.get("end").and_then(Value::as_f64).unwrap_or(0.0);
        let score = event.get("score").and_then(Value::as_f64).unwrap_or(0.0);
        let where_s = match event.get("match_index").and_then(Value::as_i64) {
            Some(m) => format!("match {m}"),
            None => "outside matches".to_string(),
        };
        let _ = writeln_tolerant(
            out,
            &format!(
                "  {} - {}  {label:6} score={score:.2}  ({where_s})",
                format_hms(ts),
                format_hms(end),
            ),
        );
    }
    if let Some(out_path) = output {
        let _ = writeln_tolerant(out, &format!("events written to {}", out_path.display()));
    }
    if wrote_metadata {
        let _ = writeln_tolerant(
            out,
            &format!(
                "indicator_layout and events written to {}",
                report.metadata_path.display()
            ),
        );
    }
}

/// Run `allaganeye indicators` using live `probe_video`, `detect_indicator_events`, and CAS guard.
pub fn run_indicators(
    opts: &IndicatorsOptions,
    out: &mut (impl Write + Send),
    err: &mut (impl Write + Send),
) -> u8 {
    let cancel = install_cancel_flag();
    run_indicators_with(
        opts,
        out,
        err,
        cancel.as_ref(),
        probe_video,
        guard_mtime,
        |source, payload, stage_opts, notice, progress, stop| {
            detect_indicator_events(source, payload, stage_opts, notice, progress, Some(stop))
        },
    )
}

/// Core `indicators` execution with injectable probe, CAS guard, and detection stage.
pub fn run_indicators_with<P, G, S>(
    opts: &IndicatorsOptions,
    out: &mut (impl Write + Send),
    err: &mut (impl Write + Send),
    cancel_flag: &AtomicBool,
    probe_fn: P,
    mut guard_fn: G,
    stage_fn: S,
) -> u8
where
    P: FnOnce(&Path) -> Result<ProbeResult>,
    G: FnMut(&Path, Option<i64>) -> Result<()>,
    S: FnOnce(
        &Path,
        &Map<String, Value>,
        &DetectStageOptions,
        &mut (dyn FnMut(StageNotice) + Send),
        &mut dyn FnMut(&str),
        &AtomicBool,
    ) -> Result<IndicatorRun>,
{
    let json_mode = opts.json_mode;

    let run_result: Result<IndicatorReport> = (|| {
        let region = parse_region_f64(opts.region.as_deref())?;
        if !opts.interval.is_finite() {
            return Err(AllaganEyeError::config_validation(format!(
                "--interval must be a finite number, got {}",
                opts.interval
            )));
        }
        if opts.interval < MIN_INTERVAL {
            return Err(AllaganEyeError::config_validation(format!(
                "--interval must be >= {MIN_INTERVAL}s (continuous KO updates arrive every 0.15-0.35s); got {}",
                opts.interval
            )));
        }

        let mut payload = read_metadata(&opts.metadata_path)?;
        let source = resolve_source_path(&payload, Some(&opts.metadata_path))?;
        reject_output_aliasing_inputs(opts.output.as_deref(), &opts.metadata_path, &source)?;
        if opts.write {
            reject_staging_aliasing_protected(&opts.metadata_path, &source)?;
        }

        let probe = probe_fn(&source)?;
        let frame_size = (probe.width as usize, probe.height as usize);
        let duration = probe.duration;

        if region.is_some() && opts.recalibrate {
            return Err(AllaganEyeError::config_validation(
                "--region and --recalibrate are mutually exclusive; --region already skips auto calibration",
            ));
        }

        let stage_opts = DetectStageOptions {
            frame_size,
            duration,
            codec: if probe.codec.is_empty() {
                None
            } else {
                Some(probe.codec)
            },
            interval: opts.interval,
            gpu: opts.gpu,
            region,
            recalibrate: opts.recalibrate,
            progress_step: PROGRESS_STEP_SECONDS,
        };

        let out_mu = std::sync::Mutex::new(&mut *out);
        let err_mu = std::sync::Mutex::new(&mut *err);

        let mut on_notice = |notice: StageNotice| match notice {
            StageNotice::Calibrating => {
                if json_mode {
                    let mut g = out_mu.lock().unwrap_or_else(|e| e.into_inner());
                    let _ = writeln_tolerant(
                        &mut **g,
                        &json!({"type": "progress", "phase": "calibrating"}).to_string(),
                    );
                    let _ = g.flush();
                }
            }
            StageNotice::Layout { layout } => {
                if json_mode {
                    let mut g = out_mu.lock().unwrap_or_else(|e| e.into_inner());
                    let _ = writeln_tolerant(
                        &mut **g,
                        &json!({"type": "progress", "phase": "scanning", "layout": layout})
                            .to_string(),
                    );
                    let _ = g.flush();
                }
            }
            StageNotice::Progress {
                processed_s,
                total_s,
                eta_s,
            } => {
                let mut update = json!({
                    "type": "progress",
                    "phase": "scanning",
                    "processed_s": processed_s,
                    "total_s": total_s,
                });
                let suffix = if let Some(eta) = eta_s {
                    update
                        .as_object_mut()
                        .expect("object")
                        .insert("eta_s".into(), json!(eta));
                    format!(" [ETA {}]", format_hms(eta))
                } else {
                    String::new()
                };
                if json_mode {
                    let mut g = out_mu.lock().unwrap_or_else(|e| e.into_inner());
                    let _ = writeln_tolerant(&mut **g, &update.to_string());
                    let _ = g.flush();
                } else {
                    let mut g = err_mu.lock().unwrap_or_else(|e| e.into_inner());
                    let _ = writeln!(&mut **g, "  scanned {processed_s:.0}s / {total_s:.0}s{suffix}");
                }
            }
        };

        let mut on_progress = |msg: &str| {
            if !json_mode {
                let mut g = err_mu.lock().unwrap_or_else(|e| e.into_inner());
                let _ = writeln!(&mut **g, "{msg}");
            }
        };

        let run = stage_fn(
            &source,
            &payload,
            &stage_opts,
            &mut on_notice,
            &mut on_progress,
            cancel_flag,
        )?;

        let report = IndicatorReport {
            layout: run.layout,
            events: run.events,
            metadata_path: opts.metadata_path.clone(),
            recalibrated: run.recalibrated,
        };

        // 1st CAS before staging `-o` so conflict never creates a report file.
        if opts.write {
            guard_fn(&opts.metadata_path, opts.expected_mtime)?;
        }

        let staged = match opts.output.as_deref() {
            Some(out_path) => Some(StagingGuard::create(out_path, &report.to_payload())?),
            None => None,
        };

        // 2nd CAS immediately before metadata write-back; StagingGuard drops temp on failure.
        if opts.write {
            guard_fn(&opts.metadata_path, opts.expected_mtime)?;
            let merged_events = with_clip_overrides(&report.events, payload.get("events"));
            let highlights =
                highlight_payloads(&merged_events, DEFAULT_WINDOW_SECONDS).unwrap_or_default();
            payload.insert("indicator_layout".into(), report.layout.clone());
            payload.insert("events".into(), Value::Array(merged_events));
            payload.insert("highlights".into(), Value::Array(highlights));
            payload.insert("indicator_status".into(), json!(INDICATOR_STATUS_DETECTED));
            write_metadata_atomic(&opts.metadata_path, &Value::Object(payload))?;
        }

        if let (Some(guard), Some(out_path)) = (staged, opts.output.as_deref()) {
            guard.publish(out_path)?;
        }

        Ok(report)
    })();

    let report = match run_result {
        Ok(r) => r,
        Err(e) => {
            if e.kind() == ErrorKind::Cancelled {
                if json_mode {
                    let _ = writeln_tolerant(
                        out,
                        &json!({"type": "error", "message": "cancelled"}).to_string(),
                    );
                    let _ = out.flush();
                } else {
                    let _ = writeln!(err, "Cancelled.");
                }
                return 130;
            }
            if json_mode {
                let _ = writeln_tolerant(
                    out,
                    &json!({"type": "error", "message": e.message()}).to_string(),
                );
                let _ = out.flush();
            } else {
                let _ = writeln!(err, "Error: {}", e.message());
            }
            return e.exit_code();
        }
    };

    if json_mode {
        let mut complete = report.to_payload();
        if let Some(obj) = complete.as_object_mut() {
            obj.insert("type".into(), json!("complete"));
            obj.insert("wrote_metadata".into(), json!(opts.write));
        }
        let _ = writeln_tolerant(out, &complete.to_string());
        let _ = out.flush();
    } else {
        print_summary(out, &report, opts.write, opts.output.as_deref());
    }
    0
}
