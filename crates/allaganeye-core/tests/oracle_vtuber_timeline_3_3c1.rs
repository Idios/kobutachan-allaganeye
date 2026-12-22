use allaganeye_core::video::capture_region::ScorebarLocalization;
use allaganeye_core::video::detector_alg::MatchBoundary;
use allaganeye_core::video::vtuber_timeline::{
    adjudicate_gap, band_slice, blackout_runs, boundary_blackout_runs, evidence_flags,
    has_peek_boundary_blackout, segment_timeline, snap_end, snap_segment_edges, snap_start,
    snap_window_needs_extension, tolerant_runs, GapProbe, TimelineProbe, BLACKOUT_B_MAX,
    BOUNDARY_BLACKOUT_MIN_PROBES, FROZEN_MAX, FROZEN_RUN_MIN_PROBES,
    INTRA_MATCH_FLICKER_MAX_PROBES, MERGE_RATE, SNAP_FLICKER_TOL, TIMELINE_MAD_MIN,
    TIMELINE_QUORUM, TIMELINE_WINDOW,
};
use serde_json::Value;

fn fixture() -> Value {
    let raw = include_str!("../../../tests/fixtures/oracle/vtuber_timeline_3_3c1.json");
    serde_json::from_str(raw).expect("valid oracle JSON")
}

fn gp(t: f64, present: bool, mad: Option<f64>, b: Option<f64>) -> GapProbe {
    GapProbe {
        t,
        present,
        band_mad: mad,
        band_b: b,
    }
}

fn pairs(v: &Value) -> Vec<(usize, usize)> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|p| {
            let arr = p.as_array().unwrap();
            (arr[0].as_u64().unwrap() as usize, arr[1].as_u64().unwrap() as usize)
        })
        .collect()
}

#[test]
fn oracle_vtuber_timeline_3_3c1_matches_python() {
    let fx = fixture();

    // 1. band_slice
    let a_mid = ScorebarLocalization {
        x_left: 600,
        x_right: 1300,
        y_top: 20,
        y_bottom: 65,
        confidence: 0.8,
    };
    let a_edge = ScorebarLocalization {
        x_left: 0,
        x_right: 1919,
        y_top: 3,
        y_bottom: 1075,
        confidence: 0.7,
    };
    let (y0, y1, x0, x1) = band_slice(&a_mid);
    assert_eq!(
        vec![y0 as u64, y1 as u64, x0 as u64, x1 as u64],
        fx["band_slices"]["mid"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_u64().unwrap())
            .collect::<Vec<_>>()
    );
    let (ey0, ey1, ex0, ex1) = band_slice(&a_edge);
    assert_eq!(
        vec![ey0 as u64, ey1 as u64, ex0 as u64, ex1 as u64],
        fx["band_slices"]["edge"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_u64().unwrap())
            .collect::<Vec<_>>()
    );

    // 2. segment_timeline
    let mut tl_probes = Vec::new();
    for i in 0..60usize {
        let t = (i * 10) as f64;
        let (present, mad) = if (2..=22).contains(&i) {
            let p = i % 4 == 2;
            (p, Some(if p { 2.5 } else { 2.0 }))
        } else if (26..=29).contains(&i) {
            (true, Some(if i == 27 { 0.5 } else { 2.0 }))
        } else if (35..=52).contains(&i) {
            (i != 42, if i == 42 { None } else { Some(3.0) })
        } else {
            (false, Some(1.0))
        };
        tl_probes.push(TimelineProbe {
            t,
            present,
            band_mad: mad,
        });
    }
    let segs = segment_timeline(
        &tl_probes,
        120.0,
        TIMELINE_MAD_MIN,
        TIMELINE_WINDOW,
        TIMELINE_QUORUM,
    );
    let exp_segs: Vec<MatchBoundary> =
        serde_json::from_value(fx["segment_timeline"].clone()).unwrap();
    assert_eq!(segs, exp_segs);

    // 3. blackout_runs, evidence_flags, boundary_blackout_runs, snap_window_needs_extension
    let bbr_probes = vec![
        gp(0.0, true, Some(3.0), Some(100.0)),
        gp(1.0, false, Some(0.5), Some(5.0)),
        gp(2.0, false, Some(0.5), Some(5.0)),
        gp(5.0, true, Some(3.0), Some(100.0)),
        gp(20.0, true, Some(3.0), Some(100.0)),
        gp(21.0, false, Some(0.5), Some(5.0)),
        gp(22.0, false, Some(0.5), Some(5.0)),
        gp(23.0, false, Some(0.5), Some(5.0)),
        gp(24.0, false, Some(0.5), Some(5.0)),
        gp(25.0, false, Some(0.5), Some(5.0)),
        gp(26.0, true, Some(3.0), Some(100.0)),
        gp(40.0, false, Some(0.5), Some(5.0)),
        gp(41.0, false, None, None),
        gp(42.0, false, Some(0.5), Some(5.0)),
        gp(50.0, true, Some(3.0), Some(100.0)),
    ];
    assert_eq!(
        blackout_runs(&bbr_probes, BLACKOUT_B_MAX),
        pairs(&fx["blackout_runs"])
    );
    let exp_ev: Vec<bool> = fx["evidence_flags"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_bool().unwrap())
        .collect();
    assert_eq!(evidence_flags(&bbr_probes, FROZEN_MAX), exp_ev);
    assert_eq!(
        boundary_blackout_runs(
            &bbr_probes,
            BLACKOUT_B_MAX,
            FROZEN_MAX,
            BOUNDARY_BLACKOUT_MIN_PROBES,
            INTRA_MATCH_FLICKER_MAX_PROBES,
        ),
        pairs(&fx["boundary_blackout_runs"])
    );
    let (eb, ea) = snap_window_needs_extension(&bbr_probes, BLACKOUT_B_MAX);
    let exp_ext = fx["snap_window_ext"].as_array().unwrap();
    assert!((eb - exp_ext[0].as_f64().unwrap()).abs() < 1e-12);
    assert!((ea - exp_ext[1].as_f64().unwrap()).abs() < 1e-12);

    // 4. tolerant_runs
    let mut tol_flags = vec![true];
    tol_flags.extend(std::iter::repeat_n(false, 10));
    tol_flags.push(true);
    tol_flags.extend(std::iter::repeat_n(false, 11));
    tol_flags.extend([true, false, true]);
    assert_eq!(
        tolerant_runs(&tol_flags, SNAP_FLICKER_TOL),
        pairs(&fx["tolerant_runs"])
    );

    // 5. snap_end
    let se_normal: Vec<_> = (90..160)
        .map(|t| gp(t as f64, t <= 105, Some(3.0), Some(100.0)))
        .collect();
    let se_rescue: Vec<_> = (110..260)
        .map(|t| {
            gp(
                t as f64,
                (110..=120).contains(&t) || (185..=187).contains(&t),
                Some(3.0),
                Some(100.0),
            )
        })
        .collect();
    let se_sparse: Vec<_> = (110..260)
        .map(|t| {
            gp(
                t as f64,
                (110..=120).contains(&t) || t == 185 || t == 195,
                Some(3.0),
                Some(100.0),
            )
        })
        .collect();
    assert_eq!(
        snap_end(&se_normal, 100.0, 160.0, SNAP_FLICKER_TOL),
        fx["snap_end"]["normal"].as_f64()
    );
    assert_eq!(
        snap_end(&se_rescue, 200.0, 260.0, SNAP_FLICKER_TOL),
        fx["snap_end"]["rescue"].as_f64()
    );
    assert_eq!(
        snap_end(&se_sparse, 200.0, 260.0, SNAP_FLICKER_TOL),
        fx["snap_end"]["sparse"].as_f64()
    );

    // 6. snap_start
    let ss_p1: Vec<_> = (100..210)
        .map(|t| {
            gp(
                t as f64,
                t >= 180,
                Some(3.0),
                Some(if [150, 151, 170, 171].contains(&t) {
                    5.0
                } else {
                    100.0
                }),
            )
        })
        .collect();
    let ss_p2: Vec<_> = (100..220)
        .map(|t| {
            gp(
                t as f64,
                t >= 205,
                Some(3.0),
                Some(if [192, 193, 200, 201].contains(&t) {
                    5.0
                } else {
                    100.0
                }),
            )
        })
        .collect();
    let ss_p3: Vec<_> = (100..200)
        .map(|t| gp(t as f64, t >= 165, Some(3.0), Some(100.0)))
        .collect();
    assert_eq!(
        snap_start(
            &ss_p1,
            100.0,
            180.0,
            None,
            BLACKOUT_B_MAX,
            FROZEN_MAX,
            SNAP_FLICKER_TOL,
        ),
        fx["snap_start"]["p1"].as_f64()
    );
    assert_eq!(
        snap_start(
            &ss_p2,
            100.0,
            180.0,
            Some(215.0),
            BLACKOUT_B_MAX,
            FROZEN_MAX,
            SNAP_FLICKER_TOL,
        ),
        fx["snap_start"]["p2"].as_f64()
    );
    assert_eq!(
        snap_start(
            &ss_p3,
            100.0,
            180.0,
            None,
            BLACKOUT_B_MAX,
            FROZEN_MAX,
            SNAP_FLICKER_TOL,
        ),
        fx["snap_start"]["p3"].as_f64()
    );

    // 7. snap_segment_edges
    let sse_probes: Vec<_> = (90..200)
        .map(|t| {
            gp(
                t as f64,
                t <= 105 || t >= 185,
                Some(3.0),
                Some(if t == 175 || t == 176 { 5.0 } else { 100.0 }),
            )
        })
        .collect();
    let sse_cross: Vec<_> = (100..110)
        .map(|t| gp(t as f64, true, Some(3.0), Some(100.0)))
        .collect();
    let (ne, ns) = snap_segment_edges(100.0, 180.0, &sse_probes, BLACKOUT_B_MAX, Some(200.0));
    assert_eq!(
        vec![ne, ns],
        fx["snap_segment_edges"]["normal"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap())
            .collect::<Vec<_>>()
    );
    let (ce, cs) = snap_segment_edges(105.0, 105.0, &sse_cross, BLACKOUT_B_MAX, None);
    assert_eq!(
        vec![ce, cs],
        fx["snap_segment_edges"]["cross"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap())
            .collect::<Vec<_>>()
    );

    // 8. peek & adjudicate_gap
    let peek_1: Vec<_> = (0..30)
        .map(|t| gp(t as f64, false, Some(3.0), Some(if t == 10 { 5.0 } else { 100.0 })))
        .collect();
    let peek_2: Vec<_> = (0..30)
        .map(|t| {
            gp(
                t as f64,
                false,
                Some(3.0),
                Some(if t == 10 || t == 11 { 5.0 } else { 100.0 }),
            )
        })
        .collect();
    let peek_flicker: Vec<_> = (0..30)
        .map(|t| {
            gp(
                t as f64,
                t != 10 && t != 11,
                Some(3.0),
                Some(if t == 10 || t == 11 { 5.0 } else { 100.0 }),
            )
        })
        .collect();
    assert_eq!(
        has_peek_boundary_blackout(&peek_1, BLACKOUT_B_MAX, FROZEN_MAX),
        fx["peek"]["one_probe"].as_bool().unwrap()
    );
    assert_eq!(
        has_peek_boundary_blackout(&peek_2, BLACKOUT_B_MAX, FROZEN_MAX),
        fx["peek"]["two_probe"].as_bool().unwrap()
    );
    assert_eq!(
        has_peek_boundary_blackout(&peek_flicker, BLACKOUT_B_MAX, FROZEN_MAX),
        fx["peek"]["flicker"].as_bool().unwrap()
    );

    let adj_merge: Vec<_> = (0..20)
        .map(|t| gp(t as f64, t % 5 == 0, Some(3.0), Some(100.0)))
        .collect();
    let adj_low_rate: Vec<_> = (0..20)
        .map(|t| gp(t as f64, t == 0, Some(3.0), Some(100.0)))
        .collect();
    let adj_frozen: Vec<_> = (0..20)
        .map(|t| {
            gp(
                t as f64,
                true,
                Some(if (5..15).contains(&t) { 0.5 } else { 3.0 }),
                Some(100.0),
            )
        })
        .collect();
    let adj_flicker_merge: Vec<_> = (0..20)
        .map(|t| {
            gp(
                t as f64,
                t != 10 && t != 11,
                Some(3.0),
                Some(if t == 10 || t == 11 { 5.0 } else { 100.0 }),
            )
        })
        .collect();
    let adj_boundary_blackout: Vec<_> = (0..20)
        .map(|t| gp(t as f64, false, Some(3.0), Some(if t == 10 { 5.0 } else { 100.0 })))
        .collect();
    let adj_unknown: Vec<_> = (0..5).map(|t| gp(t as f64, false, None, None)).collect();

    for (key, probes) in [
        ("merge", &adj_merge),
        ("low_rate", &adj_low_rate),
        ("frozen", &adj_frozen),
        ("flicker_merge", &adj_flicker_merge),
        ("boundary_blackout", &adj_boundary_blackout),
        ("all_unknown", &adj_unknown),
    ] {
        let got = adjudicate_gap(
            probes,
            MERGE_RATE,
            FROZEN_MAX,
            FROZEN_RUN_MIN_PROBES,
            BLACKOUT_B_MAX,
        );
        assert_eq!(
            got.as_str(),
            fx["adjudicate_gap"][key].as_str().unwrap(),
            "adjudicate_gap {key}"
        );
    }
}
