use allaganeye_core::video::presence::{
    compare_segments, grid_timestamps, refine_boundary, segment_presence, GroundTruthMatch,
    PresenceMatch,
};
use allaganeye_core::video::probe_state::{PresenceSample, PresenceState};
use serde_json::Value;

fn fixture() -> Value {
    let raw = include_str!("../../../tests/fixtures/oracle/presence_3_3b2.json");
    serde_json::from_str(raw).expect("valid oracle JSON")
}

#[test]
fn oracle_presence_3_3b2_matches_python() {
    let fx = fixture();

    for (k, dur, stride) in [
        ("exact", 20.0, 4.0),
        ("non_div", 10.0, 3.0),
        ("short", 0.5, 4.0),
        ("zero", 0.0, 4.0),
    ] {
        let exp: Vec<f64> = fx["grids"][k]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap())
            .collect();
        assert_eq!(grid_timestamps(dur, stride).unwrap(), exp, "grid {k}");
    }

    let samples = [
        (0.0, PresenceState::Absent),
        (10.0, PresenceState::Present),
        (60.0, PresenceState::Present),
        (80.0, PresenceState::Absent),
        (100.0, PresenceState::Present),
        (200.0, PresenceState::Present),
        (210.0, PresenceState::Unknown),
        (220.0, PresenceState::Present),
        (240.0, PresenceState::Absent),
        (350.0, PresenceState::Present),
        (370.0, PresenceState::Present),
        (380.0, PresenceState::Absent),
        (450.0, PresenceState::Present),
        (620.0, PresenceState::Present),
    ]
    .into_iter()
    .map(|(t, st)| PresenceSample {
        time: t,
        state: st,
        confidence: 1.0,
    })
    .collect::<Vec<_>>();

    let segs = segment_presence(&samples, 30.0, 120.0);
    let exp_segs = fx["segment_presence"].as_array().unwrap();
    assert_eq!(segs.len(), exp_segs.len());
    for (g, e) in segs.iter().zip(exp_segs) {
        assert_eq!(g.start, e["start"].as_f64().unwrap());
        assert_eq!(g.end, e["end"].as_f64().unwrap());
    }

    let fwd = refine_boundary(100.0, 104.0, 0.25, |t| t <= 102.3);
    let bwd = refine_boundary(50.0, 46.0, 0.25, |t| t >= 47.7);
    assert!((fwd - fx["refine_fwd"].as_f64().unwrap()).abs() < 1e-12);
    assert!((bwd - fx["refine_bwd"].as_f64().unwrap()).abs() < 1e-12);

    let cmp = compare_segments(
        &[
            PresenceMatch {
                start: 50.0,
                end: 1056.0,
            },
            PresenceMatch {
                start: 1257.0,
                end: 2176.0,
            },
            PresenceMatch {
                start: 4000.0,
                end: 4500.0,
            },
        ],
        &[
            GroundTruthMatch {
                start: 49.0,
                end: 1054.0,
            },
            GroundTruthMatch {
                start: 1256.0,
                end: 2178.0,
            },
            GroundTruthMatch {
                start: 3000.0,
                end: 3500.0,
            },
        ],
        5.0,
    );
    assert_eq!(
        cmp.matched as u64,
        fx["compare_segments"]["matched"].as_u64().unwrap()
    );
    assert_eq!(
        cmp.missed as u64,
        fx["compare_segments"]["missed"].as_u64().unwrap()
    );
    assert_eq!(
        cmp.spurious as u64,
        fx["compare_segments"]["spurious"].as_u64().unwrap()
    );
    assert!(
        (cmp.max_boundary_error() - fx["compare_segments"]["max_boundary_error"].as_f64().unwrap())
            .abs()
            < 1e-12
    );
}
