//! Unit and property tests for `highlights::{scoring, selection}`
//! (port of `tests/test_highlight_scoring.py` 31 + `tests/test_highlight_selection.py` 9 + `test_clips.py` rank integration).

use allaganeye_core::error::ErrorKind;
use allaganeye_core::export::clips::{plan_clips, plan_highlight_clips, Clip, ClipPlan};
use allaganeye_core::highlights::scoring::{
    group_streaks, rank_streaks, score_events, score_streak, scoring_events_from_metadata,
    to_highlights, Highlight, ScoringEvent, ScoringWeights, SignalKind, Streak, DEFAULT_WEIGHTS,
    DEFAULT_WINDOW_SECONDS,
};
use allaganeye_core::highlights::selection::{
    highlight_payloads, highlights_from_events, load_highlights, rank_clips, sanitize_highlights,
};
use proptest::prelude::*;
use serde_json::{json, Value};

fn ko(start: f64) -> ScoringEvent {
    ScoringEvent {
        kind: SignalKind::Ko,
        start,
        end: start + 1.5,
        position: None,
        signal_id: String::new(),
        match_index: None,
    }
}

fn assist(start: f64) -> ScoringEvent {
    ScoringEvent {
        kind: SignalKind::Assist,
        start,
        end: start + 1.5,
        position: None,
        signal_id: String::new(),
        match_index: None,
    }
}

#[test]
fn group_streaks_window_partitions_and_order_invariance() {
    assert!(group_streaks(&[], DEFAULT_WINDOW_SECONDS).unwrap().is_empty());

    // Chaining within window and splitting beyond window
    let chained = group_streaks(&[ko(9.0), assist(3.0), ko(6.0)], DEFAULT_WINDOW_SECONDS).unwrap();
    assert_eq!(chained.len(), 1);
    assert_eq!(chained[0].size(), 3);
    assert_eq!((chained[0].ko_count(), chained[0].assist_count()), (2, 1));
    assert_eq!(chained[0].events.iter().map(|e| e.start).collect::<Vec<_>>(), vec![3.0, 6.0, 9.0]);

    // Inclusive boundary == 10.0 vs > 10.0
    assert_eq!(group_streaks(&[ko(0.0), ko(10.0)], 10.0).unwrap().len(), 1);
    assert_eq!(group_streaks(&[ko(0.0), ko(10.5)], 10.0).unwrap().len(), 2);
    assert_eq!(group_streaks(&[ko(10.0), ko(16.0)], 5.0).unwrap().len(), 2);
    assert_eq!(group_streaks(&[ko(10.0), ko(16.0)], 6.0).unwrap().len(), 1);

    // Non-finite starts dropped; invalid windows rejected
    assert_eq!(group_streaks(&[ko(f64::NAN), ko(1.0)], 10.0).unwrap().len(), 1);
    for bad in [-1.0, f64::NAN, f64::INFINITY] {
        assert_eq!(
            group_streaks(&[ko(1.0)], bad).unwrap_err().exit_code(),
            ErrorKind::ConfigValidation.exit_code()
        );
    }

    // Span uses start times while end uses max end
    let mut e1 = ko(10.0);
    e1.end = 20.0;
    let mut e2 = assist(12.0);
    e2.end = 30.0;
    let st = &group_streaks(&[e1, e2], 10.0).unwrap()[0];
    assert_eq!(st.span_seconds(), 2.0);
    assert_eq!(st.end(), 30.0);

    // Different matches never group; None is its own partition; permutation-invariant
    let a = ScoringEvent { kind: SignalKind::Ko, start: 0.0, end: 1.0, position: Some(1), signal_id: "ko_indicator".into(), match_index: Some(1) };
    let b = ScoringEvent { kind: SignalKind::Ko, start: 0.0, end: 1.0, position: Some(2), signal_id: "ko_indicator".into(), match_index: Some(2) };
    let c = ScoringEvent { kind: SignalKind::Ko, start: 1.0, end: 2.0, position: Some(3), signal_id: "ko_indicator".into(), match_index: Some(1) };
    let base = group_streaks(&[a.clone(), b.clone(), c.clone()], 10.0).unwrap();
    for perm in [vec![b.clone(), a.clone(), c.clone()], vec![c.clone(), b.clone(), a.clone()], vec![c, a, b]] {
        assert_eq!(group_streaks(&perm, 10.0).unwrap(), base);
    }
    assert_eq!(base.len(), 2);
    assert_eq!(base[0].positions(), vec![1, 3]);
    assert_eq!(base[1].positions(), vec![2]);

    // None partition doesn't break match 1 chaining
    let none_part = group_streaks(
        &[
            ScoringEvent { kind: SignalKind::Ko, start: 10.0, end: 11.5, position: Some(1), signal_id: String::new(), match_index: Some(1) },
            ScoringEvent { kind: SignalKind::Ko, start: 11.0, end: 12.5, position: Some(2), signal_id: String::new(), match_index: None },
            ScoringEvent { kind: SignalKind::Ko, start: 12.0, end: 13.5, position: Some(3), signal_id: String::new(), match_index: Some(1) },
        ],
        10.0,
    )
    .unwrap();
    assert_eq!(
        none_part.iter().map(|s| (s.match_index(), s.size())).collect::<Vec<_>>(),
        vec![(Some(1), 2), (None, 1)]
    );
}

#[test]
fn score_streak_monotonicity_weights_and_validation() {
    const {
        assert!(DEFAULT_WINDOW_SECONDS == 10.0);
        assert!(DEFAULT_WEIGHTS.ko > DEFAULT_WEIGHTS.assist);
    }
    assert_eq!(ScoringWeights::default(), DEFAULT_WEIGHTS);
    assert_eq!(SignalKind::Ko.as_str(), "ko");
    assert_eq!(SignalKind::Assist.as_str(), "assist");

    // Empty streak rejected
    assert_eq!(
        score_streak(&Streak { events: vec![] }, 10.0, &DEFAULT_WEIGHTS)
            .unwrap_err()
            .exit_code(),
        ErrorKind::ConfigValidation.exit_code()
    );

    // KO outweighs assist; more events at equal density score higher; tighter scores higher
    let s_ko = score_streak(&group_streaks(&[ko(1.0)], 10.0).unwrap()[0], 10.0, &DEFAULT_WEIGHTS).unwrap();
    let s_as = score_streak(&group_streaks(&[assist(1.0)], 10.0).unwrap()[0], 10.0, &DEFAULT_WEIGHTS).unwrap();
    assert!(s_ko > s_as);

    let s1 = score_streak(&group_streaks(&[ko(1.0)], 10.0).unwrap()[0], 10.0, &DEFAULT_WEIGHTS).unwrap();
    let s2 = score_streak(&group_streaks(&[ko(1.0), ko(11.0)], 10.0).unwrap()[0], 10.0, &DEFAULT_WEIGHTS).unwrap();
    let s3 = score_streak(&group_streaks(&[ko(1.0), ko(11.0), ko(21.0)], 10.0).unwrap()[0], 10.0, &DEFAULT_WEIGHTS).unwrap();
    assert!(s1 < s2 && s2 < s3);

    let tight = score_streak(&group_streaks(&[ko(1.0), ko(1.5)], 10.0).unwrap()[0], 10.0, &DEFAULT_WEIGHTS).unwrap();
    let loose = score_streak(&group_streaks(&[ko(1.0), ko(5.0)], 10.0).unwrap()[0], 10.0, &DEFAULT_WEIGHTS).unwrap();
    assert!(tight > loose);

    // Assist weight applied; window changes density term
    let as_streak = &group_streaks(&[assist(1.0)], 10.0).unwrap()[0];
    let w_low = ScoringWeights::new(1.0, 0.1, 1.5, 0.25, 0.7).unwrap();
    let w_hi = ScoringWeights::new(1.0, 0.9, 1.5, 0.25, 0.7).unwrap();
    assert!(score_streak(as_streak, 10.0, &w_low).unwrap() < score_streak(as_streak, 10.0, &w_hi).unwrap());
    let ko_st = &group_streaks(&[ko(1.0)], 10.0).unwrap()[0];
    assert!(score_streak(ko_st, 5.0, &DEFAULT_WEIGHTS).unwrap() < score_streak(ko_st, 1.0, &DEFAULT_WEIGHTS).unwrap());

    // Zero weights yield length_term = 0.0 without NaN
    let w_zero = ScoringWeights::new(0.0, 0.0, 1.5, 0.25, 0.7).unwrap();
    let z_score = score_streak(ko_st, 10.0, &w_zero).unwrap();
    assert!((0.0..=1.0).contains(&z_score));

    // Invalid weights rejected
    assert!(ScoringWeights::new(-1.0, 0.35, 1.5, 0.25, 0.7).is_err());
    assert!(ScoringWeights::new(1.0, -0.1, 1.5, 0.25, 0.7).is_err());
    assert!(ScoringWeights::new(1.0, 0.35, 0.0, 0.25, 0.7).is_err());
    assert!(ScoringWeights::new(1.0, 0.35, 1.5, 0.0, 0.7).is_err());
    assert!(ScoringWeights::new(1.0, 0.35, 1.5, 0.25, 1.5).is_err());
    assert!(ScoringWeights::new(f64::NAN, 0.35, 1.5, 0.25, 0.7).is_err());

    // score_events keeps occurrence order; rank_streaks sorts score desc then time asc
    let scored = score_events(&[ko(40.0), assist(10.0), ko(25.0)], 10.0, &DEFAULT_WEIGHTS).unwrap();
    assert_eq!(scored.iter().map(|s| s.streak.start()).collect::<Vec<_>>(), vec![10.0, 25.0, 40.0]);
    let ranked = rank_streaks(&score_events(&[assist(10.0), ko(30.0), ko(30.5)], 10.0, &DEFAULT_WEIGHTS).unwrap());
    assert_eq!(ranked[0].streak.start(), 30.0);
    assert_eq!(ranked.last().unwrap().streak.start(), 10.0);
}

#[test]
fn metadata_conversion_sanitization_load_and_rank_clips() {
    let raw = vec![
        Value::Null,
        json!("bogus"),
        json!({"signal_id": "future", "timestamp": 1.0, "end": 2.0, "match_index": 1}),
        json!({"signal_id": "ko_indicator", "timestamp": "x", "end": 1.0}),
        json!({"signal_id": "ko_indicator", "timestamp": 200.0, "end": 201.5, "match_index": 1.0}),
        json!({"signal_id": "ko_indicator", "timestamp": 700.0, "end": 701.5, "match_index": 2}),
        json!({"signal_id": "ko_indicator", "timestamp": 703.0, "end": 704.5, "match_index": 2}),
    ];
    let converted = scoring_events_from_metadata(&raw);
    assert_eq!(converted.len(), 3);
    assert_eq!(converted[0].position, Some(5));
    assert_eq!(converted[0].match_index, Some(1));

    let hls = highlights_from_events(&raw, DEFAULT_WINDOW_SECONDS).unwrap();
    assert_eq!(hls.len(), 2);
    assert_eq!(hls[0].event_positions, vec![6, 7]);
    assert_eq!(hls[1].event_positions, vec![5]);
    assert_eq!(highlight_payloads(&raw, DEFAULT_WINDOW_SECONDS).unwrap()[0]["index"], 1);

    // load_highlights absent / non-array / all-invalid -> None
    assert!(load_highlights(&json!({}), None).is_none());
    assert!(load_highlights(&json!({"highlights": "bad"}), None).is_none());
    assert!(load_highlights(&json!({"highlights": [{"index": 0}]}), None).is_none());
    assert!(sanitize_highlights(&json!("not-list"), None).is_empty());

    let loaded = load_highlights(
        &json!({
            "highlights": [{
                "index": 1,
                "match_index": 2,
                "start": 700,
                "end": 704.5,
                "score": 0.6,
                "event_positions": [6, 7],
                "signal_ids": ["ko_indicator"],
            }]
        }),
        Some(&raw),
    )
    .unwrap();
    assert_eq!(loaded[0].event_positions, vec![6, 7]);

    // rank_clips: orders, renumbers, respects top, rejects top=0, excludes excluded_events from merged_events
    let plan = ClipPlan {
        clips: vec![
            Clip {
                index: 1,
                match_index: 1,
                start: 190.0,
                end: 214.5,
                signal_ids: vec!["ko_indicator".into()],
                event_indexes: vec![1],
                score: None,
                rank: None,
                excluded_events: vec![],
            },
            Clip {
                index: 2,
                match_index: 2,
                start: 690.0,
                end: 711.5,
                signal_ids: vec!["ko_indicator".into()],
                event_indexes: vec![2, 3],
                score: None,
                rank: None,
                excluded_events: vec![(3, 703.0)],
            },
        ],
        outside_events: 1,
        merged_events: 2,
    };
    let hl_list = vec![
        Highlight { index: 1, match_index: Some(2), start: 700.0, end: 704.5, score: 0.9, event_positions: vec![2, 3], signal_ids: vec!["ko_indicator".into()] },
        Highlight { index: 2, match_index: Some(1), start: 200.0, end: 201.5, score: 0.3, event_positions: vec![1], signal_ids: vec!["ko_indicator".into()] },
        // Lower score on pos 2 must not overwrite 0.9
        Highlight { index: 3, match_index: Some(2), start: 700.0, end: 701.5, score: 0.1, event_positions: vec![2], signal_ids: vec!["ko_indicator".into()] },
    ];
    let ranked = rank_clips(&plan, &hl_list, None).unwrap();
    assert_eq!(ranked.clips[0].index, 1);
    assert_eq!(ranked.clips[0].rank, Some(1));
    assert_eq!(ranked.clips[0].score, Some(0.9));
    assert_eq!(ranked.clips[0].start, 690.0);
    assert_eq!(ranked.merged_events, 0); // event 3 is excluded
    assert_eq!(ranked.outside_events, 1);

    let top1 = rank_clips(&plan, &hl_list, Some(1)).unwrap();
    assert_eq!(top1.clips.len(), 1);
    assert_eq!(top1.clips[0].start, 690.0);

    // Without highlights -> chronological with score 0.0
    let chrono = rank_clips(&plan, &[], None).unwrap();
    assert_eq!(chrono.clips[0].start, 190.0);
    assert_eq!(chrono.clips[0].score, Some(0.0));

    // top=0 rejected
    assert_eq!(
        rank_clips(&plan, &[], Some(0)).unwrap_err().exit_code(),
        ErrorKind::ConfigValidation.exit_code()
    );

    // Integration: plan_highlight_clips + rank_clips(top=2) selects distinct scenes (#1229 R3)
    let m = vec![json!({"index": 1, "start_time": 100.0, "end_time": 400.0})];
    let evs = vec![
        json!({"signal_id": "ko_indicator", "timestamp": 200.0, "end": 201.5, "match_index": 1}),
        json!({"signal_id": "ko_indicator", "timestamp": 210.0, "end": 211.5, "match_index": 1}),
        json!({"signal_id": "ko_indicator", "timestamp": 320.0, "end": 321.5, "match_index": 1}),
        json!({"signal_id": "ko_indicator", "timestamp": 360.0, "end": 361.5, "match_index": 1}),
    ];
    let scene_hls = highlights_from_events(&evs, DEFAULT_WINDOW_SECONDS).unwrap();
    let refs: Vec<_> = scene_hls.iter().map(|h| h.to_highlight_ref()).collect();
    let p_scenes = plan_highlight_clips(&evs, &m, Some(&refs), 3.0, 3.0, None).unwrap();
    let top2 = rank_clips(&p_scenes, &scene_hls, Some(2)).unwrap();
    assert_eq!(top2.clips.len(), 2);
    assert_eq!(top2.clips[0].event_indexes, vec![1, 2]);
    assert_eq!(top2.clips[1].event_indexes, vec![3]);
}

#[test]
fn highlights_mutation_hardening_boundaries() {
    // 1. ScoringEvent::from_signal rejects non-finite timestamp OR non-finite end independently.
    assert!(ScoringEvent::from_signal("ko_indicator", 10.0, f64::NAN, Some(1), Some(1)).is_none());
    assert!(ScoringEvent::from_signal("ko_indicator", f64::NAN, 10.0, Some(1), Some(1)).is_none());
    assert!(
        ScoringEvent::from_signal("assist_indicator", f64::INFINITY, 10.0, None, None).is_none()
    );
    assert!(
        ScoringEvent::from_signal("assist_indicator", 10.0, f64::NEG_INFINITY, None, None)
            .is_none()
    );

    let ko_at = |start: f64, position: Option<usize>, match_index: Option<i64>| ScoringEvent {
        kind: SignalKind::Ko,
        start,
        end: start + 1.5,
        position,
        signal_id: "ko_indicator".into(),
        match_index,
    };

    // 2. validate_window accepts exact 0.0 (only < 0.0 or non-finite is rejected).
    let zero_window = group_streaks(&[ko(10.0)], 0.0).unwrap();
    assert_eq!(zero_window.len(), 1);

    // 3. Deterministic tie-breaking via match_sort_key and pos_sort_key at identical start times.
    let same_start = vec![
        ko_at(10.0, Some(2), Some(2)),
        ko_at(10.0, Some(1), None),
        ko_at(10.0, Some(3), Some(1)),
    ];
    let grouped = group_streaks(&same_start, 5.0).unwrap();
    let match_order: Vec<Option<i64>> = grouped.iter().map(|s| s.match_index()).collect();
    assert_eq!(match_order, vec![None, Some(1), Some(2)]);

    let same_match = vec![
        ko_at(10.0, Some(2), Some(1)),
        ko_at(10.0, None, Some(1)),
        ko_at(10.0, Some(1), Some(1)),
    ];
    let grouped_pos = group_streaks(&same_match, 5.0).unwrap();
    let pos_order: Vec<Option<usize>> = grouped_pos[0].events.iter().map(|e| e.position).collect();
    assert_eq!(pos_order, vec![None, Some(1), Some(2)]);

    // 4. score_streak overflow-safe scale guard: absent KO weight does not inflate scale for assist-only streaks.
    let assist_only = Streak {
        events: vec![assist(10.0)],
    };
    let default_assist_score =
        score_streak(&assist_only, DEFAULT_WINDOW_SECONDS, &DEFAULT_WEIGHTS).unwrap();
    let huge_ko_weights = ScoringWeights {
        ko: 1e308,
        ..DEFAULT_WEIGHTS
    };
    assert_eq!(
        score_streak(&assist_only, DEFAULT_WINDOW_SECONDS, &huge_ko_weights).unwrap(),
        default_assist_score
    );
    let ko_only = Streak {
        events: vec![ko(10.0)],
    };
    let default_ko_score =
        score_streak(&ko_only, DEFAULT_WINDOW_SECONDS, &DEFAULT_WEIGHTS).unwrap();
    let huge_assist_weights = ScoringWeights {
        assist: 1e308,
        ..DEFAULT_WEIGHTS
    };
    assert_eq!(
        score_streak(&ko_only, DEFAULT_WINDOW_SECONDS, &huge_assist_weights).unwrap(),
        default_ko_score
    );
    let mixed = Streak {
        events: vec![ko(10.0), assist(12.0)],
    };
    let huge_all = ScoringWeights {
        ko: 1e308,
        assist: 1e308,
        saturation: 1e308,
        ..DEFAULT_WEIGHTS
    };
    let mixed_score = score_streak(&mixed, DEFAULT_WINDOW_SECONDS, &huge_all).unwrap();
    assert!((0.0..=1.0).contains(&mixed_score));

    // 5. sanitize_highlights accepts exact boundary values score=1.0, start=0.0, end=0.0, and rejects end < start.
    let raw = json!([
        {
            "index": 1,
            "match_index": 1,
            "start": 0.0,
            "end": 0.0,
            "score": 1.0,
            "event_positions": [1],
            "signal_ids": ["ko_indicator"],
        },
        {
            "index": 2,
            "match_index": 1,
            "start": 5.0,
            "end": 4.9,
            "score": 0.5,
            "event_positions": [1],
            "signal_ids": ["ko_indicator"],
        }
    ]);
    let sanitized = sanitize_highlights(&raw, None);
    assert_eq!(sanitized.len(), 1);
    assert_eq!(sanitized[0]["score"], 1.0);
    assert_eq!(sanitized[0]["start"], 0.0);
    assert_eq!(sanitized[0]["end"], 0.0);

    // 6. rank_clips keeps the maximum score when multiple highlights reference the same event position in ascending score order.
    let m = vec![json!({"index": 1, "start_time": 0.0, "end_time": 500.0})];
    let evs = vec![
        json!({"signal_id": "ko_indicator", "timestamp": 100.0, "end": 101.0, "match_index": 1}),
        json!({"signal_id": "ko_indicator", "timestamp": 200.0, "end": 201.0, "match_index": 1}),
    ];
    let plan = plan_clips(&evs, &m, 5.0, 5.0, 5.0);
    let ascending_hls = vec![
        Highlight {
            index: 1,
            match_index: Some(1),
            start: 100.0,
            end: 101.0,
            score: 0.2,
            event_positions: vec![1],
            signal_ids: vec!["ko_indicator".into()],
        },
        Highlight {
            index: 2,
            match_index: Some(1),
            start: 100.0,
            end: 101.0,
            score: 0.9,
            event_positions: vec![1],
            signal_ids: vec!["ko_indicator".into()],
        },
        Highlight {
            index: 3,
            match_index: Some(1),
            start: 200.0,
            end: 201.0,
            score: 0.5,
            event_positions: vec![2],
            signal_ids: vec!["ko_indicator".into()],
        },
    ];
    let ranked = rank_clips(&plan, &ascending_hls, None).unwrap();
    assert_eq!(ranked.clips[0].event_indexes, vec![1]);
    assert_eq!(ranked.clips[0].score, Some(0.9));
    assert_eq!(ranked.clips[1].event_indexes, vec![2]);
    assert_eq!(ranked.clips[1].score, Some(0.5));

    // Float 2^63 (i64::MAX as f64) must NOT saturate to i64::MAX in scoring or sanitize_highlights.
    let ov_ev = vec![json!({
        "signal_id": "ko_indicator",
        "timestamp": 10.0,
        "end": 11.5,
        "match_index": 9_223_372_036_854_775_808.0_f64,
    })];
    let parsed_ov = scoring_events_from_metadata(&ov_ev);
    assert_eq!(parsed_ov.len(), 1);
    assert_eq!(parsed_ov[0].match_index, None);

    let ov_hl = json!([
        {
            "index": 9_223_372_036_854_775_808.0_f64,
            "match_index": 1,
            "start": 10.0,
            "end": 11.5,
            "score": 0.5,
            "event_positions": [1],
            "signal_ids": ["ko_indicator"],
        },
        {
            "index": 1,
            "match_index": 9_223_372_036_854_775_808.0_f64,
            "start": 10.0,
            "end": 11.5,
            "score": 0.5,
            "event_positions": [1],
            "signal_ids": ["ko_indicator"],
        },
        {
            "index": 1.5,
            "match_index": 1,
            "start": 10.0,
            "end": 11.5,
            "score": 0.5,
            "event_positions": [1],
            "signal_ids": ["ko_indicator"],
        }
    ]);
    assert!(sanitize_highlights(&ov_hl, Some(&ov_ev)).is_empty());
}

proptest! {
    #[test]
    fn score_streak_is_always_bounded_in_unit_interval(
        starts in prop::collection::vec(0.0f64..500.0f64, 1..8),
        is_ko in prop::collection::vec(any::<bool>(), 1..8),
        window in 0.0f64..30.0f64
    ) {
        let events: Vec<ScoringEvent> = starts
            .into_iter()
            .zip(is_ko.into_iter().cycle())
            .map(|(s, k)| ScoringEvent {
                kind: if k { SignalKind::Ko } else { SignalKind::Assist },
                start: s,
                end: s + 1.5,
                position: None,
                signal_id: String::new(),
                match_index: Some(1),
            })
            .collect();
        let scored = score_events(&events, window, &DEFAULT_WEIGHTS).unwrap();
        let hls = to_highlights(&scored);
        prop_assert_eq!(hls.len(), scored.len());
        for (i, h) in hls.iter().enumerate() {
            prop_assert_eq!(h.index, i + 1);
            prop_assert!((0.0..=1.0).contains(&h.score));
            if i > 0 {
                prop_assert!(hls[i - 1].score >= h.score);
            }
        }
    }
}
