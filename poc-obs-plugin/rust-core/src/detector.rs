//! Non-blocking online Y800 brightness detector for the OBS 33 PoC.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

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
            blackout_threshold: 20.0,
            upper_margin: 15.0,
            min_blackout_duration_s: 1.5,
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
    if width == 0 || height == 0 || linesize < width {
        return None;
    }
    let min_len = height
        .checked_sub(1)?
        .checked_mul(linesize)?
        .checked_add(width)?;
    if data.len() < min_len {
        return None;
    }

    let mut sum: u64 = 0;
    for row in 0..height {
        let start = row * linesize;
        let slice = &data[start..start + width];
        for &px in slice {
            sum += u64::from(px);
        }
    }
    let total_px = width.checked_mul(height)? as f64;
    Some(sum as f64 / total_px)
}

pub fn summarize_latency_us(samples: &[u64]) -> CallbackLatencySummary {
    if samples.is_empty() {
        return CallbackLatencySummary::default();
    }
    let mut sorted = samples.to_vec();
    sorted.sort_unstable();
    let len = sorted.len();
    let percentile = |num: usize, den: usize| -> u64 {
        let idx = ((len - 1) * num) / den;
        sorted[idx]
    };
    CallbackLatencySummary {
        count: len as u64,
        p50_us: percentile(50, 100),
        p95_us: percentile(95, 100),
        p99_us: percentile(99, 100),
        max_us: sorted[len - 1],
    }
}

#[derive(Debug, Clone)]
pub struct LiveMatchState {
    config: LiveDetectorConfig,
    first_ts_ns: Option<u64>,
    trace: Vec<(f64, f64)>,
    in_blackout: bool,
    blackout_start_s: Option<f64>,
    active_match_start_s: Option<f64>,
    active_match_end_s: Option<f64>,
    emitted_for_current_blackout: bool,
    next_match_index: u32,
    matches: Vec<LiveMatchBoundary>,
    last_brightness: Option<f64>,
}

impl LiveMatchState {
    pub fn new(config: LiveDetectorConfig) -> Self {
        Self {
            config,
            first_ts_ns: None,
            trace: Vec::new(),
            in_blackout: false,
            blackout_start_s: None,
            active_match_start_s: None,
            active_match_end_s: None,
            emitted_for_current_blackout: false,
            next_match_index: 1,
            matches: Vec::new(),
            last_brightness: None,
        }
    }

    pub fn push_brightness_ns(
        &mut self,
        timestamp_ns: u64,
        brightness: f64,
    ) -> Option<LiveMatchBoundary> {
        let base = *self.first_ts_ns.get_or_insert(timestamp_ns);
        let t_s = timestamp_ns.saturating_sub(base) as f64 / 1_000_000_000.0;
        self.push_brightness_s(t_s, brightness)
    }

    pub fn push_brightness_s(&mut self, t_s: f64, brightness: f64) -> Option<LiveMatchBoundary> {
        if !t_s.is_finite() || !brightness.is_finite() {
            return None;
        }
        self.last_brightness = Some(brightness);
        self.trace.push((t_s, brightness));

        let cutoff = self.config.blackout_threshold + self.config.upper_margin;
        if brightness < cutoff {
            if !self.in_blackout {
                self.in_blackout = true;
                self.blackout_start_s = Some(t_s);
                self.emitted_for_current_blackout = false;
            }
            let b_start = self.blackout_start_s.unwrap_or(t_s);
            if !self.emitted_for_current_blackout
                && (t_s - b_start) >= self.config.min_blackout_duration_s
            {
                if let (Some(m_start), Some(m_end)) =
                    (self.active_match_start_s, self.active_match_end_s)
                {
                    if (m_end - m_start) >= self.config.min_match_duration_s {
                        let boundary = LiveMatchBoundary {
                            match_index: self.next_match_index,
                            start_s: m_start,
                            end_s: m_end,
                        };
                        self.next_match_index += 1;
                        self.matches.push(boundary.clone());
                        self.active_match_start_s = None;
                        self.active_match_end_s = None;
                        self.emitted_for_current_blackout = true;
                        return Some(boundary);
                    }
                    // Short bright segment discarded once blackout confirms separation.
                    self.active_match_start_s = None;
                    self.active_match_end_s = None;
                }
                self.emitted_for_current_blackout = true;
            }
            None
        } else {
            if self.in_blackout {
                self.in_blackout = false;
                self.blackout_start_s = None;
                self.emitted_for_current_blackout = false;
            }
            if self.active_match_start_s.is_none() {
                self.active_match_start_s = Some(t_s);
            }
            self.active_match_end_s = Some(t_s);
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
        &self.trace
    }
}

struct FrameMsg {
    data: Vec<u8>,
    width: usize,
    height: usize,
    linesize: usize,
    timestamp_ns: u64,
    callback_us: u64,
}

struct WorkerShared {
    state: LiveMatchState,
    frames_processed: u64,
    callback_samples_us: Vec<u64>,
}

/// Bounded drop-when-full worker isolating brightness analysis from the OBS render thread.
pub struct LiveDetectorWorker {
    sender: Option<SyncSender<FrameMsg>>,
    join: Option<JoinHandle<()>>,
    shared: Arc<Mutex<WorkerShared>>,
    frames_received: Arc<AtomicU64>,
    frames_dropped_channel: Arc<AtomicU64>,
}

impl LiveDetectorWorker {
    pub fn spawn<F>(config: LiveDetectorConfig, on_match: F) -> Self
    where
        F: FnMut(LiveMatchBoundary) + Send + 'static,
    {
        Self::spawn_with_capacity(config, CHANNEL_CAPACITY, on_match)
    }

    pub fn spawn_with_capacity<F>(
        config: LiveDetectorConfig,
        capacity: usize,
        mut on_match: F,
    ) -> Self
    where
        F: FnMut(LiveMatchBoundary) + Send + 'static,
    {
        let (tx, rx) = mpsc::sync_channel::<FrameMsg>(capacity.max(1));
        let shared = Arc::new(Mutex::new(WorkerShared {
            state: LiveMatchState::new(config),
            frames_processed: 0,
            callback_samples_us: Vec::new(),
        }));
        let frames_received = Arc::new(AtomicU64::new(0));
        let frames_dropped_channel = Arc::new(AtomicU64::new(0));

        let shared_bg = Arc::clone(&shared);
        let join = thread::spawn(move || {
            while let Ok(msg) = rx.recv() {
                let brightness =
                    compute_mean_brightness_y800(&msg.data, msg.width, msg.height, msg.linesize);
                let maybe_match = {
                    let mut guard = shared_bg.lock().unwrap_or_else(|e| e.into_inner());
                    guard.frames_processed += 1;
                    guard.callback_samples_us.push(msg.callback_us);
                    brightness.and_then(|b| guard.state.push_brightness_ns(msg.timestamp_ns, b))
                };
                if let Some(boundary) = maybe_match {
                    on_match(boundary);
                }
            }
        });

        Self {
            sender: Some(tx),
            join: Some(join),
            shared,
            frames_received,
            frames_dropped_channel,
        }
    }

    /// Non-blocking enqueue. Returns `false` if full (frame dropped) or stopped.
    pub fn try_push_y800(
        &self,
        data: &[u8],
        width: usize,
        height: usize,
        linesize: usize,
        timestamp_ns: u64,
        callback_us: u64,
    ) -> bool {
        self.frames_received.fetch_add(1, Ordering::Relaxed);
        let Some(sender) = &self.sender else {
            self.frames_dropped_channel.fetch_add(1, Ordering::Relaxed);
            return false;
        };
        let required = match height
            .checked_sub(1)
            .and_then(|r| r.checked_mul(linesize))
            .and_then(|o| o.checked_add(width))
        {
            Some(n) if width > 0 && height > 0 && linesize >= width && data.len() >= n => n,
            _ => {
                self.frames_dropped_channel.fetch_add(1, Ordering::Relaxed);
                return false;
            }
        };
        let msg = FrameMsg {
            data: data[..required].to_vec(),
            width,
            height,
            linesize,
            timestamp_ns,
            callback_us,
        };
        match sender.try_send(msg) {
            Ok(()) => true,
            Err(TrySendError::Full(_)) | Err(TrySendError::Disconnected(_)) => {
                self.frames_dropped_channel.fetch_add(1, Ordering::Relaxed);
                false
            }
        }
    }

    pub fn snapshot(&self) -> LiveDetectorSnapshot {
        let guard = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        LiveDetectorSnapshot {
            frames_received: self.frames_received.load(Ordering::Relaxed),
            frames_processed: guard.frames_processed,
            frames_dropped_channel: self.frames_dropped_channel.load(Ordering::Relaxed),
            last_brightness: guard.state.last_brightness(),
            matches: guard.state.matches().to_vec(),
            callback_latency: summarize_latency_us(&guard.callback_samples_us),
        }
    }

    pub fn stop_and_snapshot(mut self) -> LiveDetectorSnapshot {
        self.sender.take();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
        self.snapshot()
    }
}

impl Drop for LiveDetectorWorker {
    fn drop(&mut self) {
        self.sender.take();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}
