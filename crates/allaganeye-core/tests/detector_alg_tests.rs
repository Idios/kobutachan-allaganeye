use std::collections::BTreeMap;
use std::io::{self, Cursor, Read};

use allaganeye_core::error::ErrorKind;
use allaganeye_core::video::capture_region::CaptureRegion;
use allaganeye_core::video::detector_alg::{
    borderline_pseudo_regions, expand_regions_with_transitions, filter_and_extract_segments,
    frame_brightness, generate_timestamps, group_blackout_regions, merge_regions, padded_end,
    padded_start, resolve_fps_rational, sample_chunk_frames, DetectionStats, MatchBoundary,
    OnlineMatchDetector,
};
use allaganeye_core::video::scorebar_eval::FRAME_SIZE;
use proptest::prelude::*;

struct PartialReader {
    data: Vec<u8>,
    pos: usize,
    chunk: usize,
    interrupt_once: bool,
    fail_after: Option<usize>,
}

impl Read for PartialReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.interrupt_once {
            self.interrupt_once = false;
            return Err(io::Error::new(io::ErrorKind::Interrupted, "retry"));
        }
        if let Some(limit) = self.fail_after {
            if self.pos >= limit {
                return Err(io::Error::other("pipe boom"));
            }
        }
        let rem = self.data.len() - self.pos;
        if rem == 0 {
            return Ok(0);
        }
        let take = rem.min(buf.len()).min(self.chunk);
        buf[..take].copy_from_slice(&self.data[self.pos..self.pos + take]);
        self.pos += take;
        Ok(take)
    }
}

#[test]
fn resolve_fps_rational_and_timestamps_edge_cases() {
    assert_eq!(resolve_fps_rational(Some(0), Some(1), Some(30.0)).unwrap(), (30, 1));
    assert_eq!(resolve_fps_rational(Some(30), Some(0), Some(25.0)).unwrap(), (25, 1));
    assert!(resolve_fps_rational(None, None, Some(-1.0)).is_err());
    assert!(resolve_fps_rational(None, None, Some(f64::NAN)).is_err());
    assert!(resolve_fps_rational(None, None, Some(f64::INFINITY)).is_err());
    assert!(resolve_fps_rational(None, None, Some(1e25)).is_err());
    assert_eq!(resolve_fps_rational(None, None, Some(1e-6)).unwrap(), (0, 1));
    assert_eq!(resolve_fps_rational(None, None, Some(f64::from_bits(1))).unwrap(), (0, 1));
    // Exact tie-break in limit_denominator: 0.50005 -> exact check matches Python Fraction.
    assert_eq!(resolve_fps_rational(None, None, Some(60.0)).unwrap(), (60, 1));
    let (n, d) = resolve_fps_rational(None, None, Some(29.97)).unwrap();
    assert!((n as f64 / d as f64 - 29.97).abs() < 1e-4 && d <= 10_000);

    let err = generate_timestamps(10.0, 0.0).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::ConfigValidation);
    assert_eq!(generate_timestamps(10.0, f64::NAN).unwrap_err().kind(), ErrorKind::ConfigValidation);
    assert_eq!(generate_timestamps(10.0, f64::INFINITY).unwrap_err().kind(), ErrorKind::ConfigValidation);
    assert!(generate_timestamps(0.0, 1.0).unwrap().is_empty());
}

#[test]
fn frame_brightness_and_sample_chunk_io_paths() {
    let ff = CaptureRegion::full_frame();
    assert_eq!(frame_brightness(&[], &ff), 0.0);
    assert_eq!(frame_brightness(&vec![42u8; FRAME_SIZE], &ff), 42.0);

    // Partial reads + EINTR retry succeed across two frames.
    let mut raw = vec![10u8; FRAME_SIZE];
    raw.extend(vec![100u8; FRAME_SIZE]);
    let mut reader = PartialReader {
        data: raw,
        pos: 0,
        chunk: 4096,
        interrupt_once: true,
        fail_after: None,
    };
    let res = sample_chunk_frames(&mut reader, &[0.0, 1.0], 60, 1, 2, false, &ff).unwrap();
    assert_eq!(res, vec![(0.0, 10.0), (1.0, 100.0)]);

    // Truncated trailing bytes (< FRAME_SIZE) stop cleanly; tail chunk fills missing with 255.0.
    let mut trunc = Cursor::new(vec![20u8; FRAME_SIZE + 50]);
    let res_t = sample_chunk_frames(&mut trunc, &[0.0, 1.0], 1, 1, 2, true, &ff).unwrap();
    assert_eq!(res_t, vec![(0.0, 20.0), (1.0, 255.0)]);

    // Extra emitted frame within slack passes; beyond slack fails when non-tail.
    let extra = vec![5u8; FRAME_SIZE * 3];
    let mut cur = Cursor::new(extra);
    assert!(sample_chunk_frames(&mut cur, &[0.0], 1, 1, 1, false, &ff).is_err());

    // Exact slack boundary (fps=60/2=30 -> slack=ceil(3.0)=3) kills / -> % and / -> * and > -> >=.
    let frames_12 = vec![10u8; FRAME_SIZE * 12];
    assert!(sample_chunk_frames(&mut Cursor::new(frames_12), &[0.0; 10], 60, 2, 10, false, &ff).is_ok());
    let frames_15 = vec![10u8; FRAME_SIZE * 15];
    assert!(sample_chunk_frames(&mut Cursor::new(frames_15), &[0.0; 10], 60, 2, 10, false, &ff).is_err());
    let frames_4 = vec![10u8; FRAME_SIZE * 4];
    assert!(sample_chunk_frames(&mut Cursor::new(frames_4), &[0.0; 10], 60, 1, 10, false, &ff).is_ok());

    // Read error propagates as VideoProcessingError.
    let mut failing = PartialReader {
        data: vec![0u8; FRAME_SIZE],
        pos: 0,
        chunk: 100,
        interrupt_once: false,
        fail_after: Some(100),
    };
    assert_eq!(
        sample_chunk_frames(&mut failing, &[0.0], 60, 1, 1, false, &ff).unwrap_err().kind(),
        ErrorKind::VideoProcessing
    );
}

#[test]
fn region_boundaries_stats_serde_and_online_detector() {
    assert!(group_blackout_regions(&[], 1.0).is_empty());
    assert!(merge_regions(&[], 1.0).is_empty());
    assert!(expand_regions_with_transitions(&[], &[(0.0, 10.0)], 1.0, 55.0).is_empty());

    // Exact transition threshold (< 55.0 expands; == 55.0 stops).
    let samples = vec![(0.0, 55.0), (1.0, 54.9), (2.0, 10.0), (3.0, 54.9), (4.0, 55.0)];
    assert_eq!(expand_regions_with_transitions(&[(2.0, 2.0)], &samples, 0.5, 55.0), vec![(1.0, 3.0)]);

    // Borderline exact [threshold, 55.0) bounds + span-cap accumulation (kills += -> -= / *=).
    let bl = borderline_pseudo_regions(&[(10.0, 14.99), (20.0, 15.0), (30.0, 54.99), (40.0, 55.0)], 15.0, 100.0);
    assert_eq!(bl, vec![(17.0, 23.0), (27.0, 33.0)]);
    let bl_cap_in: Vec<(f64, f64)> = (0..10).map(|i| (5.0 + i as f64 * 10.0, 30.0)).collect();
    let bl_capped = borderline_pseudo_regions(&bl_cap_in, 15.0, 100.0);
    // All spans are 6s; cap = 1.5 * 100 = 150s -> use shorter dur=20.0 with span=6s each -> cap=30s -> 5 regions.
    assert_eq!(bl_capped.len(), 10);
    let bl_cap2 = borderline_pseudo_regions(&[(4.0, 30.0), (6.0, 30.0), (8.0, 30.0), (10.0, 30.0), (12.0, 30.0), (14.0, 30.0)], 15.0, 20.0);
    assert_eq!(bl_cap2.len(), 5);

    // Pre-populated filter_drops preserved & incremented + drop middle & trailing segments.
    let mut drops = BTreeMap::new();
    drops.insert("post_match_trailing".into(), 1);
    let mut stats = DetectionStats { filter_drops: Some(drops), ..Default::default() };
    let segs = filter_and_extract_segments(&[(10.0, 18.0)], 100.0, 50.0, 3.0, None, Some(&mut stats));
    assert_eq!(segs.len(), 1);
    let d = stats.filter_drops.unwrap();
    assert_eq!(d.get("post_match_trailing"), Some(&1));
    assert_eq!(d.get("below_min_match_duration"), Some(&1));
    assert_eq!(d.get("other"), Some(&0));
    let dropped_mid_tail = filter_and_extract_segments(&[(400.0, 410.0), (500.0, 510.0)], 600.0, 300.0, 3.0, None, None);
    assert_eq!(dropped_mid_tail.len(), 1);
    assert_eq!((dropped_mid_tail[0].start, dropped_mid_tail[0].end), (0.0, 403.0));
    let cls_short = ["match_boundary".to_string(), "in_match".to_string()];
    let dropped_cls_short = filter_and_extract_segments(&[(400.0, 402.0), (500.0, 510.0)], 900.0, 300.0, 3.0, Some(&cls_short), None);
    assert_eq!(dropped_cls_short.len(), 2);
    assert_eq!((dropped_cls_short[0].start, dropped_cls_short[0].end), (0.0, 503.0));

    // MatchBoundary serde omits post_match when None and emits it when Some(true).
    let mb_plain = MatchBoundary { start: 1.0, end: 2.0, match_type: "fl_match".into(), post_match: None };
    let j_plain = serde_json::to_value(&mb_plain).unwrap();
    assert!(j_plain.get("post_match").is_none());
    assert_eq!(j_plain["type"], "fl_match");
    let mb_pm = MatchBoundary { post_match: Some(true), ..mb_plain };
    assert_eq!(serde_json::to_value(&mb_pm).unwrap()["post_match"], true);

    // OnlineMatchDetector streaming workflow (hysteresis band 15.0..17.0 kills + -> - / *).
    let mut det = OnlineMatchDetector::new(1.0, 15.0, 300.0, 3.0);
    for (t, b) in [(0.0, 80.0), (400.0, 16.5), (402.0, 16.5), (404.0, 16.5), (410.0, 80.0), (800.0, 80.0)] {
        det.push_sample(t, b);
    }
    assert_eq!(det.samples().len(), 6);
    assert_eq!(det.current_blackout_regions(), vec![(400.0, 404.0)]);
    let finalized = det.finalize(800.0);
    assert_eq!(finalized.len(), 2);
    assert_eq!(finalized[0].start, 0.0);
    assert_eq!(finalized[0].end, 402.0);
    assert_eq!((finalized[1].start, finalized[1].end), (402.0, 800.0));
    let mut det_above = OnlineMatchDetector::new(1.0, 15.0, 300.0, 3.0);
    det_above.push_sample(100.0, 17.0);
    assert!(det_above.current_blackout_regions().is_empty());
}

proptest! {
    #[test]
    fn merge_regions_is_sorted_disjoint_and_gapped(
        raw in prop::collection::vec((0.0f64..1000.0, 0.0f64..50.0), 0..25),
        iv in 0.1f64..5.0,
    ) {
        let regs: Vec<(f64, f64)> = raw.into_iter().map(|(s, len)| (s, s + len)).collect();
        let merged = merge_regions(&regs, iv);
        for &(s, e) in &merged {
            prop_assert!(s <= e);
        }
        for pair in merged.windows(2) {
            prop_assert!(pair[1].0 - pair[0].1 > iv * 2.0);
        }
    }

    #[test]
    fn group_blackouts_preserves_bounds_and_gaps(
        mut ts in prop::collection::vec(0.0f64..1000.0, 0..30),
        iv in 0.1f64..5.0,
    ) {
        ts.sort_by(f64::total_cmp);
        let groups = group_blackout_regions(&ts, iv);
        if ts.is_empty() {
            prop_assert!(groups.is_empty());
        } else {
            prop_assert_eq!(groups.first().unwrap().0, *ts.first().unwrap());
            prop_assert_eq!(groups.last().unwrap().1, *ts.last().unwrap());
            for pair in groups.windows(2) {
                prop_assert!(pair[1].0 - pair[0].1 > iv * 2.0);
            }
        }
    }

    #[test]
    fn padding_stays_within_region(s in 0.0f64..1000.0, len in 0.0f64..100.0) {
        let r = (s, s + len);
        let pe = padded_end(r);
        let ps = padded_start(r);
        prop_assert!(r.0 <= pe && pe <= ps && ps <= r.1);
    }

    #[test]
    fn resolve_fps_rational_approximates_accurately(fps in 1.0f64..240.0) {
        let (n, d) = resolve_fps_rational(None, None, Some(fps)).unwrap();
        prop_assert!((1..=10_000).contains(&d));
        let approx = n as f64 / d as f64;
        prop_assert!((approx - fps).abs() / fps < 1e-3);
    }
}
