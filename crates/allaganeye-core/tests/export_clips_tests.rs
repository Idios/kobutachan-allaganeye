//! Unit, invariant grid, and property tests for `export::clips`
//! (port of `tests/test_clips.py` clip-planning suite).

use allaganeye_core::error::ErrorKind;
use allaganeye_core::export::clips::{
    clip_type_label, filter_clips, plan_clips, plan_highlight_clips, split_overlaps, ClipUnit,
    HighlightRef, DEFAULT_GAP_SECONDS, DEFAULT_POST_SECONDS, DEFAULT_PRE_SECONDS,
};
use proptest::prelude::*;
use serde_json::{json, Value};

fn default_matches() -> Vec<Value> {
    vec![
        json!({"index": 1, "start_time": 100.0, "end_time": 400.0}),
        json!({"index": 2, "start_time": 500.0, "end_time": 800.0}),
    ]
}

fn ev(ts: f64) -> Value {
    json!({
        "signal_id": "ko_indicator",
        "timestamp": ts,
        "end": ts + 1.5,
        "score": 0.9,
        "match_index": 1,
    })
}

fn ev_full(ts: f64, end: f64, sig: &str, mi: Option<i64>) -> Value {
    json!({
        "signal_id": sig,
        "timestamp": ts,
        "end": end,
        "match_index": mi,
    })
}

fn ev_manual(ts: f64, end: f64, cs: f64, ce: f64) -> Value {
    json!({
        "signal_id": "ko_indicator",
        "timestamp": ts,
        "end": end,
        "match_index": 1,
        "clip_start": cs,
        "clip_end": ce,
    })
}

fn hl(positions: &[usize], score: f64) -> HighlightRef {
    HighlightRef {
        event_positions: positions.to_vec(),
        score,
    }
}

fn merged_union_cents(intervals: &[(f64, f64)]) -> Vec<(i64, i64)> {
    let mut cents: Vec<(i64, i64)> = intervals
        .iter()
        .map(|&(a, b)| ((a * 100.0).round_ties_even() as i64, (b * 100.0).round_ties_even() as i64))
        .collect();
    cents.sort_unstable();
    let mut merged: Vec<(i64, i64)> = Vec::new();
    for (a, b) in cents {
        if let Some(last) = merged.last_mut() {
            if a <= last.1 {
                last.1 = last.1.max(b);
                continue;
            }
        }
        merged.push((a, b));
    }
    merged
}

fn total_overlap(intervals: &[(f64, f64)]) -> f64 {
    let mut total = 0.0;
    for i in 0..intervals.len() {
        for j in (i + 1)..intervals.len() {
            let ov = intervals[i].1.min(intervals[j].1) - intervals[i].0.max(intervals[j].0);
            if ov > 0.0 {
                total += ov;
            }
        }
    }
    total
}

#[test]
fn defaults_and_basic_bundling_clamping_filtering() {
    assert_eq!((DEFAULT_PRE_SECONDS, DEFAULT_POST_SECONDS, DEFAULT_GAP_SECONDS), (10.0, 10.0, 0.0));
    let matches = default_matches();

    // Single event
    let p1 = plan_clips(&[ev(200.0)], &matches, 10.0, 10.0, 0.0);
    assert_eq!(p1.clips.len(), 1);
    assert_eq!((p1.clips[0].start, p1.clips[0].end, p1.clips[0].index), (190.0, 211.5, 1));
    assert!((p1.clips[0].duration() - 21.5).abs() < 1e-9);
    assert_eq!(p1.clips[0].type_label(), "ko");

    // Margin overlap merges even with small gap (200.5 -> 218.0 <= max(5, 20) = 20)
    let p_m = plan_clips(&[ev_full(200.0, 200.5, "ko_indicator", Some(1)), ev(218.0)], &matches, 10.0, 10.0, 5.0);
    assert_eq!(p_m.clips.len(), 1);
    assert_eq!(p_m.merged_events, 1);

    // Inclusive gap boundary (205.5 - 200.5 == 5.0 with pre=post=0)
    let p_inc = plan_clips(&[ev_full(200.0, 200.5, "ko_indicator", Some(1)), ev(205.5)], &matches, 0.0, 0.0, 5.0);
    assert_eq!(p_inc.clips.len(), 1);

    // Separate outside margin, configurable gap, chained events, different matches never merge
    let p_sep = plan_clips(&[ev_full(200.0, 200.5, "ko_indicator", Some(1)), ev(230.0)], &matches, 10.0, 10.0, 5.0);
    assert_eq!(p_sep.clips.len(), 2);
    assert!(p_sep.clips[0].end < p_sep.clips[1].start);
    assert_eq!(plan_clips(&[ev_full(200.0, 200.5, "ko_indicator", Some(1)), ev(230.0)], &matches, 10.0, 10.0, 40.0).clips.len(), 1);
    assert_eq!(plan_clips(&[ev(399.0), ev_full(500.5, 502.0, "ko_indicator", Some(2))], &matches, 10.0, 10.0, 600.0).clips.len(), 2);

    // Clamp to match and >= 0 even if match start < 0
    let p_neg = plan_clips(&[ev(0.5)], &[json!({"index": 1, "start_time": -30.0, "end_time": 100.0})], 10.0, 10.0, 0.0);
    assert_eq!(p_neg.clips[0].start, 0.0);

    // Malformed / outside / integral float match_index
    let malformed = vec![
        Value::Null,
        json!("junk"),
        json!({"signal_id": "ko_indicator", "timestamp": "x", "end": 1.0, "match_index": 1}),
        json!({"signal_id": "", "timestamp": 1.0, "end": 2.0, "match_index": 1}),
        json!({"signal_id": "ko_indicator", "timestamp": 200.0, "end": 201.5, "match_index": 1.0}),
        json!({"signal_id": "ko_indicator", "timestamp": 250.0, "match_index": 1}), // missing end -> uses timestamp
    ];
    let p_bad = plan_clips(&malformed, &[Value::Null, json!({"index": 1.0, "start_time": 100.0, "end_time": 400.0})], 10.0, 10.0, 0.0);
    assert_eq!(p_bad.outside_events, 4);
    assert_eq!(p_bad.clips.len(), 2);
    assert_eq!(p_bad.clips[0].event_indexes, vec![5]);
    assert_eq!(p_bad.clips[1].event_indexes, vec![6]);

    // Filter clips preserves original clip.index and recalculates merged_events
    let many = vec![ev(200.0), ev(203.0), ev(206.0), ev_full(700.0, 701.5, "ko_indicator", Some(2)), ev_full(703.0, 704.5, "ko_indicator", Some(2)), ev_full(50.0, 51.0, "ko_indicator", None)];
    let p_all = plan_clips(&many, &matches, 10.0, 10.0, 0.0);
    assert_eq!(p_all.merged_events, 3);
    assert_eq!(p_all.outside_events, 1);
    assert_eq!(filter_clips(&p_all, &[]).clips.len(), 2);
    let f2 = filter_clips(&p_all, &[4]);
    assert_eq!(f2.clips.len(), 1);
    assert_eq!(f2.clips[0].index, 2);
    assert_eq!(f2.merged_events, 1);
    assert_eq!(f2.outside_events, 1);
    assert!(filter_clips(&p_all, &[99]).clips.is_empty());

    // Explicit manual window: overrides pre/post, never merges with neighbours, invalid/out-of-match falls back
    let p_exp = plan_clips(&[ev_manual(200.0, 201.5, 190.0, 210.0), ev_full(201.0, 202.5, "assist_indicator", Some(1))], &matches, 10.0, 10.0, 0.0);
    assert_eq!(p_exp.clips.len(), 2);
    assert_eq!(p_exp.merged_events, 0);
    let p_inv_exp = plan_clips(&[ev_manual(200.0, 201.5, 210.0, 200.0), ev_manual(260.0, 261.5, 800.0, 900.0)], &matches, 10.0, 10.0, 0.0);
    assert_eq!((p_inv_exp.clips[0].start, p_inv_exp.clips[0].end), (190.0, 211.5));
    assert_eq!((p_inv_exp.clips[1].start, p_inv_exp.clips[1].end), (250.0, 271.5));
}

#[test]
fn highlight_plan_edge_cases_nested_manual_zero_width_and_top() {
    let matches = default_matches();
    let m0 = vec![json!({"index": 1, "start_time": 0.0, "end_time": 600.0})];

    // top=0 rejected with exit 5
    assert_eq!(
        plan_highlight_clips(&[], &matches, None, 10.0, 10.0, Some(0))
            .unwrap_err()
            .exit_code(),
        ErrorKind::ConfigValidation.exit_code()
    );

    // Midpoint split (190..211.5 & 205..226.5 -> 208.25) and top=1 pre-selection (N4)
    let e_ov = vec![ev(200.0), ev(215.0)];
    let h_ov = vec![hl(&[1], 0.9), hl(&[2], 0.5)];
    let p_ov = plan_highlight_clips(&e_ov, &matches, Some(&h_ov), 10.0, 10.0, None).unwrap();
    assert_eq!(
        p_ov.clips.iter().map(|c| (c.start, c.end)).collect::<Vec<_>>(),
        vec![(190.0, 208.25), (208.25, 226.5)]
    );
    let p_top1 = plan_highlight_clips(&e_ov, &matches, Some(&h_ov), 10.0, 10.0, Some(1)).unwrap();
    assert_eq!(
        p_top1.clips.iter().map(|c| (c.start, c.end)).collect::<Vec<_>>(),
        vec![(190.0, 211.5)]
    );

    // Nested manual ranges kept unsplit without losing video (N1)
    let nested = vec![
        ev_manual(200.0, 201.5, 120.0, 300.0),
        ev_manual(210.0, 211.5, 130.0, 280.0),
        ev_manual(220.0, 221.5, 131.0, 230.0),
    ];
    let p_nest = plan_highlight_clips(&nested, &matches, Some(&[hl(&[1], 0.9), hl(&[2], 0.8), hl(&[3], 0.7)]), 10.0, 10.0, None).unwrap();
    assert_eq!(
        p_nest.clips.iter().map(|c| (c.start, c.end)).collect::<Vec<_>>(),
        vec![(120.0, 300.0), (130.0, 280.0), (131.0, 230.0)]
    );

    // Zero-width same-time events are NOT split (ADV-04)
    let zw = vec![ev_full(100.0, 100.0, "ko_indicator", Some(1)), ev_full(100.0, 100.0, "ko_indicator", Some(1))];
    let p_zw = plan_highlight_clips(&zw, &m0, Some(&[hl(&[1], 0.9), hl(&[2], 0.5)]), 10.0, 10.0, None).unwrap();
    assert_eq!(
        p_zw.clips.iter().map(|c| (c.start, c.end)).collect::<Vec<_>>(),
        vec![(90.0, 110.0), (90.0, 110.0)]
    );

    // Zero-width events 0.02s apart split cleanly at 100.01
    let zw2 = vec![ev_full(100.0, 100.0, "ko_indicator", Some(1)), ev_full(100.02, 100.02, "ko_indicator", Some(1))];
    let p_zw2 = plan_highlight_clips(&zw2, &matches, None, 0.03, 0.01, None).unwrap();
    assert_eq!(
        p_zw2.clips.iter().map(|c| (c.start, c.end)).collect::<Vec<_>>(),
        vec![(100.0, 100.01), (100.01, 100.03)]
    );

    // Contained short manual range bridged cleanly (clip-plan7-01)
    let bridged = vec![
        ev_full(79.2, 86.5, "ko_indicator", Some(1)),
        ev_manual(108.1, 109.6, 108.1, 109.6),
        ev_full(118.6, 120.0, "ko_indicator", Some(1)),
    ];
    let p_br = plan_highlight_clips(&bridged, &m0, Some(&[hl(&[1], 0.4), hl(&[2], 0.3), hl(&[3], 0.25)]), 0.0, 45.0, None).unwrap();
    assert_eq!(
        p_br.clips.iter().map(|c| (c.start, c.end)).collect::<Vec<_>>(),
        vec![(79.2, 118.6), (108.1, 109.6), (118.6, 165.0)]
    );

    // Manual envelope excluded_events & merged_events exclusion (N5) + shared highlight dedup (N21) + cross-match split
    let excl = vec![ev_manual(195.0, 196.0, 190.0, 200.0), ev(206.4)];
    let p_excl = plan_highlight_clips(&excl, &matches, Some(&[hl(&[1, 2], 0.9), hl(&[1], 0.1)]), 10.0, 10.0, None).unwrap();
    assert_eq!(p_excl.clips.len(), 1);
    assert_eq!(p_excl.clips[0].excluded_events, vec![(2, 206.4)]);
    assert_eq!(p_excl.merged_events, 0);

    let xmatch = vec![ev(200.0), ev_full(600.0, 601.5, "ko_indicator", Some(2))];
    let p_xm = plan_highlight_clips(&xmatch, &matches, Some(&[hl(&[1, 2], 0.9)]), 10.0, 10.0, None).unwrap();
    assert_eq!(p_xm.clips.len(), 2);
    assert_eq!(p_xm.clips[0].match_index, 1);
    assert_eq!(p_xm.clips[1].match_index, 2);
}

#[test]
fn clips_mutation_hardening_boundaries() {
    let matches = default_matches();

    // 1. Zero-width match span (start_time == end_time) must be rejected
    let zero_match = vec![json!({"index": 1, "start_time": 200.0, "end_time": 200.0})];
    let p_zm = plan_clips(&[ev(200.0)], &zero_match, 10.0, 10.0, 0.0);
    assert!(p_zm.clips.is_empty());
    assert_eq!(p_zm.outside_events, 1);

    // 1b. Float 2^63 (i64::MAX as f64) must NOT saturate to i64::MAX in parse_match_index
    let overflow_match = vec![json!({"index": 9_223_372_036_854_775_808.0_f64, "start_time": 100.0, "end_time": 300.0})];
    let overflow_ev = json!({"timestamp": 200.0, "end": 201.5, "signal_id": "ko_indicator", "match_index": 9_223_372_036_854_775_808.0_f64});
    let p_ov = plan_clips(&[overflow_ev], &overflow_match, 10.0, 10.0, 0.0);
    assert!(p_ov.clips.is_empty());
    assert_eq!(p_ov.outside_events, 1);

    // 2. Equal manual range (clip_start == clip_end) falls back to automatic pre/post
    let p_eq = plan_clips(&[ev_manual(200.0, 201.5, 200.0, 200.0)], &matches, 10.0, 10.0, 0.0);
    assert_eq!((p_eq.clips[0].start, p_eq.clips[0].end), (190.0, 211.5));

    // 3. Single-event highlight with manual window excluding its own event timestamp
    //    must run through highlight path (setting excluded_events & empty signal_ids)
    let p_self_excl = plan_highlight_clips(
        &[ev_manual(205.0, 206.5, 190.0, 200.0)],
        &matches,
        Some(&[hl(&[1], 0.8)]),
        10.0,
        10.0,
        None,
    )
    .unwrap();
    assert_eq!(p_self_excl.clips.len(), 1);
    assert_eq!(p_self_excl.clips[0].excluded_events, vec![(1, 205.0)]);
    assert!(p_self_excl.clips[0].signal_ids.is_empty());

    // 4. Shared event position across two highlights keeps MAX score regardless of order
    let two_evs = vec![ev(200.0), ev(300.0)];
    let asc = plan_highlight_clips(
        &two_evs,
        &matches,
        Some(&[hl(&[1], 0.2), hl(&[2], 0.5), hl(&[1], 0.9)]),
        10.0,
        10.0,
        Some(1),
    )
    .unwrap();
    assert_eq!(asc.clips[0].event_indexes, vec![1]);

    let desc = plan_highlight_clips(
        &two_evs,
        &matches,
        Some(&[hl(&[1], 0.9), hl(&[2], 0.5), hl(&[1], 0.2)]),
        10.0,
        10.0,
        Some(1),
    )
    .unwrap();
    assert_eq!(desc.clips[0].event_indexes, vec![1]);

    // 5. Contained unit boundaries: same-start shorter inner, same-end later inner,
    //    and non-contained overlapping clip bridging across contained inner clips
    let m0 = vec![json!({"index": 1, "start_time": 0.0, "end_time": 600.0})];
    let complex_evs = vec![
        ev_full(50.0, 52.0, "ko_indicator", Some(1)),             // auto: [50, 97]
        ev_manual(60.0, 61.0, 50.0, 65.0),                        // same start (50), shorter end (65) -> contained
        ev_manual(85.0, 86.0, 80.0, 97.0),                        // later start (80), same end (97) -> contained
        ev_full(90.0, 92.0, "ko_indicator", Some(1)),             // auto: [90, 137] -> overlaps clip 1 across contained 2 & 3
    ];
    let p_cx = plan_highlight_clips(
        &complex_evs,
        &m0,
        Some(&[hl(&[1], 0.9), hl(&[2], 0.8), hl(&[3], 0.7), hl(&[4], 0.6)]),
        0.0,
        45.0,
        None,
    )
    .unwrap();
    // Clip 1 and Clip 4 must be split cleanly at 90.0 (preserving cores [50,52] and [90,92])
    let c1 = p_cx.clips.iter().find(|c| c.event_indexes == vec![1]).unwrap();
    let c4 = p_cx.clips.iter().find(|c| c.event_indexes == vec![4]).unwrap();
    assert!(c1.end <= c4.start, "c1={c1:?} c4={c4:?}");
}

#[test]
fn x1_grid_no_overlaps_and_union_core_invariants() {
    let m0 = vec![json!({"index": 1, "start_time": 0.0, "end_time": 600.0})];
    let timestamps = [120.0, 124.0, 135.0, 148.0, 155.0, 220.0, 260.0];
    let events: Vec<Value> = timestamps.iter().map(|&t| ev(t)).collect();
    for pre in [0.0, 5.0, 10.0, 20.0, 30.0, 60.0] {
        for post in [0.0, 5.0, 10.0, 20.0, 30.0, 60.0] {
            let plan = plan_highlight_clips(&events, &m0, None, pre, post, None).unwrap();
            let intervals: Vec<(f64, f64)> = plan.clips.iter().map(|c| (c.start, c.end)).collect();
            assert_eq!(total_overlap(&intervals), 0.0, "pre={pre} post={post}");
            let expected: Vec<(f64, f64)> = timestamps
                .iter()
                .map(|&ts| ((ts - pre).max(0.0), (ts + 1.5 + post).min(600.0)))
                .collect();
            assert_eq!(merged_union_cents(&intervals), merged_union_cents(&expected));
            for (i, &ts) in timestamps.iter().enumerate() {
                let owner = plan.clips.iter().find(|c| c.event_indexes.contains(&(i + 1))).unwrap();
                assert!(owner.start <= ts && ts + 1.5 <= owner.end);
            }
        }
    }
}

proptest! {
    #[test]
    fn clip_type_label_is_safe_and_bounded(raw in prop::collection::vec("[a-zA-Z0-9_!/: -]{0,20}", 0..5)) {
        let label = clip_type_label(&raw);
        prop_assert!(!label.is_empty());
        prop_assert!(label.chars().count() <= 32);
        prop_assert!(label.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'));
    }

    #[test]
    fn split_overlaps_always_preserves_union_positive_width_and_cores(
        specs in prop::collection::vec((0u32..18000u32, 100u32..5000u32, 0u32..100u32, 0u32..100u32), 2..7)
    ) {
        let units: Vec<ClipUnit> = specs
            .into_iter()
            .enumerate()
            .map(|(i, (s_c, len_c, f1, f2))| {
                let start = s_c as f64 / 100.0;
                let end = (s_c + len_c) as f64 / 100.0;
                let lo = f1.min(f2);
                let hi = f1.max(f2);
                let cs = ((s_c as f64 + len_c as f64 * lo as f64 / 100.0).round_ties_even()) / 100.0;
                let ce = ((s_c as f64 + len_c as f64 * hi as f64 / 100.0).round_ties_even()) / 100.0;
                ClipUnit {
                    match_index: 1,
                    start,
                    end,
                    signal_ids: vec!["ko_indicator".to_string()],
                    positions: vec![i + 1],
                    core_start: cs,
                    core_end: ce,
                    excluded_events: Vec::new(),
                }
            })
            .collect();
        let before_intervals: Vec<(f64, f64)> = units.iter().map(|u| (u.start, u.end)).collect();
        let before = merged_union_cents(&before_intervals);
        let out = split_overlaps(units.clone());
        prop_assert_eq!(out.len(), units.len());
        let after_intervals: Vec<(f64, f64)> = out.iter().map(|u| (u.start, u.end)).collect();
        prop_assert_eq!(merged_union_cents(&after_intervals), before);
        for u in &out {
            prop_assert!(u.end > u.start);
        }
        for orig in &units {
            let own = out
                .iter()
                .find(|u| u.positions == orig.positions)
                .expect("every input unit must remain in output");
            prop_assert!(
                own.start <= orig.core_start + 1e-9 && orig.core_end <= own.end + 1e-9,
                "own={own:?} orig={orig:?}"
            );
        }
    }
}

#[test]
fn split_overlaps_handles_1000_overlapping_unsplitable_clips_fast() {
    let units: Vec<ClipUnit> = (0..1000)
        .map(|i| {
            let start = i as f64;
            let end = start + 200.0;
            ClipUnit {
                match_index: 1,
                start,
                end,
                signal_ids: vec!["ko_indicator".to_string()],
                positions: vec![i + 1],
                core_start: start,
                core_end: end,
                excluded_events: Vec::new(),
            }
        })
        .collect();
    let before = merged_union_cents(
        &units
            .iter()
            .map(|u| (u.start, u.end))
            .collect::<Vec<_>>(),
    );
    let started = std::time::Instant::now();
    let out = split_overlaps(units);
    let elapsed = started.elapsed();
    assert_eq!(out.len(), 1000);
    assert_eq!(
        merged_union_cents(&out.iter().map(|u| (u.start, u.end)).collect::<Vec<_>>()),
        before
    );
    for u in &out {
        assert!(u.end > u.start);
    }
    assert!(
        elapsed < std::time::Duration::from_secs(2),
        "split_overlaps took too long for 1000 unsplitable overlapping clips: {elapsed:?}"
    );
}

#[test]
fn split_overlaps_exercises_rejected_union_and_matches_nested_cases() {
    let make_unit = |start: f64, end: f64, core_start: f64, core_end: f64, pos: usize| ClipUnit {
        match_index: 1,
        start,
        end,
        signal_ids: vec!["ko_indicator".to_string()],
        positions: vec![pos],
        core_start,
        core_end,
        excluded_events: Vec::new(),
    };
    // Unit 0 contains unit 1: overlap_boundary returns Some(_), but splitting drops [b.end, a.end]
    // so union_cents rejects the split and keeps total union intact.
    let nested = vec![
        make_unit(0.0, 100.0, 10.0, 20.0, 1),
        make_unit(30.0, 50.0, 40.0, 45.0, 2),
    ];
    let before = merged_union_cents(&nested.iter().map(|u| (u.start, u.end)).collect::<Vec<_>>());
    let out = split_overlaps(nested);
    assert_eq!(out.len(), 2);
    assert_eq!(
        merged_union_cents(&out.iter().map(|u| (u.start, u.end)).collect::<Vec<_>>()),
        before
    );
    assert_eq!((out[0].start, out[0].end), (0.0, 100.0));
    assert_eq!((out[1].start, out[1].end), (30.0, 50.0));

    // Nested + cascading overlap: outer unit 0 rejected against 1, while 0 vs 2 takes the fast path.
    let mixed = vec![
        make_unit(0.0, 100.0, 10.0, 20.0, 1),
        make_unit(30.0, 50.0, 40.0, 45.0, 2),
        make_unit(80.0, 140.0, 120.0, 130.0, 3),
    ];
    let before_mixed =
        merged_union_cents(&mixed.iter().map(|u| (u.start, u.end)).collect::<Vec<_>>());
    let out_mixed = split_overlaps(mixed);
    assert_eq!(
        merged_union_cents(
            &out_mixed
                .iter()
                .map(|u| (u.start, u.end))
                .collect::<Vec<_>>()
        ),
        before_mixed
    );
    assert!(out_mixed[0].end <= out_mixed[2].start + 1e-9);
}
