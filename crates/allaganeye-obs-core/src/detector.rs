//! Non-blocking Y800 brightness worker and live match detector reusing `allaganeye-core`.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use allaganeye_core::video::detector_alg::{
    MatchBoundary, OnlineMatchDetector, BLACKOUT_THRESHOLD_UPPER_MARGIN,
};
use serde::{Deserialize, Serialize};

pub const CHANNEL_CAPACITY: usize = 4;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiveDetectorConfig {
    pub blackout_threshold: f64,
    pub upper_margin: f64,
    pub min_blackout_duration_s: f64,
    pub min_match_duration_s: f64,
}

impl Default for LiveDetectorConfig {
    fn default() -> Self {
        Self {
            blackout_threshold: 15.0,
            upper_margin: BLACKOUT_THRESHOLD_UPPER_MARGIN,
            min_blackout_duration_s: 3.0,
            min_match_duration_s: 300.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveMatchBoundary {
    pub match_index: u32,
    pub start_s: f64,
    pub end_s: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CallbackLatencySummary {
    pub count: u64,
    pub p50_us: u64,
    pub p95_us: u64,
    pub p99_us: u64,
    pub max_us: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LiveDetectorSnapshot {
    pub frames_received: u64,
    pub frames_processed: u64,
    pub frames_dropped_channel: u64,
    pub last_brightness: Option<f64>,
    pub matches: Vec<LiveMatchBoundary>,
    pub callback_latency: CallbackLatencySummary,
}

/// Compute mean brightness over a Y800 grayscale plane using `u64` accumulation.
pub fn compute_mean_brightness_y800(
    data: &[u8],
    width: usize,
    height: usize,
    linesize: usize,
) -> Option<f64> {
    let required = required_plane_bytes(width, height, linesize)?;
    if data.len() < required {
        return None;
    }
    let mut sum: u64 = 0;
    for row in 0..height {
        let start = row * linesize;
        for &px in &data[start..start + width] {
            sum += u64::from(px);
        }
    }
    Some(sum as f64 / width.checked_mul(height)? as f64)
}

fn required_plane_bytes(width: usize, height: usize, linesize: usize) -> Option<usize> {
    if width == 0 || height == 0 || linesize < width {
        return None;
    }
    height
        .checked_sub(1)?
        .checked_mul(linesize)?
        .checked_add(width)
}

pub fn summarize_latency_us(samples: &[u64]) -> CallbackLatencySummary {
    if samples.is_empty() {
        return CallbackLatencySummary::default();
    }
    let mut sorted = samples.to_vec();
    sorted.sort_unstable();
    let last = sorted.len() - 1;
    let pct = |num: usize| sorted[(last * num) / 100];
    CallbackLatencySummary {
        count: sorted.len() as u64,
        p50_us: pct(50),
        p95_us: pct(95),
        p99_us: pct(99),
        max_us: sorted[last],
    }
}

#[derive(Debug, Clone)]
pub struct LiveMatchState {
    config: LiveDetectorConfig,
    online: OnlineMatchDetector,
    first_ts_ns: Option<u64>,
    in_blackout: bool,
    blackout_start_s: Option<f64>,
    active_start_s: Option<f64>,
    active_end_s: Option<f64>,
    emitted_for_blackout: bool,
    next_match_index: u32,
    matches: Vec<LiveMatchBoundary>,
    last_brightness: Option<f64>,
}

impl LiveMatchState {
    pub fn new(config: LiveDetectorConfig) -> Self {
        let online = OnlineMatchDetector::new(
            1.0,
            config.blackout_threshold,
            config.min_match_duration_s,
            config.min_blackout_duration_s,
        );
        Self {
            config,
            online,
            first_ts_ns: None,
            in_blackout: false,
            blackout_start_s: None,
            active_start_s: None,
            active_end_s: None,
            emitted_for_blackout: false,
            next_match_index: 1,
            matches: Vec::new(),
            last_brightness: None,
        }
    }

    pub fn push_brightness_ns(&mut self, ts_ns: u64, brightness: f64) -> Option<LiveMatchBoundary> {
        let base = *self.first_ts_ns.get_or_insert(ts_ns);
        self.push_brightness_s(
            ts_ns.saturating_sub(base) as f64 / 1_000_000_000.0,
            brightness,
        )
    }

    pub fn push_brightness_s(&mut self, t_s: f64, brightness: f64) -> Option<LiveMatchBoundary> {
        if !t_s.is_finite() || !brightness.is_finite() {
            return None;
        }
        self.last_brightness = Some(brightness);
        self.online.push_sample(t_s, brightness);
        let cutoff = self.config.blackout_threshold + self.config.upper_margin;
        if brightness < cutoff {
            if !self.in_blackout {
                self.in_blackout = true;
                self.blackout_start_s = Some(t_s);
                self.emitted_for_blackout = false;
            }
            let b_start = self.blackout_start_s.unwrap_or(t_s);
            if !self.emitted_for_blackout && (t_s - b_start) >= self.config.min_blackout_duration_s
            {
                self.emitted_for_blackout = true;
                if let (Some(ms), Some(me)) = (self.active_start_s.take(), self.active_end_s.take())
                {
                    if (me - ms) >= self.config.min_match_duration_s {
                        let boundary = LiveMatchBoundary {
                            match_index: self.next_match_index,
                            start_s: ms,
                            end_s: me,
                        };
                        self.next_match_index += 1;
                        self.matches.push(boundary.clone());
                        return Some(boundary);
                    }
                }
            }
            None
        } else {
            self.in_blackout = false;
            self.blackout_start_s = None;
            self.emitted_for_blackout = false;
            if self.active_start_s.is_none() {
                self.active_start_s = Some(t_s);
            }
            self.active_end_s = Some(t_s);
            None
        }
    }

    pub fn matches(&self) -> &[LiveMatchBoundary] {
        &self.matches
    }

    pub fn last_brightness(&self) -> Option<f64> {
        self.last_brightness
    }

    pub fn trace(&self) -> &[(f64, f64)] {
        self.online.samples()
    }

    pub fn finalize_offline(&self, total_duration_s: f64) -> Vec<MatchBoundary> {
        self.online.finalize(total_duration_s)
    }
}

struct FrameMsg {
    data: Vec<u8>,
    width: usize,
    height: usize,
    linesize: usize,
    timestamp_ns: u64,
}

struct WorkerShared {
    state: LiveMatchState,
    frames_processed: u64,
}

/// Bounded drop-when-full worker isolating brightness computation from the OBS render thread.
pub struct LiveDetectorWorker {
    sender: Option<SyncSender<FrameMsg>>,
    join: Option<JoinHandle<()>>,
    shared: Arc<Mutex<WorkerShared>>,
    latencies_us: Mutex<Vec<u64>>,
    frames_received: Arc<AtomicU64>,
    frames_dropped_channel: Arc<AtomicU64>,
}

impl LiveDetectorWorker {
    pub fn spawn<F: FnMut(LiveMatchBoundary) + Send + 'static>(
        config: LiveDetectorConfig,
        on_match: F,
    ) -> Self {
        Self::spawn_with_capacity(config, CHANNEL_CAPACITY, on_match)
    }

    pub fn spawn_with_capacity<F: FnMut(LiveMatchBoundary) + Send + 'static>(
        config: LiveDetectorConfig,
        capacity: usize,
        mut on_match: F,
    ) -> Self {
        let (tx, rx) = mpsc::sync_channel::<FrameMsg>(capacity.max(1));
        let shared = Arc::new(Mutex::new(WorkerShared {
            state: LiveMatchState::new(config),
            frames_processed: 0,
        }));
        let frames_received = Arc::new(AtomicU64::new(0));
        let frames_dropped_channel = Arc::new(AtomicU64::new(0));
        let shared_bg = Arc::clone(&shared);
        let join = thread::spawn(move || {
            while let Ok(msg) = rx.recv() {
                let b =
                    compute_mean_brightness_y800(&msg.data, msg.width, msg.height, msg.linesize);
                let found = {
                    let mut g = shared_bg.lock().unwrap_or_else(|e| e.into_inner());
                    g.frames_processed += 1;
                    b.and_then(|v| g.state.push_brightness_ns(msg.timestamp_ns, v))
                };
                if let Some(boundary) = found {
                    on_match(boundary);
                }
            }
        });
        Self {
            sender: Some(tx),
            join: Some(join),
            shared,
            latencies_us: Mutex::new(Vec::new()),
            frames_received,
            frames_dropped_channel,
        }
    }

    pub fn try_push_y800(
        &self,
        data: &[u8],
        width: usize,
        height: usize,
        linesize: usize,
        timestamp_ns: u64,
    ) -> bool {
        self.frames_received.fetch_add(1, Ordering::Relaxed);
        let enqueued = (|| -> Option<()> {
            let sender = self.sender.as_ref()?;
            let req = required_plane_bytes(width, height, linesize).filter(|&n| data.len() >= n)?;
            let data = data[..req].to_vec();
            sender
                .try_send(FrameMsg {
                    data,
                    width,
                    height,
                    linesize,
                    timestamp_ns,
                })
                .ok()
        })()
        .is_some();
        if !enqueued {
            self.frames_dropped_channel.fetch_add(1, Ordering::Relaxed);
        }
        enqueued
    }

    /// Record the current frame's callback latency without blocking the render thread.
    pub fn record_callback_latency_us(&self, elapsed_us: u64) {
        if let Ok(mut g) = self.latencies_us.try_lock() {
            g.push(elapsed_us);
        }
    }

    pub fn snapshot(&self) -> LiveDetectorSnapshot {
        let g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        let lats = self.latencies_us.lock().unwrap_or_else(|e| e.into_inner());
        LiveDetectorSnapshot {
            frames_received: self.frames_received.load(Ordering::Relaxed),
            frames_processed: g.frames_processed,
            frames_dropped_channel: self.frames_dropped_channel.load(Ordering::Relaxed),
            last_brightness: g.state.last_brightness(),
            matches: g.state.matches().to_vec(),
            callback_latency: summarize_latency_us(&lats),
        }
    }

    fn stop_thread(&mut self) {
        self.sender.take();
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }

    pub fn stop_and_take_result(mut self) -> (LiveDetectorSnapshot, Vec<(f64, f64)>) {
        self.stop_thread();
        let snap = self.snapshot();
        let trace = self
            .shared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .state
            .trace()
            .to_vec();
        (snap, trace)
    }
}

impl Drop for LiveDetectorWorker {
    fn drop(&mut self) {
        self.stop_thread();
    }
}
