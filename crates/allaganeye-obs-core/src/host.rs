//! `ObsHost` abstraction decoupling `SessionManager` from real processes and integrity checks.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use allaganeye_core::integrity::{
    check_install_dir_with_log_root, IntegrityErrorPayload, INTEGRITY_SKIP_ENV,
};
use allaganeye_core::pipeline::metadata::{build_system_info, build_system_info_with, SystemInfoPayload};
use allaganeye_core::system_info::probe_gpu_vendors;
use allaganeye_core::video::probe::{probe_video_with_bin, ProbeResult};
use serde::{Deserialize, Serialize};

use crate::detector::LiveMatchBoundary;

#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
#[cfg(windows)]
const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;

pub const DEFAULT_DEBOUNCE_DURATION: Duration = Duration::from_secs(3);
pub const MAX_CAPTURED_PROPOSALS: usize = 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MinimapProposalRegion {
    pub match_index: usize,
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CliStepOutcome {
    pub exit_code: i32,
    pub minimap_proposals: Vec<MinimapProposalRegion>,
}

impl CliStepOutcome {
    pub fn from_code(exit_code: i32) -> Self {
        Self {
            exit_code,
            minimap_proposals: Vec::new(),
        }
    }
}

/// Parse a validated minimap `proposal` NDJSON event (`region != null`, `x/y >= 0`, `w/h >= 16`).
pub fn parse_minimap_proposal_value(val: &serde_json::Value) -> Option<MinimapProposalRegion> {
    if val.get("type")?.as_str()? != "proposal" {
        return None;
    }
    let match_index = usize::try_from(val.get("match_index")?.as_u64()?).ok()?;
    let reg = val.get("region")?.as_object()?;
    let x = reg.get("x")?.as_i64()?;
    let y = reg.get("y")?.as_i64()?;
    let w = reg.get("w")?.as_i64()?;
    let h = reg.get("h")?.as_i64()?;
    if x < 0 || y < 0 || w < 16 || h < 16 {
        return None;
    }
    x.checked_add(w)?;
    y.checked_add(h)?;
    Some(MinimapProposalRegion {
        match_index,
        x,
        y,
        w,
        h,
    })
}

/// Grouped minimap crop batch: `((x, y, w, h), sorted_unique_match_indexes)`.
pub type MinimapCropBatch = ((i64, i64, i64, i64), Vec<usize>);

/// Group deduplicated `match_index` values by exact `(x, y, w, h)` crop rectangle.
///
/// If a corrupt stream repeats the same `match_index`, the first occurrence wins.
pub fn group_minimap_crop_batches(proposals: &[MinimapProposalRegion]) -> Vec<MinimapCropBatch> {
    let mut seen_matches = BTreeSet::new();
    let mut by_region: BTreeMap<(i64, i64, i64, i64), BTreeSet<usize>> = BTreeMap::new();
    for p in proposals {
        if !seen_matches.insert(p.match_index) {
            continue;
        }
        by_region
            .entry((p.x, p.y, p.w, p.h))
            .or_default()
            .insert(p.match_index);
    }
    by_region
        .into_iter()
        .map(|(rect, set)| (rect, set.into_iter().collect()))
        .collect()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BundledTools {
    pub plugin_dir: PathBuf,
    pub allaganeye_bin: PathBuf,
    pub bundled_allaganeye_found: bool,
    pub ffmpeg_dir: Option<PathBuf>,
    pub ffmpeg_bin: PathBuf,
    pub ffprobe_bin: PathBuf,
    pub bundled_ffmpeg_found: bool,
}

impl BundledTools {
    pub fn with_cli_override(mut self, bin: PathBuf) -> Self {
        self.bundled_allaganeye_found = bin.is_file();
        self.allaganeye_bin = bin;
        self
    }
}

pub fn resolve_bundled_tools(plugin_dir: &Path) -> BundledTools {
    let ext = if cfg!(windows) { ".exe" } else { "" };
    let pick = |dir: &Path, stem: &str| {
        let name = format!("{stem}{ext}");
        let p = dir.join(&name);
        (
            p.is_file(),
            if p.is_file() { p } else { PathBuf::from(name) },
        )
    };
    let (cli_ok, allaganeye_bin) = pick(plugin_dir, "allaganeye");
    let ff_dir = plugin_dir.join("ffmpeg");
    let (f_ok, bundled_ff) = pick(&ff_dir, "ffmpeg");
    let (p_ok, bundled_fp) = pick(&ff_dir, "ffprobe");
    let ff_ok = f_ok && p_ok;
    BundledTools {
        plugin_dir: plugin_dir.to_path_buf(),
        allaganeye_bin,
        bundled_allaganeye_found: cli_ok,
        ffmpeg_dir: ff_ok.then_some(ff_dir),
        ffmpeg_bin: if ff_ok {
            bundled_ff
        } else {
            PathBuf::from(format!("ffmpeg{ext}"))
        },
        ffprobe_bin: if ff_ok {
            bundled_fp
        } else {
            PathBuf::from(format!("ffprobe{ext}"))
        },
        bundled_ffmpeg_found: ff_ok,
    }
}

#[derive(Debug, Default)]
pub struct JobCancellation {
    cancelled: AtomicBool,
    active_child: Mutex<Option<Child>>,
}

impl JobCancellation {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    /// Track a newly spawned child; kills it immediately and returns `false` if already cancelled.
    pub fn set_child(&self, mut child: Child) -> bool {
        let mut g = self.active_child.lock().unwrap_or_else(|e| e.into_inner());
        if self.cancelled.load(Ordering::SeqCst) {
            let _ = child.kill();
            let _ = child.wait();
            return false;
        }
        *g = Some(child);
        true
    }

    pub fn take_child(&self) -> Option<Child> {
        self.active_child
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        if let Some(mut child) = self.take_child() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[derive(Debug, Clone)]
pub struct CliRunSpec {
    pub args: Vec<OsString>,
    pub phase: String,
    pub pct_start: u32,
    pub pct_end: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Option3CutMetric {
    pub session_id: u64,
    pub match_index: u32,
    pub start_s: f64,
    pub end_s: f64,
    pub output_path: String,
    pub success: bool,
    pub elapsed_ms: u64,
    pub output_bytes: u64,
    pub stderr_tail: String,
}

pub trait ObsHost: Send + Sync + 'static {
    fn tools(&self) -> &BundledTools;
    fn verify_integrity(&self, plugin_dir: &Path, log_root: &Path)
        -> Option<IntegrityErrorPayload>;
    fn run_cli_step(
        &self,
        spec: &CliRunSpec,
        cancel: &JobCancellation,
        on_progress: &mut dyn FnMut(u32),
    ) -> Result<CliStepOutcome, String>;
    fn run_option3_cut(
        &self,
        session_id: u64,
        recording_path: &Path,
        out_dir: &Path,
        boundary: &LiveMatchBoundary,
        cancel: &JobCancellation,
    ) -> Option3CutMetric;
    fn debounce_duration(&self) -> Duration {
        DEFAULT_DEBOUNCE_DURATION
    }
    fn probe_video(&self, _video_path: &Path) -> Result<ProbeResult, String> {
        Err("probe unavailable".to_string())
    }
    fn system_info(&self) -> SystemInfoPayload {
        build_system_info_with(Vec::new(), None, Vec::new())
    }
}

pub struct SystemObsHost {
    tools: BundledTools,
}

impl SystemObsHost {
    pub fn new(tools: BundledTools) -> Self {
        Self { tools }
    }
}

pub fn configure_command_env(cmd: &mut Command, tools: &BundledTools) {
    if let Some(ff_dir) = &tools.ffmpeg_dir {
        let mut paths = vec![ff_dir.clone()];
        if let Some(existing) = std::env::var_os("PATH") {
            paths.extend(std::env::split_paths(&existing));
        }
        if let Ok(joined) = std::env::join_paths(paths) {
            cmd.env("PATH", joined);
        }
        cmd.env("ALLAGANEYE_FFMPEG", &tools.ffmpeg_bin);
        cmd.env("ALLAGANEYE_FFPROBE", &tools.ffprobe_bin);
    }
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
}

fn tail_stderr(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let len = text.chars().count();
    text.chars().skip(len.saturating_sub(500)).collect()
}

impl ObsHost for SystemObsHost {
    fn tools(&self) -> &BundledTools {
        &self.tools
    }

    fn verify_integrity(
        &self,
        plugin_dir: &Path,
        log_root: &Path,
    ) -> Option<IntegrityErrorPayload> {
        if std::env::var(INTEGRITY_SKIP_ENV).ok().as_deref() == Some("1") {
            return None;
        }
        check_install_dir_with_log_root(
            &plugin_dir.join("integrity-manifest.json"),
            plugin_dir,
            log_root,
        )
    }

    fn probe_video(&self, video_path: &Path) -> Result<ProbeResult, String> {
        probe_video_with_bin(video_path, &self.tools.ffprobe_bin).map_err(|e| e.to_string())
    }

    fn system_info(&self) -> SystemInfoPayload {
        build_system_info(probe_gpu_vendors(), None)
    }

    fn run_cli_step(
        &self,
        spec: &CliRunSpec,
        cancel: &JobCancellation,
        on_progress: &mut dyn FnMut(u32),
    ) -> Result<CliStepOutcome, String> {
        if cancel.is_cancelled() {
            return Ok(CliStepOutcome::from_code(-1));
        }
        let mut cmd = Command::new(&self.tools.allaganeye_bin);
        cmd.args(&spec.args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        configure_command_env(&mut cmd, &self.tools);
        let mut child = cmd.spawn().map_err(|e| {
            format!(
                "failed to spawn {}: {e}",
                self.tools.allaganeye_bin.display()
            )
        })?;
        let stdout = child.stdout.take();
        if !cancel.set_child(child) {
            return Ok(CliStepOutcome::from_code(-1));
        }
        let mut minimap_proposals = Vec::new();
        let capture_proposals =
            spec.phase == "minimap" && !spec.args.iter().any(|a| a == "--region");
        if let Some(out) = stdout {
            let span = spec.pct_end.saturating_sub(spec.pct_start) as f64;
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(&line) {
                    if let (Some(c), Some(t)) = (
                        val.get("completed").and_then(serde_json::Value::as_f64),
                        val.get("total").and_then(serde_json::Value::as_f64),
                    ) {
                        if t > 0.0 {
                            let pct =
                                spec.pct_start + ((c / t).clamp(0.0, 1.0) * span).round() as u32;
                            on_progress(pct);
                        }
                    }
                    if capture_proposals && minimap_proposals.len() < MAX_CAPTURED_PROPOSALS {
                        if let Some(p) = parse_minimap_proposal_value(&val) {
                            minimap_proposals.push(p);
                        }
                    }
                }
            }
        }
        let code = cancel
            .take_child()
            .and_then(|mut c| c.wait().ok())
            .and_then(|s| s.code());
        Ok(CliStepOutcome {
            exit_code: code.unwrap_or(-1),
            minimap_proposals,
        })
    }

    fn run_option3_cut(
        &self,
        session_id: u64,
        recording_path: &Path,
        out_dir: &Path,
        boundary: &LiveMatchBoundary,
        cancel: &JobCancellation,
    ) -> Option3CutMetric {
        let t0 = Instant::now();
        let _ = fs::create_dir_all(out_dir);
        let out_path = out_dir.join(format!("live_match_{:03}.mp4", boundary.match_index));
        let (start_s, end_s) = (boundary.start_s, boundary.end_s);
        let mut m = Option3CutMetric {
            session_id,
            match_index: boundary.match_index,
            start_s,
            end_s,
            output_path: out_path.to_string_lossy().into_owned(),
            ..Default::default()
        };
        if !cancel.is_cancelled() {
            let mut cmd = Command::new(&self.tools.ffmpeg_bin);
            let (ss, to) = (format!("{start_s:.3}"), format!("{end_s:.3}"));
            cmd.args(["-y", "-ss", &ss, "-to", &to, "-i"])
                .arg(recording_path)
                .args(["-c", "copy", "-avoid_negative_ts", "make_zero"])
                .arg(&out_path)
                .stdout(Stdio::null())
                .stderr(Stdio::piped());
            configure_command_env(&mut cmd, &self.tools);
            match cmd.spawn() {
                Ok(c) => {
                    if cancel.set_child(c) {
                        if let Some(Ok(out)) = cancel.take_child().map(|c| c.wait_with_output()) {
                            m.success = out.status.success();
                            m.output_bytes =
                                fs::metadata(&out_path).map(|md| md.len()).unwrap_or(0);
                            m.stderr_tail = tail_stderr(&out.stderr);
                        }
                    }
                }
                Err(err) => m.stderr_tail = err.to_string(),
            }
        }
        m.elapsed_ms = t0.elapsed().as_millis() as u64;
        m
    }
}
