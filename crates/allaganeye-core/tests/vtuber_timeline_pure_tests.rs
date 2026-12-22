use allaganeye_core::video::capture_region::ScorebarLocalization;
use allaganeye_core::video::vtuber_timeline::{
    adjudicate_gap, band_frame_stats, blackout_runs, boundary_blackout_runs, evidence_flags,
    has_peek_boundary_blackout, segment_timeline, snap_end, snap_segment_edges, snap_start,
    snap_window_needs_extension, tolerant_runs, GapDecision, GapProbe, TimelineProbe,
    BLACKOUT_B_MAX, BOUNDARY_BLACKOUT_MIN_PROBES, EDGE_PROBE_LIMIT, FROZEN_MAX,
    FROZEN_RUN_MIN_PROBES, INTRA_EVIDENCE_AFTER_S, INTRA_EVIDENCE_BEFORE_S,
    INTRA_MATCH_FLICKER_MAX_PROBES, LONG_GAP_EDGE_WINDOW_S, LONG_GAP_START_BACK_S, MERGE_GAP_MAX,
    MERGE_RATE, SNAP_FLICKER_TOL, TIMELINE_MAD_MIN, TIMELINE_QUORUM, TIMELINE_WINDOW,
};
use proptest::prelude::*;

fn gp(t: f64, present: bool, mad: Option<f64>, b: Option<f64>) -> GapProbe {
    GapProbe {
        t,
        present,
        band_mad: mad,
        band_b: b,
    }
}

#[test]
fn constant_invariants_and_band_frame_stats() {
    // Non-overlapping long-gap head/tail window invariant (pinned by Python test suite).
    const { assert!(LONG_GAP_EDGE_WINDOW_S + LONG_GAP_START_BACK_S <= MERGE_GAP_MAX) };

    let anchor = ScorebarLocalization {
        x_left: 2,
        x_right: 5,
        y_top: 10,
        y_bottom: 12,
        confidence: 0.9,
    };
    let (h, w) = (30usize, 10usize);
    let mut f1 = vec![0u8; h * w * 3];
    let mut f2 = vec![0u8; h * w * 3];
    for y in 0..=23 {
        for x in 2..=5 {
            let idx = (y * w + x) * 3;
            f1[idx..idx + 3].copy_from_slice(&[60, 90, 120]);
            f2[idx..idx + 3].copy_from_slice(&[63, 87, 126]);
        }
    }
    let (mad, b) = band_frame_stats(&f1, &f2, h, w, &anchor);
    assert!((mad - 4.0).abs() < 1e-12);
    assert!((b - 90.0).abs() < 1e-12);
    // Short buffers or empty slice return (0.0, 0.0).
    assert_eq!(band_frame_stats(&[0u8; 3], &f2, h, w, &anchor), (0.0, 0.0));
    let oob = ScorebarLocalization {
        x_left: 50,
        x_right: 60,
        y_top: 0,
        y_bottom: 5,
        confidence: 0.9,
    };
    assert_eq!(band_frame_stats(&f1, &f2, h, w, &oob), (0.0, 0.0));
}

#[test]
fn segment_timeline_run_collection_and_exact_boundaries() {
    assert!(segment_timeline(&[], 100.0, TIMELINE_MAD_MIN, TIMELINE_WINDOW, TIMELINE_QUORUM).is_empty());

    // Exact mad_min boundary (1.5 passes, 1.49 fails) and exact min_match_duration boundary.
    let probes = vec![
        TimelineProbe { t: 0.0, present: true, band_mad: Some(1.49) },
        TimelineProbe { t: 10.0, present: true, band_mad: Some(1.5) },
        TimelineProbe { t: 20.0, present: true, band_mad: Some(1.5) },
        TimelineProbe { t: 30.0, present: false, band_mad: Some(5.0) },
    ];
    let exact = segment_timeline(&probes, 30.0, 1.5, 9, 2);
    assert_eq!(exact.len(), 1);
    assert_eq!((exact[0].start, exact[0].end, exact[0].match_type.as_str()), (0.0, 30.0, "fl_match"));
    assert!(segment_timeline(&probes, 30.1, 1.5, 9, 2).is_empty());

    // Trailing in-match run reaching the last probe is flushed cleanly.
    let tail_only = vec![
        TimelineProbe { t: 0.0, present: false, band_mad: Some(2.0) },
        TimelineProbe { t: 100.0, present: true, band_mad: Some(2.0) },
        TimelineProbe { t: 200.0, present: true, band_mad: Some(2.0) },
    ];
    let res = segment_timeline(&tail_only, 100.0, 1.5, 3, 2);
    assert_eq!(res.len(), 1);
    assert_eq!((res[0].start, res[0].end), (100.0, 200.0));
}

#[test]
fn boundary_blackout_guard_window_extension_and_snap_edge_cases() {
    assert!(blackout_runs(&[], BLACKOUT_B_MAX).is_empty());
    assert!(boundary_blackout_runs(&[], BLACKOUT_B_MAX, FROZEN_MAX, 1, 4).is_empty());
    assert_eq!(snap_window_needs_extension(&[], BLACKOUT_B_MAX), (0.0, 0.0));
    assert_eq!(snap_end(&[], 0.0, 10.0, SNAP_FLICKER_TOL), None);
    assert_eq!(snap_start(&[], 0.0, 10.0, None, BLACKOUT_B_MAX, FROZEN_MAX, SNAP_FLICKER_TOL), None);
    assert_eq!(snap_segment_edges(10.0, 20.0, &[], BLACKOUT_B_MAX, None), (10.0, 20.0));

    // Exact guard thresholds: before == 5.0s AND after == 10.0s -> flicker filtered;
    // before == 5.1s OR after == 10.1s -> NOT filtered (accepted).
    let exact_flicker = vec![
        gp(0.0, true, Some(1.0), Some(100.0)),
        gp(5.0, false, Some(0.5), Some(30.0)), // exact BLACKOUT_B_MAX=30.0, before=5.0
        gp(15.0, true, Some(1.0), Some(100.0)), // after=10.0
    ];
    assert!(boundary_blackout_runs(&exact_flicker, BLACKOUT_B_MAX, FROZEN_MAX, 1, 4).is_empty());
    assert_eq!(evidence_flags(&exact_flicker, FROZEN_MAX), vec![true, false, true]);

    let beyond_before = vec![
        gp(0.0, true, Some(1.0), Some(100.0)),
        gp(5.1, false, Some(0.5), Some(30.0)),
        gp(15.0, true, Some(1.0), Some(100.0)),
    ];
    assert_eq!(boundary_blackout_runs(&beyond_before, BLACKOUT_B_MAX, FROZEN_MAX, 1, 4), vec![(1, 1)]);

    let beyond_after = vec![
        gp(0.0, true, Some(1.0), Some(100.0)),
        gp(5.0, false, Some(0.5), Some(30.0)),
        gp(15.1, true, Some(1.0), Some(100.0)),
    ];
    assert_eq!(boundary_blackout_runs(&beyond_after, BLACKOUT_B_MAX, FROZEN_MAX, 1, 4), vec![(1, 1)]);

    // Run length == 4 is still guarded; length == 5 bypasses guard.
    let len4 = vec![
        gp(0.0, true, Some(2.0), Some(100.0)),
        gp(1.0, false, Some(0.5), Some(5.0)),
        gp(2.0, false, Some(0.5), Some(5.0)),
        gp(3.0, false, Some(0.5), Some(5.0)),
        gp(4.0, false, Some(0.5), Some(5.0)),
        gp(5.0, true, Some(2.0), Some(100.0)),
    ];
    assert!(boundary_blackout_runs(&len4, BLACKOUT_B_MAX, FROZEN_MAX, 1, INTRA_MATCH_FLICKER_MAX_PROBES).is_empty());

    // Extension calculation at both edges and exact non-truncated interior.
    let clean_interior = vec![
        gp(0.0, false, Some(2.0), Some(100.0)),
        gp(INTRA_EVIDENCE_BEFORE_S, false, Some(0.5), Some(5.0)),
        gp(INTRA_EVIDENCE_BEFORE_S + INTRA_EVIDENCE_AFTER_S, false, Some(2.0), Some(100.0)),
    ];
    assert_eq!(snap_window_needs_extension(&clean_interior, BLACKOUT_B_MAX), (0.0, 0.0));

    let both_trunc = vec![
        gp(10.0, false, Some(2.0), Some(100.0)),
        gp(12.0, false, Some(0.5), Some(5.0)), // gap_before=2 -> ext 3.0; gap_after=6 -> ext 4.0
        gp(18.0, false, Some(2.0), Some(100.0)),
    ];
    let (eb, ea) = snap_window_needs_extension(&both_trunc, BLACKOUT_B_MAX);
    assert!((eb - 3.0).abs() < 1e-12 && (ea - 4.0).abs() < 1e-12);

    // snap_end: non-leading run (start == EDGE_PROBE_LIMIT) rejected; candidate >= mid rejected;
    // t=0.0 preserved by snap_segment_edges (not treated as falsy).
    let non_leading: Vec<_> = (0..30)
        .map(|i| gp(i as f64, i >= EDGE_PROBE_LIMIT, Some(2.0), Some(100.0)))
        .collect();
    assert_eq!(snap_end(&non_leading, 0.0, 100.0, SNAP_FLICKER_TOL), None);

    let mut zero_end = vec![gp(0.0, true, Some(2.0), Some(100.0))];
    for t in 1..=12 {
        zero_end.push(gp(t as f64, false, Some(2.0), Some(100.0)));
    }
    zero_end.push(gp(18.0, false, Some(0.5), Some(5.0)));
    zero_end.push(gp(25.0, true, Some(2.0), Some(100.0)));
    let (ne, ns) = snap_segment_edges(10.0, 20.0, &zero_end, BLACKOUT_B_MAX, None);
    assert_eq!((ne, ns), (0.0, 18.0));

    // snap_start: Priority 3 rejects trailing run when candidate <= mid or tail distance >= EDGE_PROBE_LIMIT.
    let p3_mid_reject: Vec<_> = (100..120)
        .map(|t| gp(t as f64, t >= 110, Some(2.0), Some(100.0)))
        .collect();
    assert_eq!(
        snap_start(&p3_mid_reject, 100.0, 120.0, None, BLACKOUT_B_MAX, FROZEN_MAX, SNAP_FLICKER_TOL),
        None
    );

    // snap_start Priority 2 skipped when ext_hi is None; picks first run in `(hi, ext_hi]` when Some.
    let p2_only = vec![
        gp(100.0, false, Some(2.0), Some(100.0)),
        gp(181.0, false, Some(0.5), Some(5.0)),
        gp(185.0, false, Some(2.0), Some(100.0)),
        gp(190.0, false, Some(0.5), Some(5.0)),
    ];
    assert_eq!(
        snap_start(&p2_only, 100.0, 180.0, None, BLACKOUT_B_MAX, FROZEN_MAX, SNAP_FLICKER_TOL),
        None
    );
    assert_eq!(
        snap_start(&p2_only, 100.0, 180.0, Some(200.0), BLACKOUT_B_MAX, FROZEN_MAX, SNAP_FLICKER_TOL),
        Some(181.0)
    );
}

#[test]
fn adjudicate_gap_frozen_boundary_exact_rate_and_peek_frozen_override() {
    // Frozen run of length 9 does NOT trigger boundary; length 10 DOES.
    let frozen9: Vec<_> = (0..20)
        .map(|t| gp(t as f64, true, Some(if (5..14).contains(&t) { 0.99 } else { 1.0 }), Some(100.0)))
        .collect();
    assert_eq!(
        adjudicate_gap(&frozen9, MERGE_RATE, FROZEN_MAX, FROZEN_RUN_MIN_PROBES, BLACKOUT_B_MAX),
        GapDecision::Merge
    );
    let frozen10: Vec<_> = (0..20)
        .map(|t| gp(t as f64, true, Some(if (5..15).contains(&t) { 0.99 } else { 1.0 }), Some(100.0)))
        .collect();
    assert_eq!(
        adjudicate_gap(&frozen10, MERGE_RATE, FROZEN_MAX, FROZEN_RUN_MIN_PROBES, BLACKOUT_B_MAX),
        GapDecision::Boundary
    );

    // Exact merge_rate: 3/20 == 0.15 -> Merge; 2/20 == 0.10 -> Boundary.
    let rate_exact: Vec<_> = (0..20)
        .map(|t| gp(t as f64, t < 3, Some(2.0), Some(100.0)))
        .collect();
    assert_eq!(
        adjudicate_gap(&rate_exact, MERGE_RATE, FROZEN_MAX, FROZEN_RUN_MIN_PROBES, BLACKOUT_B_MAX),
        GapDecision::Merge
    );
    let rate_below: Vec<_> = (0..20)
        .map(|t| gp(t as f64, t < 2, Some(2.0), Some(100.0)))
        .collect();
    assert_eq!(
        adjudicate_gap(&rate_below, MERGE_RATE, FROZEN_MAX, FROZEN_RUN_MIN_PROBES, BLACKOUT_B_MAX),
        GapDecision::Boundary
    );

    // UNKNOWN splitting two 1-probe blackouts keeps each separate from merging into a 2-probe run.
    let split_by_unknown = vec![
        gp(0.0, false, Some(2.0), Some(5.0)),
        gp(1.0, false, None, None),
        gp(2.0, false, Some(2.0), Some(5.0)),
    ];
    assert!(!has_peek_boundary_blackout(&split_by_unknown, BLACKOUT_B_MAX, FROZEN_MAX));

    // Frozen_max forwarded to has_peek_boundary_blackout changes flicker evidence gating.
    let peek_custom_frozen = vec![
        gp(0.0, true, Some(2.0), Some(100.0)),
        gp(1.0, false, Some(0.5), Some(5.0)),
        gp(2.0, false, Some(0.5), Some(5.0)),
        gp(3.0, true, Some(2.0), Some(100.0)),
    ];
    assert!(!has_peek_boundary_blackout(&peek_custom_frozen, BLACKOUT_B_MAX, 1.0));
    assert!(has_peek_boundary_blackout(&peek_custom_frozen, BLACKOUT_B_MAX, 5.0));

    // Empty tolerant_runs.
    assert!(tolerant_runs(&[false, false, false], SNAP_FLICKER_TOL).is_empty());
    assert_eq!(BOUNDARY_BLACKOUT_MIN_PROBES, 1);
}

#[test]
fn vtuber_mutation_hardening_boundaries() {
    // band_frame_stats: short f2 returns (0.0, 0.0) (kills `<` -> `>` on f2.len()).
    let anchor = ScorebarLocalization {
        x_left: 2,
        x_right: 5,
        y_top: 10,
        y_bottom: 12,
        confidence: 0.9,
    };
    let f1 = vec![100u8; 30 * 10 * 3];
    assert_eq!(band_frame_stats(&f1, &[0u8; 3], 30, 10, &anchor), (0.0, 0.0));

    // segment_timeline: positive-t short run (100..120, dur=20 < 50; 120+100=220 >= 50) dropped.
    let short_pos = vec![
        TimelineProbe { t: 100.0, present: true, band_mad: Some(2.0) },
        TimelineProbe { t: 110.0, present: true, band_mad: Some(2.0) },
        TimelineProbe { t: 120.0, present: true, band_mad: Some(2.0) },
    ];
    assert!(segment_timeline(&short_pos, 50.0, 1.5, 3, 2).is_empty());

    // snap_end: candidate == mid rejected (`<` vs `<=`); candidate == rescue_threshold NOT rescued;
    // rescue candidate with run_end_t == mid rejected (`<` vs `<=`).
    let cand_eq_mid: Vec<_> = (100..160)
        .map(|t| gp(t as f64, t <= 130, Some(2.0), Some(100.0)))
        .collect();
    assert_eq!(snap_end(&cand_eq_mid, 100.0, 160.0, SNAP_FLICKER_TOL), None);

    // lo=200, hi=260 -> mid=230, rescue_threshold=140. Leading ends at 140 (== rescue_threshold):
    // must NOT jump to follow-up run 185..187.
    let at_rescue_thr: Vec<_> = (130..260)
        .map(|t| {
            gp(
                t as f64,
                (130..=140).contains(&t) || (185..=187).contains(&t),
                Some(2.0),
                Some(100.0),
            )
        })
        .collect();
    assert_eq!(
        snap_end(&at_rescue_thr, 200.0, 260.0, SNAP_FLICKER_TOL),
        Some(140.0)
    );

    // Rescue follow-up ending exactly at mid=230 is rejected -> stays at leading 120.0.
    let rescue_eq_mid: Vec<_> = (110..260)
        .map(|t| {
            gp(
                t as f64,
                (110..=120).contains(&t) || (228..=230).contains(&t),
                Some(2.0),
                Some(100.0),
            )
        })
        .collect();
    assert_eq!(
        snap_end(&rescue_eq_mid, 200.0, 260.0, SNAP_FLICKER_TOL),
        Some(120.0)
    );

    // snap_start: P1 excludes t_end == lo (`lo < t_end`); P2 excludes t_end > ext_hi (`&&` vs `||`);
    // P3 excludes trailing run with distance == EDGE_PROBE_LIMIT.
    let at_lo = vec![
        gp(100.0, false, Some(0.5), Some(5.0)), // t_end == lo (100.0) -> excluded from P1
        gp(150.0, false, Some(2.0), Some(100.0)),
        gp(220.0, false, Some(0.5), Some(5.0)), // > ext_hi (200.0) -> excluded from P2
    ];
    assert_eq!(
        snap_start(&at_lo, 100.0, 180.0, Some(200.0), BLACKOUT_B_MAX, FROZEN_MAX, SNAP_FLICKER_TOL),
        None
    );

    // P3 tail distance == EDGE_PROBE_LIMIT (15) -> rejected; distance == 14 -> accepted.
    let p3_exact_limit: Vec<_> = (100..150)
        .map(|t| gp(t as f64, (130..=134).contains(&t), Some(2.0), Some(100.0)))
        .collect();
    // last index = 49, re = 34 -> 49 - 34 = 15 == EDGE_PROBE_LIMIT -> None
    assert_eq!(
        snap_start(&p3_exact_limit, 100.0, 150.0, None, BLACKOUT_B_MAX, FROZEN_MAX, SNAP_FLICKER_TOL),
        None
    );

    // adjudicate_gap: half-UNKNOWN probe (band_b Some, band_mad None) excluded from `valid`.
    let half_unknown = vec![
        gp(0.0, true, None, Some(100.0)),
        gp(1.0, true, None, Some(100.0)),
    ];
    assert_eq!(
        adjudicate_gap(&half_unknown, MERGE_RATE, FROZEN_MAX, FROZEN_RUN_MIN_PROBES, BLACKOUT_B_MAX),
        GapDecision::Boundary
    );
}

proptest! {
    #[test]
    fn prop_tolerant_runs_endpoints_are_always_true(
        flags in prop::collection::vec(any::<bool>(), 0..64),
        tol in 0usize..8,
    ) {
        let runs = tolerant_runs(&flags, tol);
        for w in runs.windows(2) {
            prop_assert!(w[0].1 < w[1].0);
            prop_assert!(w[1].0 - w[0].1 - 1 > tol);
        }
        for (s, e) in runs {
            prop_assert!(s <= e);
            prop_assert!(flags[s]);
            prop_assert!(flags[e]);
        }
    }

    #[test]
    fn prop_snap_segment_edges_never_crosses(
        prev_end in 50.0f64..200.0,
        gap in 10.0f64..150.0,
        bits in prop::collection::vec((any::<bool>(), 0u8..120), 1..40),
    ) {
        let next_start = prev_end + gap;
        let probes: Vec<GapProbe> = bits
            .iter()
            .enumerate()
            .map(|(i, &(present, b))| GapProbe {
                t: prev_end - 5.0 + i as f64 * (gap / bits.len() as f64),
                present,
                band_mad: Some(3.0),
                band_b: Some(b as f64),
            })
            .collect();
        let (ne, ns) = snap_segment_edges(prev_end, next_start, &probes, BLACKOUT_B_MAX, Some(next_start + 15.0));
        prop_assert!(ne < ns);
    }
}
