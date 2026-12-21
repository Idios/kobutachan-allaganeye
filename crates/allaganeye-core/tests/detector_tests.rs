use std::collections::BTreeSet;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::LazyLock;

use allaganeye_core::error::{AllaganEyeError, ErrorKind};
use allaganeye_core::video::capture_region::CaptureRegion;
use allaganeye_core::video::detector::{
    decode_chunk_cpu, flag_post_match_trailing, plan_cpu_chunks, plan_refine_timestamps,
    plan_trailing_probe_points, probe_single_frame_brightness, refine_blackout_regions, scan_cpu,
    scan_cpu_with_runner, CpuChunkDecodeParams, CpuScanOptions, CPU_CHUNK_CAP,
};
use allaganeye_core::video::detector_alg::{generate_timestamps, DetectionStats, MatchBoundary};
use allaganeye_core::video::frame_source::SyntheticFrameSource;
use allaganeye_core::video::scorebar_eval::{
    EMBLEM_POSITIONS, FRAME_SIZE, SCOREBAR_V2_PROBE_HEIGHT, SCOREBAR_V2_PROBE_WIDTH,
};
use proptest::prelude::*;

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
    use tempfile::TempDir;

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
