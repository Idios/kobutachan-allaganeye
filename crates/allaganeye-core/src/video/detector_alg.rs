//! Pure blackout detection algorithms and stateful online detector (port of pure functions in
//! `allaganeye/video/detector.py`; L5 OBS prep per spec §5.3).

use std::collections::BTreeMap;
use std::io::Read;

use serde::{Deserialize, Serialize};

use crate::error::{AllaganEyeError, Result};
use crate::video::capture_region::{region_mean, CaptureRegion};
use crate::video::scorebar_eval::{FRAME_SIZE, SAMPLE_HEIGHT, SAMPLE_WIDTH};

pub const SEEK_LEAD_SECONDS: f64 = 5.0;
pub const TRANSITION_THRESHOLD: f64 = 55.0;
pub const BLACKOUT_THRESHOLD_UPPER_MARGIN: f64 = 2.0;
pub const ENABLE_BORDERLINE_REFINEMENT: bool = true;
pub const BORDERLINE_REFINE_RADIUS: f64 = 3.0;
pub const BORDERLINE_SPAN_CAP_FRACTION: f64 = 1.5;
pub const REFINE_INTERVAL: f64 = 0.25;
pub const REFINE_WINDOW: f64 = 5.0;
pub const REFINED_MIN_BLACKOUT: f64 = 1.5;
pub const BLACKOUT_PADDING: f64 = 3.0;
pub const TRAILING_PROBE_STRIDE: f64 = 60.0;

/// A detected match segment with start/end timestamps (seconds) and classification type.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MatchBoundary {
    pub start: f64,
    pub end: f64,
    #[serde(rename = "type")]
    pub match_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post_match: Option<bool>,
}

/// Optional pipeline statistics populated during match boundary detection (`--verbose`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DetectionStats {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pass1_samples: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pass1_blackout_frames: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pass1_elapsed_s: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pass2_regions: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pass2_elapsed_s: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scorebar_match_boundary: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scorebar_in_match: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scorebar_non_fl: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scorebar_unknown: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scorebar_elapsed_s: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_promotions: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter_candidates: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter_drops: Option<BTreeMap<String, usize>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter_unknown: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub masked_segments_dropped: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub masked_l2_zero_gap_merges: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vtuber_timeline_probes: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vtuber_anchor_confidence: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vtuber_gaps_tested: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vtuber_gaps_merged: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vtuber_merge_overridden: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vtuber_v4_dropped: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vtuber_low_confidence_segments: Option<usize>,
}

fn gcd_u128(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a
}

fn limit_denominator(mut num: u128, mut den: u128, max_den: u128) -> (u64, u64) {
    let g = gcd_u128(num, den);
    num /= g;
    den /= g;
    if den <= max_den {
        return (num as u64, den as u64);
    }
    let (mut p0, mut q0, mut p1, mut q1) = (0u128, 1u128, 1u128, 0u128);
    let (mut n, mut d) = (num, den);
    loop {
        let a = n / d;
        let q2 = q0 + a * q1;
        if q2 > max_den {
            break;
        }
        let p2 = p0 + a * p1;
        (p0, q0, p1, q1) = (p1, q1, p2, q2);
        let rem = n - a * d;
        if rem == 0 {
            break;
        }
        (n, d) = (d, rem);
    }
    let k = (max_den - q0) / q1;
    let b1_n = p0 + k * p1;
    let b1_d = q0 + k * q1;
    let diff2 = (p1 * den).abs_diff(num * q1) * b1_d;
    let diff1 = (b1_n * den).abs_diff(num * b1_d) * q1;
    if diff2 <= diff1 {
        (p1 as u64, q1 as u64)
    } else {
        (b1_n as u64, b1_d as u64)
    }
}

/// Resolve frame rate as `(num, den)` matching Python's `_resolve_fps_rational` (#576).
pub fn resolve_fps_rational(
    fps_num: Option<u64>,
    fps_den: Option<u64>,
    source_fps: Option<f64>,
) -> Result<(u64, u64)> {
    if let (Some(n), Some(d)) = (fps_num, fps_den) {
        if n > 0 && d > 0 {
            return Ok((n, d));
        }
    }
    if let Some(fps) = source_fps {
        if fps.is_finite() && fps > 0.0 {
            let bits = fps.to_bits();
            let exp_bits = ((bits >> 52) & 0x7ff) as i32;
            let frac = bits & ((1u64 << 52) - 1);
            let (mut mant, mut exp) = if exp_bits > 0 {
                ((1u128 << 52) | u128::from(frac), exp_bits - 1023 - 52)
            } else {
                (u128::from(frac), -1022 - 52)
            };
            while exp < 0 && mant.is_multiple_of(2) {
                mant >>= 1;
                exp += 1;
            }
            if exp >= 0 {
                let shift = exp as u32;
                if shift <= 63 && mant.leading_zeros() >= shift {
                    if let Ok(n) = u64::try_from(mant << shift) {
                        return Ok((n, 1));
                    }
                }
                return Err(AllaganEyeError::video_processing(
                    "source_fps exceeds representable rational range.",
                ));
            }
            let shift = (-exp) as u32;
            if shift > 70 {
                return Ok((0, 1));
            }
            return Ok(limit_denominator(mant, 1u128 << shift, 10_000));
        }
    }
    Err(AllaganEyeError::video_processing(
        "source_fps not provided to detector (need fps_num/fps_den or source_fps).",
    ))
}

/// Mean brightness of a `320x180` grayscale buffer inside `region` (full-frame fast path).
pub fn frame_brightness(frame_gray: &[u8], region: &CaptureRegion) -> f64 {
    if region.is_full_frame() {
        if frame_gray.is_empty() {
            return 0.0;
        }
        let sum: u64 = frame_gray.iter().map(|&b| u64::from(b)).sum();
        return sum as f64 / frame_gray.len() as f64;
    }
    region_mean(frame_gray, SAMPLE_HEIGHT, SAMPLE_WIDTH, region)
}

/// Generate Pass-1 sampling timestamps from `0.0` up to (excluding) `duration`.
pub fn generate_timestamps(duration: f64, interval: f64) -> Result<Vec<f64>> {
    if !interval.is_finite() || interval <= 0.0 {
        return Err(AllaganEyeError::config_validation(format!(
            "interval must be positive, got {interval}"
        )));
    }
    let mut out = Vec::new();
    let mut t = 0.0;
    while t < duration {
        out.push(t);
        t += interval;
    }
    Ok(out)
}

fn read_full_frame<R: Read>(stream: &mut R, buf: &mut [u8]) -> Result<usize> {
    let mut filled = 0usize;
    while filled < buf.len() {
        match stream.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => {
                return Err(AllaganEyeError::video_processing(format!(
                    "failed reading rawvideo frame: {e}"
                )));
            }
        }
    }
    Ok(filled)
}

/// Sample grayscale frames from a select-filtered rawvideo stream with dynamic VFR detection.
pub fn sample_chunk_frames<R: Read>(
    stream: &mut R,
    chunk_timestamps: &[f64],
    fps_num: u64,
    fps_den: u64,
    expected_frames: usize,
    is_tail_chunk: bool,
    region: &CaptureRegion,
) -> Result<Vec<(f64, f64)>> {
    let source_fps = fps_num as f64 / fps_den.max(1) as f64;
    let mut results = vec![255.0f64; chunk_timestamps.len()];
    let mut emit_count = 0usize;
    let mut buf = vec![0u8; FRAME_SIZE];

    loop {
        let filled = read_full_frame(stream, &mut buf)?;
        if filled < FRAME_SIZE {
            break;
        }
        if emit_count < chunk_timestamps.len() {
            results[emit_count] = frame_brightness(&buf, region);
        }
        emit_count += 1;
    }

    let slack = ((expected_frames as f64 * 0.01) as usize).max((source_fps * 0.1).ceil() as usize);
    let diff = emit_count.abs_diff(expected_frames);
    if diff > slack && !is_tail_chunk {
        return Err(AllaganEyeError::video_processing(format!(
            "Dynamic VFR detection: chunk emitted {emit_count} frames, expected {expected_frames} (slack=+-{slack}). Input may be VFR or decoder anomaly."
        )));
    }
    Ok(chunk_timestamps.iter().copied().zip(results).collect())
}

/// Build `±BORDERLINE_REFINE_RADIUS` pseudo-regions around borderline frames, capped by duration.
pub fn borderline_pseudo_regions(
    results: &[(f64, f64)],
    blackout_threshold: f64,
    total_duration: f64,
) -> Vec<(f64, f64)> {
    let mut regions: Vec<(f64, f64)> = results
        .iter()
        .filter(|&&(_, b)| b >= blackout_threshold && b < TRANSITION_THRESHOLD)
        .map(|&(t, _)| {
            (
                (t - BORDERLINE_REFINE_RADIUS).max(0.0),
                (t + BORDERLINE_REFINE_RADIUS).min(total_duration),
            )
        })
        .collect();
    regions.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
    let cap_span = BORDERLINE_SPAN_CAP_FRACTION * total_duration;
    let mut capped = Vec::new();
    let mut running = 0.0;
    for (start, end) in regions {
        let span = end - start;
        if running + span > cap_span {
            break;
        }
        capped.push((start, end));
        running += span;
    }
    capped
}

/// Sort and merge overlapping or adjacent `(start, end)` regions within `sample_interval * 2`.
pub fn merge_regions(regions: &[(f64, f64)], sample_interval: f64) -> Vec<(f64, f64)> {
    if regions.is_empty() {
        return Vec::new();
    }
    let tolerance = sample_interval * 2.0;
    let mut sorted = regions.to_vec();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
    let mut merged = vec![sorted[0]];
    for (start, end) in sorted.into_iter().skip(1) {
        let last = merged.last_mut().expect("non-empty");
        if start - last.1 <= tolerance {
            last.1 = last.1.max(end);
        } else {
            merged.push((start, end));
        }
    }
    merged
}

/// Group consecutive blackout timestamps within `sample_interval * 2` into `(start, end)` spans.
pub fn group_blackout_regions(blackout_times: &[f64], sample_interval: f64) -> Vec<(f64, f64)> {
    if blackout_times.is_empty() {
        return Vec::new();
    }
    let tolerance = sample_interval * 2.0;
    let mut regions = Vec::new();
    let mut start = blackout_times[0];
    let mut end = blackout_times[0];
    for &t in &blackout_times[1..] {
        if t - end <= tolerance {
            end = t;
        } else {
            regions.push((start, end));
            start = t;
            end = t;
        }
    }
    regions.push((start, end));
    regions
}

/// Expand blackout spans through adjacent timestamps strictly below `transition_threshold`.
pub fn expand_regions_with_transitions(
    blackout_regions: &[(f64, f64)],
    all_results: &[(f64, f64)],
    sample_interval: f64,
    transition_threshold: f64,
) -> Vec<(f64, f64)> {
    if blackout_regions.is_empty() {
        return Vec::new();
    }
    let mut sorted_samples = all_results.to_vec();
    sorted_samples.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut expanded = Vec::with_capacity(blackout_regions.len());
    for &(reg_start, reg_end) in blackout_regions {
        let mut new_start = reg_start;
        let mut new_end = reg_end;
        for &(t, b) in sorted_samples.iter().rev() {
            if t >= reg_start {
                continue;
            }
            if b < transition_threshold {
                new_start = t;
            } else {
                break;
            }
        }
        for &(t, b) in &sorted_samples {
            if t <= reg_end {
                continue;
            }
            if b < transition_threshold {
                new_end = t;
            } else {
                break;
            }
        }
        expanded.push((new_start, new_end));
    }
    merge_regions(&expanded, sample_interval)
}

/// Infer segment type from adjacent blackout classifications.
pub fn infer_segment_type(left_cls: &str, right_cls: &str) -> &'static str {
    let is_boundary = |c: &str| matches!(c, "match_boundary" | "in_match");
    if is_boundary(left_cls) && is_boundary(right_cls) {
        "fl_match"
    } else {
        "unknown"
    }
}

/// Offset a segment end into the start of the following blackout region.
pub fn padded_end(region: (f64, f64)) -> f64 {
    let eff = BLACKOUT_PADDING.min((region.1 - region.0) / 2.0);
    region.0 + eff
}

/// Offset a segment start into the end of the preceding blackout region.
pub fn padded_start(region: (f64, f64)) -> f64 {
    let eff = BLACKOUT_PADDING.min((region.1 - region.0) / 2.0);
    region.1 - eff
}

/// Filter blackout spans by duration and extract padded match segments between them.
pub fn filter_and_extract_segments(
    blackout_regions: &[(f64, f64)],
    total_duration: f64,
    min_match_duration: f64,
    min_blackout_duration: f64,
    classifications: Option<&[String]>,
    mut stats: Option<&mut DetectionStats>,
) -> Vec<MatchBoundary> {
    if let Some(st) = stats.as_deref_mut() {
        st.filter_candidates = Some(blackout_regions.len());
        let drops = st.filter_drops.get_or_insert_with(BTreeMap::new);
        drops.entry("below_min_match_duration".into()).or_insert(0);
        drops.entry("other".into()).or_insert(0);
    }
    let record_drop = |st: &mut Option<&mut DetectionStats>, key: &str| {
        if let Some(s) = st.as_deref_mut() {
            let drops = s.filter_drops.get_or_insert_with(BTreeMap::new);
            *drops.entry(key.into()).or_insert(0) += 1;
        }
    };
    let finalize = |st: &mut Option<&mut DetectionStats>, segs: Vec<MatchBoundary>| {
        if let Some(s) = st.as_deref_mut() {
            s.filter_unknown = Some(segs.iter().filter(|m| m.match_type == "unknown").count());
        }
        segs
    };
    if let Some(cls) = classifications {
        assert_eq!(cls.len(), blackout_regions.len(), "classifications length must match regions");
    }

    let kept_regions: Vec<(f64, f64)>;
    let kept_cls: Option<Vec<&str>>;
    if let Some(cls) = classifications {
        let mut kr = Vec::new();
        let mut kc = Vec::new();
        for (&r, c) in blackout_regions.iter().zip(cls) {
            if r.1 - r.0 >= min_blackout_duration {
                kr.push(r);
                kc.push(c.as_str());
            }
        }
        kept_regions = kr;
        kept_cls = Some(kc);
    } else {
        kept_regions = blackout_regions
            .iter()
            .copied()
            .filter(|r| r.1 - r.0 >= min_blackout_duration)
            .collect();
        kept_cls = None;
    }

    if kept_regions.is_empty() {
        return if total_duration >= min_match_duration {
            finalize(
                &mut stats,
                vec![MatchBoundary {
                    start: 0.0,
                    end: total_duration,
                    match_type: "unknown".into(),
                    post_match: None,
                }],
            )
        } else {
            record_drop(&mut stats, "other");
            finalize(&mut stats, Vec::new())
        };
    }

    let mut segments = Vec::new();
    if kept_regions[0].0 > 0.0 {
        let seg_end = padded_end(kept_regions[0]).min(total_duration);
        if seg_end >= min_match_duration {
            segments.push(MatchBoundary {
                start: 0.0,
                end: seg_end,
                match_type: "unknown".into(),
                post_match: None,
            });
        } else {
            record_drop(&mut stats, "below_min_match_duration");
        }
    }
    for i in 0..kept_regions.len() - 1 {
        let seg_start = padded_start(kept_regions[i]).max(0.0);
        let seg_end = padded_end(kept_regions[i + 1]).min(total_duration);
        if seg_end - seg_start >= min_match_duration {
            let match_type = kept_cls
                .as_ref()
                .map_or("unknown", |c| infer_segment_type(c[i], c[i + 1]));
            segments.push(MatchBoundary {
                start: seg_start,
                end: seg_end,
                match_type: match_type.into(),
                post_match: None,
            });
        } else {
            record_drop(&mut stats, "below_min_match_duration");
        }
    }
    let last_start = padded_start(*kept_regions.last().expect("non-empty")).max(0.0);
    if total_duration - last_start >= min_match_duration {
        segments.push(MatchBoundary {
            start: last_start,
            end: total_duration,
            match_type: "unknown".into(),
            post_match: None,
        });
    } else {
        record_drop(&mut stats, "below_min_match_duration");
    }
    finalize(&mut stats, segments)
}

/// Stateful online blackout/match detector decoupled from video I/O (L5 OBS prep, spec §5.3).
#[derive(Debug, Clone)]
pub struct OnlineMatchDetector {
    sample_interval: f64,
    blackout_threshold: f64,
    min_match_duration: f64,
    min_blackout_duration: f64,
    samples: Vec<(f64, f64)>,
}

impl OnlineMatchDetector {
    pub fn new(
        sample_interval: f64,
        blackout_threshold: f64,
        min_match_duration: f64,
        min_blackout_duration: f64,
    ) -> Self {
        Self {
            sample_interval,
            blackout_threshold,
            min_match_duration,
            min_blackout_duration,
            samples: Vec::new(),
        }
    }

    pub fn push_sample(&mut self, timestamp_s: f64, brightness: f64) {
        self.samples.push((timestamp_s, brightness));
    }

    pub fn samples(&self) -> &[(f64, f64)] {
        &self.samples
    }

    pub fn current_blackout_regions(&self) -> Vec<(f64, f64)> {
        let cutoff = self.blackout_threshold + BLACKOUT_THRESHOLD_UPPER_MARGIN;
        let mut times: Vec<f64> = self
            .samples
            .iter()
            .filter(|&&(_, b)| b < cutoff)
            .map(|&(t, _)| t)
            .collect();
        times.sort_by(f64::total_cmp);
        let grouped = group_blackout_regions(&times, self.sample_interval);
        expand_regions_with_transitions(
            &grouped,
            &self.samples,
            self.sample_interval,
            TRANSITION_THRESHOLD,
        )
    }

    pub fn finalize(&self, total_duration: f64) -> Vec<MatchBoundary> {
        let regions = self.current_blackout_regions();
        filter_and_extract_segments(
            &regions,
            total_duration,
            self.min_match_duration,
            self.min_blackout_duration,
            None,
            None,
        )
    }
}
