use std::cell::RefCell;

use allaganeye_core::error::AllaganEyeError;
use allaganeye_core::video::capture_region::ScorebarLocalization;
use allaganeye_core::video::detector_alg::{DetectionStats, MatchBoundary};
use allaganeye_core::video::frame_source::SyntheticFrameSource;
use allaganeye_core::video::scorebar_eval::{
    EMBLEM_RELATIVE_POSITIONS, SCOREBAR_V2_PROBE_HEIGHT, SCOREBAR_V2_PROBE_WIDTH,
};
use allaganeye_core::video::vtuber_timeline::{
    clear_pre_v4_stats, detect_matches_timeline_with, probe_gap_one_with, probe_gap_with,
    probe_pair_with, refine_segments_with, resolve_vtuber_anchor, resolve_vtuber_anchor_with,
    scan_timeline_with, snap_outer_edges_with, timeline_timestamps, DetectTimelineOptions,
    GapProbe, TimelineProbe, VtuberTimelineDeps, EDGE_EXT_END_S, EDGE_EXT_S, GAP_STRIDE,
    LONG_GAP_EDGE_WINDOW_S, LONG_GAP_START_BACK_S, LOW_CONFIDENCE_SEGMENT_S, MERGE_GAP_MAX,
    SNAP_WINDOW_EXTEND_MAX_S, VT_ANCHOR_NUM_SAMPLES,
};
use proptest::prelude::*;

fn synth_scorebar_frame(bg: u8) -> Vec<u8> {
    let (w, h) = (SCOREBAR_V2_PROBE_WIDTH, SCOREBAR_V2_PROBE_HEIGHT);
    let mut frame = vec![bg; h * w * 3];
    for y in 0..45 {
        for x in 580..=1340 {
            let idx = (y * w + x) * 3;
            frame[idx..idx + 3].copy_from_slice(&[50, 50, 200]);
        }
    }
    let bar_w = (1340 - 580) as f64;
    for &(_name, cx_rel, hw_rel, ey1, ey2) in &EMBLEM_RELATIVE_POSITIONS {
        let cx = (580.0 + cx_rel * bar_w) as usize;
        let hw = ((hw_rel * bar_w) as usize).max(2);
        for y in ey1..ey2 {
            for (col, x) in (cx - hw..cx + hw).enumerate() {
                let rgb = if (col / 2) % 2 == 0 {
                    [200, 30, 30]
                } else {
                    [0, 0, 0]
                };
                let idx = (y * w + x) * 3;
                frame[idx..idx + 3].copy_from_slice(&rgb);
            }
        }
    }
    frame
}

fn anchor_sample() -> ScorebarLocalization {
    ScorebarLocalization {
        x_left: 580,
        x_right: 1340,
        y_top: 0,
        y_bottom: 44,
        confidence: 0.85,
    }
}

fn seg(start: f64, end: f64) -> MatchBoundary {
    MatchBoundary {
        start,
        end,
        match_type: "fl_match".to_string(),
        post_match: None,
    }
}

fn gp(t: f64, present: bool, mad: Option<f64>, b: Option<f64>) -> GapProbe {
    GapProbe {
        t,
        present,
        band_mad: mad,
        band_b: b,
    }
}

#[test]
fn v0_anchor_v1_scan_and_v3_probe_io_contracts() {
    // V0: consensus hits >= 5 resolves anchor; all None or errors -> None.
    let bar1 = synth_scorebar_frame(40);
    let bar2 = synth_scorebar_frame(50);
    let blank = vec![40u8; SCOREBAR_V2_PROBE_HEIGHT * SCOREBAR_V2_PROBE_WIDTH * 3];

    let mut count = 0usize;
    let resolved = resolve_vtuber_anchor_with(1000.0, |_| {
        count += 1;
        if count <= 8 {
            Ok(Some(bar1.clone()))
        } else if count <= 12 {
            Ok(Some(blank.clone()))
        } else if count == 13 {
            Err(AllaganEyeError::video_processing("transient"))
        } else {
            Ok(None)
        }
    });
    assert_eq!(count, VT_ANCHOR_NUM_SAMPLES);
    let anchor = resolved.expect("resolved anchor");
    assert!(anchor.confidence >= 0.5);

    let miss_src = SyntheticFrameSource::new().with_rgb_hires(|_| Ok(None));
    assert!(resolve_vtuber_anchor(&miss_src, 1000.0).is_none());

    // probe_pair_with & probe_gap_one_with: moving scorebar pair -> present=true, mad>0;
    // None or short frame -> band_mad=None.
    let pair_src = SyntheticFrameSource::new().with_rgb_hires(move |t| {
        if t < 5.0 {
            Ok(Some(if (t - 1.0).abs() < 1e-6 {
                bar1.clone()
            } else {
                bar2.clone()
            }))
        } else if t < 15.0 {
            Ok(Some(vec![1u8; 16])) // short buffer
        } else {
            Ok(None)
        }
    });
    let p_ok = probe_pair_with(&pair_src, 1.0, &anchor);
    assert!(p_ok.present);
    assert!(p_ok.band_mad.unwrap() > 0.0);
    assert!(probe_pair_with(&pair_src, 10.0, &anchor).band_mad.is_none());
    assert!(probe_pair_with(&pair_src, 20.0, &anchor).band_mad.is_none());

    let g_ok = probe_gap_one_with(&pair_src, 1.0, &anchor);
    assert!(g_ok.present);
    assert!(g_ok.band_mad.unwrap() > 0.0);
    assert!(g_ok.band_b.unwrap() > 30.0);
    let g_short = probe_gap_one_with(&pair_src, 10.0, &anchor);
    assert!(g_short.band_mad.is_none() && g_short.band_b.is_none());
    let g_none = probe_gap_one_with(&pair_src, 20.0, &anchor);
    assert!(g_none.band_mad.is_none() && g_none.band_b.is_none());

    // timeline_timestamps & scan_timeline_with: ordered results, per-probe isolation, progress cb.
    assert_eq!(timeline_timestamps(0.0), vec![0.0]);
    assert_eq!(timeline_timestamps(35.0), vec![0.0, 10.0, 20.0]);
    let mut progress_log = Vec::new();
    let mut cb = |done: usize, total: usize, bc: usize| progress_log.push((done, total, bc));
    let scanned = scan_timeline_with(40.0, Some(2), Some(&mut cb), |t| {
        if (t - 20.0).abs() < 1e-6 {
            Err(AllaganEyeError::video_processing("single fail"))
        } else {
            Ok(TimelineProbe {
                t,
                present: true,
                band_mad: Some(2.5),
            })
        }
    });
    assert_eq!(
        scanned.iter().map(|p| p.t).collect::<Vec<_>>(),
        vec![0.0, 10.0, 20.0, 30.0]
    );
    assert!(scanned[2].band_mad.is_none());
    assert_eq!(progress_log, vec![(1, 4, 0), (2, 4, 0), (3, 4, 0), (4, 4, 0)]);

    // probe_gap_with: empty guards, exact stride grid, per-probe error isolation.
    assert!(probe_gap_with(10.0, 10.0, GAP_STRIDE, Some(2), |_| unreachable!()).is_empty());
    assert!(probe_gap_with(10.0, 20.0, 0.0, Some(2), |_| unreachable!()).is_empty());
    let gapped = probe_gap_with(100.0, 104.0, 1.0, Some(2), |t| {
        if (t - 102.0).abs() < 1e-6 {
            Err(AllaganEyeError::video_processing("hiccup"))
        } else {
            Ok(gp(t, true, Some(2.0), Some(80.0)))
        }
    });
    assert_eq!(
        gapped.iter().map(|p| p.t).collect::<Vec<_>>(),
        vec![100.0, 101.0, 102.0, 103.0]
    );
    assert!(gapped[2].band_mad.is_none() && gapped[2].band_b.is_none());
}

#[test]
fn v3_refine_segments_merge_peek_override_cache_extension_long_gap_and_guards() {
    assert!(refine_segments_with(&[], None, &mut |_, _| unreachable!()).is_empty());
    assert!(snap_outer_edges_with(&[], &mut |_, _| unreachable!()).is_empty());

    // 1. Short gap merge vs peek boundary override + stats tracking.
    let mut st_merge = DetectionStats::default();
    let calls = RefCell::new(Vec::<(f64, f64)>::new());
    let merged = refine_segments_with(
        &[seg(100.0, 500.0), seg(600.0, 1000.0)],
        Some(&mut st_merge),
        &mut |t0, t1| {
            calls.borrow_mut().push((t0, t1));
            // Adjudication window (500..600): high present rate -> merge;
            // Peek window (600..645): no blackout -> confirms merge.
            let n = (t1 - t0) as usize;
            Ok((0..n)
                .map(|i| gp(t0 + i as f64, true, Some(3.0), Some(100.0)))
                .collect())
        },
    );
    assert_eq!(merged.len(), 1);
    assert_eq!(st_merge.vtuber_gaps_tested, Some(1));
    assert_eq!(st_merge.vtuber_gaps_merged, Some(1));
    assert_eq!(st_merge.vtuber_merge_overridden, None);

    // 2. Peek boundary blackout (>= 2 probes) overrides merge -> keeps 2 segments, increments overridden,
    //    caches snap probes for Pass 2, and applies window extension if truncated.
    let mut st_over = DetectionStats::default();
    let mut seen_windows = Vec::new();
    let overridden = refine_segments_with(
        &[seg(100.0, 500.0), seg(600.0, 1000.0)],
        Some(&mut st_over),
        &mut |t0, t1| {
            seen_windows.push((t0, t1));
            let n = ((t1 - t0) as usize).max(1);
            if (t0 - 500.0).abs() < 1e-6 && (t1 - 600.0).abs() < 1e-6 {
                // High present rate -> adjudicate_gap returns Merge
                Ok((0..n)
                    .map(|i| gp(t0 + i as f64, true, Some(3.0), Some(100.0)))
                    .collect())
            } else if (t0 - 600.0).abs() < 1e-6 && (t1 - (600.0 + EDGE_EXT_S)).abs() < 1e-6 {
                // Peek window: 2-probe boundary blackout at 610..=611 -> override!
                Ok((0..n)
                    .map(|i| {
                        let t = t0 + i as f64;
                        gp(t, false, Some(3.0), Some(if (610.0..=611.0).contains(&t) { 5.0 } else { 100.0 }))
                    })
                    .collect())
            } else if (t0 - (500.0 - EDGE_EXT_END_S)).abs() < 1e-6
                && (t1 - (600.0 + EDGE_EXT_S)).abs() < 1e-6
            {
                // Snap window with blackout near right edge (642..=643) triggering 1-time after_ext!
                Ok((0..n)
                    .map(|i| {
                        let t = t0 + i as f64;
                        gp(
                            t,
                            t <= 505.0,
                            Some(3.0),
                            Some(if (642.0..=643.0).contains(&t) || (590.0..=591.0).contains(&t) {
                                5.0
                            } else {
                                100.0
                            }),
                        )
                    })
                    .collect())
            } else {
                // Extended snap window or outer edges
                Ok((0..n)
                    .map(|i| {
                        let t = t0 + i as f64;
                        gp(
                            t,
                            t <= 505.0,
                            Some(3.0),
                            Some(if (590.0..=591.0).contains(&t) { 5.0 } else { 100.0 }),
                        )
                    })
                    .collect())
            }
        },
    );
    assert_eq!(overridden.len(), 2);
    assert_eq!(st_over.vtuber_gaps_tested, Some(1));
    assert_eq!(st_over.vtuber_gaps_merged, None);
    assert_eq!(st_over.vtuber_merge_overridden, Some(1));
    assert_eq!(overridden[0].end, 505.0);
    assert_eq!(overridden[1].start, 591.0);
    // Verify extension call happened beyond 600 + EDGE_EXT_S (<= +SNAP_WINDOW_EXTEND_MAX_S).
    assert!(seen_windows.iter().any(|&(_, hi)| hi > 600.0 + EDGE_EXT_S && hi <= 600.0 + EDGE_EXT_S + SNAP_WINDOW_EXTEND_MAX_S + 1.0));

    // 3. Long gap (> MERGE_GAP_MAX) probes head & tail independently, snaps both, and respects inversion guard.
    let mut long_windows = Vec::new();
    let long_res = refine_segments_with(
        &[seg(100.0, 500.0), seg(500.0 + MERGE_GAP_MAX + 50.0, 1400.0)],
        None,
        &mut |t0, t1| {
            long_windows.push((t0, t1));
            let n = ((t1 - t0) as usize).max(1);
            Ok((0..n)
                .map(|i| {
                    let t = t0 + i as f64;
                    let is_tail_bo = (830.0..=832.0).contains(&t);
                    gp(t, t <= 490.0, Some(3.0), Some(if is_tail_bo { 5.0 } else { 100.0 }))
                })
                .collect())
        },
    );
    assert_eq!(long_res.len(), 2);
    assert_eq!(long_res[0].end, 490.0);
    assert_eq!(long_res[1].start, 832.0);
    assert!(long_windows.iter().any(|&(a, b)| (a - (500.0 - EDGE_EXT_END_S)).abs() < 1e-6 && (b - (500.0 + LONG_GAP_EDGE_WINDOW_S)).abs() < 1e-6));
    assert!(long_windows.iter().any(|&(a, b)| (a - (850.0 - LONG_GAP_START_BACK_S)).abs() < 1e-6 && (b - (850.0 + EDGE_EXT_S)).abs() < 1e-6));

    // 4. Inversion guard + Pass 1 / Pass 2 error isolation keeps coarse non-inverted segments.
    let inv = refine_segments_with(
        &[seg(450.0, 500.0), seg(900.0, 920.0)],
        None,
        &mut |t0, t1| {
            let n = ((t1 - t0) as usize).max(1);
            if (t0 - (500.0 - EDGE_EXT_END_S)).abs() < 1e-6 {
                // Leading evidence ends at 400.0 <= prev.start (450.0) -> inversion guard reverts to 500.0!
                Ok((0..n)
                    .map(|i| gp(t0 + i as f64, (t0 + i as f64) <= 400.0, Some(3.0), Some(100.0)))
                    .collect())
            } else if (t0 - (900.0 - LONG_GAP_START_BACK_S)).abs() < 1e-6 {
                // Blackout at 930 >= nxt.end (920.0) -> inversion guard reverts to 900.0!
                Ok((0..n)
                    .map(|i| {
                        let t = t0 + i as f64;
                        gp(t, false, Some(3.0), Some(if t == 930.0 { 5.0 } else { 100.0 }))
                    })
                    .collect())
            } else {
                Err(AllaganEyeError::video_processing("outer fail isolated"))
            }
        },
    );
    assert_eq!(inv[0], seg(450.0, 500.0));
    assert_eq!(inv[1], seg(900.0, 920.0));

    // 5. Outer edge snap: single segment start+end snap with crossing guard and t0 >= 0 clamp.
    let outer = snap_outer_edges_with(&[seg(20.0, 80.0)], &mut |t0, t1| {
        assert!(t0 >= 0.0, "negative seek {t0}");
        let n = ((t1 - t0) as usize).max(1);
        Ok((0..n)
            .map(|i| {
                let t = t0 + i as f64;
                gp(
                    t,
                    (12.0..=75.0).contains(&t),
                    Some(3.0),
                    Some(if (10.0..=11.0).contains(&t) { 5.0 } else { 100.0 }),
                )
            })
            .collect())
    });
    assert_eq!(outer[0].start, 11.0);
    assert_eq!(outer[0].end, 75.0);
}

#[test]
fn v0_to_v4_orchestration_degradation_stats_cleanup_and_low_confidence() {
    let opts = DetectTimelineOptions {
        duration_hint: 3000.0,
        min_match_duration: 100.0,
        workers: Some(2),
    };
    let anchor = anchor_sample();
    let noop_gap = |_: &ScorebarLocalization, _: f64, _: f64, _: Option<usize>| Ok(Vec::new());
    let pass_v4 = |segs: &[MatchBoundary],
                   _: &ScorebarLocalization,
                   _: Option<usize>,
                   _: &mut DetectionStats,
                   _: f64| segs.to_vec();

    // 1. V0 anchor miss -> None, stats untouched.
    let mut st = DetectionStats::default();
    let deps_no_anchor = VtuberTimelineDeps {
        resolve_anchor: &|_| None,
        scan_timeline: &|_, _, _, _| unreachable!(),
        probe_gap: &noop_gap,
        validate_segments: &pass_v4,
    };
    assert!(detect_matches_timeline_with(&opts, None, Some(&mut st), &deps_no_anchor).is_none());
    assert_eq!(st, DetectionStats::default());

    // 2. UNKNOWN > 50% -> None; UNKNOWN == 50% proceeds!
    let make_probes = |unknown_count: usize, total: usize| -> Vec<TimelineProbe> {
        (0..total)
            .map(|i| TimelineProbe {
                t: (i * 10) as f64,
                present: i >= unknown_count,
                band_mad: if i < unknown_count { None } else { Some(3.0) },
            })
            .collect()
    };
    let deps_over_50 = VtuberTimelineDeps {
        resolve_anchor: &|_| Some(anchor),
        scan_timeline: &|_, _, _, _| make_probes(21, 40), // 52.5% > 50%
        probe_gap: &noop_gap,
        validate_segments: &pass_v4,
    };
    assert!(detect_matches_timeline_with(&opts, None, Some(&mut st), &deps_over_50).is_none());
    assert_eq!(st, DetectionStats::default());

    let deps_exact_50 = VtuberTimelineDeps {
        resolve_anchor: &|_| Some(anchor),
        scan_timeline: &|_, _, _, _| make_probes(20, 40), // exactly 50% -> NOT aborted
        probe_gap: &noop_gap,
        validate_segments: &pass_v4,
    };
    let (res_50, reg_50) =
        detect_matches_timeline_with(&opts, None, Some(&mut st), &deps_exact_50).expect("50% passes");
    assert_eq!(res_50.len(), 1);
    assert_eq!(reg_50.coarse.source, "band");
    assert!(reg_50.fallback_reason.is_none());

    // 3. V2 empty -> None without writing any vtuber_* stats.
    let mut st_v2_empty = DetectionStats::default();
    let deps_v2_empty = VtuberTimelineDeps {
        resolve_anchor: &|_| Some(anchor),
        scan_timeline: &|_, _, _, _| {
            (0..20)
                .map(|i| TimelineProbe {
                    t: (i * 10) as f64,
                    present: false,
                    band_mad: Some(3.0),
                })
                .collect()
        },
        probe_gap: &noop_gap,
        validate_segments: &pass_v4,
    };
    assert!(
        detect_matches_timeline_with(&opts, None, Some(&mut st_v2_empty), &deps_v2_empty).is_none()
    );
    assert_eq!(st_v2_empty, DetectionStats::default());

    // 4. V4 all-drop -> clears ALL 5 pre-V4 stats keys and leaves post-V4 keys unset.
    let mut st_v4_drop = DetectionStats {
        mode: Some("CPU".to_string()),
        vtuber_gaps_tested: Some(3),
        vtuber_gaps_merged: Some(1),
        vtuber_merge_overridden: Some(1),
        ..DetectionStats::default()
    };
    let deps_v4_drop = VtuberTimelineDeps {
        resolve_anchor: &|_| Some(anchor),
        scan_timeline: &|_, _, _, _| make_probes(0, 30),
        probe_gap: &noop_gap,
        validate_segments: &|_, _, _, local_st, _| {
            local_st.masked_segments_dropped = Some(1);
            Vec::new()
        },
    };
    assert!(
        detect_matches_timeline_with(&opts, None, Some(&mut st_v4_drop), &deps_v4_drop).is_none()
    );
    assert_eq!(st_v4_drop.mode.as_deref(), Some("CPU"));
    assert_eq!(st_v4_drop.vtuber_timeline_probes, None);
    assert_eq!(st_v4_drop.vtuber_anchor_confidence, None);
    assert_eq!(st_v4_drop.vtuber_gaps_tested, None);
    assert_eq!(st_v4_drop.vtuber_gaps_merged, None);
    assert_eq!(st_v4_drop.vtuber_merge_overridden, None);
    assert_eq!(st_v4_drop.vtuber_v4_dropped, None);
    assert_eq!(st_v4_drop.vtuber_low_confidence_segments, None);

    // 5. V4 partial drop + low-confidence (> 1800s) segment counting + exact stats translation.
    let mut st_ok = DetectionStats::default();
    let deps_ok = VtuberTimelineDeps {
        resolve_anchor: &|_| Some(anchor),
        scan_timeline: &|_, _, _, _| {
            (0..220)
                .map(|i| TimelineProbe {
                    t: (i * 10) as f64,
                    present: i < 190,
                    band_mad: Some(3.0),
                })
                .collect()
        },
        probe_gap: &noop_gap,
        validate_segments: &|segs, _, _, local_st, _| {
            local_st.masked_segments_dropped = Some(2);
            let mut out = segs.to_vec();
            out.push(seg(2000.0, 2000.0 + LOW_CONFIDENCE_SEGMENT_S)); // exact 1800s -> NOT low-conf
            out
        },
    };
    let (bounds, _) =
        detect_matches_timeline_with(&opts, None, Some(&mut st_ok), &deps_ok).expect("ok");
    assert_eq!(bounds.len(), 2);
    assert_eq!(st_ok.vtuber_timeline_probes, Some(220));
    assert_eq!(st_ok.vtuber_anchor_confidence, Some(0.85));
    assert_eq!(st_ok.vtuber_v4_dropped, Some(2));
    assert_eq!(st_ok.vtuber_low_confidence_segments, Some(1));
    assert_eq!(st_ok.masked_segments_dropped, None);

    clear_pre_v4_stats(&mut st_ok);
    assert!(st_ok.vtuber_timeline_probes.is_none());
    assert!(st_ok.vtuber_v4_dropped.is_some());
}

#[test]
fn v0_v4_mutation_hardening_windows_and_timestamps() {
    let anchor = anchor_sample();
    let bar1 = synth_scorebar_frame(40);
    let bar2 = synth_scorebar_frame(50);

    // Exact second-frame timestamp t + TIMELINE_PAIR_DT (= 2.5 when t = 2.0).
    let exact_pair_src = SyntheticFrameSource::new().with_rgb_hires(move |t| {
        if (t - 2.0).abs() < 1e-6 {
            Ok(Some(bar1.clone()))
        } else if (t - 2.5).abs() < 1e-6 {
            Ok(Some(bar2.clone()))
        } else {
            Ok(None)
        }
    });
    assert!(probe_pair_with(&exact_pair_src, 2.0, &anchor).band_mad.is_some());
    assert!(probe_gap_one_with(&exact_pair_src, 2.0, &anchor).band_mad.is_some());

    // Non-unit stride in probe_gap_with (kills `/` -> `*` and `*` -> `/`).
    let stride2 = probe_gap_with(100.0, 106.0, 2.0, Some(2), |t| {
        Ok(gp(t, false, Some(2.0), Some(100.0)))
    });
    assert_eq!(
        stride2.iter().map(|p| p.t).collect::<Vec<_>>(),
        vec![100.0, 102.0, 104.0]
    );

    // Pass 1 exception -> Pass 2 cache miss probes exact [prev_end-120, next_start+45],
    // AND left-edge truncated blackout at t=382 triggers exact left extension to 377.0.
    let mut windows = Vec::new();
    let mut call_num = 0usize;
    let res = refine_segments_with(
        &[seg(100.0, 500.0), seg(600.0, 1000.0)],
        None,
        &mut |t0, t1| {
            call_num += 1;
            windows.push((t0, t1));
            if call_num == 1 {
                // Pass 1 adjudication fails -> treated as boundary with no cache entry.
                return Err(AllaganEyeError::video_processing("pass1 transient"));
            }
            let n = ((t1 - t0) as usize).max(1);
            if (t0 - 380.0).abs() < 1e-6 && (t1 - 645.0).abs() < 1e-6 {
                // Blackout at t=382 (gap_before = 2.0 < 5.0 -> before_ext = 3.0 -> new_t0 = 377.0).
                Ok((0..n)
                    .map(|i| {
                        let t = t0 + i as f64;
                        gp(t, false, Some(2.0), Some(if t == 382.0 { 5.0 } else { 100.0 }))
                    })
                    .collect())
            } else {
                Ok((0..n)
                    .map(|i| gp(t0 + i as f64, false, Some(2.0), Some(100.0)))
                    .collect())
            }
        },
    );
    assert_eq!(res.len(), 2);
    assert!(windows.iter().any(|&(a, b)| (a - 380.0).abs() < 1e-6 && (b - 645.0).abs() < 1e-6));
    assert!(windows.iter().any(|&(a, b)| (a - 377.0).abs() < 1e-6 && (b - 645.0).abs() < 1e-6));

    // snap_outer_edges_with: verify exact outer probe windows and exact-equality crossing rejection.
    let mut outer_wins = Vec::new();
    let eq_cross = snap_outer_edges_with(&[seg(100.0, 150.0)], &mut |t0, t1| {
        outer_wins.push((t0, t1));
        let n = ((t1 - t0) as usize).max(1);
        if (t0 - 55.0).abs() < 1e-6 {
            // Blackout ending exactly at first.end (150.0) in (100, 160] -> new_start == first.end -> rejected!
            Ok((0..n)
                .map(|i| {
                    let t = t0 + i as f64;
                    gp(t, false, Some(2.0), Some(if t == 150.0 { 5.0 } else { 100.0 }))
                })
                .collect())
        } else {
            // Leading evidence ending exactly at last.start (100.0) -> new_end == last.start -> rejected!
            Ok((0..n)
                .map(|i| gp(t0 + i as f64, (t0 + i as f64) <= 100.0, Some(2.0), Some(100.0)))
                .collect())
        }
    });
    assert_eq!(outer_wins, vec![(55.0, 160.0), (55.0, 161.0), (30.0, 195.0)]);
    assert_eq!(eq_cross[0], seg(100.0, 150.0));

    // Low-confidence check on positive-start segment (2000..3850, dur=1850 > 1800; 3850/2000 = 1.925).
    let opts = DetectTimelineOptions {
        duration_hint: 4000.0,
        min_match_duration: 100.0,
        workers: Some(1),
    };
    let mut st = DetectionStats::default();
    let noop_gap = |_: &ScorebarLocalization, _: f64, _: f64, _: Option<usize>| Ok(Vec::new());
    let deps = VtuberTimelineDeps {
        resolve_anchor: &|_| Some(anchor),
        scan_timeline: &|_, _, _, _| {
            (0..20)
                .map(|i| TimelineProbe {
                    t: (i * 10) as f64,
                    present: true,
                    band_mad: Some(3.0),
                })
                .collect()
        },
        probe_gap: &noop_gap,
        validate_segments: &|_, _, _, _, _| vec![seg(2000.0, 3850.0)],
    };
    let (out, _) = detect_matches_timeline_with(&opts, None, Some(&mut st), &deps).expect("ok");
    assert_eq!(out.len(), 1);
    assert_eq!(st.vtuber_low_confidence_segments, Some(1));
}

proptest! {
    #[test]
    fn prop_refine_segments_preserves_positive_length_and_order(
        d1 in 150.0f64..400.0,
        gap in 50.0f64..450.0,
        d2 in 150.0f64..400.0,
    ) {
        let s1 = seg(50.0, 50.0 + d1);
        let s2 = seg(50.0 + d1 + gap, 50.0 + d1 + gap + d2);
        let out = refine_segments_with(&[s1, s2], None, &mut |t0, t1| {
            let n = ((t1 - t0) as usize).min(200);
            Ok((0..n)
                .map(|i| gp(t0 + i as f64, i % 3 == 0, Some(2.5), Some(if i == n / 2 { 10.0 } else { 90.0 })))
                .collect())
        });
        prop_assert!(!out.is_empty());
        for s in &out {
            prop_assert!(s.start < s.end);
        }
        for w in out.windows(2) {
            prop_assert!(w[0].end < w[1].start);
        }
    }
}
