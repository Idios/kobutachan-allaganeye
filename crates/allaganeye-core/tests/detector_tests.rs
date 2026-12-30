use std::collections::BTreeSet;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use allaganeye_core::error::{AllaganEyeError, ErrorKind};
use allaganeye_core::ffmpeg_path::{find_ffmpeg, find_ffprobe};
use allaganeye_core::video::capture_region::{CaptureRegion, RegionTimeline};
use allaganeye_core::video::detector::{
    decode_chunk_cpu, detect_match_boundaries, detect_match_boundaries_with_hooks,
    drop_pre_match_leading, flag_post_match_trailing, plan_cpu_chunks, plan_leading_probe_points,
    plan_refine_timestamps, plan_trailing_probe_points, probe_single_frame_brightness,
    refine_blackout_regions, scan_cpu, scan_cpu_with_runner, CpuChunkDecodeParams, CpuScanOptions,
    DetectCallbacks, DetectHooks, DetectOptions, CPU_CHUNK_CAP,
};
use allaganeye_core::video::detector_alg::{generate_timestamps, DetectionStats, MatchBoundary};
use allaganeye_core::video::frame_source::SyntheticFrameSource;
use allaganeye_core::video::gpu_detector::{GpuScanCallbacks, GpuScanOptions, GpuUsageStatus};
use allaganeye_core::video::probe::probe_video;
use allaganeye_core::video::probe_state::PresenceState;
use allaganeye_core::video::scorebar_eval::{
    EMBLEM_POSITIONS, FRAME_SIZE, SCOREBAR_V2_PROBE_HEIGHT, SCOREBAR_V2_PROBE_WIDTH,
};
use allaganeye_core::video::splitter::split_video;
use proptest::prelude::*;
use tempfile::TempDir;

const HI_BYTES: usize = SCOREBAR_V2_PROBE_WIDTH * SCOREBAR_V2_PROBE_HEIGHT * 3;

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

fn seg(start: f64, end: f64, match_type: &str) -> MatchBoundary {
    MatchBoundary {
        start,
        end,
        match_type: match_type.to_string(),
        post_match: None,
    }
}

#[test]
fn plan_and_scan_cpu_overlap_fill_and_cancellation() {
    let empty = plan_cpu_chunks(0.0, 1.0, 4).unwrap();
    assert_eq!(empty.num_chunks, 0);
    assert!(empty.chunks.is_empty());
    assert_eq!(plan_cpu_chunks(10.0, 1.0, 0).unwrap().num_chunks, 4);
    assert_eq!(plan_cpu_chunks(10.0, 1.0, 64).unwrap().num_chunks, CPU_CHUNK_CAP);

    let mut empty_opts = CpuScanOptions::new("v.mp4", 0.0, 1.0, 15.0);
    empty_opts.cpu_count_override = Some(4);
    assert!(scan_cpu_with_runner(&empty_opts, None::<&mut fn(usize, usize, usize)>, |_| {
        panic!("must not run")
    })
    .unwrap()
    .is_empty());

    // First-writer-wins on overlap, safety fill 255.0 for omitted timestamps, progress counts.
    let mut opts = CpuScanOptions::new("v.mp4", 10.0, 2.0, 15.0);
    opts.cpu_count_override = Some(2);
    opts.workers = Some(1);
    let mut prog = Vec::new();
    let mut cb = |c: usize, t: usize, bc: usize| prog.push((c, t, bc));
    let out = scan_cpu_with_runner(&opts, Some(&mut cb), |spec| {
        if spec.chunk_start == 0.0 {
            Ok(vec![(0.0, 10.0), (2.0, 15.0), (6.0, 100.0)])
        } else {
            // Overlapping t=6.0 attempts to overwrite with 5.0; t=8.0 omitted -> 255.0 fill.
            Ok(vec![(6.0, 5.0)])
        }
    })
    .unwrap();
    assert_eq!(out, vec![(0.0, 10.0), (2.0, 15.0), (4.0, 255.0), (6.0, 100.0), (8.0, 255.0)]);
    assert_eq!(prog, vec![(1, 5, 1), (2, 5, 1), (3, 5, 1)]);

    // Error propagates and cancels remaining chunks immediately.
    let mut fail_opts = CpuScanOptions::new("v.mp4", 100.0, 1.0, 15.0);
    fail_opts.cpu_count_override = Some(16);
    fail_opts.workers = Some(1);
    let calls = AtomicUsize::new(0);
    let err = scan_cpu_with_runner(&fail_opts, None::<&mut fn(usize, usize, usize)>, |_| {
        calls.fetch_add(1, Ordering::SeqCst);
        Err(AllaganEyeError::video_processing("vfr boom"))
    })
    .expect_err("error propagates");
    assert_eq!(err.message(), "vfr boom");
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    // Thin auto-discovery wrappers never panic on nonexistent video.
    let missing_video = Path::new("/nonexistent-dir-pr3-2d1/missing.mp4");
    let params = CpuChunkDecodeParams {
        video_path: missing_video,
        chunk_start: 0.0,
        chunk_end: 4.0,
        sample_interval: 2.0,
        chunk_timestamps: &[0.0, 2.0],
        source_fps_num: Some(30),
        source_fps_den: Some(1),
        source_fps: None,
        is_tail_chunk: true,
        region: CaptureRegion::full_frame(),
    };
    match decode_chunk_cpu(&params) {
        Ok(v) => assert_eq!(v, vec![(0.0, 255.0), (2.0, 255.0)]),
        Err(e) => assert_eq!(e.kind(), ErrorKind::VideoProcessing),
    }
    let mut scan_opts = CpuScanOptions::new(missing_video, 4.0, 2.0, 15.0);
    scan_opts.source_fps_num = Some(30);
    scan_opts.source_fps_den = Some(1);
    match scan_cpu(&scan_opts, None::<&mut fn(usize, usize, usize)>) {
        Ok(v) => assert_eq!(v, vec![(0.0, 255.0), (2.0, 255.0)]),
        Err(e) => assert_eq!(e.kind(), ErrorKind::VideoProcessing),
    }
}

#[test]
fn refine_and_trailing_edge_cases() {
    let region = CaptureRegion {
        x: 0.0,
        y: 0.0,
        w: 1.0,
        h: 0.5,
        confidence: 1.0,
        source: "band".into(),
    };
    let mut mixed = vec![0u8; FRAME_SIZE];
    mixed[FRAME_SIZE / 2..].fill(200);
    let mixed_copy = mixed.clone();
    let src = SyntheticFrameSource::new().with_gray(move |t| {
        if t == 1.0 {
            Ok(Some(mixed_copy.clone()))
        } else if t == 2.0 {
            Ok(None)
        } else {
            Err(AllaganEyeError::video_processing("err"))
        }
    });
    assert_eq!(probe_single_frame_brightness(&src, 1.0, &region), 0.0);
    assert_eq!(probe_single_frame_brightness(&src, 2.0, &region), 255.0);
    assert_eq!(probe_single_frame_brightness(&src, 3.0, &region), 255.0);

    let mut prog = Vec::new();
    {
        let mut cb = |d: usize, t: usize| prog.push((d, t));
        assert!(refine_blackout_regions(&src, &[], 15.0, 10.0, Some(1), &region, Some(&mut cb)).is_empty());
    }
    assert!(prog.is_empty());

    let fine_src = SyntheticFrameSource::new().with_gray(|t| {
        let b = if (1.0..=3.0).contains(&t) {
            5u8
        } else if t == 3.25 {
            15u8
        } else {
            100u8
        };
        Ok(Some(vec![b; FRAME_SIZE]))
    });
    let refined = {
        let mut cb = |d: usize, t: usize| prog.push((d, t));
        refine_blackout_regions(
            &fine_src,
            &[(1.5, 2.5)],
            15.0,
            10.0,
            Some(2),
            &CaptureRegion::full_frame(),
            Some(&mut cb),
        )
    };
    assert_eq!(refined, vec![(1.0, 3.0)]);
    assert_eq!(prog[0], (0, prog.last().unwrap().1));
    assert_eq!(prog.last().unwrap().0, prog.last().unwrap().1);

    // Trailing flag: guard clauses, hit True, probe None, all False.
    let false_src = SyntheticFrameSource::new().with_rgb_hires(|_| Ok(Some(V2_FALSE_FRAME.clone())));
    let mut st = DetectionStats::default();
    assert_eq!(flag_post_match_trailing(vec![seg(0.0, 1000.0, "unknown")], &false_src, 1000.0, 300.0, Some(&mut st))[0].post_match, None);
    assert_eq!(flag_post_match_trailing(vec![seg(0.0, 400.0, "fl_match"), seg(405.0, 1000.0, "fl_match")], &false_src, 1000.0, 300.0, Some(&mut st))[1].post_match, None);
    assert_eq!(flag_post_match_trailing(vec![seg(0.0, 400.0, "fl_match"), seg(405.0, 998.0, "unknown")], &false_src, 1000.0, 300.0, Some(&mut st))[1].post_match, None);
    assert_eq!(flag_post_match_trailing(vec![seg(0.0, 400.0, "fl_match"), seg(999.0, 1000.0, "unknown")], &false_src, 1000.0, 300.0, Some(&mut st))[1].post_match, None);
    assert!(st.filter_drops.is_none());

    let true_src = SyntheticFrameSource::new().with_rgb_hires(|_| Ok(Some(V2_TRUE_FRAME.clone())));
    assert_eq!(flag_post_match_trailing(vec![seg(0.0, 400.0, "fl_match"), seg(405.0, 1000.0, "unknown")], &true_src, 1000.0, 300.0, Some(&mut st))[1].post_match, None);
    let none_src = SyntheticFrameSource::new();
    assert_eq!(flag_post_match_trailing(vec![seg(0.0, 400.0, "fl_match"), seg(405.0, 1000.0, "unknown")], &none_src, 1000.0, 300.0, Some(&mut st))[1].post_match, None);

    let flagged = flag_post_match_trailing(vec![seg(0.0, 400.0, "fl_match"), seg(405.0, 1000.0, "unknown")], &false_src, 1000.0, 300.0, Some(&mut st));
    assert_eq!(flagged[1].post_match, Some(true));
    assert_eq!(st.filter_drops.unwrap().get("post_match_trailing"), Some(&1));
}

#[test]
fn leading_probe_points_and_drop_pre_match_leading_guards() {
    assert!(plan_leading_probe_points(10.0, 10.0, 300.0).is_empty());
    assert!(plan_leading_probe_points(10.0, 5.0, 300.0).is_empty());
    assert!(plan_leading_probe_points(f64::NAN, 10.0, 300.0).is_empty());
    assert!(plan_leading_probe_points(0.0, 10.0, 0.0).is_empty());
    assert!(plan_leading_probe_points(0.0, f64::from_bits(1), 300.0).is_empty());
    assert_eq!(plan_leading_probe_points(0.0, 2.0, 300.0), vec![1.0]);
    assert_eq!(plan_leading_probe_points(0.0, 2.5, 300.0), vec![1.25]);
    assert_eq!(plan_leading_probe_points(0.0, 10.0, 300.0), vec![1.0, 9.0]);

    // 22m lobby: step <= 150s -> 10 points; 3h lobby: max adjacent gap <= 150s.
    let lobby_22m = plan_leading_probe_points(0.0, 1325.0, 300.0);
    assert_eq!(lobby_22m.len(), 10);
    assert!(lobby_22m.windows(2).all(|w| w[0] < w[1] && w[1] - w[0] <= 150.0 + 1e-6));
    let lobby_3h = plan_leading_probe_points(0.0, 10800.0, 300.0);
    assert!(lobby_3h.len() >= 70);
    assert!(lobby_3h.windows(2).all(|w| w[0] < w[1] && w[1] - w[0] <= 150.0 + 1e-6));
    assert!(lobby_3h.iter().all(|&t| t > 0.0 && t < 10800.0));
    // Large finite timestamps terminate cleanly without looping forever.
    let large_pts = plan_leading_probe_points(1e18, 1e18 + 200.0, 300.0);
    assert!(!large_pts.is_empty() && large_pts.len() <= 3 && large_pts.windows(2).all(|w| w[0] < w[1]));

    let seg = |s: f64, e: f64, ty: &str| MatchBoundary {
        start: s,
        end: e,
        match_type: ty.into(),
        post_match: None,
    };
    let false_src = SyntheticFrameSource::new().with_rgb_hires(|_| Ok(Some(V2_FALSE_FRAME.clone())));
    let true_src = SyntheticFrameSource::new().with_rgb_hires(|_| Ok(Some(V2_TRUE_FRAME.clone())));
    let none_src = SyntheticFrameSource::new();
    let err_src = SyntheticFrameSource::new()
        .with_rgb_hires(|_| Err(AllaganEyeError::video_processing("decode failed")));
    let one_true_src = SyntheticFrameSource::new().with_rgb_hires(|t| {
        Ok(Some(if (t - 1.0).abs() < 1e-6 {
            V2_TRUE_FRAME.clone()
        } else {
            V2_FALSE_FRAME.clone()
        }))
    });

    // Guards: single segment, already fl_match, start >= 1.0 / < 0.0 / NaN, no subsequent fl_match.
    let mut st = DetectionStats {
        filter_unknown: Some(2),
        ..Default::default()
    };
    assert_eq!(drop_pre_match_leading(vec![seg(0.0, 1000.0, "unknown")], &false_src, 300.0, Some(&mut st)).len(), 1);
    assert_eq!(drop_pre_match_leading(vec![seg(0.0, 400.0, "fl_match"), seg(405.0, 1000.0, "fl_match")], &false_src, 300.0, Some(&mut st)).len(), 2);
    assert_eq!(drop_pre_match_leading(vec![seg(1.0, 400.0, "unknown"), seg(405.0, 1000.0, "fl_match")], &false_src, 300.0, Some(&mut st)).len(), 2);
    assert_eq!(drop_pre_match_leading(vec![seg(-0.5, 400.0, "unknown"), seg(405.0, 1000.0, "fl_match")], &false_src, 300.0, Some(&mut st)).len(), 2);
    assert_eq!(drop_pre_match_leading(vec![seg(f64::NAN, 400.0, "unknown"), seg(405.0, 1000.0, "fl_match")], &false_src, 300.0, Some(&mut st)).len(), 2);
    assert_eq!(drop_pre_match_leading(vec![seg(0.0, 400.0, "unknown"), seg(405.0, 1000.0, "unknown")], &false_src, 300.0, Some(&mut st)).len(), 2);
    assert!(st.filter_drops.is_none());
    assert_eq!(st.filter_unknown, Some(2));

    // Mid-match leading (all true or single true), None, and Err are preserved (fail-safe).
    let sample = vec![seg(0.0, 400.0, "unknown"), seg(405.0, 1000.0, "fl_match")];
    assert_eq!(drop_pre_match_leading(sample.clone(), &true_src, 300.0, Some(&mut st)).len(), 2);
    assert_eq!(drop_pre_match_leading(sample.clone(), &one_true_src, 300.0, Some(&mut st)).len(), 2);
    assert_eq!(drop_pre_match_leading(sample.clone(), &none_src, 300.0, Some(&mut st)).len(), 2);
    assert_eq!(drop_pre_match_leading(sample.clone(), &err_src, 300.0, Some(&mut st)).len(), 2);
    assert!(st.filter_drops.is_none());

    // Confirmed pre-match lobby before fl_match is dropped and stats updated.
    let dropped = drop_pre_match_leading(sample, &false_src, 300.0, Some(&mut st));
    assert_eq!(dropped.len(), 1);
    assert_eq!(dropped[0].match_type, "fl_match");
    assert_eq!(st.filter_drops.unwrap().get("pre_match_leading"), Some(&1));
    assert_eq!(st.filter_unknown, Some(1));

    // Pipeline integration: standard drops leading + flags trailing; keep_trailing keeps trailing;
    // masked fallback (returning None) keeps leading.
    let cpu = |_: &_, _: Option<&mut dyn FnMut(usize, usize, usize)>| {
        Ok(vec![(0.0, 100.0), (500.0, 10.0), (1000.0, 10.0), (1590.0, 100.0)])
    };
    let src = SyntheticFrameSource::new()
        .with_gray(|t| {
            let dark = (499.0..=502.0).contains(&t) || (999.0..=1002.0).contains(&t);
            Ok(Some(vec![if dark { 5u8 } else { 100u8 }; FRAME_SIZE]))
        })
        .with_rgb_hires(|t| {
            Ok(Some(if t > 502.0 && t < 999.0 { V2_TRUE_FRAME.clone() } else { V2_FALSE_FRAME.clone() }))
        });
    let no_masked = |_: &DetectOptions, _: &[(f64, f64)], _: Option<&mut DetectionStats>| None;
    let base_opts = || {
        let mut o = DetectOptions::new("v.mp4");
        o.duration_hint = Some(1600.0);
        o.sample_interval = 10.0;
        o.min_match_duration = 300.0;
        o.src_resolution = Some((1920, 1080));
        o
    };
    let hooks = DetectHooks {
        frame_source: Some(&src),
        cpu_scanner: Some(&cpu),
        masked_fallback: Some(&no_masked),
        ..DetectHooks::default()
    };
    let std_segs = detect_match_boundaries_with_hooks(&base_opts(), None, &mut DetectCallbacks::default(), &hooks).unwrap();
    assert_eq!(std_segs.len(), 2);
    assert_eq!(std_segs[0].match_type, "fl_match");
    assert_eq!(std_segs[1].post_match, Some(true));

    let mut kt_opts = base_opts();
    kt_opts.keep_trailing = true;
    let kt_segs = detect_match_boundaries_with_hooks(&kt_opts, None, &mut DetectCallbacks::default(), &hooks).unwrap();
    assert_eq!(kt_segs.len(), 2);
    assert_eq!(kt_segs[0].match_type, "fl_match");
    assert_eq!(kt_segs[1].post_match, None);

    let mut m_opts = base_opts();
    m_opts.masked = true;
    let m_segs = detect_match_boundaries_with_hooks(&m_opts, None, &mut DetectCallbacks::default(), &hooks).unwrap();
    assert_eq!(m_segs.len(), 3);
    assert_eq!(m_segs[0].match_type, "unknown");
}

proptest! {
    #[test]
    fn cpu_plan_covers_grid_and_refine_trailing_bounds(
        duration in 1.0f64..500.0,
        interval in 0.5f64..5.0,
        cpu in 0usize..64,
    ) {
        let plan = plan_cpu_chunks(duration, interval, cpu).unwrap();
        let grid = generate_timestamps(duration, interval).unwrap();
        prop_assert!((1..=CPU_CHUNK_CAP).contains(&plan.num_chunks));
        let covered: BTreeSet<u64> = plan.chunks.iter().flat_map(|c| c.chunk_timestamps.iter().map(|t| t.to_bits())).collect();
        for t in grid {
            prop_assert!(covered.contains(&t.to_bits()));
        }
        let refined = plan_refine_timestamps(&[(duration * 0.2, duration * 0.3)], duration);
        for w in refined.windows(2) {
            prop_assert!(w[0] < w[1]);
        }
        for &t in &refined {
            prop_assert!(t >= 0.0 && t <= duration);
        }
        if duration > 2.0 {
            let pts = plan_trailing_probe_points(0.0, duration, 300.0);
            for &p in &pts {
                prop_assert!(p > 0.0 && p < duration);
            }
        }
    }
}

#[cfg(unix)]
mod unix_subprocess_tests {
    use super::*;
    use allaganeye_core::video::detector::{
        decode_chunk_cpu_with_bin, decode_chunk_cpu_with_bin_and_deadline, scan_cpu_with_bin,
    };
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::time::Duration;

    fn write_script(dir: &Path, name: &str, body: &str) -> PathBuf {
        let path = dir.join(name);
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        let mut perms = fs::metadata(&path).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&path, perms).unwrap();
        path
    }

    fn cpu_params<'a>(ts: &'a [f64], is_tail: bool) -> CpuChunkDecodeParams<'a> {
        CpuChunkDecodeParams {
            video_path: Path::new("v.mp4"),
            chunk_start: 0.0,
            chunk_end: 10.0,
            sample_interval: 1.0,
            chunk_timestamps: ts,
            source_fps_num: Some(60),
            source_fps_den: Some(1),
            source_fps: None,
            is_tail_chunk: is_tail,
            region: CaptureRegion::full_frame(),
        }
    }

    #[test]
    fn decode_chunk_cpu_and_scan_with_bin_contracts() {
        let dir = TempDir::new().unwrap();
        let missing = Path::new("/nonexistent-dir-pr3-2d1/missing-ffmpeg");
        assert!(decode_chunk_cpu_with_bin(&cpu_params(&[], false), missing).unwrap().is_empty());
        assert!(decode_chunk_cpu_with_bin(&cpu_params(&[0.0, 1.0], false), missing)
            .unwrap_err()
            .message()
            .contains("ffmpeg not found"));

        let data = dir.path().join("two.bin");
        let mut raw = vec![100u8; FRAME_SIZE * 2];
        raw[FRAME_SIZE..].fill(5);
        fs::write(&data, &raw).unwrap();
        let ok_sh = write_script(dir.path(), "ok.sh", &format!("cat '{}'", data.display()));
        assert_eq!(
            decode_chunk_cpu_with_bin(&cpu_params(&[0.0, 1.0], false), &ok_sh).unwrap(),
            vec![(0.0, 100.0), (1.0, 5.0)]
        );

        let mut scan_opts = CpuScanOptions::new("v.mp4", 4.0, 2.0, 15.0);
        scan_opts.source_fps_num = Some(30);
        scan_opts.source_fps_den = Some(1);
        scan_opts.cpu_count_override = Some(1);
        assert_eq!(
            scan_cpu_with_bin(&scan_opts, &ok_sh, None::<&mut fn(usize, usize, usize)>).unwrap(),
            vec![(0.0, 100.0), (2.0, 5.0)]
        );

        let fail_sh = write_script(dir.path(), "fail.sh", &format!("cat '{}'\nexit 1", data.display()));
        assert_eq!(
            decode_chunk_cpu_with_bin(&cpu_params(&[0.0, 1.0], false), &fail_sh).unwrap(),
            vec![(0.0, 255.0), (1.0, 255.0)]
        );

        let vfr_grid: Vec<f64> = (0..100).map(|i| i as f64).collect();
        let empty_sh = write_script(dir.path(), "empty.sh", "exit 0");
        assert!(decode_chunk_cpu_with_bin(&cpu_params(&vfr_grid, false), &empty_sh)
            .unwrap_err()
            .message()
            .contains("Dynamic VFR"));

        let stall_sh = write_script(dir.path(), "stall.sh", "exec sleep 5");
        assert_eq!(
            decode_chunk_cpu_with_bin_and_deadline(&cpu_params(&[0.0, 1.0], false), &stall_sh, Some(Duration::from_millis(80))).unwrap(),
            vec![(0.0, 255.0), (1.0, 255.0)]
        );

        let linger_sh = write_script(dir.path(), "linger.sh", &format!("cat '{}'\nexec 1>&-\nexec sleep 5", data.display()));
        assert_eq!(
            decode_chunk_cpu_with_bin_and_deadline(&cpu_params(&[0.0, 1.0], false), &linger_sh, Some(Duration::from_millis(120))).unwrap(),
            vec![(0.0, 255.0), (1.0, 255.0)]
        );

        let non_exec = dir.path().join("noexec.sh");
        fs::write(&non_exec, "#!/bin/sh\nexit 0\n").unwrap();
        let mut perms = fs::metadata(&non_exec).unwrap().permissions();
        perms.set_mode(0o644);
        fs::set_permissions(&non_exec, perms).unwrap();
        assert!(decode_chunk_cpu_with_bin(&cpu_params(&[0.0, 1.0], false), &non_exec)
            .unwrap_err()
            .message()
            .contains("CPU decode v2 failed to spawn"));
    }
}

#[test]
fn detect_match_boundaries_gpu_fallback_obs_vtuber_and_masked_hooks() {
    // Invalid duration_hint rejected.
    for bad in [None, Some(0.0), Some(-5.0), Some(f64::NAN), Some(f64::INFINITY)] {
        let mut opts = DetectOptions::new("v.mp4");
        opts.duration_hint = bad;
        let err =
            detect_match_boundaries(&opts, None, &mut DetectCallbacks::default()).expect_err("bad dur");
        assert_eq!(err.kind(), ErrorKind::VideoProcessing);
    }

    // TestGpuFallbackIntegration::test_fallback_to_cpu (49/49 of test_gpu_detector.py).
    let mut gpu_opts = DetectOptions::new("v.mp4");
    gpu_opts.duration_hint = Some(300.0);
    gpu_opts.min_match_duration = 100.0;
    gpu_opts.use_gpu = true;
    let gpu_calls = Arc::new(AtomicUsize::new(0));
    let cpu_calls = Arc::new(AtomicUsize::new(0));
    let gc = Arc::clone(&gpu_calls);
    let cc = Arc::clone(&cpu_calls);
    let gpu_fail = move |_: &GpuScanOptions, _: &mut GpuScanCallbacks<'_>| {
        gc.fetch_add(1, Ordering::SeqCst);
        Err(AllaganEyeError::video_processing("GPU failed"))
    };
    let cpu_ok = move |_: &_, _: Option<&mut dyn FnMut(usize, usize, usize)>| {
        cc.fetch_add(1, Ordering::SeqCst);
        Ok(vec![(0.0, 128.0), (100.0, 128.0), (200.0, 128.0)])
    };
    let hooks = DetectHooks {
        frame_source: Some(&SyntheticFrameSource::new()),
        gpu_scanner: Some(&gpu_fail),
        cpu_scanner: Some(&cpu_ok),
        ..DetectHooks::default()
    };
    let mut st = DetectionStats::default();
    let res = detect_match_boundaries_with_hooks(
        &gpu_opts,
        Some(&mut st),
        &mut DetectCallbacks::default(),
        &hooks,
    )
    .unwrap();
    assert_eq!(gpu_calls.load(Ordering::SeqCst), 1);
    assert_eq!(cpu_calls.load(Ordering::SeqCst), 1);
    assert_eq!(st.mode.as_deref(), Some("CPU (GPU fallback)"));
    assert_eq!(res.len(), 1);

    // Non-VideoProcessing GPU error propagates without CPU fallback.
    let gpu_cfg = |_: &GpuScanOptions, _: &mut GpuScanCallbacks<'_>| {
        Err(AllaganEyeError::config_validation("bad gpu"))
    };
    let cfg_hooks = DetectHooks {
        gpu_scanner: Some(&gpu_cfg),
        ..DetectHooks::default()
    };
    assert_eq!(
        detect_match_boundaries_with_hooks(
            &gpu_opts,
            None,
            &mut DetectCallbacks::default(),
            &cfg_hooks
        )
        .unwrap_err()
        .kind(),
        ErrorKind::ConfigValidation
    );

    // Full OBS pipeline: hysteresis (+2.0), Pass 2, scorebar filter, trailing flag vs keep_trailing.
    let mut obs_opts = DetectOptions::new("v.mp4");
    obs_opts.duration_hint = Some(1000.0);
    obs_opts.sample_interval = 10.0;
    obs_opts.min_match_duration = 300.0;
    obs_opts.src_resolution = Some((1920, 1080));
    let obs_cpu = |_: &_, _: Option<&mut dyn FnMut(usize, usize, usize)>| {
        Ok(vec![
            (0.0, 100.0),
            (100.0, 100.0),
            (500.0, 16.0),
            (510.0, 100.0),
            (990.0, 100.0),
        ])
    };
    let obs_src = SyntheticFrameSource::new()
        .with_gray(|t| {
            Ok(Some(vec![
                if (499.0..=502.0).contains(&t) {
                    5u8
                } else {
                    100u8
                };
                FRAME_SIZE
            ]))
        })
        .with_rgb_hires(|t| {
            // Blackout [499, 502] has scorebar pre=True, post=False -> match_boundary; trailing probes False.
            if t < 499.0 {
                Ok(Some(V2_TRUE_FRAME.clone()))
            } else {
                Ok(Some(V2_FALSE_FRAME.clone()))
            }
        });
    let mut seen_brightness = 0usize;
    let mut seen_region: Option<RegionTimeline> = None;
    let mut refine_calls = 0usize;
    let mut sb_calls = 0usize;
    let mut b_cb = |r: &[(f64, f64)]| seen_brightness = r.len();
    let mut r_cb = |rt: &RegionTimeline| seen_region = Some(rt.clone());
    let mut rp_cb = |_: usize, _: usize| refine_calls += 1;
    let mut sp_cb = |_: usize, _: usize| sb_calls += 1;
    let mut cbs = DetectCallbacks {
        brightness: Some(&mut b_cb),
        region: Some(&mut r_cb),
        refine_progress: Some(&mut rp_cb),
        scorebar_progress: Some(&mut sp_cb),
        ..DetectCallbacks::default()
    };
    let obs_hooks = DetectHooks {
        frame_source: Some(&obs_src),
        cpu_scanner: Some(&obs_cpu),
        ..DetectHooks::default()
    };
    let mut obs_stats = DetectionStats::default();
    let obs_segs =
        detect_match_boundaries_with_hooks(&obs_opts, Some(&mut obs_stats), &mut cbs, &obs_hooks)
            .unwrap();
    assert_eq!(seen_brightness, 5);
    assert_eq!(seen_region.unwrap().coarse, CaptureRegion::full_frame());
    assert!(refine_calls > 0 && sb_calls == 1);
    assert_eq!(obs_stats.mode.as_deref(), Some("CPU"));
    assert_eq!(obs_stats.pass1_samples, Some(5));
    assert_eq!(obs_stats.pass1_blackout_frames, Some(0));
    assert_eq!(obs_stats.pass2_regions, Some(1));
    assert_eq!(obs_segs.len(), 2);
    assert_eq!(obs_segs[1].post_match, Some(true));

    obs_opts.keep_trailing = true;
    let kept = detect_match_boundaries_with_hooks(
        &obs_opts,
        None,
        &mut DetectCallbacks::default(),
        &obs_hooks,
    )
    .unwrap();
    assert_eq!(kept[1].post_match, None);

    // VTuber timeline short-circuit forwards progress_callback and emits region timeline.
    let band = CaptureRegion {
        x: 0.1,
        y: 0.1,
        w: 0.8,
        h: 0.8,
        confidence: 0.9,
        source: "band".into(),
    };
    let band_tl = RegionTimeline {
        coarse: band.clone(),
        segments: vec![],
        fallback_reason: None,
    };
    let tl_hit = |_: &DetectOptions,
                  prog: Option<&mut dyn FnMut(usize, usize, usize)>,
                  _: Option<&mut DetectionStats>| {
        if let Some(cb) = prog {
            cb(3, 5, 1);
        }
        Some((vec![seg(10.0, 400.0, "fl_match")], band_tl.clone()))
    };
    let mut vt_opts = obs_opts.clone();
    vt_opts.vtuber = true;
    vt_opts.keep_trailing = false;
    let mut vt_prog = Vec::new();
    let mut vt_reg = None;
    let mut vt_p_cb = |c: usize, t: usize, b: usize| vt_prog.push((c, t, b));
    let mut vt_r_cb = |rt: &RegionTimeline| vt_reg = Some(rt.clone());
    let mut vt_cbs = DetectCallbacks {
        progress: Some(&mut vt_p_cb),
        region: Some(&mut vt_r_cb),
        ..DetectCallbacks::default()
    };
    let vt_hooks = DetectHooks {
        vtuber_timeline: Some(&tl_hit),
        ..DetectHooks::default()
    };
    let vt_out =
        detect_match_boundaries_with_hooks(&vt_opts, None, &mut vt_cbs, &vt_hooks).unwrap();
    assert_eq!(vt_out.len(), 1);
    assert_eq!(vt_prog, vec![(3, 5, 1)]);
    assert_eq!(vt_reg.unwrap().coarse.source, "band");

    // Masked fallback trigger (0 blackouts) and callback firing.
    let no_dark = |_: &_, _: Option<&mut dyn FnMut(usize, usize, usize)>| Ok(vec![(0.0, 100.0)]);
    let mf_hit = |_: &DetectOptions, _: &[(f64, f64)], _: Option<&mut DetectionStats>| {
        Some((vec![seg(0.0, 500.0, "fl_match")], band.clone()))
    };
    let mut mf_fired = false;
    let mut mf_reg = None;
    let mut mf_cb = || mf_fired = true;
    let mut mf_r_cb = |rt: &RegionTimeline| mf_reg = Some(rt.clone());
    let mut mf_cbs = DetectCallbacks {
        masked_fallback: Some(&mut mf_cb),
        region: Some(&mut mf_r_cb),
        ..DetectCallbacks::default()
    };
    let mf_hooks = DetectHooks {
        cpu_scanner: Some(&no_dark),
        masked_fallback: Some(&mf_hit),
        ..DetectHooks::default()
    };
    let mf_out =
        detect_match_boundaries_with_hooks(&obs_opts, None, &mut mf_cbs, &mf_hooks).unwrap();
    assert!(mf_fired);
    assert_eq!(mf_reg.unwrap().coarse.source, "band");
    assert_eq!(mf_out.len(), 1);

    // GPU success mode label.
    let gpu_ok = |_: &GpuScanOptions, _: &mut GpuScanCallbacks<'_>| {
        Ok(vec![(0.0, 128.0), (100.0, 128.0)])
    };
    let mut g_stats = DetectionStats::default();
    let g_hooks = DetectHooks {
        gpu_scanner: Some(&gpu_ok),
        frame_source: Some(&SyntheticFrameSource::new()),
        ..DetectHooks::default()
    };
    detect_match_boundaries_with_hooks(
        &gpu_opts,
        Some(&mut g_stats),
        &mut DetectCallbacks::default(),
        &g_hooks,
    )
    .unwrap();
    assert_eq!(g_stats.mode.as_deref(), Some("GPU"));
}

#[test]
fn detect_match_boundaries_forwards_all_gpu_callbacks() {
    let mut opts = DetectOptions::new("v.mp4");
    opts.duration_hint = Some(300.0);
    opts.min_match_duration = 100.0;
    opts.use_gpu = true;

    let sample_status = GpuUsageStatus::Active {
        decoder: "h264_cuvid".into(),
    };
    let status_for_hook = sample_status.clone();
    let gpu_hook = move |_: &GpuScanOptions, cbs: &mut GpuScanCallbacks<'_>| {
        if let Some(cb) = cbs.progress.as_deref_mut() {
            cb(2, 10, 1);
        }
        if let Some(cb) = cbs.chunk_progress.as_deref_mut() {
            cb(1, 2, 4.5);
        }
        if let Some(cb) = cbs.chunk_dispatch.as_deref_mut() {
            cb(2);
        }
        if let Some(cb) = cbs.gpu_usage.as_deref_mut() {
            cb(&status_for_hook);
        }
        if let Some(cb) = cbs.boundary_drop.as_deref_mut() {
            cb(1, 5, 3);
        }
        Ok(vec![(0.0, 128.0), (100.0, 128.0)])
    };

    let mut seen_p = Vec::new();
    let mut seen_cp = Vec::new();
    let mut seen_cd = Vec::new();
    let mut seen_gu = Vec::new();
    let mut seen_bd = Vec::new();
    {
        let mut p_cb = |c, t, b| seen_p.push((c, t, b));
        let mut cp_cb = |d, t, eta| seen_cp.push((d, t, eta));
        let mut cd_cb = |n| seen_cd.push(n);
        let mut gu_cb = |s: &GpuUsageStatus| seen_gu.push(s.clone());
        let mut bd_cb = |c, t, d| seen_bd.push((c, t, d));
        let mut cbs = DetectCallbacks {
            progress: Some(&mut p_cb),
            chunk_progress: Some(&mut cp_cb),
            chunk_dispatch: Some(&mut cd_cb),
            gpu_usage: Some(&mut gu_cb),
            boundary_drop: Some(&mut bd_cb),
            ..DetectCallbacks::default()
        };
        let hooks = DetectHooks {
            gpu_scanner: Some(&gpu_hook),
            frame_source: Some(&SyntheticFrameSource::new()),
            ..DetectHooks::default()
        };
        detect_match_boundaries_with_hooks(&opts, None, &mut cbs, &hooks).unwrap();
    }
    assert_eq!(seen_p, vec![(2, 10, 1)]);
    assert_eq!(seen_cp, vec![(1, 2, 4.5)]);
    assert_eq!(seen_cd, vec![2]);
    assert_eq!(seen_gu, vec![sample_status]);
    assert_eq!(seen_bd, vec![(1, 5, 3)]);
}

#[test]
fn detect_match_boundaries_threshold_hysteresis_and_borderline_refinement() {
    // Pass 1 strict count (< blackout_threshold) vs hysteresis (< blackout_threshold + 2.0).
    let mut opts = DetectOptions::new("v.mp4");
    opts.duration_hint = Some(1000.0);
    opts.sample_interval = 10.0;
    opts.blackout_threshold = 15.0;
    opts.min_match_duration = 300.0;
    let cpu_boundary = |_: &_, _: Option<&mut dyn FnMut(usize, usize, usize)>| {
        Ok(vec![
            (0.0, 100.0),
            (100.0, 14.0),
            (150.0, 13.0),
            (200.0, 15.0),
            (300.0, 16.0),
            (990.0, 100.0),
        ])
    };
    let dark_src = SyntheticFrameSource::new().with_gray(|t| {
        let b = if (99.0..=101.0).contains(&t)
            || (199.0..=201.0).contains(&t)
            || (299.0..=301.0).contains(&t)
        {
            5u8
        } else {
            100u8
        };
        Ok(Some(vec![b; FRAME_SIZE]))
    });
    let mut st = DetectionStats::default();
    let hooks = DetectHooks {
        frame_source: Some(&dark_src),
        cpu_scanner: Some(&cpu_boundary),
        ..DetectHooks::default()
    };
    detect_match_boundaries_with_hooks(&opts, Some(&mut st), &mut DetectCallbacks::default(), &hooks)
        .unwrap();
    assert_eq!(st.pass1_blackout_frames, Some(2));
    assert_eq!(st.pass2_regions, Some(3));

    // blackout_threshold = 54.0 -> pass1_threshold = 56.0 (> TRANSITION_THRESHOLD = 55.0):
    // 55.0 enters blackout_times; 56.0 does NOT (kills < -> <= and + -> -/* on pass1_threshold).
    let mut hyst_opts = opts.clone();
    hyst_opts.blackout_threshold = 54.0;
    let hyst_cpu = |_: &_, _: Option<&mut dyn FnMut(usize, usize, usize)>| {
        Ok(vec![
            (0.0, 100.0),
            (200.0, 56.0),
            (500.0, 55.0),
            (990.0, 100.0),
        ])
    };
    let hyst_src = SyntheticFrameSource::new().with_gray(|t| {
        let b = if (199.0..=202.0).contains(&t) || (499.0..=502.0).contains(&t) {
            5u8
        } else {
            100u8
        };
        Ok(Some(vec![b; FRAME_SIZE]))
    });
    let mut hyst_st = DetectionStats::default();
    let hyst_hooks = DetectHooks {
        frame_source: Some(&hyst_src),
        cpu_scanner: Some(&hyst_cpu),
        ..DetectHooks::default()
    };
    detect_match_boundaries_with_hooks(
        &hyst_opts,
        Some(&mut hyst_st),
        &mut DetectCallbacks::default(),
        &hyst_hooks,
    )
    .unwrap();
    assert_eq!(hyst_st.pass1_blackout_frames, Some(0));
    assert_eq!(hyst_st.pass2_regions, Some(1));

    // Borderline pseudo-region: 0 frames < 17.0, single frame at 30.0 triggers Pass 2 [495, 505].
    let border_cpu = |_: &_, _: Option<&mut dyn FnMut(usize, usize, usize)>| {
        Ok(vec![(0.0, 100.0), (500.0, 30.0), (990.0, 100.0)])
    };
    let border_src = SyntheticFrameSource::new().with_gray(|t| {
        Ok(Some(vec![
            if (499.0..=502.0).contains(&t) {
                5u8
            } else {
                100u8
            };
            FRAME_SIZE
        ]))
    });
    let mut border_st = DetectionStats::default();
    let border_hooks = DetectHooks {
        frame_source: Some(&border_src),
        cpu_scanner: Some(&border_cpu),
        ..DetectHooks::default()
    };
    let segs = detect_match_boundaries_with_hooks(
        &opts,
        Some(&mut border_st),
        &mut DetectCallbacks::default(),
        &border_hooks,
    )
    .unwrap();
    assert_eq!(border_st.pass1_blackout_frames, Some(0));
    assert_eq!(border_st.pass2_regions, Some(1));
    assert_eq!(segs.len(), 2);
}

#[test]
fn detect_match_boundaries_vtuber_fallback_and_masked_truth_table() {
    let band = CaptureRegion {
        x: 0.1,
        y: 0.2,
        w: 0.7,
        h: 0.6,
        confidence: 0.85,
        source: "stage0".into(),
    };
    let obs_src = SyntheticFrameSource::new()
        .with_gray(|t| {
            Ok(Some(vec![
                if (499.0..=502.0).contains(&t) {
                    5u8
                } else {
                    100u8
                };
                FRAME_SIZE
            ]))
        })
        .with_rgb_hires(|t| {
            if t < 499.0 {
                Ok(Some(V2_TRUE_FRAME.clone()))
            } else {
                Ok(Some(V2_FALSE_FRAME.clone()))
            }
        });
    let one_dark_cpu = |_: &_, _: Option<&mut dyn FnMut(usize, usize, usize)>| {
        Ok(vec![(0.0, 100.0), (500.0, 5.0), (990.0, 100.0)])
    };

    // vtuber=false never calls vtuber_timeline, stage0_region_resolver, or scorebar_localizer.
    let tl_called = Arc::new(AtomicBool::new(false));
    let s0_called = Arc::new(AtomicBool::new(false));
    let loc_called = Arc::new(AtomicBool::new(false));
    let mf_called = Arc::new(AtomicBool::new(false));
    let tc = Arc::clone(&tl_called);
    let sc = Arc::clone(&s0_called);
    let lc = Arc::clone(&loc_called);
    let mc = Arc::clone(&mf_called);
    let tl_spy = move |_: &DetectOptions,
                       _: Option<&mut dyn FnMut(usize, usize, usize)>,
                       _: Option<&mut DetectionStats>| {
        tc.store(true, Ordering::SeqCst);
        None
    };
    let band_for_s0 = band.clone();
    let s0_spy = move |_: &DetectOptions| {
        sc.store(true, Ordering::SeqCst);
        (band_for_s0.clone(), Some("no_anchor".into()))
    };
    let loc_spy = move |bytes: &[u8],
                        _: Option<&allaganeye_core::video::capture_region::ScorebarLocalization>| {
        lc.store(true, Ordering::SeqCst);
        if bytes.first() == Some(&40) {
            PresenceState::Present
        } else {
            PresenceState::Absent
        }
    };
    let mf_spy = move |_: &DetectOptions, _: &[(f64, f64)], _: Option<&mut DetectionStats>| {
        mc.store(true, Ordering::SeqCst);
        None
    };
    let mut obs_opts = DetectOptions::new("v.mp4");
    obs_opts.duration_hint = Some(1000.0);
    obs_opts.sample_interval = 10.0;
    obs_opts.min_match_duration = 300.0;
    obs_opts.src_resolution = Some((1920, 1080));
    let obs_hooks = DetectHooks {
        frame_source: Some(&obs_src),
        cpu_scanner: Some(&one_dark_cpu),
        vtuber_timeline: Some(&tl_spy),
        stage0_region_resolver: Some(&s0_spy),
        masked_fallback: Some(&mf_spy),
        scorebar_localizer: Some(&loc_spy),
        ..DetectHooks::default()
    };
    detect_match_boundaries_with_hooks(&obs_opts, None, &mut DetectCallbacks::default(), &obs_hooks)
        .unwrap();
    assert!(!tl_called.load(Ordering::SeqCst));
    assert!(!s0_called.load(Ordering::SeqCst));
    assert!(!loc_called.load(Ordering::SeqCst));
    assert!(!mf_called.load(Ordering::SeqCst));

    // vtuber=true with vtuber_timeline returning None AND empty Some((vec![], ...)) falls back to Stage 0,
    // propagates fallback_reason, passes detect_region to CPU scanner, sets localize=true, skips trailing flag.
    let empty_tl = |_: &DetectOptions,
                    _: Option<&mut dyn FnMut(usize, usize, usize)>,
                    _: Option<&mut DetectionStats>| {
        Some((
            Vec::new(),
            RegionTimeline {
                coarse: CaptureRegion::full_frame(),
                segments: vec![],
                fallback_reason: None,
            },
        ))
    };
    let mut vt_opts = obs_opts.clone();
    vt_opts.vtuber = true;
    vt_opts.masked = true;
    vt_opts.keep_trailing = false;
    for use_empty_tl in [false, true] {
        s0_called.store(false, Ordering::SeqCst);
        loc_called.store(false, Ordering::SeqCst);
        mf_called.store(false, Ordering::SeqCst);
        let seen_cpu_reg = Arc::new(Mutex::new(None));
        let scr = Arc::clone(&seen_cpu_reg);
        let vt_cpu = move |opts: &CpuScanOptions, _: Option<&mut dyn FnMut(usize, usize, usize)>| {
            *scr.lock().unwrap() = Some(opts.region.clone());
            Ok(vec![(0.0, 100.0), (500.0, 5.0), (990.0, 100.0)])
        };
        let mut seen_rt = None;
        let out = {
            let mut r_cb = |rt: &RegionTimeline| seen_rt = Some(rt.clone());
            let mut cbs = DetectCallbacks {
                region: Some(&mut r_cb),
                ..DetectCallbacks::default()
            };
            let hooks = DetectHooks {
                frame_source: Some(&obs_src),
                cpu_scanner: Some(&vt_cpu),
                vtuber_timeline: if use_empty_tl {
                    Some(&empty_tl)
                } else {
                    Some(&tl_spy)
                },
                stage0_region_resolver: Some(&s0_spy),
                masked_fallback: Some(&mf_spy),
                scorebar_localizer: Some(&loc_spy),
                ..DetectHooks::default()
            };
            detect_match_boundaries_with_hooks(&vt_opts, None, &mut cbs, &hooks).unwrap()
        };
        assert!(s0_called.load(Ordering::SeqCst));
        assert!(loc_called.load(Ordering::SeqCst));
        assert!(!mf_called.load(Ordering::SeqCst));
        assert_eq!(seen_cpu_reg.lock().unwrap().as_ref(), Some(&band));
        let rt = seen_rt.unwrap();
        assert_eq!(rt.coarse, band);
        assert_eq!(rt.fallback_reason.as_deref(), Some("no_anchor"));
        assert_eq!(out.len(), 2);
        assert_eq!(out[1].post_match, None);
    }

    // vtuber=true + masked=true + 0 blackouts must NOT invoke masked_fallback.
    let no_dark_cpu = |_: &_, _: Option<&mut dyn FnMut(usize, usize, usize)>| Ok(vec![(0.0, 100.0)]);
    mf_called.store(false, Ordering::SeqCst);
    let vt_nodark_hooks = DetectHooks {
        frame_source: Some(&obs_src),
        cpu_scanner: Some(&no_dark_cpu),
        masked_fallback: Some(&mf_spy),
        ..DetectHooks::default()
    };
    detect_match_boundaries_with_hooks(
        &vt_opts,
        None,
        &mut DetectCallbacks::default(),
        &vt_nodark_hooks,
    )
    .unwrap();
    assert!(!mf_called.load(Ordering::SeqCst));

    // vtuber=false + masked=true + >=1 blackouts DOES invoke masked_fallback; returning None falls through.
    let mut masked_opts = obs_opts.clone();
    masked_opts.masked = true;
    mf_called.store(false, Ordering::SeqCst);
    let mut mf_cb_fired = false;
    let mut seen_fallback_rt = None;
    {
        let mut mf_cb = || mf_cb_fired = true;
        let mut r_cb = |rt: &RegionTimeline| seen_fallback_rt = Some(rt.clone());
        let mut cbs = DetectCallbacks {
            masked_fallback: Some(&mut mf_cb),
            region: Some(&mut r_cb),
            ..DetectCallbacks::default()
        };
        let masked_none_hooks = DetectHooks {
            frame_source: Some(&obs_src),
            cpu_scanner: Some(&one_dark_cpu),
            masked_fallback: Some(&mf_spy),
            ..DetectHooks::default()
        };
        detect_match_boundaries_with_hooks(&masked_opts, None, &mut cbs, &masked_none_hooks)
            .unwrap();
    }
    assert!(mf_called.load(Ordering::SeqCst));
    assert!(!mf_cb_fired);
    assert_eq!(seen_fallback_rt.unwrap().coarse, CaptureRegion::full_frame());
}

#[test]
fn detect_match_boundaries_effective_min_blackout_and_no_src_resolution() {
    // src_resolution=None skips scorebar filtering and trailing flag.
    // min_blackout_duration=5.0 clamps to REFINED_MIN_BLACKOUT (1.5s), so a 2.0s blackout splits.
    let mut opts = DetectOptions::new("v.mp4");
    opts.duration_hint = Some(1000.0);
    opts.sample_interval = 10.0;
    opts.min_match_duration = 300.0;
    opts.min_blackout_duration = 5.0;
    opts.src_resolution = None;
    let cpu = |_: &_, _: Option<&mut dyn FnMut(usize, usize, usize)>| {
        Ok(vec![(0.0, 100.0), (500.0, 5.0), (990.0, 100.0)])
    };
    let src_2s = SyntheticFrameSource::new().with_gray(|t| {
        Ok(Some(vec![
            if (500.0..=502.0).contains(&t) {
                5u8
            } else {
                100u8
            };
            FRAME_SIZE
        ]))
    });
    let mut sb_calls = 0usize;
    let segs_5 = {
        let mut sp_cb = |_: usize, _: usize| sb_calls += 1;
        let mut cbs = DetectCallbacks {
            scorebar_progress: Some(&mut sp_cb),
            ..DetectCallbacks::default()
        };
        let hooks = DetectHooks {
            frame_source: Some(&src_2s),
            cpu_scanner: Some(&cpu),
            ..DetectHooks::default()
        };
        detect_match_boundaries_with_hooks(&opts, None, &mut cbs, &hooks).unwrap()
    };
    assert_eq!(sb_calls, 0);
    assert_eq!(segs_5.len(), 2);
    assert_eq!(segs_5[1].post_match, None);

    // min_blackout_duration=0.5 keeps 0.5 < REFINED_MIN_BLACKOUT (1.5s), so a 1.0s blackout splits.
    let mut opts_short = opts;
    opts_short.min_blackout_duration = 0.5;
    let src_1s = SyntheticFrameSource::new().with_gray(|t| {
        Ok(Some(vec![
            if (500.0..=501.0).contains(&t) {
                5u8
            } else {
                100u8
            };
            FRAME_SIZE
        ]))
    });
    let hooks_short = DetectHooks {
        frame_source: Some(&src_1s),
        cpu_scanner: Some(&cpu),
        ..DetectHooks::default()
    };
    let segs_short = detect_match_boundaries_with_hooks(
        &opts_short,
        None,
        &mut DetectCallbacks::default(),
        &hooks_short,
    )
    .unwrap();
    assert_eq!(segs_short.len(), 2);
}

#[test]
fn synthetic_mp4_detect_and_split_e2e() {
    let (Ok(ffmpeg), Ok(_ffprobe)) = (find_ffmpeg(), find_ffprobe()) else {
        return;
    };
    let dir = TempDir::new().unwrap();
    let mp4 = dir.path().join("synthetic.mp4");
    let status = std::process::Command::new(&ffmpeg)
        .args([
            "-y",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=white:s=320x180:r=30:d=4",
            "-f",
            "lavfi",
            "-i",
            "color=black:s=320x180:r=30:d=3",
            "-f",
            "lavfi",
            "-i",
            "color=white:s=320x180:r=30:d=5",
            "-filter_complex",
            "[0:v][1:v][2:v]concat=n=3:v=1:a=0",
            "-c:v",
            "mpeg4",
            "-pix_fmt",
            "yuv420p",
        ])
        .arg(&mp4)
        .status()
        .expect("run ffmpeg");
    assert!(status.success(), "synthetic mp4 encode failed");

    let probed = probe_video(&mp4).expect("probe synthetic mp4");
    let mut opts = DetectOptions::new(&mp4);
    opts.duration_hint = Some(probed.duration);
    opts.sample_interval = 1.0;
    opts.min_match_duration = 2.0;
    opts.min_blackout_duration = 2.0;
    opts.source_fps = Some(probed.fps);
    let segs = detect_match_boundaries(&opts, None, &mut DetectCallbacks::default()).expect("detect");
    assert_eq!(segs.len(), 2, "expected 2 segments, got {segs:?}");
    assert!((segs[0].end - 5.5).abs() < 0.75, "segs={segs:?}");
    assert!((segs[1].start - 5.5).abs() < 0.75, "segs={segs:?}");
    let out_dir = dir.path().join("splits");
    std::fs::create_dir_all(&out_dir).unwrap();
    let files = split_video(&mp4, &segs, &out_dir, None::<&mut fn(usize, usize)>).expect("split");
    assert_eq!(files.len(), 2);
    for f in files {
        assert!(probe_video(&f).expect("probe split").duration > 2.0);
    }
}

#[cfg(unix)]
#[test]
fn decode_chunk_cpu_cancel_aborts_promptly_with_cancelled_error() {
    use allaganeye_core::video::detector::decode_chunk_cpu_with_bin_and_cancel;
    use std::os::unix::fs::PermissionsExt;
    use std::time::{Duration, Instant};

    let dir = TempDir::new().unwrap();
    let slow = dir.path().join("slow_cpu.sh");
    std::fs::write(&slow, "#!/bin/sh\nexec sleep 10\n").unwrap();
    let mut perms = std::fs::metadata(&slow).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&slow, perms).unwrap();

    let grid = [0.0, 5.0];
    let params = CpuChunkDecodeParams {
        video_path: Path::new("test.mp4"),
        chunk_start: 0.0,
        chunk_end: 10.0,
        sample_interval: 5.0,
        chunk_timestamps: &grid,
        source_fps_num: Some(60),
        source_fps_den: Some(1),
        source_fps: None,
        is_tail_chunk: false,
        region: CaptureRegion::full_frame(),
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_bg = Arc::clone(&cancel);
    let t0 = Instant::now();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(80));
        cancel_bg.store(true, Ordering::Release);
    });
    let err = decode_chunk_cpu_with_bin_and_cancel(
        &params,
        &slow,
        Some(Duration::from_secs(10)),
        Some(&cancel),
    )
    .expect_err("cancel must abort CPU decode instead of returning 255.0 fallback");
    assert_eq!(err.kind(), ErrorKind::Cancelled);
    assert!(t0.elapsed() < Duration::from_secs(2), "cancel took {:?}", t0.elapsed());
}

#[test]
fn scan_cpu_sibling_cancelled_error_does_not_mask_real_error() {
    use std::time::Duration;

    let opts = CpuScanOptions {
        video_path: Path::new("test.mp4").to_path_buf(),
        duration: 400.0,
        sample_interval: 5.0,
        blackout_threshold: 15.0,
        workers: Some(2),
        cpu_count_override: Some(4),
        source_fps_num: None,
        source_fps_den: None,
        source_fps: None,
        region: CaptureRegion::full_frame(),
    };
    let barrier = std::sync::Barrier::new(2);
    let call_idx = AtomicUsize::new(0);
    let err = scan_cpu_with_runner(&opts, None::<&mut fn(usize, usize, usize)>, |_spec| {
        let id = call_idx.fetch_add(1, Ordering::AcqRel);
        if id < 2 {
            barrier.wait();
        }
        if id == 0 {
            Err(AllaganEyeError::cancelled("sibling cancelled"))
        } else {
            std::thread::sleep(Duration::from_millis(25));
            Err(AllaganEyeError::video_processing("real decode failure"))
        }
    })
    .expect_err("real error must win over sibling Cancelled error");
    assert_eq!(err.kind(), ErrorKind::VideoProcessing);
    assert!(err.message().contains("real decode failure"));
}

#[test]
fn detect_match_boundaries_returns_cancelled_when_masked_fallback_cancels() {
    let mut opts = DetectOptions::new("test.mp4");
    opts.duration_hint = Some(120.0);
    opts.sample_interval = 5.0;
    opts.masked = true;
    let cancel = AtomicBool::new(false);
    let region_cb_called = AtomicBool::new(false);
    let cpu_ok = |_: &_, _: Option<&mut dyn FnMut(usize, usize, usize)>| {
        Ok(vec![(0.0, 120.0), (60.0, 120.0)])
    };
    let mf_cancel = |_: &DetectOptions, _: &[(f64, f64)], _: Option<&mut DetectionStats>| {
        cancel.store(true, Ordering::Release);
        None
    };
    let hooks = DetectHooks {
        frame_source: Some(&SyntheticFrameSource::new()),
        cpu_scanner: Some(&cpu_ok),
        masked_fallback: Some(&mf_cancel),
        cancel: Some(&cancel),
        ..DetectHooks::default()
    };
    let mut on_region = |_: &RegionTimeline| {
        region_cb_called.store(true, Ordering::Release);
    };
    let mut cbs = DetectCallbacks {
        region: Some(&mut on_region),
        ..DetectCallbacks::default()
    };
    let err = detect_match_boundaries_with_hooks(&opts, None, &mut cbs, &hooks)
        .expect_err("cancel during masked_fallback must return Cancelled");
    assert_eq!(err.kind(), ErrorKind::Cancelled);
    assert!(
        !region_cb_called.load(Ordering::Acquire),
        "must not fall through past masked_fallback after cancel"
    );
}
