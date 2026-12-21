use std::collections::BTreeSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use allaganeye_core::error::AllaganEyeError;
use allaganeye_core::video::capture_region::ScorebarLocalization;
use allaganeye_core::video::detector_alg::DetectionStats;
use allaganeye_core::video::frame_source::SyntheticFrameSource;
use allaganeye_core::video::probe_state::PresenceState;
use allaganeye_core::video::scorebar::{
    classify_blackout, classify_flank_timestamps, filter_blackouts_with_scorebar,
    merge_boundary_pairs, merge_gap_probe_points, presence_from_raw_with, probe_scorebar_context,
    reprobe_flank_timestamps, resolve_workers, resolve_workers_with_cpu, ScorebarFilterOptions,
    ScorebarMethod, ScorebarProbeOptions, DEFAULT_WORKER_CAP,
};
use allaganeye_core::video::scorebar_eval::{
    EMBLEM_POSITIONS, SAMPLE_WIDTH, SCOREBAR_V2_PROBE_HEIGHT, SCOREBAR_V2_PROBE_WIDTH,
};
use proptest::prelude::*;

const HI_BYTES: usize = SCOREBAR_V2_PROBE_WIDTH * SCOREBAR_V2_PROBE_HEIGHT * 3;
const LO_H: usize = 180;

static V2_TRUE_FRAME: LazyLock<Vec<u8>> = LazyLock::new(|| {
    let mut frame = vec![40u8; HI_BYTES];
    for &(_, x1, y1, x2, y2) in &EMBLEM_POSITIONS {
        for y in y1..y2 {
            for x in x1..x2 {
                let off = (y * SCOREBAR_V2_PROBE_WIDTH + x) * 3;
                if ((x - x1) / 2) % 2 == 0 {
                    frame[off] = 200;
                    frame[off + 1] = 30;
                    frame[off + 2] = 30;
                } else {
                    frame[off] = 0;
                    frame[off + 1] = 0;
                    frame[off + 2] = 0;
                }
            }
        }
    }
    frame
});

static V2_FALSE_FRAME: LazyLock<Vec<u8>> = LazyLock::new(|| vec![0u8; HI_BYTES]);

/// Build a 320x180 RGB24 frame that triggers `has_scorebar_v1 == Some(true)`.
fn make_v1_true_frame(height: usize) -> Vec<u8> {
    let mut frame = vec![60u8; SAMPLE_WIDTH * height * 3];
    let x1 = (SAMPLE_WIDTH as f64 * 0.35) as usize;
    let x2 = (SAMPLE_WIDTH as f64 * 0.65) as usize;
    let y2 = (height as f64 * 0.04) as usize;
    let third = (x2 - x1) / 3;
    for y in 0..y2 {
        for x in x1..x2 {
            let off = (y * SAMPLE_WIDTH + x) * 3;
            let stripe = if (x % 2) == 0 { 0i16 } else { 20i16 };
            let (r, g, b) = if x < x1 + third {
                (120 + stripe, 30, 30)
            } else if x < x1 + third * 2 {
                (30, 120 + stripe, 30)
            } else {
                (30, 30, 120 + stripe)
            };
            frame[off] = r as u8;
            frame[off + 1] = g as u8;
            frame[off + 2] = b as u8;
        }
    }
    frame
}

#[test]
fn resolve_workers_and_presence_hook() {
    assert_eq!(resolve_workers_with_cpu(None, 0), 4);
    assert_eq!(resolve_workers_with_cpu(None, 8), 8);
    assert_eq!(resolve_workers_with_cpu(None, 128), DEFAULT_WORKER_CAP);
    assert_eq!(resolve_workers_with_cpu(Some(0), 8), 1);
    assert_eq!(resolve_workers_with_cpu(Some(50), 8), 50);
    assert!(resolve_workers(None) >= 1 && resolve_workers(None) <= DEFAULT_WORKER_CAP);
    assert_eq!(resolve_workers(Some(3)), 3);

    let called = Arc::new(AtomicUsize::new(0));
    let called_h = Arc::clone(&called);
    let anchor = ScorebarLocalization {
        x_left: 600,
        x_right: 1300,
        y_top: 0,
        y_bottom: 45,
        confidence: 1.0,
    };
    let hook = move |bytes: &[u8], anc: Option<&ScorebarLocalization>| {
        called_h.fetch_add(1, Ordering::SeqCst);
        if anc.is_some() && bytes[0] == 7 {
            PresenceState::Present
        } else {
            PresenceState::Absent
        }
    };
    assert_eq!(presence_from_raw_with(None, Some(&anchor), &hook), PresenceState::Unknown);
    assert_eq!(called.load(Ordering::SeqCst), 0);
    assert_eq!(presence_from_raw_with(Some(&[7]), Some(&anchor), &hook), PresenceState::Present);
    assert_eq!(presence_from_raw_with(Some(&[7]), None, &hook), PresenceState::Absent);
    assert_eq!(called.load(Ordering::SeqCst), 2);
}

#[test]
fn probe_scorebar_context_dedup_order_errors_and_v2_v1_routing() {
    let empty_src = SyntheticFrameSource::new();
    let empty = probe_scorebar_context(&empty_src, &[], &ScorebarProbeOptions::new(LO_H));
    assert!(empty.scorebar_results.is_empty());
    assert!(empty.raw_frames.is_empty());
    assert!(empty.localize_results.is_empty());

    // Duplicate timestamps probed once; results aligned with original order; errors -> None.
    let lo_calls = Arc::new(AtomicUsize::new(0));
    let hi_calls = Arc::new(AtomicUsize::new(0));
    let lc = Arc::clone(&lo_calls);
    let hc = Arc::clone(&hi_calls);
    let src = SyntheticFrameSource::new()
        .with_rgb_lowres(move |t, h| {
            lc.fetch_add(1, Ordering::SeqCst);
            if t == 3.0 {
                Err(AllaganEyeError::video_processing("lo err"))
            } else {
                Ok(Some(vec![t as u8; SAMPLE_WIDTH * h * 3]))
            }
        })
        .with_rgb_hires(move |t| {
            hc.fetch_add(1, Ordering::SeqCst);
            if t == 1.0 {
                Ok(Some(V2_TRUE_FRAME.clone()))
            } else if t == 2.0 {
                Ok(Some(V2_FALSE_FRAME.clone()))
            } else {
                Err(AllaganEyeError::video_processing("hi err"))
            }
        });
    let mut opts = ScorebarProbeOptions::new(LO_H);
    opts.workers = Some(2);
    let ctx = probe_scorebar_context(&src, &[3.0, 1.0, 2.0, 1.0, 0.0], &opts);
    assert_eq!(lo_calls.load(Ordering::SeqCst), 4);
    assert_eq!(hi_calls.load(Ordering::SeqCst), 4);
    assert_eq!(ctx.scorebar_results, vec![None, Some(true), Some(false), Some(true), Some(false)]);
    assert_eq!(ctx.raw_frames[1].as_deref().unwrap()[0], 1);
    assert_eq!(ctx.raw_frames[3].as_deref().unwrap()[0], 1);
    assert!(ctx.raw_frames[0].is_none());
    assert!(ctx.localize_results.iter().all(Option::is_none));

    // V2 False must NOT fall back to V1 even when lowres frame triggers V1 True (#307/#313).
    let v1_true = make_v1_true_frame(LO_H);
    let v1_copy = v1_true.clone();
    let v2_false_src = SyntheticFrameSource::new()
        .with_rgb_hires(|_| Ok(Some(V2_FALSE_FRAME.clone())))
        .with_rgb_lowres(move |_, _| Ok(Some(v1_copy.clone())));
    let mut no_lo = ScorebarProbeOptions::new(LO_H);
    no_lo.with_lowres = false;
    let res = probe_scorebar_context(&v2_false_src, &[1.0], &no_lo);
    assert_eq!(res.scorebar_results, vec![Some(false)]);
    assert_eq!(res.raw_frames, vec![None]);

    // V2 None lazily probes lowres ONLY when V2 returns None (even with with_lowres=false).
    let lazy_lo = Arc::new(AtomicUsize::new(0));
    let ll = Arc::clone(&lazy_lo);
    let v1_copy2 = v1_true.clone();
    let lazy_src = SyntheticFrameSource::new()
        .with_rgb_hires(|t| {
            if t == 1.0 {
                Ok(Some(V2_TRUE_FRAME.clone()))
            } else {
                Ok(None)
            }
        })
        .with_rgb_lowres(move |t, _| {
            ll.fetch_add(1, Ordering::SeqCst);
            assert_eq!(t, 2.0);
            Ok(Some(v1_copy2.clone()))
        });
    let lazy_res = probe_scorebar_context(&lazy_src, &[1.0, 2.0], &no_lo);
    assert_eq!(lazy_res.scorebar_results, vec![Some(true), Some(true)]);
    assert_eq!(lazy_lo.load(Ordering::SeqCst), 1);

    // V1 method skips hi-res probe completely.
    let v1_hi = Arc::new(AtomicUsize::new(0));
    let vh = Arc::clone(&v1_hi);
    let v1_src = SyntheticFrameSource::new()
        .with_rgb_hires(move |_| {
            vh.fetch_add(1, Ordering::SeqCst);
            Ok(Some(V2_TRUE_FRAME.clone()))
        })
        .with_rgb_lowres(move |_, _| Ok(Some(v1_true.clone())));
    let mut v1_opts = ScorebarProbeOptions::new(LO_H);
    v1_opts.method = ScorebarMethod::V1;
    v1_opts.with_localize = true;
    let v1_res = probe_scorebar_context(&v1_src, &[1.0], &v1_opts);
    assert_eq!(v1_res.scorebar_results, vec![Some(true)]);
    assert_eq!(v1_res.localize_results, vec![None]);
    assert_eq!(v1_hi.load(Ordering::SeqCst), 0);

    // with_localize=true + V2 + localizer=None -> Some(Unknown).
    let mut loc_none_opts = ScorebarProbeOptions::new(LO_H);
    loc_none_opts.with_localize = true;
    let loc_none_res = probe_scorebar_context(&v2_false_src, &[1.0], &loc_none_opts);
    assert_eq!(loc_none_res.localize_results, vec![Some(PresenceState::Unknown)]);

    // with_localize=true + V2 + localizer=Some forwards anchor.
    let seen_anchor = Arc::new(Mutex::new(false));
    let sa = Arc::clone(&seen_anchor);
    let anchor = ScorebarLocalization {
        x_left: 600,
        x_right: 1300,
        y_top: 0,
        y_bottom: 45,
        confidence: 1.0,
    };
    let hook = move |_raw: &[u8], anc: Option<&ScorebarLocalization>| {
        *sa.lock().unwrap() = anc.is_some();
        PresenceState::Present
    };
    let mut loc_opts = ScorebarProbeOptions::new(LO_H);
    loc_opts.with_localize = true;
    loc_opts.anchor = Some(&anchor);
    loc_opts.localizer = Some(&hook);
    let loc_res = probe_scorebar_context(&v2_false_src, &[1.0], &loc_opts);
    assert_eq!(loc_res.localize_results, vec![Some(PresenceState::Present)]);
    assert!(*seen_anchor.lock().unwrap());
}

#[test]
fn classify_blackout_static_override_reprobe_and_localize() {
    // Short OBS in_match with static post frames overrides to match_boundary; long does not.
    let src_static_post = SyntheticFrameSource::new()
        .with_rgb_hires(|_| Ok(Some(V2_TRUE_FRAME.clone())))
        .with_rgb_lowres(|t, h| {
            let val = if t >= 102.0 { 50u8 } else { ((t as usize * 17) % 256) as u8 };
            Ok(Some(vec![val; SAMPLE_WIDTH * h * 3]))
        });
    let opts = ScorebarFilterOptions::new(200.0, LO_H);
    assert_eq!(classify_blackout(&src_static_post, (100.0, 102.0), &opts), "match_boundary");
    assert_eq!(classify_blackout(&src_static_post, (100.0, 103.5), &opts), "in_match");

    // When both pre and post are static on a short in_match, only post is overridden -> match_boundary.
    let src_both_static = SyntheticFrameSource::new()
        .with_rgb_hires(|_| Ok(Some(V2_TRUE_FRAME.clone())))
        .with_rgb_lowres(|_, h| Ok(Some(vec![50u8; SAMPLE_WIDTH * h * 3])));
    assert_eq!(classify_blackout(&src_both_static, (100.0, 102.0), &opts), "match_boundary");

    // Localize path must NOT apply static-screen override.
    let loc_present = |_: &[u8], _: Option<&ScorebarLocalization>| PresenceState::Present;
    let mut loc_opts = ScorebarFilterOptions::new(200.0, LO_H);
    loc_opts.localize = true;
    loc_opts.localizer = Some(&loc_present);
    assert_eq!(classify_blackout(&src_static_post, (100.0, 102.0), &loc_opts), "in_match");

    // Re-probe skipped when pre or post is already True.
    let hits = Arc::new(Mutex::new(Vec::<f64>::new()));
    let hs = Arc::clone(&hits);
    let skip_src = SyntheticFrameSource::new().with_rgb_hires(move |t| {
        hs.lock().unwrap().push(t);
        if t < 100.0 {
            Ok(Some(V2_TRUE_FRAME.clone()))
        } else {
            Ok(Some(V2_FALSE_FRAME.clone()))
        }
    });
    assert_eq!(classify_blackout(&skip_src, (100.0, 105.0), &opts), "match_boundary");
    assert_eq!(hits.lock().unwrap().len(), 6);

    // Re-probe triggers on both-false and recovers post=True at t=111..113.
    let recover_src = SyntheticFrameSource::new().with_rgb_hires(|t| {
        if t >= 110.0 {
            Ok(Some(V2_TRUE_FRAME.clone()))
        } else {
            Ok(Some(V2_FALSE_FRAME.clone()))
        }
    });
    assert_eq!(classify_blackout(&recover_src, (100.0, 105.0), &opts), "match_boundary");

    // Empty re-probe side when duration == 0.0 -> stays non_fl/unknown cleanly.
    let all_false = SyntheticFrameSource::new().with_rgb_hires(|_| Ok(Some(V2_FALSE_FRAME.clone())));
    assert_eq!(classify_blackout(&all_false, (0.0, 0.0), &ScorebarFilterOptions::new(0.0, LO_H)), "non_fl");
}

#[test]
fn filter_and_merge_edge_cases_and_progress() {
    let all_false = SyntheticFrameSource::new().with_rgb_hires(|_| Ok(Some(V2_FALSE_FRAME.clone())));
    let opts = ScorebarFilterOptions::new(200.0, LO_H);
    let mut stats = DetectionStats::default();
    let mut progress = Vec::new();
    let (empty_r, empty_c) = {
        let mut cb = |d: usize, t: usize| progress.push((d, t));
        filter_blackouts_with_scorebar(&all_false, &[], &opts, Some(&mut stats), Some(&mut cb))
    };
    assert!(empty_r.is_empty() && empty_c.is_empty());
    assert!(progress.is_empty());
    assert_eq!(stats.scorebar_non_fl, Some(0));
    assert_eq!(stats.audio_promotions, Some(0));

    let single = merge_boundary_pairs(&all_false, vec![(10.0, 15.0)], vec!["match_boundary".into()], &opts);
    assert_eq!(single, (vec![(10.0, 15.0)], vec!["match_boundary".into()]));

    let non_mb = merge_boundary_pairs(
        &all_false,
        vec![(10.0, 15.0), (50.0, 55.0)],
        vec!["match_boundary".into(), "unknown".into()],
        &opts,
    );
    assert_eq!(non_mb.0.len(), 2);

    // Filter progress fires (1, n)..=(n, n) and stats counts match_boundary accurately.
    let mb_src = SyntheticFrameSource::new().with_rgb_hires(|t| {
        if t < 10.0 {
            Ok(Some(V2_TRUE_FRAME.clone()))
        } else {
            Ok(Some(V2_FALSE_FRAME.clone()))
        }
    });
    let mut mb_stats = DetectionStats::default();
    let (r2, c2) = {
        let mut cb = |d: usize, t: usize| progress.push((d, t));
        filter_blackouts_with_scorebar(
            &mb_src,
            &[(10.0, 15.0), (30.0, 35.0)],
            &opts,
            Some(&mut mb_stats),
            Some(&mut cb),
        )
    };
    assert_eq!(r2, vec![(10.0, 15.0)]);
    assert_eq!(c2, vec!["match_boundary".to_string()]);
    assert_eq!(mb_stats.scorebar_match_boundary, Some(1));
    assert_eq!(progress, vec![(1, 2), (2, 2)]);
}

proptest! {
    #[test]
    fn flank_and_reprobe_timestamps_are_clamped_sorted_unique_and_disjoint(
        start in 0.0f64..500.0,
        width in 0.0f64..30.0,
        tail in 0.0f64..50.0,
    ) {
        let end = start + width;
        let duration = end + tail;
        let (pre, post) = classify_flank_timestamps((start, end), duration);
        prop_assert!((1..=3).contains(&pre.len()));
        prop_assert!((1..=3).contains(&post.len()));
        for &t in pre.iter().chain(&post) {
            prop_assert!(t >= 0.0 && t <= duration);
        }
        let (pre_re, post_re) = reprobe_flank_timestamps((start, end), duration, &pre, &post);
        let pre_set: BTreeSet<u64> = pre.iter().map(|t| t.to_bits()).collect();
        let post_set: BTreeSet<u64> = post.iter().map(|t| t.to_bits()).collect();
        for &t in &pre_re {
            prop_assert!(t >= 0.0 && t <= duration && !pre_set.contains(&t.to_bits()));
        }
        for &t in &post_re {
            prop_assert!(t >= 0.0 && t <= duration && !post_set.contains(&t.to_bits()));
        }
    }

    #[test]
    fn merge_gap_points_and_workers_invariants(
        gap_start in 0.0f64..5000.0,
        gap_len in 1.0f64..10000.0,
        cpu in 0usize..128,
    ) {
        let gap_end = gap_start + gap_len;
        let pts = merge_gap_probe_points(gap_start, gap_end);
        prop_assert_eq!(pts.len(), 9);
        for &p in &pts {
            prop_assert!(p > gap_start && p < gap_end);
        }
        let w = resolve_workers_with_cpu(None, cpu);
        prop_assert!((1..=DEFAULT_WORKER_CAP).contains(&w));
    }
}
