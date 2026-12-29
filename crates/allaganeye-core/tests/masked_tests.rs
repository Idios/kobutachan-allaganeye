use std::sync::atomic::{AtomicUsize, Ordering};

use allaganeye_core::error::AllaganEyeError;
use allaganeye_core::video::capture_region::{CaptureRegion, ScorebarLocalization};
use allaganeye_core::video::detector::DetectOptions;
use allaganeye_core::video::detector_alg::{DetectionStats, MatchBoundary};
use allaganeye_core::video::frame_source::SyntheticFrameSource;
use allaganeye_core::video::masked::{
    detect_masked_fallback_with, plan_masked_region_timestamps, resolve_detect_region_with,
    resolve_masked_region_with, resolve_scorebar_anchor_with, validate_match_segments,
    validate_match_segments_with, MaskedFallbackDeps, OnAllDrop, ANCHOR_NUM_SAMPLES,
    STAGE0_NUM_SAMPLES,
};
use allaganeye_core::video::probe_state::{PresenceSample, PresenceState};
use allaganeye_core::video::scorebar_eval::{
    EMBLEM_RELATIVE_POSITIONS, SAMPLE_HEIGHT, SAMPLE_WIDTH, SCOREBAR_V2_PROBE_HEIGHT,
    SCOREBAR_V2_PROBE_WIDTH,
};
use proptest::prelude::*;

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

fn seg(start: f64, end: f64, kind: &str) -> MatchBoundary {
    MatchBoundary {
        start,
        end,
        match_type: kind.to_string(),
        post_match: None,
    }
}

#[test]
fn stage0_masked_region_and_scorebar_anchor_resolvers() {
    let bar = synth_scorebar_frame();
    let blank = vec![40u8; SCOREBAR_V2_PROBE_HEIGHT * SCOREBAR_V2_PROBE_WIDTH * 3];

    // Stage 0: hit -> band region with fallback_reason=None
    let mut calls = 0usize;
    let (reg, reason) = resolve_detect_region_with(1000.0, |_| {
        calls += 1;
        if calls <= 3 {
            Ok(Some(bar.clone()))
        } else {
            Ok(Some(blank.clone()))
        }
    });
    assert_eq!(calls, STAGE0_NUM_SAMPLES);
    assert!(!reg.is_full_frame());
    assert_eq!(reg.source, "band");
    assert_eq!(reason, None);

    // Stage 0: consensus miss -> FULL_FRAME + "consensus_miss"
    let (reg_miss, reason_miss) = resolve_detect_region_with(1000.0, |_| Ok(Some(blank.clone())));
    assert!(reg_miss.is_full_frame());
    assert_eq!(reason_miss.as_deref(), Some("consensus_miss"));

    // Stage 0: probe error -> FULL_FRAME + "anchor_error"
    let (reg_err, reason_err) = resolve_detect_region_with(1000.0, |_| {
        Err(AllaganEyeError::video_processing("ffmpeg failed"))
    });
    assert!(reg_err.is_full_frame());
    assert_eq!(reason_err.as_deref(), Some("anchor_error"));

    // resolve_scorebar_anchor_with: >= 5 confident hits resolves; error returns None; < 5 misses.
    let mut a_calls = 0usize;
    let anch = resolve_scorebar_anchor_with(1000.0, |_| {
        a_calls += 1;
        if a_calls <= 6 {
            Ok(Some(bar.clone()))
        } else if a_calls == 7 {
            Ok(None)
        } else {
            Ok(Some(blank.clone()))
        }
    });
    assert_eq!(a_calls, ANCHOR_NUM_SAMPLES);
    assert!(anch.is_some());
    assert!(resolve_scorebar_anchor_with(1000.0, |_| Ok(Some(blank.clone()))).is_none());
    assert!(
        resolve_scorebar_anchor_with(1000.0, |_| Err(AllaganEyeError::video_processing("boom")))
            .is_none()
    );

    // plan_masked_region_timestamps edge cases + resolve_masked_region_with mask-free detection.
    assert!(plan_masked_region_timestamps(0.0, None).is_empty());
    assert!(plan_masked_region_timestamps(f64::NAN, None).is_empty());
    assert!(
        resolve_masked_region_with(1000.0, Some(2), None, |_| Ok(None)).is_full_frame()
    );

    // Synthesize masked video: left 30% bright static overlay (200), right 70% alternates 100 / 5.
    let n_calls = AtomicUsize::new(0);
    let masked_reg = resolve_masked_region_with(1000.0, Some(2), None, |_| {
        let k = n_calls.fetch_add(1, Ordering::SeqCst);
        let mut img = vec![200u8; SAMPLE_HEIGHT * SAMPLE_WIDTH];
        let game_val = if k.is_multiple_of(2) { 100u8 } else { 5u8 };
        for y in 0..SAMPLE_HEIGHT {
            for x in (SAMPLE_WIDTH * 3 / 10)..SAMPLE_WIDTH {
                img[y * SAMPLE_WIDTH + x] = game_val;
            }
        }
        Ok(Some(img))
    });
    assert!(!masked_reg.is_full_frame());
    assert!(masked_reg.x >= 0.25 && masked_reg.w >= 0.6);
}

#[test]
fn layer2_validate_edge_chain_merge_quorum_boundary_and_production_source() {
    // Quorum exact boundary: 1/15 dropped, 2/15 kept; chain merge across 3 zero-gap segments
    // touching end edge turns merged type to "unknown".
    let segs = vec![
        seg(100.0, 200.0, "unknown"),   // 1 present -> dropped
        seg(300.0, 500.0, "unknown"),   // 2 present -> kept fl_match
        seg(500.005, 700.0, "unknown"), // zero-gap (< 0.01) + 2 present -> merged
        seg(700.005, 999.6, "unknown"), // zero-gap + touches edge (999.6 >= 1000 - 0.5) -> merged & "unknown"
    ];
    let mut stats = DetectionStats::default();
    let out = validate_match_segments_with(
        &segs,
        Some(2),
        Some(&mut stats),
        1000.0,
        OnAllDrop::Keep,
        |t| {
            let is_present = (110.0..118.0).contains(&t) // only k=1 hit in 100..200 -> 1 < 2 -> drop!
                || (310.0..330.0).contains(&t)           // k=1,2 in 300..500 -> 2 >= 2 -> keep!
                || (510.0..530.0).contains(&t)           // k=1,2 in 500..700 -> 2 >= 2 -> keep!
                || (710.0..740.0).contains(&t);          // k=1,2 in 700..999.6 -> 2 >= 2 -> keep!
            Ok(PresenceSample {
                time: t,
                state: if is_present {
                    PresenceState::Present
                } else {
                    PresenceState::Absent
                },
                confidence: 1.0,
            })
        },
    );
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].start, 300.0);
    assert_eq!(out[0].end, 999.6);
    assert_eq!(out[0].match_type, "unknown");
    assert_eq!(stats.masked_segments_dropped, Some(1));
    assert_eq!(stats.masked_l2_zero_gap_merges, Some(2));

    // Production validate_match_segments via SyntheticFrameSource (present, absent, None -> UNKNOWN).
    let bar = synth_scorebar_frame();
    let blank = vec![40u8; SCOREBAR_V2_PROBE_HEIGHT * SCOREBAR_V2_PROBE_WIDTH * 3];
    let anchor = ScorebarLocalization {
        x_left: 580,
        x_right: 1340,
        y_top: 0,
        y_bottom: 44,
        confidence: 0.9,
    };
    let src = SyntheticFrameSource::new().with_rgb_hires(move |t| {
        if (100.0..500.0).contains(&t) {
            Ok(Some(bar.clone()))
        } else if (600.0..900.0).contains(&t) {
            Ok(Some(blank.clone()))
        } else {
            Ok(None)
        }
    });
    let prod_out = validate_match_segments(
        &src,
        &[
            seg(100.0, 500.0, "unknown"),
            seg(600.0, 900.0, "unknown"),
            seg(950.0, 1100.0, "unknown"),
        ],
        &anchor,
        Some(2),
        None,
        1500.0,
        OnAllDrop::Keep,
    );
    assert_eq!(prod_out.len(), 2);
    assert_eq!(prod_out[0].match_type, "fl_match");
    assert_eq!(prod_out[1].match_type, "unknown"); // all-UNKNOWN conservative keep
}

#[test]
fn detect_masked_fallback_full_pipeline_and_gpu_fallback() {
    let mut opts = DetectOptions::new("dummy.mkv");
    opts.duration_hint = Some(1000.0);
    opts.sample_interval = 1.0;
    opts.min_match_duration = 200.0;
    opts.min_blackout_duration = 3.0;
    opts.use_gpu = true;
    opts.src_resolution = Some((1920, 1080));
    opts.workers = Some(1);

    // 1. No mask-free region (FULL_FRAME) -> returns None.
    let full_deps = MaskedFallbackDeps {
        region_resolver: Some(&|_, _, _| CaptureRegion::full_frame()),
        ..Default::default()
    };
    assert!(detect_masked_fallback_with(&opts, &[], None, &full_deps).is_none());

    // 2. Mask-free region found, GPU fails -> CPU fallback, Pass 2 + scorebar + Layer 2 -> fl_match.
    let bar = synth_scorebar_frame();
    let blank = vec![40u8; SCOREBAR_V2_PROBE_HEIGHT * SCOREBAR_V2_PROBE_WIDTH * 3];
    let anchor = ScorebarLocalization {
        x_left: 580,
        x_right: 1340,
        y_top: 0,
        y_bottom: 44,
        confidence: 0.9,
    };
    let mask_region = CaptureRegion {
        x: 0.3,
        y: 0.0,
        w: 0.7,
        h: 1.0,
        confidence: 1.0,
        source: "mask_free".to_string(),
    };
    let src = SyntheticFrameSource::new()
        .with_gray(|t| {
            // Blackout windows at [100..=106] and [600..=606]; game elsewhere.
            let dark = (100.0..=106.0).contains(&t) || (600.0..=606.0).contains(&t);
            Ok(Some(vec![if dark { 5u8 } else { 100u8 }; SAMPLE_HEIGHT * SAMPLE_WIDTH]))
        })
        .with_rgb_hires(move |t| {
            if (107.0..600.0).contains(&t) {
                Ok(Some(bar.clone()))
            } else {
                Ok(Some(blank.clone()))
            }
        });
    let cpu_scan = |cpu_opts: &allaganeye_core::video::detector::CpuScanOptions,
                    _: Option<&mut dyn FnMut(usize, usize, usize)>| {
        assert!(!cpu_opts.region.is_full_frame());
        let mut out = Vec::new();
        for t in 0..1000 {
            let tf = t as f64;
            let b = if (100..=106).contains(&t) || (600..=606).contains(&t) {
                5.0
            } else {
                100.0
            };
            out.push((tf, b));
        }
        Ok(out)
    };
    let gpu_fail = |_: &allaganeye_core::video::gpu_detector::GpuScanOptions,
                    _: &mut allaganeye_core::video::gpu_detector::GpuScanCallbacks<'_>| {
        Err(AllaganEyeError::video_processing("nvdec unavailable"))
    };
    let reg_res = |_: f64, _: Option<usize>, _: Option<&[(f64, f64)]>| mask_region.clone();
    let anch_res = |_: f64| Some(anchor);
    let deps = MaskedFallbackDeps {
        frame_source: Some(&src),
        region_resolver: Some(&reg_res),
        anchor_resolver: Some(&anch_res),
        gpu_scanner: Some(&gpu_fail),
        cpu_scanner: Some(&cpu_scan),
        scorebar_localizer: None,
        cancel: None,
    };
    let mut stats = DetectionStats::default();
    let (segs, resolved_reg) =
        detect_masked_fallback_with(&opts, &[(100.0, 20.0)], Some(&mut stats), &deps)
            .expect("masked fallback succeeds");
    assert_eq!(resolved_reg, mask_region);
    assert_eq!(segs.len(), 1);
    assert_eq!(segs[0].match_type, "fl_match");
    assert!(segs[0].start >= 100.0 && segs[0].end <= 606.0);
    assert_eq!(stats.filter_unknown, Some(0));
    assert_eq!(stats.masked_segments_dropped, Some(1)); // trailing [603..1000] dropped by Layer 2
}

#[test]
fn masked_mutation_hardening_boundaries() {
    // Empty brightness hint falls back to 48 even samples (not 32).
    assert_eq!(plan_masked_region_timestamps(1000.0, Some(&[])).len(), 48);

    // Exactly 1 valid frame -> FULL_FRAME; 2 valid alternating masked frames -> non-full-frame.
    let one_frame = AtomicUsize::new(0);
    assert!(resolve_masked_region_with(1000.0, Some(1), None, |_| {
        if one_frame.fetch_add(1, Ordering::SeqCst) == 0 {
            Ok(Some(vec![100u8; SAMPLE_HEIGHT * SAMPLE_WIDTH]))
        } else {
            Ok(None)
        }
    })
    .is_full_frame());

    let two_frames = AtomicUsize::new(0);
    let reg2 = resolve_masked_region_with(1000.0, Some(1), None, |_| {
        let k = two_frames.fetch_add(1, Ordering::SeqCst);
        if k >= 2 {
            return Ok(None);
        }
        let mut img = vec![200u8; SAMPLE_HEIGHT * SAMPLE_WIDTH];
        let v = if k == 0 { 100u8 } else { 5u8 };
        for y in 0..SAMPLE_HEIGHT {
            for x in (SAMPLE_WIDTH * 3 / 10)..SAMPLE_WIDTH {
                img[y * SAMPLE_WIDTH + x] = v;
            }
        }
        Ok(Some(img))
    });
    assert!(!reg2.is_full_frame());

    // validate_match_segments_with: duration_hint == 0.0 disables edge preservation;
    // ZERO_GAP_EPS == 0.01 does NOT merge; dropped_count == 0 keeps masked_segments_dropped = None.
    let mut st0 = DetectionStats::default();
    let no_edge_check = validate_match_segments_with(
        &[seg(0.0, 400.0, "unknown"), seg(400.02, 800.0, "unknown")],
        Some(1),
        Some(&mut st0),
        0.0,
        OnAllDrop::Keep,
        |t| {
            Ok(PresenceSample {
                time: t,
                state: PresenceState::Present,
                confidence: 1.0,
            })
        },
    );
    assert_eq!(no_edge_check.len(), 2);
    assert_eq!(no_edge_check[0].match_type, "fl_match");
    assert_eq!(st0.masked_segments_dropped, None);
    assert_eq!(st0.masked_l2_zero_gap_merges, None);

    // Non-edge [600..999] with duration=1000 is re-typed to fl_match (kills duration - EDGE_EPS -> + or /).
    let non_edge_end = validate_match_segments_with(
        &[seg(600.0, 999.0, "unknown")],
        Some(1),
        None,
        1000.0,
        OnAllDrop::Keep,
        |t| {
            Ok(PresenceSample {
                time: t,
                state: PresenceState::Present,
                confidence: 1.0,
            })
        },
    );
    assert_eq!(non_edge_end[0].match_type, "fl_match");

    // detect_masked_fallback_with: duration_hint=0 -> None; non-VideoProcessing GPU err -> None;
    // brightness_results non-empty forwarded as Some; Pass 1 upper margin (15 + 2 = 17) catches b=16.0.
    let mut opts0 = DetectOptions::new("dummy.mkv");
    opts0.duration_hint = Some(0.0);
    assert!(detect_masked_fallback_with(&opts0, &[], None, &MaskedFallbackDeps::default()).is_none());

    let mask_region = CaptureRegion {
        x: 0.3,
        y: 0.0,
        w: 0.7,
        h: 1.0,
        confidence: 1.0,
        source: "mask_free".to_string(),
    };
    let mut opts_gpu = DetectOptions::new("dummy.mkv");
    opts_gpu.duration_hint = Some(1000.0);
    opts_gpu.use_gpu = true;
    let saw_hint = AtomicUsize::new(0);
    let reg_cb = |_: f64, _: Option<usize>, h: Option<&[(f64, f64)]>| {
        if h.is_some() {
            saw_hint.fetch_add(1, Ordering::SeqCst);
        }
        mask_region.clone()
    };
    let gpu_cfg_err = |_: &allaganeye_core::video::gpu_detector::GpuScanOptions,
                       _: &mut allaganeye_core::video::gpu_detector::GpuScanCallbacks<'_>| {
        Err(AllaganEyeError::config_validation("bad gpu config"))
    };
    let deps_cfg_err = MaskedFallbackDeps {
        region_resolver: Some(&reg_cb),
        gpu_scanner: Some(&gpu_cfg_err),
        cpu_scanner: Some(&|_, _| unreachable!("non-VideoProcessing must not fallback to CPU")),
        ..Default::default()
    };
    assert!(detect_masked_fallback_with(&opts_gpu, &[(10.0, 20.0)], None, &deps_cfg_err).is_none());
    assert_eq!(saw_hint.load(Ordering::SeqCst), 1);

    // Pass 1 upper hysteresis margin: b=16.0 (< 15.0 + 2.0) detected as blackout when b=17.0 is not.
    let mut opts_hyst = DetectOptions::new("dummy.mkv");
    opts_hyst.duration_hint = Some(600.0);
    opts_hyst.sample_interval = 1.0;
    opts_hyst.blackout_threshold = 15.0;
    opts_hyst.min_match_duration = 100.0;
    opts_hyst.min_blackout_duration = 3.0;
    opts_hyst.src_resolution = None;
    opts_hyst.workers = Some(1);
    let src_hyst = SyntheticFrameSource::new().with_gray(|t| {
        let dark = (200.0..=205.0).contains(&t);
        Ok(Some(vec![if dark { 5u8 } else { 100u8 }; SAMPLE_HEIGHT * SAMPLE_WIDTH]))
    });
    let cpu_hyst = |_: &allaganeye_core::video::detector::CpuScanOptions,
                    _: Option<&mut dyn FnMut(usize, usize, usize)>| {
        Ok((0..600)
            .map(|t| {
                let b = if (200..=205).contains(&t) { 16.0 } else { 100.0 };
                (t as f64, b)
            })
            .collect())
    };
    let deps_hyst = MaskedFallbackDeps {
        frame_source: Some(&src_hyst),
        region_resolver: Some(&|_, _, _| mask_region.clone()),
        cpu_scanner: Some(&cpu_hyst),
        ..Default::default()
    };
    let (hyst_segs, _) =
        detect_masked_fallback_with(&opts_hyst, &[], None, &deps_hyst).expect("hyst ok");
    assert_eq!(hyst_segs.len(), 2);
}

proptest! {
    #[test]
    fn prop_plan_masked_timestamps_sorted_unique_and_bounded(
        dur in 10.0f64..5000.0,
        n_hint in 0usize..60,
    ) {
        let hint: Vec<(f64, f64)> = (0..n_hint)
            .map(|i| ((i as f64) * (dur / (n_hint.max(1) as f64)), ((i * 37) % 255) as f64))
            .collect();
        let ts = plan_masked_region_timestamps(dur, (!hint.is_empty()).then_some(hint.as_slice()));
        prop_assert!(!ts.is_empty());
        for w in ts.windows(2) {
            prop_assert!(w[0] < w[1]);
        }
        for &t in &ts {
            prop_assert!(t >= 0.0 && t < dur);
        }
    }
}
