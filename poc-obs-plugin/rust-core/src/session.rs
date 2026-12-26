//! Session management, job queue, continuous recording isolation, and PoC benchmarks.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::detector::{
    compute_mean_brightness_y800, LiveDetectorConfig, LiveDetectorSnapshot, LiveDetectorWorker,
    LiveMatchBoundary, LiveMatchState,
};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
#[cfg(windows)]
const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;

const TAIL_SAMPLE_WIDTH: usize = 320;
const TAIL_SAMPLE_HEIGHT: usize = 180;
const TAIL_FRAME_BYTES: usize = TAIL_SAMPLE_WIDTH * TAIL_SAMPLE_HEIGHT;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct PluginConfig {
    pub auto_process: bool,
    pub mode: String,
    pub detect_route: String,
    pub codec: String,
    pub auto_clips: bool,
    pub clips_top: u32,
    pub auto_minimap: bool,
    pub output_dir: String,
    pub min_match_duration_s: f64,
    pub min_blackout_duration_s: f64,
    pub add_chapters: bool,
}

impl Default for PluginConfig {
    fn default() -> Self {
        Self {
            auto_process: true,
            mode: "option3b".to_string(),
            detect_route: "standard".to_string(),
            codec: "copy".to_string(),
            auto_clips: false,
            clips_top: 3,
            auto_minimap: false,
            output_dir: String::new(),
            min_match_duration_s: 300.0,
            min_blackout_duration_s: 1.5,
            add_chapters: false,
        }
    }
}

impl PluginConfig {
    pub fn normalized(mut self) -> Self {
        if !matches!(self.mode.as_str(), "option3b" | "option3" | "option2") {
            self.mode = "option3b".to_string();
        }
        if !matches!(self.detect_route.as_str(), "standard" | "masked" | "vtuber") {
            self.detect_route = "standard".to_string();
        }
        if !matches!(self.codec.as_str(), "copy" | "h264") {
            self.codec = "copy".to_string();
        }
        if self.clips_top == 0 {
            self.clips_top = 1;
        }
        if !self.min_match_duration_s.is_finite() || self.min_match_duration_s < 1.0 {
            self.min_match_duration_s = 300.0;
        }
        if !self.min_blackout_duration_s.is_finite() || self.min_blackout_duration_s < 0.25 {
            self.min_blackout_duration_s = 1.5;
        }
        self
    }

    pub fn merge_from_json(&self, json_str: &str) -> Result<Self, serde_json::Error> {
        let mut base =
            serde_json::to_value(self).unwrap_or(serde_json::Value::Object(Default::default()));
        let patch: serde_json::Value = serde_json::from_str(json_str)?;
        if let (Some(base_obj), Some(patch_obj)) = (base.as_object_mut(), patch.as_object()) {
            for (k, v) in patch_obj {
                base_obj.insert(k.clone(), v.clone());
            }
        }
        let merged: PluginConfig = serde_json::from_value(base)?;
        Ok(merged.normalized())
    }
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

pub fn resolve_bundled_tools(plugin_dir: &Path) -> BundledTools {
    let exe_suffix = if cfg!(windows) { ".exe" } else { "" };
    let cli_name = format!("allaganeye{exe_suffix}");
    let ffmpeg_name = format!("ffmpeg{exe_suffix}");
    let ffprobe_name = format!("ffprobe{exe_suffix}");

    let bundled_cli = plugin_dir.join(&cli_name);
    let bundled_allaganeye_found = bundled_cli.is_file();
    let allaganeye_bin = if bundled_allaganeye_found {
        bundled_cli
    } else {
        PathBuf::from(cli_name)
    };

    let candidate_ffmpeg_dir = plugin_dir.join("ffmpeg");
    let bundled_ffmpeg = candidate_ffmpeg_dir.join(&ffmpeg_name);
    let bundled_ffprobe = candidate_ffmpeg_dir.join(&ffprobe_name);
    let bundled_ffmpeg_found = bundled_ffmpeg.is_file() && bundled_ffprobe.is_file();

    let (ffmpeg_dir, ffmpeg_bin, ffprobe_bin) = if bundled_ffmpeg_found {
        (Some(candidate_ffmpeg_dir), bundled_ffmpeg, bundled_ffprobe)
    } else {
        (
            None,
            PathBuf::from(ffmpeg_name),
            PathBuf::from(ffprobe_name),
        )
    };

    BundledTools {
        plugin_dir: plugin_dir.to_path_buf(),
        allaganeye_bin,
        bundled_allaganeye_found,
        ffmpeg_dir,
        ffmpeg_bin,
        ffprobe_bin,
        bundled_ffmpeg_found,
    }
}

fn configure_command_env(cmd: &mut Command, tools: &BundledTools) {
    if let Some(ffmpeg_dir) = &tools.ffmpeg_dir {
        cmd.env("ALLAGANEYE_FFMPEG", &tools.ffmpeg_bin);
        let sep = if cfg!(windows) { ";" } else { ":" };
        let existing_path = std::env::var_os("PATH").unwrap_or_default();
        let mut combined = OsString::from(ffmpeg_dir.as_os_str());
        if !existing_path.is_empty() {
            combined.push(sep);
            combined.push(existing_path);
        }
        cmd.env("PATH", combined);
    }
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
}

pub fn derive_output_dir(video_path: &Path, configured_output_dir: &str) -> PathBuf {
    let stem = video_path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("recording");
    let folder_name = format!("{stem}_allaganeye");
    let trimmed = configured_output_dir.trim();
    if trimmed.is_empty() {
        let parent = video_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        parent.join(folder_name)
    } else {
        PathBuf::from(trimmed).join(folder_name)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    PendingDeferred,
    Running,
    Completed,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JobRecord {
    pub job_id: u64,
    pub session_id: Option<u64>,
    pub video_path: String,
    pub output_dir: String,
    pub mode: String,
    pub detect_route: String,
    pub codec: String,
    pub status: JobStatus,
    pub phase: String,
    pub progress_pct: u32,
    pub match_count: usize,
    pub error: Option<String>,
    pub detect_ms: Option<u64>,
    pub export_ms: Option<u64>,
    pub minimap_ms: Option<u64>,
    pub clips_ms: Option<u64>,
    pub total_ms: Option<u64>,
    pub enqueued_at_ms: u64,
    pub finished_at_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChapterMarker {
    pub name: String,
    pub timestamp_s: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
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

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Option2TailMetric {
    pub session_id: u64,
    pub probe_count: u64,
    pub probe_ok: u64,
    pub probe_err: u64,
    pub decode_ok: u64,
    pub decode_err: u64,
    pub avg_probe_ms: f64,
    pub max_probe_ms: u64,
    pub matches_detected: usize,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionMetric {
    pub session_id: u64,
    pub recording_path: String,
    pub mode: String,
    pub detect_route: String,
    pub obs_frames_dropped: u64,
    pub obs_total_frames: u64,
    pub live_snapshot: LiveDetectorSnapshot,
    pub option2_tail: Option<Option2TailMetric>,
    pub started_at_ms: u64,
    pub stopped_at_ms: u64,
    pub stop_to_enqueue_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PocMetrics {
    pub sessions: Vec<SessionMetric>,
    pub option3_cuts: Vec<Option3CutMetric>,
    pub jobs: Vec<JobRecord>,
    pub bundled_allaganeye_found: bool,
    pub bundled_ffmpeg_found: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StateSnapshot {
    pub recording_active: bool,
    pub current_session_id: Option<u64>,
    pub current_recording_path: Option<String>,
    pub live_match_count: usize,
    pub frames_received: u64,
    pub frames_dropped_channel: u64,
    pub last_obs_frames_dropped: u64,
    pub last_obs_total_frames: u64,
    pub config: PluginConfig,
    pub jobs: Vec<JobRecord>,
    pub bundled_allaganeye_found: bool,
    pub bundled_ffmpeg_found: bool,
}

struct Option2Tailer {
    stop: Arc<(Mutex<bool>, Condvar)>,
    join: Option<JoinHandle<Option2TailMetric>>,
}

impl Option2Tailer {
    fn spawn(
        session_id: u64,
        recording_path: PathBuf,
        tools: BundledTools,
        detector_cfg: LiveDetectorConfig,
        cancel_flag: Arc<AtomicBool>,
    ) -> Self {
        let stop = Arc::new((Mutex::new(false), Condvar::new()));
        let stop_bg = Arc::clone(&stop);
        let join = thread::spawn(move || {
            let mut metric = Option2TailMetric {
                session_id,
                ..Default::default()
            };
            let mut live_state = LiveMatchState::new(detector_cfg);
            let mut last_t = 0.0_f64;
            let mut probe_ms_sum: u64 = 0;

            loop {
                let (lock, cv) = &*stop_bg;
                let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                let (guard, _) = cv
                    .wait_timeout_while(guard, Duration::from_secs(2), |s| {
                        !*s && !cancel_flag.load(Ordering::Relaxed)
                    })
                    .unwrap_or_else(|e| e.into_inner());
                if *guard || cancel_flag.load(Ordering::Relaxed) {
                    break;
                }
                drop(guard);

                if !recording_path.exists() {
                    continue;
                }

                let t0 = Instant::now();
                metric.probe_count += 1;
                let mut probe_cmd = Command::new(&tools.ffprobe_bin);
                probe_cmd
                    .args([
                        "-v",
                        "error",
                        "-show_entries",
                        "format=duration",
                        "-of",
                        "default=noprint_wrappers=1:nokey=1",
                    ])
                    .arg(&recording_path)
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped());
                configure_command_env(&mut probe_cmd, &tools);

                match probe_cmd.output() {
                    Ok(out) if out.status.success() => {
                        metric.probe_ok += 1;
                        let dur_s = String::from_utf8_lossy(&out.stdout)
                            .trim()
                            .parse::<f64>()
                            .unwrap_or(0.0);
                        if dur_s > last_t + 1.0 {
                            let sample_t = last_t;
                            let mut dec_cmd = Command::new(&tools.ffmpeg_bin);
                            dec_cmd
                                .args(["-v", "error", "-ss", &format!("{sample_t:.3}"), "-i"])
                                .arg(&recording_path)
                                .args([
                                    "-frames:v",
                                    "1",
                                    "-vf",
                                    "scale=320:180",
                                    "-f",
                                    "rawvideo",
                                    "-pix_fmt",
                                    "gray",
                                    "pipe:1",
                                ])
                                .stdout(Stdio::piped())
                                .stderr(Stdio::piped());
                            configure_command_env(&mut dec_cmd, &tools);

                            match dec_cmd.output() {
                                Ok(dout)
                                    if dout.status.success()
                                        && dout.stdout.len() >= TAIL_FRAME_BYTES =>
                                {
                                    metric.decode_ok += 1;
                                    if let Some(b) = compute_mean_brightness_y800(
                                        &dout.stdout[..TAIL_FRAME_BYTES],
                                        TAIL_SAMPLE_WIDTH,
                                        TAIL_SAMPLE_HEIGHT,
                                        TAIL_SAMPLE_WIDTH,
                                    ) {
                                        let _ = live_state.push_brightness_s(sample_t, b);
                                        last_t = sample_t + 2.0;
                                    }
                                }
                                Ok(dout) => {
                                    metric.decode_err += 1;
                                    if metric.errors.len() < 16 {
                                        metric.errors.push(tail_stderr(&dout.stderr));
                                    }
                                }
                                Err(err) => {
                                    metric.decode_err += 1;
                                    if metric.errors.len() < 16 {
                                        metric.errors.push(err.to_string());
                                    }
                                }
                            }
                        }
                    }
                    Ok(out) => {
                        metric.probe_err += 1;
                        if metric.errors.len() < 16 {
                            metric.errors.push(tail_stderr(&out.stderr));
                        }
                    }
                    Err(err) => {
                        metric.probe_err += 1;
                        if metric.errors.len() < 16 {
                            metric.errors.push(err.to_string());
                        }
                    }
                }
                let elapsed_ms = t0.elapsed().as_millis() as u64;
                probe_ms_sum += elapsed_ms;
                metric.max_probe_ms = metric.max_probe_ms.max(elapsed_ms);
            }

            if metric.probe_count > 0 {
                metric.avg_probe_ms = probe_ms_sum as f64 / metric.probe_count as f64;
            }
            metric.matches_detected = live_state.matches().len();
            metric
        });
        Self {
            stop,
            join: Some(join),
        }
    }

    fn stop(mut self) -> Option2TailMetric {
        {
            let (lock, cv) = &*self.stop;
            let mut stopped = lock.lock().unwrap_or_else(|e| e.into_inner());
            *stopped = true;
            cv.notify_all();
        }
        self.join
            .take()
            .and_then(|j| j.join().ok())
            .unwrap_or_default()
    }
}

struct ActiveSession {
    session_id: u64,
    recording_path: PathBuf,
    mode: String,
    detect_route: String,
    started_at_ms: u64,
    live_worker: Option<LiveDetectorWorker>,
    option2_tailer: Option<Option2Tailer>,
    option3_threads: Arc<Mutex<Vec<JoinHandle<()>>>>,
}

struct SharedState {
    config: PluginConfig,
    recording_active: bool,
    active_session: Option<ActiveSession>,
    last_obs_frames_dropped: u64,
    last_obs_total_frames: u64,
    next_session_id: u64,
    next_job_id: u64,
    jobs: Vec<JobRecord>,
    sessions: Vec<SessionMetric>,
    option3_cuts: Vec<Option3CutMetric>,
    pending_chapters: VecDeque<ChapterMarker>,
    shutdown: bool,
}

#[derive(Clone)]
struct DispatchCtx {
    shared: Arc<Mutex<SharedState>>,
    cv: Arc<Condvar>,
    tools: BundledTools,
    cancel_flag: Arc<AtomicBool>,
    active_child: Arc<Mutex<Option<Child>>>,
}

pub struct SessionManager {
    ctx: DispatchCtx,
    config_path: Option<PathBuf>,
    dispatcher: Option<JoinHandle<()>>,
}

impl SessionManager {
    pub fn new(plugin_dir: &Path, config_path: Option<&Path>) -> Self {
        let tools = resolve_bundled_tools(plugin_dir);
        let config = config_path
            .and_then(|p| fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str::<PluginConfig>(&s).ok())
            .map(PluginConfig::normalized)
            .unwrap_or_default();

        let shared = Arc::new(Mutex::new(SharedState {
            config,
            recording_active: false,
            active_session: None,
            last_obs_frames_dropped: 0,
            last_obs_total_frames: 0,
            next_session_id: 1,
            next_job_id: 1,
            jobs: Vec::new(),
            sessions: Vec::new(),
            option3_cuts: Vec::new(),
            pending_chapters: VecDeque::new(),
            shutdown: false,
        }));
        let cv = Arc::new(Condvar::new());
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let active_child = Arc::new(Mutex::new(None));
        let ctx = DispatchCtx {
            shared,
            cv,
            tools,
            cancel_flag,
            active_child,
        };

        let bg_ctx = ctx.clone();
        let dispatcher = thread::spawn(move || dispatcher_loop(bg_ctx));

        Self {
            ctx,
            config_path: config_path.map(Path::to_path_buf),
            dispatcher: Some(dispatcher),
        }
    }

    pub fn set_config_json(&self, json_str: &str) -> bool {
        let updated = {
            let mut st = self.ctx.shared.lock().unwrap_or_else(|e| e.into_inner());
            let Ok(merged) = st.config.merge_from_json(json_str) else {
                return false;
            };
            st.config = merged.clone();
            merged
        };
        if let Some(cfg_path) = &self.config_path {
            if let Err(err) = write_config_atomic(cfg_path, &updated) {
                eprintln!("[allaganeye-obs-poc] failed to persist config: {err}");
            }
        }
        true
    }

    pub fn get_config_json(&self) -> String {
        let st = self.ctx.shared.lock().unwrap_or_else(|e| e.into_inner());
        serde_json::to_string(&st.config).unwrap_or_else(|_| "{}".to_string())
    }

    pub fn on_recording_start(&self, recording_path: &str) {
        let rec_path = PathBuf::from(recording_path);
        // Stop any stale session first if a duplicate start event occurred.
        self.detach_active_session_if_any();
        self.ctx.cancel_flag.store(false, Ordering::Relaxed);

        let (session_id, cfg) = {
            let mut st = self.ctx.shared.lock().unwrap_or_else(|e| e.into_inner());
            let id = st.next_session_id;
            st.next_session_id += 1;
            st.recording_active = true;
            (id, st.config.clone())
        };

        let detector_cfg = LiveDetectorConfig {
            min_match_duration_s: cfg.min_match_duration_s,
            min_blackout_duration_s: cfg.min_blackout_duration_s,
            ..Default::default()
        };

        let option3_threads = Arc::new(Mutex::new(Vec::<JoinHandle<()>>::new()));
        let live_worker = if cfg.detect_route == "standard" && cfg.mode != "option2" {
            let shared_cb = Arc::clone(&self.ctx.shared);
            let tools_cb = self.ctx.tools.clone();
            let rec_cb = rec_path.clone();
            let mode_cb = cfg.mode.clone();
            let out_cfg = cfg.output_dir.clone();
            let add_chapters = cfg.add_chapters;
            let cancel_cb = Arc::clone(&self.ctx.cancel_flag);
            let cuts_cb = Arc::clone(&option3_threads);

            let worker = LiveDetectorWorker::spawn(detector_cfg.clone(), move |boundary| {
                if add_chapters {
                    let mut st = shared_cb.lock().unwrap_or_else(|e| e.into_inner());
                    st.pending_chapters.push_back(ChapterMarker {
                        name: format!("Match {}", boundary.match_index),
                        timestamp_s: boundary.end_s,
                    });
                }
                if mode_cb == "option3" && !cancel_cb.load(Ordering::Relaxed) {
                    let shared_cut = Arc::clone(&shared_cb);
                    let tools_cut = tools_cb.clone();
                    let rec_cut = rec_cb.clone();
                    let out_dir = derive_output_dir(&rec_cb, &out_cfg);
                    let jh = thread::spawn(move || {
                        let metric =
                            run_option3_cut(session_id, &rec_cut, &out_dir, &tools_cut, &boundary);
                        let mut st = shared_cut.lock().unwrap_or_else(|e| e.into_inner());
                        st.option3_cuts.push(metric);
                    });
                    cuts_cb.lock().unwrap_or_else(|e| e.into_inner()).push(jh);
                }
            });
            Some(worker)
        } else {
            None
        };

        let option2_tailer = if cfg.mode == "option2" && cfg.detect_route == "standard" {
            Some(Option2Tailer::spawn(
                session_id,
                rec_path.clone(),
                self.ctx.tools.clone(),
                detector_cfg,
                Arc::clone(&self.ctx.cancel_flag),
            ))
        } else {
            None
        };

        let mut st = self.ctx.shared.lock().unwrap_or_else(|e| e.into_inner());
        st.active_session = Some(ActiveSession {
            session_id,
            recording_path: rec_path,
            mode: cfg.mode,
            detect_route: cfg.detect_route,
            started_at_ms: now_ms(),
            live_worker,
            option2_tailer,
            option3_threads,
        });
    }

    pub fn on_recording_stop(&self, recording_path: &str, frames_dropped: u64, total_frames: u64) {
        let stop_start = Instant::now();
        let active = {
            let mut st = self.ctx.shared.lock().unwrap_or_else(|e| e.into_inner());
            st.recording_active = false;
            st.last_obs_frames_dropped = frames_dropped;
            st.last_obs_total_frames = total_frames;
            st.active_session.take()
        };

        let stopped_at_ms = now_ms();
        let (
            session_id,
            final_path,
            session_mode,
            session_route,
            cfg,
            live_snapshot,
            option2_tail,
            started_at_ms,
        ) = if let Some(mut sess) = active {
            let snap = sess
                .live_worker
                .take()
                .map(LiveDetectorWorker::stop_and_snapshot)
                .unwrap_or_default();
            let tail_metric = sess.option2_tailer.take().map(Option2Tailer::stop);
            let handles: Vec<JoinHandle<()>> = sess
                .option3_threads
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .drain(..)
                .collect();
            for h in handles {
                let _ = h.join();
            }
            let final_p = if !recording_path.trim().is_empty() {
                recording_path.to_string()
            } else {
                sess.recording_path.to_string_lossy().into_owned()
            };
            let cfg = self
                .ctx
                .shared
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .config
                .clone();
            (
                Some(sess.session_id),
                final_p,
                sess.mode,
                sess.detect_route,
                cfg,
                snap,
                tail_metric,
                sess.started_at_ms,
            )
        } else {
            let cfg = self
                .ctx
                .shared
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .config
                .clone();
            (
                None,
                recording_path.to_string(),
                cfg.mode.clone(),
                cfg.detect_route.clone(),
                cfg,
                LiveDetectorSnapshot::default(),
                None,
                stopped_at_ms,
            )
        };

        let stop_to_enqueue_ms = stop_start.elapsed().as_millis() as u64;
        {
            let mut st = self.ctx.shared.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(sid) = session_id {
                st.sessions.push(SessionMetric {
                    session_id: sid,
                    recording_path: final_path.clone(),
                    mode: session_mode,
                    detect_route: session_route,
                    obs_frames_dropped: frames_dropped,
                    obs_total_frames: total_frames,
                    live_snapshot,
                    option2_tail,
                    started_at_ms,
                    stopped_at_ms,
                    stop_to_enqueue_ms,
                });
            }
            if cfg.auto_process && !final_path.trim().is_empty() {
                let job = make_job_record(&mut st.next_job_id, session_id, &final_path, &cfg);
                st.jobs.push(job);
            }
        }
        self.ctx.cv.notify_all();
    }

    pub fn push_frame_y800(
        &self,
        data: &[u8],
        width: usize,
        height: usize,
        linesize: usize,
        timestamp_ns: u64,
        callback_us: u64,
    ) -> bool {
        let st = self.ctx.shared.lock().unwrap_or_else(|e| e.into_inner());
        let Some(sess) = &st.active_session else {
            return false;
        };
        let Some(worker) = &sess.live_worker else {
            return false;
        };
        worker.try_push_y800(data, width, height, linesize, timestamp_ns, callback_us)
    }

    pub fn process_file(&self, video_path: &str) -> bool {
        let trimmed = video_path.trim();
        if trimmed.is_empty() {
            return false;
        }
        self.ctx.cancel_flag.store(false, Ordering::Relaxed);
        {
            let mut st = self.ctx.shared.lock().unwrap_or_else(|e| e.into_inner());
            let cfg = st.config.clone();
            let job = make_job_record(&mut st.next_job_id, None, trimmed, &cfg);
            st.jobs.push(job);
        }
        self.ctx.cv.notify_all();
        true
    }

    pub fn cancel_all(&self) {
        self.ctx.cancel_flag.store(true, Ordering::Relaxed);
        {
            let mut st = self.ctx.shared.lock().unwrap_or_else(|e| e.into_inner());
            for job in &mut st.jobs {
                if matches!(job.status, JobStatus::PendingDeferred | JobStatus::Running) {
                    job.status = JobStatus::Cancelled;
                    job.phase = "cancelled".to_string();
                    job.finished_at_ms = Some(now_ms());
                }
            }
        }
        if let Some(mut child) = self
            .ctx
            .active_child
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.ctx.cv.notify_all();
    }

    pub fn take_pending_chapters_json(&self) -> String {
        let mut st = self.ctx.shared.lock().unwrap_or_else(|e| e.into_inner());
        let items: Vec<ChapterMarker> = st.pending_chapters.drain(..).collect();
        serde_json::to_string(&items).unwrap_or_else(|_| "[]".to_string())
    }

    pub fn get_state_json(&self) -> String {
        let st = self.ctx.shared.lock().unwrap_or_else(|e| e.into_inner());
        let (
            current_session_id,
            current_recording_path,
            live_match_count,
            frames_received,
            frames_dropped_channel,
        ) = if let Some(sess) = &st.active_session {
            let snap = sess.live_worker.as_ref().map(LiveDetectorWorker::snapshot);
            (
                Some(sess.session_id),
                Some(sess.recording_path.to_string_lossy().into_owned()),
                snap.as_ref().map(|s| s.matches.len()).unwrap_or(0),
                snap.as_ref().map(|s| s.frames_received).unwrap_or(0),
                snap.as_ref().map(|s| s.frames_dropped_channel).unwrap_or(0),
            )
        } else {
            (None, None, 0, 0, 0)
        };

        let snapshot = StateSnapshot {
            recording_active: st.recording_active,
            current_session_id,
            current_recording_path,
            live_match_count,
            frames_received,
            frames_dropped_channel,
            last_obs_frames_dropped: st.last_obs_frames_dropped,
            last_obs_total_frames: st.last_obs_total_frames,
            config: st.config.clone(),
            jobs: st.jobs.clone(),
            bundled_allaganeye_found: self.ctx.tools.bundled_allaganeye_found,
            bundled_ffmpeg_found: self.ctx.tools.bundled_ffmpeg_found,
        };
        serde_json::to_string(&snapshot).unwrap_or_else(|_| "{}".to_string())
    }

    pub fn get_metrics_json(&self) -> String {
        let st = self.ctx.shared.lock().unwrap_or_else(|e| e.into_inner());
        let metrics = PocMetrics {
            sessions: st.sessions.clone(),
            option3_cuts: st.option3_cuts.clone(),
            jobs: st.jobs.clone(),
            bundled_allaganeye_found: self.ctx.tools.bundled_allaganeye_found,
            bundled_ffmpeg_found: self.ctx.tools.bundled_ffmpeg_found,
        };
        serde_json::to_string(&metrics).unwrap_or_else(|_| "{}".to_string())
    }

    fn detach_active_session_if_any(&self) {
        let active = {
            let mut st = self.ctx.shared.lock().unwrap_or_else(|e| e.into_inner());
            st.active_session.take()
        };
        if let Some(mut sess) = active {
            if let Some(worker) = sess.live_worker.take() {
                let _ = worker.stop_and_snapshot();
            }
            if let Some(tailer) = sess.option2_tailer.take() {
                let _ = tailer.stop();
            }
            let handles: Vec<JoinHandle<()>> = sess
                .option3_threads
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .drain(..)
                .collect();
            for h in handles {
                let _ = h.join();
            }
        }
    }
}

impl Drop for SessionManager {
    fn drop(&mut self) {
        self.ctx.cancel_flag.store(true, Ordering::Relaxed);
        self.detach_active_session_if_any();
        if let Some(mut child) = self
            .ctx
            .active_child
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            let _ = child.kill();
            let _ = child.wait();
        }
        {
            let mut st = self.ctx.shared.lock().unwrap_or_else(|e| e.into_inner());
            st.shutdown = true;
        }
        self.ctx.cv.notify_all();
        if let Some(join) = self.dispatcher.take() {
            let _ = join.join();
        }
    }
}

fn make_job_record(
    next_job_id: &mut u64,
    session_id: Option<u64>,
    video_path: &str,
    cfg: &PluginConfig,
) -> JobRecord {
    let id = *next_job_id;
    *next_job_id += 1;
    let output_dir = derive_output_dir(Path::new(video_path), &cfg.output_dir);
    JobRecord {
        job_id: id,
        session_id,
        video_path: video_path.to_string(),
        output_dir: output_dir.to_string_lossy().into_owned(),
        mode: cfg.mode.clone(),
        detect_route: cfg.detect_route.clone(),
        codec: cfg.codec.clone(),
        status: JobStatus::PendingDeferred,
        phase: "queued".to_string(),
        progress_pct: 0,
        match_count: 0,
        error: None,
        detect_ms: None,
        export_ms: None,
        minimap_ms: None,
        clips_ms: None,
        total_ms: None,
        enqueued_at_ms: now_ms(),
        finished_at_ms: None,
    }
}

fn dispatcher_loop(ctx: DispatchCtx) {
    loop {
        let next_job = {
            let mut st = ctx.shared.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if st.shutdown {
                    return;
                }
                if !st.recording_active {
                    if let Some(idx) = st
                        .jobs
                        .iter()
                        .position(|j| j.status == JobStatus::PendingDeferred)
                    {
                        st.jobs[idx].status = JobStatus::Running;
                        st.jobs[idx].phase = "detecting".to_string();
                        break Some((st.jobs[idx].clone(), st.config.clone()));
                    }
                }
                st = ctx.cv.wait(st).unwrap_or_else(|e| e.into_inner());
            }
        };

        if let Some((job, cfg)) = next_job {
            execute_job(&ctx, job, cfg);
        }
    }
}

fn update_job<F: FnOnce(&mut JobRecord)>(ctx: &DispatchCtx, job_id: u64, f: F) {
    let mut st = ctx.shared.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(job) = st.jobs.iter_mut().find(|j| j.job_id == job_id) {
        f(job);
    }
}

fn is_job_cancelled(ctx: &DispatchCtx, job_id: u64) -> bool {
    let st = ctx.shared.lock().unwrap_or_else(|e| e.into_inner());
    st.jobs
        .iter()
        .find(|j| j.job_id == job_id)
        .is_some_and(|j| j.status == JobStatus::Cancelled)
        || st.shutdown
}

fn execute_job(ctx: &DispatchCtx, job: JobRecord, cfg: PluginConfig) {
    let total_t0 = Instant::now();
    let video_path = PathBuf::from(&job.video_path);
    let out_dir = PathBuf::from(&job.output_dir);

    if let Err(err) = fs::create_dir_all(&out_dir) {
        update_job(ctx, job.job_id, |j| {
            j.status = JobStatus::Failed;
            j.phase = "failed".to_string();
            j.error = Some(format!("failed to create output dir: {err}"));
            j.finished_at_ms = Some(now_ms());
        });
        return;
    }

    // 1. detect
    let detect_t0 = Instant::now();
    let mut detect_args = vec![
        OsString::from("detect"),
        video_path.as_os_str().to_os_string(),
        OsString::from("-o"),
        out_dir.as_os_str().to_os_string(),
        OsString::from("--progress-format"),
        OsString::from("json"),
        OsString::from("--min-match-duration"),
        OsString::from(format!("{}", cfg.min_match_duration_s)),
        OsString::from("--min-blackout-duration"),
        OsString::from(format!("{}", cfg.min_blackout_duration_s)),
    ];
    match job.detect_route.as_str() {
        "masked" => detect_args.push(OsString::from("--masked")),
        "vtuber" => detect_args.push(OsString::from("--vtuber")),
        _ => {}
    }
    if !cfg.auto_clips {
        detect_args.push(OsString::from("--no-indicators"));
    }
    match run_cli_step(ctx, job.job_id, "detecting", 0, 50, &detect_args) {
        Ok(0) => {}
        Ok(code) => {
            finish_step_error(ctx, job.job_id, "detect", code, total_t0);
            return;
        }
        Err(msg) => {
            finish_msg_error(ctx, job.job_id, msg, total_t0);
            return;
        }
    }
    let detect_ms = detect_t0.elapsed().as_millis() as u64;
    let metadata_path = out_dir.join("metadata.json");
    let match_count = read_match_count(&metadata_path);
    update_job(ctx, job.job_id, |j| {
        j.detect_ms = Some(detect_ms);
        j.match_count = match_count;
        j.progress_pct = 50;
    });

    // 2. export
    let export_t0 = Instant::now();
    let export_args = vec![
        OsString::from("export"),
        metadata_path.as_os_str().to_os_string(),
        OsString::from("-o"),
        out_dir.as_os_str().to_os_string(),
        OsString::from("--codec"),
        OsString::from(&job.codec),
        OsString::from("--json"),
    ];
    match run_cli_step(ctx, job.job_id, "exporting", 50, 85, &export_args) {
        Ok(0) => {}
        Ok(code) => {
            finish_step_error(ctx, job.job_id, "export", code, total_t0);
            return;
        }
        Err(msg) => {
            finish_msg_error(ctx, job.job_id, msg, total_t0);
            return;
        }
    }
    let export_ms = export_t0.elapsed().as_millis() as u64;
    update_job(ctx, job.job_id, |j| {
        j.export_ms = Some(export_ms);
        j.progress_pct = 85;
    });

    // 3. optional minimap
    let mut minimap_ms = None;
    if cfg.auto_minimap && !is_job_cancelled(ctx, job.job_id) {
        let mm_t0 = Instant::now();
        let propose_args = vec![
            OsString::from("minimap"),
            metadata_path.as_os_str().to_os_string(),
            OsString::from("--json"),
        ];
        if let Ok(0) = run_cli_step(ctx, job.job_id, "minimap", 85, 92, &propose_args) {
            minimap_ms = Some(mm_t0.elapsed().as_millis() as u64);
        }
    }

    // 4. optional clips
    let mut clips_ms = None;
    if cfg.auto_clips && !is_job_cancelled(ctx, job.job_id) {
        let cl_t0 = Instant::now();
        let clips_args = vec![
            OsString::from("clips"),
            metadata_path.as_os_str().to_os_string(),
            OsString::from("--rank"),
            OsString::from("--top"),
            OsString::from(format!("{}", cfg.clips_top)),
            OsString::from("--json"),
        ];
        if let Ok(0) = run_cli_step(ctx, job.job_id, "clips", 92, 100, &clips_args) {
            clips_ms = Some(cl_t0.elapsed().as_millis() as u64);
        }
    }

    if is_job_cancelled(ctx, job.job_id) {
        update_job(ctx, job.job_id, |j| {
            j.status = JobStatus::Cancelled;
            j.phase = "cancelled".to_string();
            j.finished_at_ms = Some(now_ms());
            j.total_ms = Some(total_t0.elapsed().as_millis() as u64);
        });
        return;
    }

    update_job(ctx, job.job_id, |j| {
        j.status = JobStatus::Completed;
        j.phase = "completed".to_string();
        j.progress_pct = 100;
        j.minimap_ms = minimap_ms;
        j.clips_ms = clips_ms;
        j.total_ms = Some(total_t0.elapsed().as_millis() as u64);
        j.finished_at_ms = Some(now_ms());
    });
}

fn finish_step_error(ctx: &DispatchCtx, job_id: u64, step: &str, code: i32, t0: Instant) {
    let cancelled = is_job_cancelled(ctx, job_id);
    update_job(ctx, job_id, |j| {
        if cancelled || j.status == JobStatus::Cancelled {
            j.status = JobStatus::Cancelled;
            j.phase = "cancelled".to_string();
        } else {
            j.status = JobStatus::Failed;
            j.phase = "failed".to_string();
            j.error = Some(format!("{step} failed with exit code {code}"));
        }
        j.total_ms = Some(t0.elapsed().as_millis() as u64);
        j.finished_at_ms = Some(now_ms());
    });
}

fn finish_msg_error(ctx: &DispatchCtx, job_id: u64, msg: String, t0: Instant) {
    update_job(ctx, job_id, |j| {
        j.status = JobStatus::Failed;
        j.phase = "failed".to_string();
        j.error = Some(msg);
        j.total_ms = Some(t0.elapsed().as_millis() as u64);
        j.finished_at_ms = Some(now_ms());
    });
}

fn run_cli_step(
    ctx: &DispatchCtx,
    job_id: u64,
    phase: &str,
    pct_start: u32,
    pct_end: u32,
    args: &[OsString],
) -> Result<i32, String> {
    if is_job_cancelled(ctx, job_id) {
        return Ok(-1);
    }
    update_job(ctx, job_id, |j| {
        j.phase = phase.to_string();
        j.progress_pct = j.progress_pct.max(pct_start);
    });

    let mut cmd = Command::new(&ctx.tools.allaganeye_bin);
    cmd.args(args).stdout(Stdio::piped()).stderr(Stdio::piped());
    configure_command_env(&mut cmd, &ctx.tools);

    let mut child = cmd.spawn().map_err(|e| {
        format!(
            "failed to spawn {}: {e}",
            ctx.tools.allaganeye_bin.display()
        )
    })?;
    let stdout = child.stdout.take();
    {
        let mut active = ctx.active_child.lock().unwrap_or_else(|e| e.into_inner());
        *active = Some(child);
    }

    if let Some(out) = stdout {
        let reader = BufReader::new(out);
        for line in reader.lines().map_while(Result::ok) {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&line) {
                if let (Some(c), Some(t)) = (
                    val.get("completed").and_then(serde_json::Value::as_f64),
                    val.get("total").and_then(serde_json::Value::as_f64),
                ) {
                    if t > 0.0 {
                        let ratio = (c / t).clamp(0.0, 1.0);
                        let span = pct_end.saturating_sub(pct_start) as f64;
                        let pct = pct_start + (ratio * span).round() as u32;
                        update_job(ctx, job_id, |j| {
                            j.progress_pct = j.progress_pct.max(pct);
                        });
                    }
                }
            }
        }
    }

    let status_opt = {
        let mut active = ctx.active_child.lock().unwrap_or_else(|e| e.into_inner());
        active.take().and_then(|mut c| c.wait().ok())
    };
    match status_opt {
        Some(status) => Ok(status.code().unwrap_or(-1)),
        None => Ok(-1),
    }
}

fn run_option3_cut(
    session_id: u64,
    recording_path: &Path,
    out_dir: &Path,
    tools: &BundledTools,
    boundary: &LiveMatchBoundary,
) -> Option3CutMetric {
    let t0 = Instant::now();
    let _ = fs::create_dir_all(out_dir);
    let out_path = out_dir.join(format!("live_match_{:03}.mp4", boundary.match_index));

    let mut cmd = Command::new(&tools.ffmpeg_bin);
    cmd.args([
        "-y",
        "-ss",
        &format!("{:.3}", boundary.start_s),
        "-to",
        &format!("{:.3}", boundary.end_s),
        "-i",
    ])
    .arg(recording_path)
    .args(["-c", "copy", "-avoid_negative_ts", "make_zero"])
    .arg(&out_path)
    .stdout(Stdio::null())
    .stderr(Stdio::piped());
    configure_command_env(&mut cmd, tools);

    match cmd.output() {
        Ok(out) => {
            let output_bytes = fs::metadata(&out_path).map(|m| m.len()).unwrap_or(0);
            Option3CutMetric {
                session_id,
                match_index: boundary.match_index,
                start_s: boundary.start_s,
                end_s: boundary.end_s,
                output_path: out_path.to_string_lossy().into_owned(),
                success: out.status.success(),
                elapsed_ms: t0.elapsed().as_millis() as u64,
                output_bytes,
                stderr_tail: tail_stderr(&out.stderr),
            }
        }
        Err(err) => Option3CutMetric {
            session_id,
            match_index: boundary.match_index,
            start_s: boundary.start_s,
            end_s: boundary.end_s,
            output_path: out_path.to_string_lossy().into_owned(),
            success: false,
            elapsed_ms: t0.elapsed().as_millis() as u64,
            output_bytes: 0,
            stderr_tail: err.to_string(),
        },
    }
}

fn read_match_count(metadata_path: &Path) -> usize {
    fs::read_to_string(metadata_path)
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .and_then(|v| v.get("matches")?.as_array().map(Vec::len))
        .unwrap_or(0)
}

fn tail_stderr(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= 500 {
        text.into_owned()
    } else {
        chars[chars.len() - 500..].iter().collect()
    }
}

fn write_config_atomic(path: &Path, cfg: &PluginConfig) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    let body = serde_json::to_string_pretty(cfg).map_err(std::io::Error::other)?;
    fs::write(&tmp, body)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
