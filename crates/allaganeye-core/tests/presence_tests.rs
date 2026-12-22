use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};

use allaganeye_core::error::{AllaganEyeError, ErrorKind};
use allaganeye_core::video::frame_source::SyntheticFrameSource;
use allaganeye_core::video::presence::{
    compare_segments, detect_matches_by_presence_with, grid_timestamps, load_ground_truth,
    localize_present_at_with, probe_present_sample_raising, refine_boundary, scan_presence_with,
    segment_presence, GroundTruthMatch, PresenceHarnessOptions, PresenceMatch,
};
use allaganeye_core::video::probe_state::{PresenceSample, PresenceState};
use allaganeye_core::video::scorebar_eval::{
    EMBLEM_RELATIVE_POSITIONS, SCOREBAR_V2_PROBE_HEIGHT, SCOREBAR_V2_PROBE_WIDTH,
};
use proptest::prelude::*;
use serde_json::json;
use tempfile::TempDir;

fn synth_scorebar_frame() -> Vec<u8> {
    let (w, h) = (SCOREBAR_V2_PROBE_WIDTH, SCOREBAR_V2_PROBE_HEIGHT);
    let mut frame = vec![40u8; h * w * 3];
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

fn samples_from(spec: &[(f64, PresenceState)]) -> Vec<PresenceSample> {
    spec.iter()
        .map(|&(time, state)| PresenceSample {
            time,
            state,
            confidence: if state == PresenceState::Unknown {
                0.0
            } else {
                1.0
            },
        })
        .collect()
}

#[test]
fn segment_presence_boundaries_gaps_and_unknown_breaks() {
    assert!(segment_presence(&[], 30.0, 60.0).is_empty());

    // Exact gap == t_gap is NOT merged (only strictly `< t_gap` absorbs).
    let exact_gap = samples_from(&[
        (0.0, PresenceState::Present),
        (60.0, PresenceState::Present),
        (80.0, PresenceState::Absent),
        (90.0, PresenceState::Present),
        (150.0, PresenceState::Present),
    ]);
    let split = segment_presence(&exact_gap, 30.0, 60.0);
    assert_eq!(
        split,
        vec![
            PresenceMatch {
                start: 0.0,
                end: 60.0
            },
            PresenceMatch {
                start: 90.0,
                end: 150.0
            },
        ]
    );

    // Gap < t_gap merges; exact duration == t_min_match is kept; `< t_min_match` dropped.
    let merged = segment_presence(&exact_gap, 30.1, 60.0);
    assert_eq!(
        merged,
        vec![PresenceMatch {
            start: 0.0,
            end: 150.0
        }]
    );
    let dropped = segment_presence(&exact_gap, 30.0, 60.1);
    assert!(dropped.is_empty());

    // UNKNOWN breaks present run identically to ABSENT.
    let unk = samples_from(&[
        (0.0, PresenceState::Present),
        (1.0, PresenceState::Unknown),
        (2.0, PresenceState::Present),
    ]);
    assert_eq!(
        segment_presence(&unk, 0.5, 0.0),
        vec![
            PresenceMatch {
                start: 0.0,
                end: 0.0
            },
            PresenceMatch {
                start: 2.0,
                end: 2.0
            },
        ]
    );
}

#[test]
fn grid_timestamps_and_refine_boundary_edge_cases() {
    assert_eq!(
        grid_timestamps(100.0, 0.0).unwrap_err().kind(),
        ErrorKind::ConfigValidation
    );
    assert_eq!(
        grid_timestamps(100.0, -1.0).unwrap_err().kind(),
        ErrorKind::ConfigValidation
    );
    assert_eq!(
        grid_timestamps(100.0, f64::NAN).unwrap_err().kind(),
        ErrorKind::ConfigValidation
    );
    assert!(grid_timestamps(0.0, 4.0).unwrap().is_empty());
    assert!(grid_timestamps(-5.0, 4.0).unwrap().is_empty());
    assert!(grid_timestamps(f64::NAN, 4.0).unwrap().is_empty());
    assert_eq!(grid_timestamps(10.0, 5.0).unwrap(), vec![0.0, 5.0]);
    assert_eq!(grid_timestamps(0.5, 4.0).unwrap(), vec![0.0]);
    let long = grid_timestamps(7303.488, 4.0).unwrap();
    assert_eq!(long.first().copied(), Some(0.0));
    assert_eq!(long.last().copied(), Some(7300.0));
    assert!(long.iter().all(|&t| t < 7303.488));

    // refine_boundary: forward, backward, tol <= 0 / NaN immediate midpoint, tight tol.
    assert!((refine_boundary(480.0, 520.0, 1.0, |t| t < 500.0) - 500.0).abs() <= 1.0);
    assert!((refine_boundary(320.0, 280.0, 1.0, |t| t >= 300.0) - 300.0).abs() <= 1.0);
    assert!((refine_boundary(480.0, 520.0, 0.1, |t| t < 500.0) - 500.0).abs() <= 0.1);
    assert_eq!(refine_boundary(10.0, 20.0, 0.0, |_| unreachable!()), 15.0);
    assert_eq!(
        refine_boundary(10.0, 20.0, f64::NAN, |_| unreachable!()),
        15.0
    );
}

#[test]
fn presence_probes_scan_isolation_fail_loud_and_e2e_refine() {
    let bar = synth_scorebar_frame();
    let blank = vec![40u8; SCOREBAR_V2_PROBE_HEIGHT * SCOREBAR_V2_PROBE_WIDTH * 3];
    let src = SyntheticFrameSource::new().with_rgb_hires(move |t| {
        if t < 10.0 {
            Ok(Some(bar.clone()))
        } else if t < 20.0 {
            Ok(Some(blank.clone()))
        } else if t < 30.0 {
            Ok(None)
        } else {
            Err(AllaganEyeError::video_processing("ffmpeg missing"))
        }
    });

    let s_pres = localize_present_at_with(&src, 5.0);
    assert_eq!(s_pres.time, 5.0);
    assert_eq!(s_pres.state, PresenceState::Present);
    assert!(s_pres.confidence > 0.0);

    let s_abs = localize_present_at_with(&src, 15.0);
    assert_eq!(s_abs.state, PresenceState::Absent);
    assert_eq!(s_abs.confidence, 0.0);

    let s_none = localize_present_at_with(&src, 25.0);
    assert_eq!(s_none.state, PresenceState::Unknown);
    assert_eq!(s_none.confidence, 0.0);

    let s_err = localize_present_at_with(&src, 35.0);
    assert_eq!(s_err.state, PresenceState::Unknown);
    assert_eq!(s_err.confidence, 0.0);
    assert_eq!(
        probe_present_sample_raising(&src, 35.0).unwrap_err().kind(),
        ErrorKind::VideoProcessing
    );

    // Empty scan (duration=0) returns empty without error.
    let empty = scan_presence_with(0.0, 4.0, 2, None, |_| unreachable!()).unwrap();
    assert!(empty.samples.is_empty());
    assert!(empty.warning.is_none());

    // Explicit times order + single probe isolation + exact min-max time range formatting.
    let explicit = scan_presence_with(999.0, 4.0, 2, Some(&[30.0, 10.0, 20.0, 40.0]), |t| {
        if (t - 20.0).abs() < 1e-9 {
            Err(AllaganEyeError::video_processing("single hiccup"))
        } else if (t - 40.0).abs() < 1e-9 {
            Ok(PresenceSample {
                time: t,
                state: PresenceState::Unknown,
                confidence: 0.0,
            })
        } else {
            Ok(PresenceSample {
                time: t,
                state: PresenceState::Present,
                confidence: 1.0,
            })
        }
    })
    .unwrap();
    assert_eq!(
        explicit.samples.iter().map(|s| s.time).collect::<Vec<_>>(),
        vec![30.0, 10.0, 20.0, 40.0]
    );
    assert_eq!(explicit.samples[2].state, PresenceState::Unknown);
    assert_eq!(explicit.samples[2].confidence, 0.0);
    let warn = explicit.warning.as_deref().unwrap();
    assert!(warn.contains("2/4 presence probes UNKNOWN"), "{warn}");
    assert!(warn.contains("non-present"), "{warn}");
    assert!(warn.contains("20.0-40.0s"), "{warn}");

    // Non-VideoProcessing error propagates directly (not converted to UNKNOWN).
    let cfg_err = scan_presence_with(8.0, 4.0, 1, None, |_| {
        Err(AllaganEyeError::config_validation("bad param"))
    })
    .unwrap_err();
    assert_eq!(cfg_err.kind(), ErrorKind::ConfigValidation);

    // All UNKNOWN via VideoProcessingError -> fail-loud preserving first cause.
    let all_err = scan_presence_with(12.0, 4.0, 2, None, |_| {
        Err(AllaganEyeError::video_processing("ffmpeg not found"))
    })
    .unwrap_err();
    assert_eq!(all_err.kind(), ErrorKind::VideoProcessing);
    assert!(all_err.message().contains("all 3 presence probes UNKNOWN"));
    assert!(all_err.message().contains("systemic probe failure"));
    assert!(all_err.message().contains("ffmpeg not found"));

    // All UNKNOWN via raw None -> fail-loud with marker cause.
    let all_none = scan_presence_with(8.0, 4.0, 2, None, |t| {
        Ok(PresenceSample {
            time: t,
            state: PresenceState::Unknown,
            confidence: 0.0,
        })
    })
    .unwrap_err();
    assert!(all_none.message().contains("all 2 presence probes UNKNOWN"));
    assert!(all_none.message().contains("decode returned no frame"));

    // End-to-end detect_matches_by_presence_with: edge clamping, interior refine, UNKNOWN warn.
    let refine_calls = AtomicUsize::new(0);
    let (matches, warnings) = detect_matches_by_presence_with(
        500.0,
        10.0,
        30.0,
        100.0,
        1.0,
        4,
        |t| {
            let st = if (0.0..=140.0).contains(&t) || (250.0..=495.0).contains(&t) {
                PresenceState::Present
            } else {
                PresenceState::Absent
            };
            Ok(PresenceSample {
                time: t,
                state: st,
                confidence: 1.0,
            })
        },
        |t| {
            if refine_calls.fetch_add(1, Ordering::SeqCst) == 0 {
                return PresenceSample {
                    time: t,
                    state: PresenceState::Unknown,
                    confidence: 0.0,
                };
            }
            let st = if (0.0..=142.0).contains(&t) || (246.0..=500.0).contains(&t) {
                PresenceState::Present
            } else {
                PresenceState::Absent
            };
            PresenceSample {
                time: t,
                state: st,
                confidence: 1.0,
            }
        },
    )
    .unwrap();
    assert_eq!(matches.len(), 2);
    assert_eq!(matches[0].start, 0.0);
    assert!((matches[0].end - 142.0).abs() <= 5.0);
    assert!((matches[1].start - 246.0).abs() <= 1.0);
    assert_eq!(matches[1].end, 500.0);
    assert!(warnings
        .iter()
        .any(|w| w.contains("UNKNOWN during boundary refine")));

    // Interior-only match refines both start and end accurately within tol.
    let (interior, int_warns) = detect_matches_by_presence_with(
        1000.0,
        100.0,
        120.0,
        60.0,
        1.0,
        2,
        |t| {
            Ok(PresenceSample {
                time: t,
                state: if (250.0..740.0).contains(&t) {
                    PresenceState::Present
                } else {
                    PresenceState::Absent
                },
                confidence: 1.0,
            })
        },
        |t| PresenceSample {
            time: t,
            state: if (250.0..740.0).contains(&t) {
                PresenceState::Present
            } else {
                PresenceState::Absent
            },
            confidence: 1.0,
        },
    )
    .unwrap();
    assert_eq!(interior.len(), 1);
    assert!((interior[0].start - 250.0).abs() <= 1.0);
    assert!((interior[0].end - 740.0).abs() <= 1.0);
    assert!(int_warns.is_empty());
}

#[test]
fn presence_harness_gt_loading_options_and_greedy_comparison() {
    let defaults = PresenceHarnessOptions::default();
    assert_eq!(defaults.stride, 4.0);
    assert_eq!(defaults.t_gap, 30.0);
    assert_eq!(defaults.t_min_match, 120.0);
    assert_eq!(defaults.tol, 1.0);
    assert_eq!(defaults.workers, 8);

    let dir = TempDir::new().unwrap();
    let gt_path = dir.path().join("gt.json");
    fs::write(
        &gt_path,
        serde_json::to_string(&json!({
            "source_file": "20260116/rec.mkv",
            "tolerance_sec": 5,
            "matches": [
                {"index": 1, "start_time": 49, "end_time": 1054},
                {"index": 2, "start_time": 1256, "end_time": 2178}
            ]
        }))
        .unwrap(),
    )
    .unwrap();
    let gt = load_ground_truth(&gt_path).unwrap();
    assert_eq!(gt.source_file, "20260116/rec.mkv");
    assert_eq!(gt.tolerance_sec, 5.0);
    assert_eq!(
        gt.matches,
        vec![
            GroundTruthMatch {
                start: 49.0,
                end: 1054.0
            },
            GroundTruthMatch {
                start: 1256.0,
                end: 2178.0
            },
        ]
    );

    assert_eq!(
        load_ground_truth(&dir.path().join("missing.json"))
            .unwrap_err()
            .kind(),
        ErrorKind::InputFile
    );
    let bad_json = dir.path().join("bad.json");
    fs::write(&bad_json, "{not-json").unwrap();
    assert_eq!(
        load_ground_truth(&bad_json).unwrap_err().kind(),
        ErrorKind::InputFile
    );
    let missing_field = dir.path().join("missing_field.json");
    fs::write(&missing_field, r#"{"source_file":"a.mkv"}"#).unwrap();
    assert_eq!(
        load_ground_truth(&missing_field).unwrap_err().kind(),
        ErrorKind::InputFile
    );

    // Greedy matching picks the tighter candidate within tolerance and does not reuse it.
    let greedy = compare_segments(
        &[
            PresenceMatch {
                start: 53.0,
                end: 1058.0,
            },
            PresenceMatch {
                start: 50.0,
                end: 1055.0,
            },
        ],
        &[GroundTruthMatch {
            start: 49.0,
            end: 1054.0,
        }],
        5.0,
    );
    assert_eq!((greedy.matched, greedy.missed, greedy.spurious), (1, 0, 1));
    assert!((greedy.max_boundary_error() - 1.0).abs() < 1e-12);

    // Exact boundary tolerance == 5.0 matches; 5.01 does not.
    let exact_tol = compare_segments(
        &[PresenceMatch {
            start: 54.0,
            end: 1049.0,
        }],
        &[GroundTruthMatch {
            start: 49.0,
            end: 1054.0,
        }],
        5.0,
    );
    assert_eq!(
        (exact_tol.matched, exact_tol.missed, exact_tol.spurious),
        (1, 0, 0)
    );
    assert!((exact_tol.max_boundary_error() - 5.0).abs() < 1e-12);

    let outside = compare_segments(
        &[PresenceMatch {
            start: 50.0,
            end: 1100.0,
        }],
        &[GroundTruthMatch {
            start: 49.0,
            end: 1054.0,
        }],
        5.0,
    );
    assert_eq!(
        (
            outside.matched,
            outside.missed,
            outside.spurious,
            outside.max_boundary_error()
        ),
        (0, 1, 1, 0.0)
    );
}

#[test]
fn presence_mutation_hardening_boundaries() {
    // Tiny positive duration (< 1e-6) still emits t=0.0 because break checks `i > 0`.
    assert_eq!(grid_timestamps(1e-7, 4.0).unwrap(), vec![0.0]);

    // When m.start == stride (m.start - stride == 0.0, NOT < 0.0), start is refined rather than snapped to 0.0.
    let (refined, _) = detect_matches_by_presence_with(
        100.0,
        10.0,
        5.0,
        20.0,
        0.5,
        2,
        |t| {
            Ok(PresenceSample {
                time: t,
                state: if (10.0..=50.0).contains(&t) {
                    PresenceState::Present
                } else {
                    PresenceState::Absent
                },
                confidence: 1.0,
            })
        },
        |t| PresenceSample {
            time: t,
            state: if (8.0..=50.0).contains(&t) {
                PresenceState::Present
            } else {
                PresenceState::Absent
            },
            confidence: 1.0,
        },
    )
    .unwrap();
    assert_eq!(refined.len(), 1);
    assert!(
        (refined[0].start - 8.0).abs() <= 0.5,
        "expected refine near 8.0, got {}",
        refined[0].start
    );

    // compare_segments: start_err dominates and exact match has 0.0 error (kills `-` -> `/`);
    // equal worst-error tie keeps the first candidate (kills `<` -> `<=`).
    let exact = compare_segments(
        &[PresenceMatch {
            start: 100.0,
            end: 200.0,
        }],
        &[GroundTruthMatch {
            start: 100.0,
            end: 200.0,
        }],
        0.5,
    );
    assert_eq!((exact.matched, exact.missed, exact.spurious), (1, 0, 0));
    assert_eq!(exact.max_boundary_error(), 0.0);

    let tie = compare_segments(
        &[
            PresenceMatch {
                start: 102.0,
                end: 200.0,
            },
            PresenceMatch {
                start: 98.0,
                end: 200.0,
            },
        ],
        &[
            GroundTruthMatch {
                start: 100.0,
                end: 200.0,
            },
            GroundTruthMatch {
                start: 96.0,
                end: 200.0,
            },
        ],
        2.5,
    );
    // First GT (100..200) has error 2.0 to BOTH candidates; first-wins consumes 102..200,
    // leaving 98..200 free to match second GT (96..200, error 2.0 <= 2.5).
    // Replacing `<` with `<=` would consume 98..200 first and leave 102..200 (err 6.0 > 2.5) unmatched.
    assert_eq!((tie.matched, tie.missed, tie.spurious), (2, 0, 0));
}

proptest! {
    #[test]
    fn prop_refine_boundary_brackets_step_within_tol(
        lo in 0.0f64..100.0,
        span in 1.0f64..50.0,
        frac in 0.05f64..0.95,
    ) {
        let hi = lo + span;
        let cut = lo + span * frac;
        let got = refine_boundary(lo, hi, 0.25, |t| t <= cut);
        prop_assert!((got - cut).abs() <= 0.25 + 1e-9);
    }

    #[test]
    fn prop_grid_timestamps_strictly_below_duration(dur in 0.1f64..500.0, stride in 0.5f64..20.0) {
        let ts = grid_timestamps(dur, stride).unwrap();
        prop_assert!(!ts.is_empty());
        prop_assert_eq!(ts[0], 0.0);
        for &t in ts.iter().skip(1) {
            prop_assert!(t < dur - 1e-6);
        }
    }
}
