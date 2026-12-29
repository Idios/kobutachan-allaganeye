//! Session manager with Option 3b `--live-samples`, MKV Option 3, and 3-layer recording protection.

use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use allaganeye_core::config::SplitConfig;
use allaganeye_core::detection::format::iso_utc_now;
use allaganeye_core::detection::metadata_writer::write_metadata_atomic;
use allaganeye_core::detection::warnings::{build_warnings, default_warning_message};
use allaganeye_core::integrity::IntegrityErrorPayload;
use allaganeye_core::pipeline::helpers::{find_gaps, partition_post_match};
use allaganeye_core::pipeline::metadata::{
    build_brightness_samples, build_metadata_payload, MetadataBuildInput,
    BRIGHTNESS_TIMELINE_TARGET_SAMPLES,
};
use allaganeye_core::pipeline::split_matches::DEFAULT_MIN_GAP_SECS;
use allaganeye_core::video::live_samples::{LiveSamplesPayload, LIVE_SAMPLES_SCHEMA_VERSION};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::config::{
    derive_output_dir, resolve_effective_mode, validate_video_file, write_config_atomic,
    PluginConfig,
};
use crate::detector::{
    finalize_live_boundaries_with_trace, LiveDetectorConfig, LiveDetectorSnapshot,
    LiveDetectorWorker, LiveRecordingData,
};
use crate::host::{
    resolve_bundled_tools, CliRunSpec, JobCancellation, ObsHost, Option3CutMetric, SystemObsHost,
};

static LIVE_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    PendingDeferred,
    Running,
    Completed,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStage {
    Pending,
    DetectDone,
    ExportDone,
    MinimapDone,
    ClipsDone,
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
    pub completed_stage: JobStage,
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
    #[serde(skip)]
    pub live_samples_path: Option<PathBuf>,
    #[serde(skip)]
    pub live_recording: Option<LiveRecordingData>,
    #[serde(skip)]
    pub used_live_metadata: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionMetric {
    pub session_id: u64,
    pub recording_path: String,
    pub mode: String,
    pub detect_route: String,
    pub started_at_ms: u64,
    pub stopped_at_ms: u64,
    pub stop_to_enqueue_ms: u64,
    pub obs_frames_dropped: u64,
    pub obs_total_frames: u64,
    pub live: LiveDetectorSnapshot,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChapterMarker {
    pub name: String,
    pub timestamp_s: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct StateSnapshot {
    pub recording_active: bool,
    pub current_session_id: Option<u64>,
    pub current_recording_path: Option<String>,
    #[serde(default)]
    pub active_route: Option<String>,
    pub live_match_count: usize,
    pub live_in_frontline: bool,
    pub live_scorebar_frames: u64,
    pub frames_received: u64,
    pub frames_dropped_channel: u64,
    pub last_obs_frames_dropped: u64,
    pub last_obs_total_frames: u64,
    pub mode_fallback_notice: Option<String>,
    pub integrity_error: Option<IntegrityErrorPayload>,
    pub config: PluginConfig,
    pub jobs: Vec<JobRecord>,
    pub bundled_allaganeye_found: bool,
    pub bundled_ffmpeg_found: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct MetricsSnapshot {
    pub sessions: Vec<SessionMetric>,
    pub option3_cuts: Vec<Option3CutMetric>,
    pub jobs: Vec<JobRecord>,
    pub integrity_error: Option<IntegrityErrorPayload>,
    pub bundled_allaganeye_found: bool,
    pub bundled_ffmpeg_found: bool,
}

struct ActiveSession {
    session_id: u64,
    recording_path: PathBuf,
    mode: String,
    detect_route: String,
    started_at_ms: u64,
    live_worker: Option<Arc<LiveDetectorWorker>>,
}

struct ActiveCut {
    cancel: Arc<JobCancellation>,
    handle: JoinHandle<()>,
}

struct SharedState {
    config: PluginConfig,
    recording_active: bool,
    last_recording_stop: Option<Instant>,
    active_session: Option<ActiveSession>,
    last_obs_frames_dropped: u64,
    last_obs_total_frames: u64,
    mode_fallback_notice: Option<String>,
    integrity_error: Option<IntegrityErrorPayload>,
    next_session_id: u64,
    next_job_id: u64,
    jobs: Vec<JobRecord>,
    job_cancels: HashMap<u64, Arc<JobCancellation>>,
    active_cuts: Vec<ActiveCut>,
    sessions: Vec<SessionMetric>,
    option3_cuts: Vec<Option3CutMetric>,
    pending_chapters: VecDeque<ChapterMarker>,
    shutdown: bool,
}

#[derive(Clone)]
struct DispatchCtx {
    shared: Arc<Mutex<SharedState>>,
    cv: Arc<Condvar>,
    host: Arc<dyn ObsHost>,
}

pub struct SessionManager {
    ctx: DispatchCtx,
    config_path: Option<PathBuf>,
    dispatcher: Option<JoinHandle<()>>,
}

impl SessionManager {
    pub fn new(plugin_dir: &Path, config_path: Option<&Path>) -> Self {
        let host = Arc::new(SystemObsHost::new(resolve_bundled_tools(plugin_dir)));
        Self::new_with_host(plugin_dir, config_path, host)
    }

    pub fn new_with_host(
        plugin_dir: &Path,
        config_path: Option<&Path>,
        host: Arc<dyn ObsHost>,
    ) -> Self {
        let log_root = config_path.and_then(Path::parent).unwrap_or(plugin_dir);
        let integrity_error = host.verify_integrity(plugin_dir, log_root);
        let config = config_path
            .and_then(|p| fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str::<PluginConfig>(&s).ok())
            .map(PluginConfig::normalized)
            .unwrap_or_default();
        let shared = Arc::new(Mutex::new(SharedState {
            config,
            recording_active: false,
            last_recording_stop: None,
            active_session: None,
            last_obs_frames_dropped: 0,
            last_obs_total_frames: 0,
            mode_fallback_notice: None,
            integrity_error,
            next_session_id: 1,
            next_job_id: 1,
            jobs: Vec::new(),
            job_cancels: HashMap::new(),
            active_cuts: Vec::new(),
            sessions: Vec::new(),
            option3_cuts: Vec::new(),
            pending_chapters: VecDeque::new(),
            shutdown: false,
        }));
        let ctx = DispatchCtx {
            shared,
            cv: Arc::new(Condvar::new()),
            host,
        };
        let bg = ctx.clone();
        let dispatcher = thread::spawn(move || dispatcher_loop(bg));
        Self {
            ctx,
            config_path: config_path.map(Path::to_path_buf),
            dispatcher: Some(dispatcher),
        }
    }

    pub fn set_config_json(&self, json_str: &str) -> Result<PluginConfig, String> {
        let current = self
            .ctx
            .shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .config
            .clone();
        let merged = current.apply_patch_json(json_str)?;
        if let Some(cfg_path) = &self.config_path {
            write_config_atomic(cfg_path, &merged)
                .map_err(|e| format!("failed to persist config: {e}"))?;
        }
        self.ctx
            .shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .config = merged.clone();
        Ok(merged)
    }

    pub fn snapshot_jobs(&self) -> Vec<JobRecord> {
        self.ctx
            .shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .jobs
            .clone()
    }

    pub fn get_config_json(&self) -> String {
        let st = self.ctx.shared.lock().unwrap_or_else(|e| e.into_inner());
        serde_json::to_string(&st.config).unwrap_or_else(|_| "{}".to_string())
    }

    pub fn on_recording_start(&self, recording_path: &str) {
        let rec_path = PathBuf::from(recording_path);
        if let Some(stale) = self
            .ctx
            .shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .active_session
            .take()
        {
            if let Some(worker) = stale.live_worker {
                let _ = worker.stop_and_take_result();
            }
        }
        let (session_id, cfg, effective_mode) = {
            let mut st = self.ctx.shared.lock().unwrap_or_else(|e| e.into_inner());
            let id = st.next_session_id;
            st.next_session_id += 1;
            st.recording_active = true;
            let (eff, notice) =
                resolve_effective_mode(&st.config.mode, &st.config.detect_route, &rec_path);
            st.mode_fallback_notice = notice;
            (id, st.config.clone(), eff)
        };
        let live_worker = if cfg.detect_route == "standard" {
            let shared_cb = Arc::clone(&self.ctx.shared);
            let host_cb = Arc::clone(&self.ctx.host);
            let rec_cb = rec_path.clone();
            let mode_cb = effective_mode.clone();
            let out_cfg = cfg.output_dir.clone();
            let add_ch = cfg.add_chapters;
            let det_cfg = LiveDetectorConfig {
                min_match_duration_s: cfg.min_match_duration_s,
                min_blackout_duration_s: cfg.min_blackout_duration_s,
                ..Default::default()
            };
            Some(Arc::new(LiveDetectorWorker::spawn(det_cfg, move |boundary| {
                if add_ch {
                    shared_cb
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .pending_chapters
                        .push_back(ChapterMarker {
                            name: format!("Match {}", boundary.match_index),
                            timestamp_s: boundary.end_s,
                        });
                }
                if mode_cb == "option3" {
                    let cancel = Arc::new(JobCancellation::new());
                    let cancel_bg = Arc::clone(&cancel);
                    let shared_cut = Arc::clone(&shared_cb);
                    let host_cut = Arc::clone(&host_cb);
                    let rec_cut = rec_cb.clone();
                    let out_dir = derive_output_dir(&rec_cb, &out_cfg);
                    let handle = thread::spawn(move || {
                        let m = host_cut
                            .run_option3_cut(session_id, &rec_cut, &out_dir, &boundary, &cancel_bg);
                        shared_cut
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .option3_cuts
                            .push(m);
                    });
                    shared_cb
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .active_cuts
                        .push(ActiveCut { cancel, handle });
                }
            })))
        } else {
            None
        };
        let mut st = self.ctx.shared.lock().unwrap_or_else(|e| e.into_inner());
        st.active_session = Some(ActiveSession {
            session_id,
            recording_path: rec_path,
            mode: effective_mode,
            detect_route: cfg.detect_route,
            started_at_ms: now_ms(),
            live_worker,
        });
        drop(st);
        self.ctx.cv.notify_all();
    }

    pub fn on_recording_stop(&self, recording_path: &str, frames_dropped: u64, total_frames: u64) {
        let stop_t0 = Instant::now();
        let active = {
            let mut st = self.ctx.shared.lock().unwrap_or_else(|e| e.into_inner());
            st.recording_active = false;
            st.last_recording_stop = Some(stop_t0);
            st.last_obs_frames_dropped = frames_dropped;
            st.last_obs_total_frames = total_frames;
            st.active_session.take()
        };
        let stopped_at_ms = now_ms();
        let stopped_at_iso = iso_utc_now();
        let (session_id, final_path, mode, route, started_at_ms, snap, mut live_data) =
            if let Some(s) = active {
                let (snap, mut live_data) = s
                    .live_worker
                    .map(|w| w.stop_and_take_result())
                    .unwrap_or_default();
                live_data.stopped_at_iso = stopped_at_iso;
                let p = if recording_path.is_empty() {
                    s.recording_path.to_string_lossy().into_owned()
                } else {
                    recording_path.to_string()
                };
                (
                    s.session_id,
                    p,
                    s.mode,
                    s.detect_route,
                    s.started_at_ms,
                    snap,
                    live_data,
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
                    0,
                    recording_path.to_string(),
                    cfg.mode,
                    cfg.detect_route,
                    stopped_at_ms,
                    LiveDetectorSnapshot::default(),
                    LiveRecordingData {
                        stopped_at_iso,
                        ..Default::default()
                    },
                )
            };
        let mut st = self.ctx.shared.lock().unwrap_or_else(|e| e.into_inner());
        let cfg = st.config.clone();
        if cfg.auto_process && !final_path.is_empty() {
            let mut job = make_job(
                &mut st.next_job_id,
                Some(session_id),
                &final_path,
                &mode,
                &route,
                &cfg,
            );
            if route == "standard" && !live_data.brightness_trace.is_empty() {
                job.live_samples_path =
                    write_live_samples_temp(job.job_id, &live_data.brightness_trace);
                job.live_recording = Some(std::mem::take(&mut live_data));
            }
            st.job_cancels
                .insert(job.job_id, Arc::new(JobCancellation::new()));
            st.jobs.push(job);
        }
        st.sessions.push(SessionMetric {
            session_id,
            recording_path: final_path,
            mode,
            detect_route: route,
            started_at_ms,
            stopped_at_ms,
            stop_to_enqueue_ms: stop_t0.elapsed().as_millis() as u64,
            obs_frames_dropped: frames_dropped,
            obs_total_frames: total_frames,
            live: snap,
        });
        drop(st);
        self.ctx.cv.notify_all();
    }

    fn active_live_worker(&self) -> Option<Arc<LiveDetectorWorker>> {
        let st = self.ctx.shared.try_lock().ok()?;
        st.active_session.as_ref()?.live_worker.as_ref().map(Arc::clone)
    }

    pub fn push_frame_y800(&self, data: &[u8], width: usize, height: usize, linesize: usize, ts_ns: u64) -> bool {
        self.active_live_worker().is_some_and(|w| w.try_push_y800(data, width, height, linesize, ts_ns))
    }

    pub fn push_scorebar_rgba(&self, data: &[u8], width: usize, height: usize, linesize: usize, ts_ns: u64) -> bool {
        self.active_live_worker().is_some_and(|w| w.try_push_scorebar_rgba(data, width, height, linesize, ts_ns))
    }

    pub fn record_callback_us(&self, elapsed_us: u64) {
        if let Ok(st) = self.ctx.shared.try_lock() {
            if let Some(w) = st
                .active_session
                .as_ref()
                .and_then(|s| s.live_worker.as_ref())
            {
                w.record_callback_latency_us(elapsed_us);
            }
        }
    }

    pub fn process_file(&self, video_path: &str) -> Result<u64, String> {
        let valid = validate_video_file(Path::new(video_path))?;
        let valid_str = valid.to_string_lossy().into_owned();
        let mut st = self.ctx.shared.lock().unwrap_or_else(|e| e.into_inner());
        let cfg = st.config.clone();
        let job = make_job(
            &mut st.next_job_id,
            None,
            &valid_str,
            "option3b",
            &cfg.detect_route,
            &cfg,
        );
        let id = job.job_id;
        st.job_cancels.insert(id, Arc::new(JobCancellation::new()));
        st.jobs.push(job);
        self.ctx.cv.notify_all();
        Ok(id)
    }

    pub fn cancel_all(&self) {
        let (job_cancels, cut_cancels) = {
            let mut st = self.ctx.shared.lock().unwrap_or_else(|e| e.into_inner());
            for j in &mut st.jobs {
                if matches!(j.status, JobStatus::PendingDeferred | JobStatus::Running) {
                    j.status = JobStatus::Cancelled;
                    j.phase = "cancelled".to_string();
                    j.finished_at_ms = Some(now_ms());
                    j.live_recording = None;
                    cleanup_temp_file(&mut j.live_samples_path);
                }
            }
            (
                st.job_cancels.values().cloned().collect::<Vec<_>>(),
                st.active_cuts
                    .iter()
                    .map(|c| Arc::clone(&c.cancel))
                    .collect::<Vec<_>>(),
            )
        };
        for c in job_cancels {
            c.cancel();
        }
        for c in cut_cancels {
            c.cancel();
        }
        self.ctx.cv.notify_all();
    }

    pub fn take_pending_chapters_json(&self) -> String {
        let items: Vec<ChapterMarker> = self
            .ctx
            .shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pending_chapters
            .drain(..)
            .collect();
        serde_json::to_string(&items).unwrap_or_else(|_| "[]".to_string())
    }

    pub fn get_state_json(&self) -> String {
        let st = self.ctx.shared.lock().unwrap_or_else(|e| e.into_inner());
        let tools = self.ctx.host.tools();
        let (sid, spath, aroute, lmc, in_fl, sb_frames, fr, fd) =
            st.active_session
                .as_ref()
                .map_or((None, None, None, 0, false, 0, 0, 0), |s| {
                    let snap = s.live_worker.as_deref().map(LiveDetectorWorker::snapshot);
                    (
                        Some(s.session_id),
                        Some(s.recording_path.to_string_lossy().into_owned()),
                        Some(s.detect_route.clone()),
                        snap.as_ref().map_or(0, |x| x.matches.len()),
                        snap.as_ref().is_some_and(|x| x.in_frontline),
                        snap.as_ref().map_or(0, |x| x.scorebar_frames_processed),
                        snap.as_ref().map_or(0, |x| x.frames_received),
                        snap.as_ref().map_or(0, |x| x.frames_dropped_channel),
                    )
                });
        let snap = StateSnapshot {
            recording_active: st.recording_active,
            current_session_id: sid,
            current_recording_path: spath,
            active_route: aroute,
            live_match_count: lmc,
            live_in_frontline: in_fl,
            live_scorebar_frames: sb_frames,
            frames_received: fr,
            frames_dropped_channel: fd,
            last_obs_frames_dropped: st.last_obs_frames_dropped,
            last_obs_total_frames: st.last_obs_total_frames,
            mode_fallback_notice: st.mode_fallback_notice.clone(),
            integrity_error: st.integrity_error.clone(),
            config: st.config.clone(),
            jobs: st.jobs.clone(),
            bundled_allaganeye_found: tools.bundled_allaganeye_found,
            bundled_ffmpeg_found: tools.bundled_ffmpeg_found,
        };
        serde_json::to_string(&snap).unwrap_or_else(|_| "{}".to_string())
    }

    pub fn get_metrics_json(&self) -> String {
        let st = self.ctx.shared.lock().unwrap_or_else(|e| e.into_inner());
        let tools = self.ctx.host.tools();
        let snap = MetricsSnapshot {
            sessions: st.sessions.clone(),
            option3_cuts: st.option3_cuts.clone(),
            jobs: st.jobs.clone(),
            integrity_error: st.integrity_error.clone(),
            bundled_allaganeye_found: tools.bundled_allaganeye_found,
            bundled_ffmpeg_found: tools.bundled_ffmpeg_found,
        };
        serde_json::to_string(&snap).unwrap_or_else(|_| "{}".to_string())
    }
}

impl Drop for SessionManager {
    fn drop(&mut self) {
        self.cancel_all();
        let (stale_session, cuts) = {
            let mut st = self.ctx.shared.lock().unwrap_or_else(|e| e.into_inner());
            st.shutdown = true;
            for j in &mut st.jobs {
                j.live_recording = None;
                cleanup_temp_file(&mut j.live_samples_path);
            }
            (
                st.active_session.take(),
                std::mem::take(&mut st.active_cuts),
            )
        };
        if let Some(s) = stale_session {
            if let Some(worker) = s.live_worker {
                let _ = worker.stop_and_take_result();
            }
        }
        self.ctx.cv.notify_all();
        if let Some(j) = self.dispatcher.take() {
            let _ = j.join();
        }
        for cut in cuts {
            let _ = cut.handle.join();
        }
    }
}

fn dispatcher_loop(ctx: DispatchCtx) {
    let debounce = ctx.host.debounce_duration();
    loop {
        let next = {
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
                        if st.jobs[idx].session_id.is_some() {
                            if let Some(stopped) = st.last_recording_stop {
                                let elapsed = stopped.elapsed();
                                if elapsed < debounce {
                                    let (g, _) = ctx
                                        .cv
                                        .wait_timeout(st, debounce - elapsed)
                                        .unwrap_or_else(|e| e.into_inner());
                                    st = g;
                                    continue;
                                }
                            }
                        }
                        st.jobs[idx].status = JobStatus::Running;
                        let job = st.jobs[idx].clone();
                        let cancel = st
                            .job_cancels
                            .get(&job.job_id)
                            .cloned()
                            .unwrap_or_else(|| Arc::new(JobCancellation::new()));
                        break Some((job, st.config.clone(), cancel));
                    }
                }
                st = ctx.cv.wait(st).unwrap_or_else(|e| e.into_inner());
            }
        };
        if let Some((job, cfg, cancel)) = next {
            execute_job(&ctx, job, cfg, cancel);
        }
    }
}

enum MinimapStageResult {
    Done(u64),
    Cancelled,
    Deferred,
}

const MAX_MINIMAP_CROP_BATCHES: usize = 64;

fn run_minimap_stage(
    ctx: &DispatchCtx,
    job: &JobRecord,
    metadata_path: &Path,
    cancel: &JobCancellation,
    p0: u32,
    p1: u32,
) -> MinimapStageResult {
    let step_t0 = Instant::now();
    let proposal_mid = p0 + (p1.saturating_sub(p0)) / 2;
    let proposal_spec = CliRunSpec {
        args: vec![
            OsString::from("minimap"),
            metadata_path.as_os_str().to_os_string(),
            OsString::from("--json"),
        ],
        phase: "minimap".to_string(),
        pct_start: p0,
        pct_end: proposal_mid,
    };
    let prop_res = ctx.host.run_cli_step(&proposal_spec, cancel, &mut |pct| {
        update_job(ctx, job.job_id, |j| {
            j.progress_pct = j.progress_pct.max(pct)
        });
    });
    if cancel.is_cancelled() {
        return MinimapStageResult::Cancelled;
    }
    let Ok(outcome) = prop_res else {
        return MinimapStageResult::Done(step_t0.elapsed().as_millis() as u64);
    };
    if !matches!(outcome.exit_code, 0 | 4) {
        return MinimapStageResult::Done(step_t0.elapsed().as_millis() as u64);
    }
    let valid_indexes = read_match_indexes(metadata_path);
    let filtered_proposals: Vec<_> = outcome
        .minimap_proposals
        .iter()
        .filter(|p| valid_indexes.contains(&p.match_index))
        .cloned()
        .collect();
    let batches: Vec<_> = crate::host::group_minimap_crop_batches(&filtered_proposals)
        .into_iter()
        .take(MAX_MINIMAP_CROP_BATCHES)
        .collect();
    if batches.is_empty() {
        return MinimapStageResult::Done(step_t0.elapsed().as_millis() as u64);
    }
    for ((x, y, w, h), indexes) in batches {
        if cancel.is_cancelled() || is_shutdown(ctx) {
            return MinimapStageResult::Cancelled;
        }
        if is_recording_active(ctx) {
            return MinimapStageResult::Deferred;
        }
        let include_csv = indexes
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let crop_spec = CliRunSpec {
            args: vec![
                OsString::from("minimap"),
                metadata_path.as_os_str().to_os_string(),
                OsString::from("--region"),
                OsString::from(format!("{x},{y},{w},{h}")),
                OsString::from("--include"),
                OsString::from(include_csv),
                OsString::from("--json"),
            ],
            phase: "minimap".to_string(),
            pct_start: proposal_mid,
            pct_end: p1,
        };
        let crop_res = ctx.host.run_cli_step(&crop_spec, cancel, &mut |pct| {
            update_job(ctx, job.job_id, |j| {
                j.progress_pct = j.progress_pct.max(pct)
            });
        });
        if cancel.is_cancelled() {
            return MinimapStageResult::Cancelled;
        }
        if !matches!(crop_res, Ok(o) if o.exit_code == 0) {
            continue;
        }
    }
    MinimapStageResult::Done(step_t0.elapsed().as_millis() as u64)
}

fn mark_indicators_failed(metadata_path: &Path) {
    let Ok(raw) = fs::read_to_string(metadata_path) else {
        return;
    };
    let Ok(mut doc) = serde_json::from_str::<Value>(&raw) else {
        return;
    };
    let Some(obj) = doc.as_object_mut() else {
        return;
    };
    obj.insert("indicator_status".into(), json!("failed"));
    let warnings = obj.entry("warnings").or_insert_with(|| json!([]));
    if let Some(arr) = warnings.as_array_mut() {
        let exists = arr
            .iter()
            .any(|w| w.get("code").and_then(Value::as_str) == Some("indicators_failed"));
        if !exists {
            arr.push(json!({
                "code": "indicators_failed",
                "message_en": default_warning_message("indicators_failed"),
                "severity": "warn",
            }));
        }
    }
    let _ = write_metadata_atomic(metadata_path, &doc);
}

fn try_write_live_metadata(
    ctx: &DispatchCtx,
    job: &JobRecord,
    cfg: &PluginConfig,
    out_dir: &Path,
    metadata_path: &Path,
    cancel: &JobCancellation,
) -> Option<usize> {
    let detect_started_at = iso_utc_now();
    let live = job.live_recording.as_ref()?;
    let probe = ctx.host.probe_video(Path::new(&job.video_path)).ok()?;
    if cancel.is_cancelled() || is_shutdown(ctx) {
        return None;
    }
    if !probe.duration.is_finite() || probe.duration <= 0.0 || !probe.fps.is_finite() || probe.fps <= 0.0 {
        return None;
    }
    let det_cfg = LiveDetectorConfig {
        min_match_duration_s: cfg.min_match_duration_s,
        min_blackout_duration_s: cfg.min_blackout_duration_s,
        ..Default::default()
    };
    let finalized = finalize_live_boundaries_with_trace(
        &live.brightness_trace,
        &live.scorebar_trace,
        probe.duration,
        &det_cfg,
    )?;
    let (active_boundaries, post_match_boundaries) = partition_post_match(&finalized.boundaries);
    let placeholder_paths: Vec<PathBuf> = (0..active_boundaries.len())
        .map(|i| PathBuf::from(format!("match_{:03}.mp4", i + 1)))
        .collect();
    let gaps = find_gaps(&finalized.boundaries, DEFAULT_MIN_GAP_SECS);
    let system_info = ctx.host.system_info();
    let brightness_samples =
        build_brightness_samples(&finalized.cleaned_brightness, BRIGHTNESS_TIMELINE_TARGET_SAMPLES)
            .filter(|bs| bs.interval_s > 0.0);
    let effective_interval = finalized.sample_interval_s;
    let split_cfg = SplitConfig {
        output_dir: out_dir.to_path_buf(),
        sample_interval: effective_interval,
        blackout_threshold: det_cfg.blackout_threshold,
        min_match_duration: cfg.min_match_duration_s,
        min_blackout_duration: cfg.min_blackout_duration_s,
        ..SplitConfig::default()
    };
    let warnings = build_warnings();
    let capture_regions = json!({
        "coarse": { "x": 0.0, "y": 0.0, "w": 1.0, "h": 1.0, "confidence": 1.0, "source": "fallback" },
        "segments": [],
        "fallback_reason": null,
    });
    let detect_completed_at = iso_utc_now();
    let detected_at = if live.stopped_at_iso.is_empty() {
        detect_completed_at.clone()
    } else {
        live.stopped_at_iso.clone()
    };
    let mut payload = build_metadata_payload(&MetadataBuildInput {
        video_path: Path::new(&job.video_path),
        source_duration: probe.duration,
        source_fps: probe.fps,
        detected_at: &detected_at,
        detection_started_at: &detect_started_at,
        detection_completed_at: &detect_completed_at,
        effective_interval,
        config: &split_cfg,
        boundaries: &active_boundaries,
        post_match_boundaries: &post_match_boundaries,
        output_files: &placeholder_paths,
        gaps: &gaps,
        system_info: &system_info,
        brightness_samples: brightness_samples.as_ref(),
        masked_fallback_used: false,
        warnings: Some(&warnings),
        capture_regions: Some(&capture_regions),
        cwd_override: None,
    })
    .ok()?;
    payload.insert("indicator_status".into(), json!("skipped"));
    if cancel.is_cancelled() || is_shutdown(ctx) {
        return None;
    }
    write_metadata_atomic(metadata_path, &Value::Object(payload)).ok()?;
    Some(active_boundaries.len())
}

fn execute_job(
    ctx: &DispatchCtx,
    mut job: JobRecord,
    cfg: PluginConfig,
    cancel: Arc<JobCancellation>,
) {
    let t0 = Instant::now();
    let out_dir = PathBuf::from(&job.output_dir);
    let metadata_path = out_dir.join("metadata.json");
    if let Err(err) = fs::create_dir_all(&out_dir) {
        return finish_job(
            ctx,
            job.job_id,
            JobStatus::Failed,
            "failed",
            Some(format!("mkdir failed: {err}")),
            t0,
        );
    }
    let mut final_error: Option<String> = None;
    let stages = [
        (JobStage::DetectDone, "detecting", 0, 50, true),
        (JobStage::ExportDone, "exporting", 50, 85, true),
        (JobStage::MinimapDone, "minimap", 85, 92, cfg.auto_minimap),
        (JobStage::ClipsDone, "clips", 92, 100, cfg.auto_clips),
    ];
    for (target, phase, p0, p1, enabled) in stages {
        if !enabled || job.completed_stage >= target {
            continue;
        }
        if cancel.is_cancelled() || is_shutdown(ctx) {
            return finish_job(ctx, job.job_id, JobStatus::Cancelled, "cancelled", None, t0);
        }
        if is_recording_active(ctx) {
            return defer_job(ctx, job.job_id);
        }
        if target == JobStage::MinimapDone {
            update_job(ctx, job.job_id, |j| {
                j.phase = phase.to_string();
                j.progress_pct = j.progress_pct.max(p0);
            });
            match run_minimap_stage(ctx, &job, &metadata_path, &cancel, p0, p1) {
                MinimapStageResult::Done(elapsed) => {
                    job.completed_stage = target;
                    update_job(ctx, job.job_id, |j| {
                        j.completed_stage = target;
                        j.progress_pct = p1;
                        j.minimap_ms = Some(elapsed);
                    });
                    continue;
                }
                MinimapStageResult::Cancelled => {
                    return finish_job(ctx, job.job_id, JobStatus::Cancelled, "cancelled", None, t0);
                }
                MinimapStageResult::Deferred => {
                    return defer_job(ctx, job.job_id);
                }
            }
        }
        if target == JobStage::DetectDone
            && job.detect_route == "standard"
            && job.live_recording.is_some()
        {
            update_job(ctx, job.job_id, |j| {
                j.phase = phase.to_string();
                j.progress_pct = j.progress_pct.max(p0);
            });
            let step_t0 = Instant::now();
            let written = try_write_live_metadata(ctx, &job, &cfg, &out_dir, &metadata_path, &cancel);
            if cancel.is_cancelled() || is_shutdown(ctx) {
                return finish_job(ctx, job.job_id, JobStatus::Cancelled, "cancelled", None, t0);
            }
            if let Some(mc) = written {
                let elapsed = step_t0.elapsed().as_millis() as u64;
                job.completed_stage = target;
                job.used_live_metadata = true;
                job.live_recording = None;
                update_job(ctx, job.job_id, |j| {
                    j.completed_stage = target;
                    j.progress_pct = p1;
                    j.detect_ms = Some(elapsed);
                    j.match_count = mc;
                    j.used_live_metadata = true;
                    j.live_recording = None;
                    cleanup_temp_file(&mut j.live_samples_path);
                });
                continue;
            }
        }
        let mut step_p0 = p0;
        if target == JobStage::ClipsDone && job.used_live_metadata {
            update_job(ctx, job.job_id, |j| {
                j.phase = phase.to_string();
                j.progress_pct = j.progress_pct.max(p0);
            });
            let ind_mid = p0 + (p1.saturating_sub(p0)) / 2;
            let ind_spec = CliRunSpec {
                args: vec![
                    OsString::from("indicators"),
                    metadata_path.as_os_str().to_os_string(),
                    OsString::from("--json"),
                ],
                phase: phase.to_string(),
                pct_start: p0,
                pct_end: ind_mid,
            };
            let ind_res = ctx.host.run_cli_step(&ind_spec, &cancel, &mut |pct| {
                update_job(ctx, job.job_id, |j| {
                    j.progress_pct = j.progress_pct.max(pct)
                });
            });
            if cancel.is_cancelled() || is_shutdown(ctx) {
                return finish_job(ctx, job.job_id, JobStatus::Cancelled, "cancelled", None, t0);
            }
            match ind_res {
                Ok(o) if o.exit_code == 0 => {
                    job.used_live_metadata = false;
                    update_job(ctx, job.job_id, |j| j.used_live_metadata = false);
                    if is_recording_active(ctx) {
                        return defer_job(ctx, job.job_id);
                    }
                    step_p0 = ind_mid;
                }
                other => {
                    let msg = match other {
                        Ok(o) => format!("indicators failed with exit code {}", o.exit_code),
                        Err(err) => format!("indicators failed: {err}"),
                    };
                    mark_indicators_failed(&metadata_path);
                    final_error = Some(msg);
                    job.used_live_metadata = false;
                    job.completed_stage = target;
                    update_job(ctx, job.job_id, |j| {
                        j.used_live_metadata = false;
                        j.completed_stage = target;
                        j.progress_pct = p1;
                    });
                    continue;
                }
            }
        }
        let args = build_stage_args(target, &job, &cfg, &out_dir, &metadata_path);
        update_job(ctx, job.job_id, |j| {
            j.phase = phase.to_string();
            j.progress_pct = j.progress_pct.max(step_p0);
        });
        let step_t0 = Instant::now();
        let spec = CliRunSpec {
            args,
            phase: phase.to_string(),
            pct_start: step_p0,
            pct_end: p1,
        };
        let res = ctx.host.run_cli_step(&spec, &cancel, &mut |pct| {
            update_job(ctx, job.job_id, |j| {
                j.progress_pct = j.progress_pct.max(pct)
            });
        });
        let elapsed = step_t0.elapsed().as_millis() as u64;
        if cancel.is_cancelled() {
            return finish_job(ctx, job.job_id, JobStatus::Cancelled, "cancelled", None, t0);
        }
        match res {
            Ok(outcome) if outcome.exit_code == 0 => {
                job.completed_stage = target;
                let mc = (target == JobStage::DetectDone).then(|| read_match_count(&metadata_path));
                update_job(ctx, job.job_id, |j| {
                    j.completed_stage = target;
                    j.progress_pct = p1;
                    match target {
                        JobStage::DetectDone => {
                            j.detect_ms = Some(elapsed);
                            j.match_count = mc.unwrap_or(0);
                            j.live_recording = None;
                            cleanup_temp_file(&mut j.live_samples_path);
                        }
                        JobStage::ExportDone => j.export_ms = Some(elapsed),
                        JobStage::MinimapDone => j.minimap_ms = Some(elapsed),
                        JobStage::ClipsDone => j.clips_ms = Some(elapsed),
                        JobStage::Pending => {}
                    }
                });
            }
            Ok(outcome) if matches!(target, JobStage::DetectDone | JobStage::ExportDone) => {
                return finish_job(
                    ctx,
                    job.job_id,
                    JobStatus::Failed,
                    "failed",
                    Some(format!("{phase} failed with exit code {}", outcome.exit_code)),
                    t0,
                );
            }
            Err(msg) if matches!(target, JobStage::DetectDone | JobStage::ExportDone) => {
                return finish_job(ctx, job.job_id, JobStatus::Failed, "failed", Some(msg), t0);
            }
            _ => {
                job.completed_stage = target;
                update_job(ctx, job.job_id, |j| j.completed_stage = target);
            }
        }
    }
    finish_job(
        ctx,
        job.job_id,
        JobStatus::Completed,
        "completed",
        final_error,
        t0,
    );
}

fn build_stage_args(
    target: JobStage,
    job: &JobRecord,
    cfg: &PluginConfig,
    out_dir: &Path,
    metadata_path: &Path,
) -> Vec<OsString> {
    match target {
        JobStage::DetectDone => {
            let mut a = vec![
                OsString::from("detect"),
                OsString::from(&job.video_path),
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
                "masked" => a.push(OsString::from("--masked")),
                "vtuber" => a.push(OsString::from("--vtuber")),
                _ => {
                    if let Some(lp) = &job.live_samples_path {
                        a.push(OsString::from("--live-samples"));
                        a.push(lp.as_os_str().to_os_string());
                    }
                }
            }
            if !cfg.auto_clips {
                a.push(OsString::from("--no-indicators"));
            }
            a
        }
        JobStage::ExportDone => vec![
            OsString::from("export"),
            metadata_path.as_os_str().to_os_string(),
            OsString::from("-o"),
            out_dir.as_os_str().to_os_string(),
            OsString::from("--codec"),
            OsString::from(&job.codec),
            OsString::from("--json"),
        ],
        JobStage::ClipsDone => vec![
            OsString::from("clips"),
            metadata_path.as_os_str().to_os_string(),
            OsString::from("--rank"),
            OsString::from("--top"),
            OsString::from(format!("{}", cfg.clips_top)),
            OsString::from("--json"),
        ],
        JobStage::Pending | JobStage::MinimapDone => Vec::new(),
    }
}

fn make_job(
    next_id: &mut u64,
    session_id: Option<u64>,
    video_path: &str,
    mode: &str,
    route: &str,
    cfg: &PluginConfig,
) -> JobRecord {
    let job_id = *next_id;
    *next_id += 1;
    JobRecord {
        job_id,
        session_id,
        video_path: video_path.to_string(),
        output_dir: derive_output_dir(Path::new(video_path), &cfg.output_dir)
            .to_string_lossy()
            .into_owned(),
        mode: mode.to_string(),
        detect_route: route.to_string(),
        codec: cfg.codec.clone(),
        status: JobStatus::PendingDeferred,
        completed_stage: JobStage::Pending,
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
        live_samples_path: None,
        live_recording: None,
        used_live_metadata: false,
    }
}

fn update_job<F: FnOnce(&mut JobRecord)>(ctx: &DispatchCtx, job_id: u64, f: F) {
    if let Some(j) = ctx
        .shared
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .jobs
        .iter_mut()
        .find(|j| j.job_id == job_id)
    {
        f(j);
    }
}

fn defer_job(ctx: &DispatchCtx, job_id: u64) {
    update_job(ctx, job_id, |j| {
        j.status = JobStatus::PendingDeferred;
        j.phase = "deferred_recording".to_string();
    });
}

fn finish_job(
    ctx: &DispatchCtx,
    job_id: u64,
    status: JobStatus,
    phase: &str,
    error: Option<String>,
    t0: Instant,
) {
    let mut st = ctx.shared.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(j) = st.jobs.iter_mut().find(|j| j.job_id == job_id) {
        j.status = status;
        j.phase = phase.to_string();
        j.error = error;
        if status == JobStatus::Completed {
            j.progress_pct = 100;
        }
        j.total_ms = Some(t0.elapsed().as_millis() as u64);
        j.finished_at_ms = Some(now_ms());
        j.live_recording = None;
        cleanup_temp_file(&mut j.live_samples_path);
    }
    st.job_cancels.remove(&job_id);
}

fn is_recording_active(ctx: &DispatchCtx) -> bool {
    ctx.shared
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .recording_active
}
fn is_shutdown(ctx: &DispatchCtx) -> bool {
    ctx.shared
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .shutdown
}

fn write_live_samples_temp(job_id: u64, trace: &[(f64, f64)]) -> Option<PathBuf> {
    let seq = LIVE_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "allaganeye-obs-live-{}-{job_id}-{seq}.json",
        std::process::id()
    ));
    let payload = LiveSamplesPayload {
        schema_version: LIVE_SAMPLES_SCHEMA_VERSION,
        samples: trace.iter().map(|&(t, b)| [t, b]).collect(),
    };
    let body = serde_json::to_vec(&payload).ok()?;
    fs::write(&path, body).ok().map(|()| path)
}

fn cleanup_temp_file(path: &mut Option<PathBuf>) {
    if let Some(p) = path.take() {
        let _ = fs::remove_file(p);
    }
}

fn read_match_count(metadata_path: &Path) -> usize {
    fs::read_to_string(metadata_path)
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .and_then(|v| v.get("matches")?.as_array().map(Vec::len))
        .unwrap_or(0)
}

fn read_match_indexes(metadata_path: &Path) -> HashSet<usize> {
    fs::read_to_string(metadata_path)
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .and_then(|v| {
            Some(
                v.get("matches")?
                    .as_array()?
                    .iter()
                    .filter_map(|m| m.get("index")?.as_u64().and_then(|n| usize::try_from(n).ok()))
                    .collect(),
            )
        })
        .unwrap_or_default()
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
