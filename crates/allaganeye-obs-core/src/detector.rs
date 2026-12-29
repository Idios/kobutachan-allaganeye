//! Non-blocking Y800 brightness worker and live match detector reusing `allaganeye-core`.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use allaganeye_core::video::detector::{plan_leading_probe_points, plan_trailing_probe_points};
use allaganeye_core::video::detector_alg::{
    filter_and_extract_segments, group_blackout_regions, MatchBoundary, OnlineMatchDetector,
    BLACKOUT_THRESHOLD_UPPER_MARGIN, REFINE_INTERVAL, REFINED_MIN_BLACKOUT, TRANSITION_THRESHOLD,
};
use allaganeye_core::video::live_samples::validate_live_samples;
use allaganeye_core::video::scorebar_eval::{
    has_scorebar_v2_top_strip, majority_scorebar, IN_MATCH_MAX_DURATION, SCOREBAR_V2_PROBE_WIDTH,
    SCOREBAR_V2_TOP_STRIP_HEIGHT,
};
use serde::{Deserialize, Serialize};

pub const CHANNEL_CAPACITY: usize = 8;
pub const SCOREBAR_CHANNEL_CAPACITY: usize = 2;
const MAX_SCOREBAR_GAP_S: f64 = 5.0;
const MAX_MERGE_GAP_SAMPLE_INTERVAL_S: f64 = 3.0;
const SCOREBAR_TS_DEDUP_EPS_S: f64 = 1e-6;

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
    #[serde(default)]
    pub in_frontline: bool,
    #[serde(default)]
    pub scorebar_frames_received: u64,
    #[serde(default)]
    pub scorebar_frames_processed: u64,
    #[serde(default)]
    pub scorebar_frames_dropped: u64,
    pub matches: Vec<LiveMatchBoundary>,
    pub callback_latency: CallbackLatencySummary,
}

/// Finalized offline-equivalent boundaries together with deduplicated brightness samples.
#[derive(Debug, Clone)]
pub struct LiveFinalized {
    pub boundaries: Vec<MatchBoundary>,
    pub cleaned_brightness: Vec<(f64, f64)>,
    pub sample_interval_s: f64,
}

/// Accumulated live recording data used to emit `metadata.json` immediately on stop.
#[derive(Debug, Clone, Default)]
pub struct LiveRecordingData {
    pub brightness_trace: Vec<(f64, f64)>,
    pub scorebar_trace: Vec<(f64, bool)>,
    pub stopped_at_iso: String,
}

/// Convert a packed RGBA top strip (`1920 x height`, `height >= 45`) into contiguous RGB24 bytes.
pub fn rgba_strip_to_rgb24(
    data: &[u8],
    width: usize,
    height: usize,
    linesize: usize,
) -> Option<Vec<u8>> {
    if width != SCOREBAR_V2_PROBE_WIDTH || height < SCOREBAR_V2_TOP_STRIP_HEIGHT {
        return None;
    }
    let row_bytes = width.checked_mul(4)?;
    if linesize < row_bytes {
        return None;
    }
    let required = height
        .checked_sub(1)?
        .checked_mul(linesize)?
        .checked_add(row_bytes)?;
    if data.len() < required {
        return None;
    }
    let rgb_len = width.checked_mul(height)?.checked_mul(3)?;
    let mut rgb = Vec::with_capacity(rgb_len);
    for row in 0..height {
        let start = row * linesize;
        for px in data[start..start + row_bytes].as_chunks::<4>().0 {
            rgb.extend_from_slice(&px[..3]);
        }
    }
    Some(rgb)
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
    blackout_dark_end_s: Option<f64>,
    active_start_s: Option<f64>,
    active_end_s: Option<f64>,
    emitted_for_blackout: bool,
    next_match_index: u32,
    matches: Vec<LiveMatchBoundary>,
    last_brightness: Option<f64>,
    scorebar_trace: Vec<(f64, bool)>,
    frontline_window: VecDeque<bool>,
    in_frontline: bool,
}

impl LiveMatchState {
    pub fn new(config: LiveDetectorConfig) -> Self {
        let online = OnlineMatchDetector::new(
            REFINE_INTERVAL, config.blackout_threshold,
            config.min_match_duration_s, config.min_blackout_duration_s,
        );
        Self {
            config, online, first_ts_ns: None, in_blackout: false,
            blackout_start_s: None, blackout_dark_end_s: None,
            active_start_s: None, active_end_s: None, emitted_for_blackout: false,
            next_match_index: 1, matches: Vec::new(), last_brightness: None,
            scorebar_trace: Vec::new(), frontline_window: VecDeque::with_capacity(3),
            in_frontline: false,
        }
    }

    fn timestamp_s(&mut self, ts_ns: u64) -> f64 {
        match self.first_ts_ns {
            None => {
                self.first_ts_ns = Some(ts_ns);
                0.0
            }
            Some(base) if ts_ns < base => {
                let delta_s = (base - ts_ns) as f64 / 1_000_000_000.0;
                self.first_ts_ns = Some(ts_ns);
                self.rebase_timestamps(delta_s);
                0.0
            }
            Some(base) => (ts_ns - base) as f64 / 1_000_000_000.0,
        }
    }

    fn rebase_timestamps(&mut self, delta_s: f64) {
        for v in [
            &mut self.blackout_start_s,
            &mut self.blackout_dark_end_s,
            &mut self.active_start_s,
            &mut self.active_end_s,
        ]
        .into_iter()
        .flatten()
        {
            *v += delta_s;
        }
        for m in &mut self.matches {
            m.start_s += delta_s;
            m.end_s += delta_s;
        }
        for (t, _) in &mut self.scorebar_trace {
            *t += delta_s;
        }
        let prev = self.online.samples().to_vec();
        let mut rebuilt = OnlineMatchDetector::new(
            REFINE_INTERVAL, self.config.blackout_threshold,
            self.config.min_match_duration_s, self.config.min_blackout_duration_s,
        );
        for (t, b) in prev {
            rebuilt.push_sample(t + delta_s, b);
        }
        self.online = rebuilt;
    }

    pub fn push_brightness_ns(&mut self, ts_ns: u64, brightness: f64) -> Option<LiveMatchBoundary> {
        let t_s = self.timestamp_s(ts_ns);
        self.push_brightness_s(t_s, brightness)
    }

    pub fn push_scorebar_ns(&mut self, ts_ns: u64, has_scorebar: bool) {
        let t_s = self.timestamp_s(ts_ns);
        self.push_scorebar_s(t_s, has_scorebar);
    }

    pub fn push_scorebar_s(&mut self, t_s: f64, has_scorebar: bool) {
        if !t_s.is_finite() {
            return;
        }
        self.scorebar_trace.push((t_s, has_scorebar));
        if self.in_blackout {
            self.frontline_window.clear();
            self.in_frontline = false;
            return;
        }
        if self.frontline_window.len() == 3 {
            self.frontline_window.pop_front();
        }
        self.frontline_window.push_back(has_scorebar);
        let trues = self.frontline_window.iter().filter(|&&p| p).count();
        self.in_frontline = trues >= 2;
    }

    pub fn push_brightness_s(&mut self, t_s: f64, brightness: f64) -> Option<LiveMatchBoundary> {
        if !t_s.is_finite() || !brightness.is_finite() {
            return None;
        }
        self.last_brightness = Some(brightness);
        self.online.push_sample(t_s, brightness);
        let cutoff = self.config.blackout_threshold + self.config.upper_margin;
        let effective_min_blackout = self.config.min_blackout_duration_s.min(REFINED_MIN_BLACKOUT);
        if brightness < cutoff {
            if !self.in_blackout {
                self.in_blackout = true;
                self.in_frontline = false;
                self.frontline_window.clear();
                self.blackout_start_s = Some(t_s);
                self.emitted_for_blackout = false;
            }
            self.blackout_dark_end_s = Some(t_s);
        } else if self.in_blackout && brightness < TRANSITION_THRESHOLD {
            // Keep blackout active across fade frames without extending dark_end_s.
        } else {
            self.in_blackout = false;
            self.blackout_start_s = None;
            self.blackout_dark_end_s = None;
            self.emitted_for_blackout = false;
            self.active_start_s.get_or_insert(t_s);
            self.active_end_s = Some(t_s);
            return None;
        }
        let b_start = self.blackout_start_s.unwrap_or(t_s);
        let dark_end = self.blackout_dark_end_s.unwrap_or(b_start);
        if !self.emitted_for_blackout && (dark_end - b_start) >= effective_min_blackout {
            self.emitted_for_blackout = true;
            if let (Some(ms), Some(me)) = (self.active_start_s.take(), self.active_end_s.take()) {
                let scorebar_ok = self.scorebar_trace.is_empty()
                    || self
                        .scorebar_trace
                        .iter()
                        .any(|&(st, p)| p && st >= ms && st <= me);
                if (me - ms) >= self.config.min_match_duration_s && scorebar_ok {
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
    }

    pub fn matches(&self) -> &[LiveMatchBoundary] {
        &self.matches
    }

    pub fn last_brightness(&self) -> Option<f64> {
        self.last_brightness
    }

    pub fn in_frontline(&self) -> bool {
        self.in_frontline
    }

    pub fn scorebar_trace(&self) -> &[(f64, bool)] {
        &self.scorebar_trace
    }

    pub fn trace(&self) -> &[(f64, f64)] {
        self.online.samples()
    }

    pub fn finalize_offline(&self, total_duration_s: f64) -> Vec<MatchBoundary> {
        self.online.finalize(total_duration_s)
    }
}

fn median_sample_interval(sorted_trace: &[(f64, f64)]) -> f64 {
    let mut diffs: Vec<f64> = sorted_trace
        .windows(2)
        .filter_map(|w| {
            let d = w[1].0 - w[0].0;
            (d.is_finite() && d > 0.0).then_some(d)
        })
        .collect();
    if diffs.is_empty() {
        return 1.0;
    }
    diffs.sort_by(f64::total_cmp);
    diffs[diffs.len() / 2].clamp(REFINE_INTERVAL, 1.0)
}

fn scorebar_window_majority(trace: &[(f64, bool)], start_s: f64, end_s: f64) -> Option<bool> {
    if end_s <= start_s {
        return None;
    }
    let vals: Vec<Option<bool>> = trace
        .iter()
        .filter(|&&(t, _)| t >= start_s && t <= end_s)
        .map(|&(_, p)| Some(p))
        .collect();
    majority_scorebar(&vals)
}

fn dedup_scorebar_trace(trace: &[(f64, bool)]) -> Vec<(f64, bool)> {
    let mut sorted: Vec<(f64, bool)> = trace.iter().copied().filter(|&(t, _)| t.is_finite()).collect();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<(f64, bool)> = Vec::with_capacity(sorted.len());
    for (t, p) in sorted {
        if let Some(last) = out.last_mut().filter(|l| t - l.0 <= SCOREBAR_TS_DEDUP_EPS_S) {
            *last = (t, p);
        } else {
            out.push((t, p));
        }
    }
    out
}

fn scorebar_trace_covers(sb: &[(f64, bool)], dur: f64) -> bool {
    if sb.is_empty() { return false; }
    if dur < 10.0 { return true; }
    let min_n = ((dur * 0.5).floor() as usize).max(2);
    sb.len() >= min_n
        && sb[0].0 <= MAX_SCOREBAR_GAP_S
        && (dur - sb[sb.len() - 1].0) <= MAX_SCOREBAR_GAP_S
        && sb.windows(2).all(|w| w[1].0 - w[0].0 <= MAX_SCOREBAR_GAP_S)
}

fn gap_all_absent_with_coverage(sb: &[(f64, bool)], gap_start: f64, gap_end: f64) -> bool {
    let gap_len = gap_end - gap_start;
    if !gap_len.is_finite() || gap_len <= 0.0 { return false; }
    let pts: Vec<(f64, bool)> = sb.iter().copied().filter(|&(t, _)| t > gap_start && t < gap_end).collect();
    let min_n = ((gap_len / 1.5).floor() as usize).max(1);
    pts.len() >= min_n
        && pts.iter().all(|&(_, p)| !p)
        && pts[0].0 - gap_start <= MAX_MERGE_GAP_SAMPLE_INTERVAL_S
        && gap_end - pts[pts.len() - 1].0 <= MAX_MERGE_GAP_SAMPLE_INTERVAL_S
        && pts.windows(2).all(|w| w[1].0 - w[0].0 <= MAX_MERGE_GAP_SAMPLE_INTERVAL_S)
}

fn nearest_scorebar_sample(sb: &[(f64, bool)], target_s: f64, max_dist_s: f64) -> Option<bool> {
    sb.iter().copied()
        .filter(|&(t, _)| (t - target_s).abs() <= max_dist_s)
        .min_by(|a, b| (a.0 - target_s).abs().total_cmp(&(b.0 - target_s).abs()))
        .map(|(_, p)| p)
}

/// Produce offline-equivalent match boundaries from live 4fps brightness and 1fps scorebar traces.
///
/// Returns `None` when live data is missing, sparse, has zero blackouts (possible masked recording),
/// or yields no valid segments so the caller falls back cleanly to CLI `detect --live-samples`.
pub fn finalize_live_boundaries(
    brightness_trace: &[(f64, f64)],
    scorebar_trace: &[(f64, bool)],
    total_duration: f64,
    config: &LiveDetectorConfig,
) -> Option<Vec<MatchBoundary>> {
    finalize_live_boundaries_with_trace(brightness_trace, scorebar_trace, total_duration, config)
        .map(|f| f.boundaries)
}

/// Same as [`finalize_live_boundaries`], also returning deduplicated brightness samples and `dt`.
pub fn finalize_live_boundaries_with_trace(
    brightness_trace: &[(f64, f64)],
    scorebar_trace: &[(f64, bool)],
    total_duration: f64,
    config: &LiveDetectorConfig,
) -> Option<LiveFinalized> {
    if !total_duration.is_finite() || total_duration <= 0.0 || brightness_trace.is_empty() {
        return None;
    }
    let mut sorted_b: Vec<(f64, f64)> = brightness_trace
        .iter()
        .copied()
        .filter(|&(t, b)| t.is_finite() && b.is_finite())
        .collect();
    sorted_b.sort_by(|a, b| a.0.total_cmp(&b.0));
    let dt = median_sample_interval(&sorted_b);
    let cleaned = validate_live_samples(brightness_trace, total_duration, dt).ok()?;
    let sorted_sb = dedup_scorebar_trace(scorebar_trace);
    if !scorebar_trace_covers(&sorted_sb, total_duration) {
        return None;
    }

    let fine_blackout_times: Vec<f64> = cleaned
        .iter()
        .filter(|&&(_, b)| b < config.blackout_threshold)
        .map(|&(t, _)| t)
        .collect();
    if fine_blackout_times.is_empty() {
        return None;
    }
    let group_dt = dt.clamp(REFINE_INTERVAL, 0.5);
    let regions = group_blackout_regions(&fine_blackout_times, group_dt);

    let mut kept_regions = Vec::new();
    let mut kept_cls = Vec::new();
    for &(r0, r1) in &regions {
        let mut pre_has = scorebar_window_majority(&sorted_sb, (r0 - 3.5).max(0.0), (r0 - 0.5).max(0.0));
        let mut post_has = scorebar_window_majority(&sorted_sb, (r1 + 0.5).min(total_duration), (r1 + 3.5).min(total_duration));
        if pre_has != Some(true) && post_has != Some(true) {
            let width = r1 - r0;
            if r0 - width - 0.5 > 0.0 {
                if let Some(v) = scorebar_window_majority(&sorted_sb, (r0 - width - 3.5).max(0.0), r0 - width - 0.5) {
                    pre_has = Some(v);
                }
            }
            if r1 + width + 0.5 < total_duration {
                if let Some(v) = scorebar_window_majority(&sorted_sb, r1 + width + 0.5, (r1 + width + 3.5).min(total_duration)) {
                    post_has = Some(v);
                }
            }
        }
        let cls = match (pre_has, post_has) {
            (None, _) | (_, None) => "unknown",
            (Some(true), Some(true)) => "in_match",
            (Some(true), _) | (_, Some(true)) => "match_boundary",
            (Some(false), Some(false)) => "non_fl",
        };
        if cls == "in_match" && (r1 - r0) < IN_MATCH_MAX_DURATION {
            continue;
        }
        if cls == "non_fl" {
            continue;
        }
        kept_regions.push((r0, r1));
        kept_cls.push(cls.to_string());
    }

    let mut merged_regions = Vec::with_capacity(kept_regions.len());
    let mut merged_cls = Vec::with_capacity(kept_cls.len());
    let mut i = 0usize;
    while i < kept_regions.len() {
        if i + 1 < kept_regions.len()
            && kept_cls[i] == "match_boundary"
            && kept_cls[i + 1] == "match_boundary"
            && gap_all_absent_with_coverage(&sorted_sb, kept_regions[i].1, kept_regions[i + 1].0)
        {
            merged_regions.push((kept_regions[i].0, kept_regions[i + 1].1));
            merged_cls.push("match_boundary".to_string());
            i += 2;
            continue;
        }
        merged_regions.push(kept_regions[i]);
        merged_cls.push(kept_cls[i].clone());
        i += 1;
    }

    let effective_min = config.min_blackout_duration_s.min(REFINED_MIN_BLACKOUT);
    let mut segs = filter_and_extract_segments(
        &merged_regions,
        total_duration,
        config.min_match_duration_s,
        effective_min,
        Some(&merged_cls),
        None,
    );
    if segs.is_empty() {
        return None;
    }

    if segs.len() >= 2
        && segs[0].match_type == "unknown"
        && (0.0..1.0).contains(&segs[0].start)
        && segs[1..].iter().any(|m| m.match_type == "fl_match")
    {
        let first = &segs[0];
        let pts = plan_leading_probe_points(first.start, first.end, config.min_match_duration_s);
        let (lead_lo, lead_hi) = if first.end - first.start > 2.0 {
            (first.start + 1.0, first.end - 1.0)
        } else {
            (first.start, first.end)
        };
        let lead_samples: Vec<bool> = sorted_sb
            .iter()
            .filter(|&&(t, _)| t >= lead_lo && t <= lead_hi)
            .map(|&(_, p)| p)
            .collect();
        let probes_all_absent = !pts.is_empty()
            && pts
                .iter()
                .all(|&pt| nearest_scorebar_sample(&sorted_sb, pt, 1.5) == Some(false));
        if probes_all_absent
            && !lead_samples.is_empty()
            && lead_samples.iter().all(|&p| !p)
        {
            segs.remove(0);
        }
    }

    if segs.len() >= 2 {
        let last = &segs[segs.len() - 1];
        if last.match_type == "unknown" && (last.end - total_duration).abs() < 1.0 {
            let pts = plan_trailing_probe_points(last.start, last.end, config.min_match_duration_s);
            let win_end = (last.start + config.min_match_duration_s).min(last.end - 1.0);
            let tail_samples: Vec<bool> = sorted_sb
                .iter()
                .filter(|&&(t, _)| t > last.start + 1.0 && t <= win_end)
                .map(|&(_, p)| p)
                .collect();
            let probes_all_absent = !pts.is_empty()
                && pts
                    .iter()
                    .all(|&pt| nearest_scorebar_sample(&sorted_sb, pt, 1.5) == Some(false));
            if probes_all_absent
                && !tail_samples.is_empty()
                && tail_samples.iter().all(|&p| !p)
            {
                if let Some(last_mut) = segs.last_mut() {
                    last_mut.post_match = Some(true);
                }
            }
        }
    }
    Some(LiveFinalized {
        boundaries: segs,
        cleaned_brightness: cleaned,
        sample_interval_s: dt,
    })
}

struct RawPlaneMsg {
    data: Vec<u8>,
    width: usize,
    height: usize,
    linesize: usize,
    timestamp_ns: u64,
}

struct WorkerShared {
    state: LiveMatchState,
    frames_processed: u64,
    scorebar_frames_processed: u64,
}

struct WorkerJoins {
    y800: Option<JoinHandle<()>>,
    scorebar: Option<JoinHandle<()>>,
}

/// Bounded drop-when-full worker isolating brightness and scorebar checks from the OBS video thread.
pub struct LiveDetectorWorker {
    y800_tx: Mutex<Option<SyncSender<RawPlaneMsg>>>,
    sb_tx: Mutex<Option<SyncSender<RawPlaneMsg>>>,
    joins: Mutex<WorkerJoins>,
    shared: Arc<Mutex<WorkerShared>>,
    latencies_us: Mutex<Vec<u64>>,
    frames_received: Arc<AtomicU64>,
    frames_dropped_channel: Arc<AtomicU64>,
    scorebar_frames_received: Arc<AtomicU64>,
    scorebar_frames_dropped: Arc<AtomicU64>,
}

impl LiveDetectorWorker {
    pub fn spawn<F: FnMut(LiveMatchBoundary) + Send + 'static>(config: LiveDetectorConfig, on_match: F) -> Self {
        Self::spawn_with_capacity(config, CHANNEL_CAPACITY, on_match)
    }

    pub fn spawn_with_capacity<F: FnMut(LiveMatchBoundary) + Send + 'static>(
        config: LiveDetectorConfig,
        capacity: usize,
        mut on_match: F,
    ) -> Self {
        let (y800_tx, y800_rx) = mpsc::sync_channel::<RawPlaneMsg>(capacity.max(1));
        let (sb_tx, sb_rx) = mpsc::sync_channel::<RawPlaneMsg>(SCOREBAR_CHANNEL_CAPACITY);
        let shared = Arc::new(Mutex::new(WorkerShared {
            state: LiveMatchState::new(config), frames_processed: 0, scorebar_frames_processed: 0,
        }));
        let (frames_received, frames_dropped_channel) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)));
        let (scorebar_frames_received, scorebar_frames_dropped) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)));
        let shared_y = Arc::clone(&shared);
        let y800_join = thread::spawn(move || {
            while let Ok(msg) = y800_rx.recv() {
                let b = compute_mean_brightness_y800(&msg.data, msg.width, msg.height, msg.linesize);
                let found = {
                    let mut g = shared_y.lock().unwrap_or_else(|e| e.into_inner());
                    g.frames_processed += 1;
                    b.and_then(|v| g.state.push_brightness_ns(msg.timestamp_ns, v))
                };
                if let Some(boundary) = found { on_match(boundary); }
            }
        });
        let shared_sb = Arc::clone(&shared);
        let sb_join = thread::spawn(move || {
            while let Ok(msg) = sb_rx.recv() {
                let has = rgba_strip_to_rgb24(&msg.data, msg.width, msg.height, msg.linesize)
                    .and_then(|rgb| has_scorebar_v2_top_strip(Some(&rgb), msg.height));
                let mut g = shared_sb.lock().unwrap_or_else(|e| e.into_inner());
                g.scorebar_frames_processed += 1;
                if let Some(present) = has { g.state.push_scorebar_ns(msg.timestamp_ns, present); }
            }
        });
        Self {
            y800_tx: Mutex::new(Some(y800_tx)), sb_tx: Mutex::new(Some(sb_tx)),
            joins: Mutex::new(WorkerJoins { y800: Some(y800_join), scorebar: Some(sb_join) }),
            shared, latencies_us: Mutex::new(Vec::new()),
            frames_received, frames_dropped_channel, scorebar_frames_received, scorebar_frames_dropped,
        }
    }

    pub fn try_push_y800(&self, data: &[u8], width: usize, height: usize, linesize: usize, timestamp_ns: u64) -> bool {
        self.frames_received.fetch_add(1, Ordering::Relaxed);
        let enqueued = (|| -> Option<()> {
            let guard = self.y800_tx.try_lock().ok()?;
            let req = required_plane_bytes(width, height, linesize).filter(|&n| data.len() >= n)?;
            guard.as_ref()?.try_send(RawPlaneMsg { data: data[..req].to_vec(), width, height, linesize, timestamp_ns }).ok()
        })().is_some();
        if !enqueued { self.frames_dropped_channel.fetch_add(1, Ordering::Relaxed); }
        enqueued
    }

    /// Non-blocking enqueue of a packed `1920 x 45` RGBA top strip.
    pub fn try_push_scorebar_rgba(&self, data: &[u8], width: usize, height: usize, linesize: usize, timestamp_ns: u64) -> bool {
        self.scorebar_frames_received.fetch_add(1, Ordering::Relaxed);
        let enqueued = (|| -> Option<()> {
            let guard = self.sb_tx.try_lock().ok()?;
            if width != SCOREBAR_V2_PROBE_WIDTH || height != SCOREBAR_V2_TOP_STRIP_HEIGHT { return None; }
            let row_bytes = width.checked_mul(4)?;
            if linesize < row_bytes { return None; }
            let req = height.checked_sub(1)?.checked_mul(linesize)?.checked_add(row_bytes).filter(|&n| data.len() >= n)?;
            guard.as_ref()?.try_send(RawPlaneMsg { data: data[..req].to_vec(), width, height, linesize, timestamp_ns }).ok()
        })().is_some();
        if !enqueued { self.scorebar_frames_dropped.fetch_add(1, Ordering::Relaxed); }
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
            in_frontline: g.state.in_frontline(),
            scorebar_frames_received: self.scorebar_frames_received.load(Ordering::Relaxed),
            scorebar_frames_processed: g.scorebar_frames_processed,
            scorebar_frames_dropped: self.scorebar_frames_dropped.load(Ordering::Relaxed),
            matches: g.state.matches().to_vec(),
            callback_latency: summarize_latency_us(&lats),
        }
    }

    fn stop_thread(&self) {
        self.y800_tx.lock().unwrap_or_else(|e| e.into_inner()).take();
        self.sb_tx.lock().unwrap_or_else(|e| e.into_inner()).take();
        let (yj, sj) = {
            let mut j = self.joins.lock().unwrap_or_else(|e| e.into_inner());
            (j.y800.take(), j.scorebar.take())
        };
        if let Some(h) = yj {
            let _ = h.join();
        }
        if let Some(h) = sj {
            let _ = h.join();
        }
    }

    pub fn stop_and_take_result(&self) -> (LiveDetectorSnapshot, LiveRecordingData) {
        self.stop_thread();
        let snap = self.snapshot();
        let g = self.shared.lock().unwrap_or_else(|e| e.into_inner());
        let data = LiveRecordingData {
            brightness_trace: g.state.trace().to_vec(),
            scorebar_trace: g.state.scorebar_trace().to_vec(),
            stopped_at_iso: String::new(),
        };
        (snap, data)
    }
}

impl Drop for LiveDetectorWorker {
    fn drop(&mut self) {
        self.stop_thread();
    }
}
