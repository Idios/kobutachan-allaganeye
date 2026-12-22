use allaganeye_core::video::detector_alg::{DetectionStats, MatchBoundary};
use allaganeye_core::video::masked::{
    plan_masked_region_timestamps, validate_match_segments_with, OnAllDrop,
};
use allaganeye_core::video::probe_state::{PresenceSample, PresenceState};
use serde_json::Value;

fn fixture() -> Value {
    let raw = include_str!("../../../tests/fixtures/oracle/masked_3_3d.json");
    serde_json::from_str(raw).expect("valid oracle JSON")
}

fn seg(start: f64, end: f64, kind: &str) -> MatchBoundary {
    MatchBoundary {
        start,
        end,
        match_type: kind.to_string(),
        post_match: None,
    }
}

#[test]
fn oracle_masked_3_3d_matches_python() {
    let fx = fixture();

    // 1. Masked region timestamps (even_only & with_hint)
    let even = plan_masked_region_timestamps(1000.0, None);
    let exp_even: Vec<f64> = fx["masked_timestamps"]["even_only"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect();
    assert_eq!(even.len(), exp_even.len());
    for (g, e) in even.iter().zip(&exp_even) {
        assert!((g - e).abs() < 1e-11, "even: {g} vs {e}");
    }

    let hint: Vec<(f64, f64)> = (0..60)
        .map(|i| ((i * 10) as f64, ((i * 17) % 100) as f64))
        .collect();
    let with_hint = plan_masked_region_timestamps(1000.0, Some(&hint));
    let exp_hint: Vec<f64> = fx["masked_timestamps"]["with_hint"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect();
    assert_eq!(with_hint.len(), exp_hint.len());
    for (g, e) in with_hint.iter().zip(&exp_hint) {
        assert!((g - e).abs() < 1e-11, "with_hint: {g} vs {e}");
    }

    // 2. Layer 2 validate_match_segments: mixed
    let mixed_in = vec![
        seg(0.0, 400.0, "unknown"),
        seg(500.0, 900.0, "unknown"),
        seg(1000.0, 1400.0, "unknown"),
        seg(1400.0, 1800.0, "unknown"),
        seg(1800.0, 2200.0, "unknown"),
    ];
    let mut mixed_stats = DetectionStats::default();
    let mixed_out = validate_match_segments_with(
        &mixed_in,
        Some(1),
        Some(&mut mixed_stats),
        2500.0,
        OnAllDrop::Keep,
        |t| {
            let state = if (1800.0..=2200.0).contains(&t) {
                PresenceState::Unknown
            } else if (0.0..=400.0).contains(&t) || (1000.0..=1800.0).contains(&t) {
                PresenceState::Present
            } else {
                PresenceState::Absent
            };
            Ok(PresenceSample {
                time: t,
                state,
                confidence: if state == PresenceState::Present {
                    0.9
                } else {
                    0.0
                },
            })
        },
    );
    let exp_mixed: Vec<MatchBoundary> =
        serde_json::from_value(fx["validate"]["mixed"]["segments"].clone()).unwrap();
    assert_eq!(mixed_out, exp_mixed);
    assert_eq!(
        mixed_stats.masked_segments_dropped.unwrap() as u64,
        fx["validate"]["mixed"]["stats"]["masked_segments_dropped"]
            .as_u64()
            .unwrap()
    );
    assert_eq!(
        mixed_stats.masked_l2_zero_gap_merges.unwrap() as u64,
        fx["validate"]["mixed"]["stats"]["masked_l2_zero_gap_merges"]
            .as_u64()
            .unwrap()
    );

    // 3. on_all_drop: Keep vs Empty
    let single = vec![seg(100.0, 500.0, "unknown")];
    let mut st_keep = DetectionStats::default();
    let out_keep = validate_match_segments_with(
        &single,
        Some(1),
        Some(&mut st_keep),
        1000.0,
        OnAllDrop::Keep,
        |t| {
            Ok(PresenceSample {
                time: t,
                state: PresenceState::Absent,
                confidence: 0.0,
            })
        },
    );
    let exp_keep: Vec<MatchBoundary> =
        serde_json::from_value(fx["validate"]["all_drop_keep"]["segments"].clone()).unwrap();
    assert_eq!(out_keep, exp_keep);
    assert_eq!(st_keep.masked_segments_dropped, None);

    let mut st_empty = DetectionStats::default();
    let out_empty = validate_match_segments_with(
        &single,
        Some(1),
        Some(&mut st_empty),
        1000.0,
        OnAllDrop::Empty,
        |t| {
            Ok(PresenceSample {
                time: t,
                state: PresenceState::Absent,
                confidence: 0.0,
            })
        },
    );
    let exp_empty: Vec<MatchBoundary> =
        serde_json::from_value(fx["validate"]["all_drop_empty"]["segments"].clone()).unwrap();
    assert_eq!(out_empty, exp_empty);
    assert_eq!(st_empty.masked_segments_dropped, None);
}
