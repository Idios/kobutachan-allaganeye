use std::collections::BTreeSet;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Barrier, Mutex};

use allaganeye_core::error::{AllaganEyeError, ErrorKind};
use allaganeye_core::video::capture_region::CaptureRegion;
use allaganeye_core::video::detector_alg::{frame_brightness, generate_timestamps};
use allaganeye_core::video::gpu_detector::{
    build_gpu_chunk_args, chunk_decode_deadline_secs, classify_gpu_usage, decode_chunk,
    decode_chunk_with_bin, gpu_decoder_for, hwaccel_output_format, is_wsl2_kernel_version,
    plan_gpu_chunks, plan_gpu_chunks_with_cap, scan_gpu, scan_gpu_with_runner, select_gpu_vendor,
    vendor_hwaccel, GpuChunkDecodeParams, GpuScanCallbacks, GpuScanOptions, GpuUsageStatus,
    MAX_CHUNKS, WSL2_MAX_PARALLEL_CAP,
};
use allaganeye_core::video::scorebar_eval::FRAME_SIZE;
use proptest::prelude::*;

fn decode_params<'a>(
    video: &'a Path,
    start: f64,
    end: f64,
    interval: f64,
    vendor: Option<&'a str>,
    codec: Option<&'a str>,
    ts: &'a [f64],
) -> GpuChunkDecodeParams<'a> {
    GpuChunkDecodeParams {
        video_path: video,
        chunk_start: start,
        chunk_end: end,
        sample_interval: interval,
        codec,
        chunk_timestamps: ts,
        vendor,
        source_fps_num: Some(60),
        source_fps_den: Some(1),
        source_fps: None,
        is_tail_chunk: false,
        region: CaptureRegion::full_frame(),
    }
}

fn arg_pos(args: &[std::ffi::OsString], flag: &str) -> usize {
    args.iter().position(|a| a == flag).expect(flag)
}

#[test]
fn vendor_decoder_hwaccel_and_select_tables() {
    assert_eq!(gpu_decoder_for("nvidia", "h264"), Some("h264_cuvid"));
    assert_eq!(gpu_decoder_for("nvidia", "hevc"), Some("hevc_cuvid"));
    assert_eq!(gpu_decoder_for("nvidia", "av1"), Some("av1_cuvid"));
    assert_eq!(gpu_decoder_for("nvidia", "vp8"), Some("vp8_cuvid"));
    assert_eq!(gpu_decoder_for("nvidia", "mpeg1video"), Some("mpeg1_cuvid"));
    assert_eq!(gpu_decoder_for("nvidia", "mpeg2video"), Some("mpeg2_cuvid"));
    assert_eq!(gpu_decoder_for("nvidia", "mpeg4"), Some("mpeg4_cuvid"));
    assert_eq!(gpu_decoder_for("nvidia", "vp9"), None);

    assert_eq!(gpu_decoder_for("amd", "h264"), Some("h264"));
    assert_eq!(gpu_decoder_for("amd", "hevc"), Some("hevc"));
    assert_eq!(gpu_decoder_for("amd", "av1"), Some("av1"));
    assert_eq!(gpu_decoder_for("amd", "vp9"), None);

    assert_eq!(gpu_decoder_for("intel", "h264"), Some("h264_qsv"));
    assert_eq!(gpu_decoder_for("intel", "hevc"), Some("hevc_qsv"));
    assert_eq!(gpu_decoder_for("intel", "vp9"), Some("vp9_qsv"));
    assert_eq!(gpu_decoder_for("intel", "av1"), Some("av1_qsv"));
    assert_eq!(gpu_decoder_for("intel", "mpeg2video"), None);
    assert_eq!(gpu_decoder_for("apple", "av1"), None);

    assert_eq!(vendor_hwaccel("nvidia"), Some("cuda"));
    assert_eq!(vendor_hwaccel("amd"), Some("d3d11va"));
    assert_eq!(vendor_hwaccel("intel"), Some("qsv"));
    assert_eq!(vendor_hwaccel("apple"), None);

    assert_eq!(hwaccel_output_format("d3d11va"), Some("d3d11"));
    assert_eq!(hwaccel_output_format("qsv"), Some("qsv"));
    assert_eq!(hwaccel_output_format("cuda"), None);
    assert_eq!(hwaccel_output_format("auto"), None);

    assert_eq!(select_gpu_vendor(None, &["nvidia", "amd"]), Some("nvidia".into()));
    assert_eq!(select_gpu_vendor(Some("auto"), &["nvidia", "amd"]), Some("nvidia".into()));
    assert_eq!(select_gpu_vendor(Some(""), &["amd", "intel"]), Some("amd".into()));
    assert_eq!(select_gpu_vendor(None, &["intel"]), Some("intel".into()));
    assert_eq!(select_gpu_vendor(None, &[] as &[&str]), None);
    assert_eq!(select_gpu_vendor(Some("nvidia"), &["nvidia", "amd"]), Some("nvidia".into()));
    assert_eq!(select_gpu_vendor(Some("intel"), &["nvidia", "intel"]), Some("intel".into()));
    assert_eq!(select_gpu_vendor(Some("amd"), &["amd", "nvidia"]), Some("amd".into()));
    assert_eq!(select_gpu_vendor(Some("nvidia"), &["amd"]), None);
    assert_eq!(select_gpu_vendor(Some("intel"), &["nvidia"]), None);
    assert_eq!(select_gpu_vendor(Some("amd"), &["nvidia"]), None);
}

#[test]
fn build_args_covers_nvidia_intel_amd_dual_seek_and_fallbacks() {
    let vp = Path::new("test.mp4");
    let grid = [0.0, 5.0];

    let no_codec = build_gpu_chunk_args(&decode_params(vp, 0.0, 10.0, 1.0, None, None, &grid), 60, 1);
    assert_eq!(no_codec[arg_pos(&no_codec, "-hwaccel") + 1], "auto");
    assert!(!no_codec.iter().any(|a| a == "-hwaccel_output_format"));

    let vp9_none =
        build_gpu_chunk_args(&decode_params(vp, 0.0, 10.0, 1.0, None, Some("vp9"), &grid), 60, 1);
    assert_eq!(vp9_none[arg_pos(&vp9_none, "-hwaccel") + 1], "auto");
    assert!(!vp9_none.iter().any(|a| a == "vp9_cuvid"));

    let nv = build_gpu_chunk_args(
        &decode_params(vp, 12.0, 22.0, 1.0, Some("nvidia"), Some("av1"), &grid),
        60,
        1,
    );
    assert_eq!(nv[arg_pos(&nv, "-hwaccel") + 1], "cuda");
    assert_eq!(nv[arg_pos(&nv, "-c:v") + 1], "av1_cuvid");
    assert!(!nv.iter().any(|a| a == "-hwaccel_output_format"));
    let i_idx = arg_pos(&nv, "-i");
    let ss_pos: Vec<usize> = nv.iter().enumerate().filter(|(_, a)| *a == "-ss").map(|(i, _)| i).collect();
    assert_eq!(ss_pos.len(), 2);
    assert!(ss_pos[0] < i_idx && ss_pos[1] > i_idx);
    assert_eq!(nv[ss_pos[0] + 1], "7");
    assert_eq!(nv[ss_pos[1] + 1], "5");
    assert_eq!(nv[arg_pos(&nv, "-fps_mode") + 1], "passthrough");
    let nv_vf = nv[arg_pos(&nv, "-vf") + 1].to_str().unwrap();
    assert!(nv_vf.starts_with("select='not(mod(n\\,60))',"));
    assert!(!nv_vf.contains("fps="));

    for (codec, dec) in [
        ("av1", "av1_qsv"),
        ("hevc", "hevc_qsv"),
        ("h264", "h264_qsv"),
        ("vp9", "vp9_qsv"),
    ] {
        let qsv = build_gpu_chunk_args(
            &decode_params(vp, 3.0, 10.0, 1.0, Some("intel"), Some(codec), &grid),
            60,
            1,
        );
        let hw_i = arg_pos(&qsv, "-hwaccel");
        let of_i = arg_pos(&qsv, "-hwaccel_output_format");
        let cv_i = arg_pos(&qsv, "-c:v");
        let i_i = arg_pos(&qsv, "-i");
        assert!(hw_i < of_i && of_i < cv_i && cv_i < i_i);
        assert_eq!(qsv[hw_i + 1], "qsv");
        assert_eq!(qsv[of_i + 1], "qsv");
        assert_eq!(qsv[cv_i + 1], dec);
        assert_eq!(qsv[arg_pos(&qsv, "-ss") + 1], "0");
        assert!(qsv[arg_pos(&qsv, "-vf") + 1].to_str().unwrap().starts_with("hwdownload,format=nv12,"));
    }

    let intel_mpeg2 = build_gpu_chunk_args(
        &decode_params(vp, 0.0, 10.0, 1.0, Some("intel"), Some("mpeg2video"), &grid),
        60,
        1,
    );
    assert_eq!(intel_mpeg2[arg_pos(&intel_mpeg2, "-hwaccel") + 1], "auto");
    assert!(!intel_mpeg2.iter().any(|a| a == "-hwaccel_output_format"));

    for codec in ["av1", "h264", "hevc"] {
        let amd = build_gpu_chunk_args(
            &decode_params(vp, 0.0, 10.0, 1.0, Some("amd"), Some(codec), &grid),
            60,
            1,
        );
        assert_eq!(amd[arg_pos(&amd, "-hwaccel") + 1], "d3d11va");
        assert_eq!(amd[arg_pos(&amd, "-hwaccel_output_format") + 1], "d3d11");
        assert_eq!(amd[arg_pos(&amd, "-c:v") + 1], codec);
        assert!(!amd.iter().any(|a| a.to_str().unwrap().contains("_amf")));
        assert!(amd[arg_pos(&amd, "-vf") + 1].to_str().unwrap().starts_with("hwdownload,format=nv12,"));
    }

    let apple = build_gpu_chunk_args(
        &decode_params(vp, 0.0, 10.0, 0.001, Some("apple"), Some("av1"), &grid),
        60,
        0,
    );
    assert_eq!(apple[arg_pos(&apple, "-hwaccel") + 1], "auto");
    assert!(apple[arg_pos(&apple, "-vf") + 1].to_str().unwrap().contains("mod(n\\,1)"));
}

#[test]
fn classify_gpu_usage_honesty_and_messages() {
    let active = classify_gpu_usage("Using h264_cuvid decoder ...", Some("h264_cuvid"));
    assert_eq!(active, GpuUsageStatus::Active { decoder: "h264_cuvid".into() });
    assert_eq!(active.format_log_message(Some("h264")), "GPU decode active: h264_cuvid");

    assert_eq!(classify_gpu_usage("plain log", Some("")), GpuUsageStatus::NotActive);

    let d3d = classify_gpu_usage("ffmpeg -hwaccel d3d11va -c:v h264", None);
    let msg = d3d.format_log_message(Some("h264")).to_lowercase();
    assert!(!msg.contains("active (d3d11va)"));
    assert!(msg.contains("requested") && msg.contains("unconfirmed"));

    assert_eq!(
        classify_gpu_usage("using QSV", Some("h264_qsv")),
        GpuUsageStatus::RequestedUnconfirmed { hwaccel: "qsv" }
    );
    assert_eq!(
        classify_gpu_usage("using CUDA", None),
        GpuUsageStatus::RequestedUnconfirmed { hwaccel: "cuda" }
    );
    assert_eq!(
        classify_gpu_usage("using hwaccel foo", None),
        GpuUsageStatus::RequestedUnconfirmed { hwaccel: "hwaccel auto" }
    );
    let none = classify_gpu_usage("plain software decode log", None);
    assert_eq!(none, GpuUsageStatus::NotActive);
    assert!(none.format_log_message(Some("")).contains("unknown"));
    assert!(none.format_log_message(None).contains("not active"));
}

#[test]
fn plan_gpu_chunks_parametric_and_bounds() {
    for (duration, interval) in [
        (48.0, 3.0),
        (100.0, 3.0),
        (60.0, 2.5),
        (30.0, 3.0),
        (5.0, 3.0),
        (100.0, 5.0),
        (3.0, 3.0),
        (8.0, 3.0),
    ] {
        let plan = plan_gpu_chunks(duration, interval, 16).expect("plan");
        let expected = generate_timestamps(duration, interval).expect("grid");
        let mut dispatched = Vec::new();
        for c in &plan.chunks {
            dispatched.extend_from_slice(&c.chunk_timestamps);
        }
        let unique: BTreeSet<u64> = dispatched.iter().map(|t| t.to_bits()).collect();
        assert_eq!(unique.len(), dispatched.len(), "duplicates for ({duration}, {interval})");
        dispatched.sort_by(|a, b| a.total_cmp(b));
        assert_eq!(dispatched, expected, "grid mismatch for ({duration}, {interval})");
    }

    let ultra = plan_gpu_chunks(5.0, 3.0, 16).unwrap();
    assert!(ultra.chunks.len() < 16);
    assert_eq!(ultra.reported_num_chunks, ultra.chunks.len());

    let long = plan_gpu_chunks(10000.0, 1.0, 8).unwrap();
    assert_eq!(long.chunks.len(), MAX_CHUNKS);

    let zero_cpu = plan_gpu_chunks(10.0, 1.0, 0).unwrap();
    assert_eq!(zero_cpu.max_parallel, 4);
    assert_eq!(plan_gpu_chunks(10.0, 1.0, 64).unwrap().max_parallel, 16);

    let empty = plan_gpu_chunks(0.0, 1.0, 8).unwrap();
    assert!(empty.chunks.is_empty());
    assert_eq!(empty.reported_num_chunks, 1);
    assert_eq!(empty.total_expected, 1);

    let tail_check = plan_gpu_chunks(10.0, 1.0, 16).unwrap();
    let near_tail = tail_check
        .chunks
        .iter()
        .find(|c| (c.chunk_end - 9.375).abs() < 1e-9)
        .expect("chunk ending at 9.375");
    assert!(near_tail.is_tail);
    let before_tail = tail_check
        .chunks
        .iter()
        .find(|c| (c.chunk_end - 8.125).abs() < 1e-9)
        .expect("chunk ending at 8.125");
    assert!(!before_tail.is_tail);

    assert_eq!(chunk_decode_deadline_secs(-10.0), 300);
    assert_eq!(chunk_decode_deadline_secs(0.0), 300);
    assert_eq!(chunk_decode_deadline_secs(149.9), 300);
    assert_eq!(chunk_decode_deadline_secs(150.0), 300);
    assert_eq!(chunk_decode_deadline_secs(150.5), 301);
    assert_eq!(chunk_decode_deadline_secs(600.0), 1200);
    assert_eq!(chunk_decode_deadline_secs(f64::NAN), 300);
}

#[test]
fn scan_gpu_with_runner_callbacks_drops_and_cancellation() {
    let mut opts = GpuScanOptions::new("test.mp4", 20.0, 1.0, 15.0);
    opts.cpu_count_override = Some(4);
    opts.codec = Some("h264".into());
    assert_eq!(opts.region, CaptureRegion::full_frame());

    let events = Arc::new(Mutex::new(Vec::<String>::new()));
    let mut chunk_calls = Vec::new();
    let mut progress_calls = Vec::new();
    let mut usage_calls = Vec::new();
    let mut drop_calls = Vec::new();
    let ev_d = Arc::clone(&events);
    let ev_r = Arc::clone(&events);
    let mut dispatch_cb = |n: usize| ev_d.lock().unwrap().push(format!("dispatch:{n}"));
    let mut chunk_cb = |d: usize, t: usize, eta: f64| {
        ev_d.lock().unwrap().push(format!("chunk:{d}/{t}"));
        chunk_calls.push((d, t, eta));
    };
    let mut prog_cb = |c: usize, t: usize, bc: usize| {
        ev_d.lock().unwrap().push(format!("prog:{c}/{t}"));
        progress_calls.push((c, t, bc));
    };
    let mut usage_cb = |s: &GpuUsageStatus| usage_calls.push(s.clone());
    let mut drop_cb = |c: usize, t: usize, d: usize| drop_calls.push((c, t, d));

    let mut cbs = GpuScanCallbacks {
        progress: Some(&mut prog_cb),
        chunk_progress: Some(&mut chunk_cb),
        chunk_dispatch: Some(&mut dispatch_cb),
        gpu_usage: Some(&mut usage_cb),
        boundary_drop: Some(&mut drop_cb),
    };
    let merged = scan_gpu_with_runner(&opts, &mut cbs, |spec| {
        ev_r.lock().unwrap().push("run".into());
        let first = spec.chunk_timestamps[0];
        let b = if first == 0.0 { 15.0 } else { 5.0 };
        Ok((vec![(first, b)], "Using h264_cuvid".into()))
    })
    .expect("scan ok");

    assert_eq!(merged.len(), 4);
    assert_eq!(usage_calls, vec![GpuUsageStatus::Active { decoder: "h264_cuvid".into() }]);
    assert_eq!(chunk_calls.len(), 4);
    assert_eq!(chunk_calls.iter().map(|c| c.0).collect::<Vec<_>>(), vec![1, 2, 3, 4]);
    assert!(chunk_calls.iter().all(|c| c.1 == 4 && c.2 >= 0.0));
    assert_eq!(chunk_calls.last().unwrap().2, 0.0);
    assert_eq!(drop_calls, vec![(4, 20, 16)]);
    assert_eq!(*progress_calls.last().unwrap(), (20, 20, 3));
    let log = events.lock().unwrap();
    assert_eq!(log[0], "dispatch:4");
    assert_eq!(log.iter().filter(|s| s.starts_with("dispatch")).count(), 1);
    let first_chunk_pos = log.iter().position(|s| s.starts_with("chunk:")).unwrap();
    let first_prog_pos = log.iter().position(|s| s.starts_with("prog:")).unwrap();
    assert!(first_chunk_pos < first_prog_pos);

    let mut fail_opts = GpuScanOptions::new("test.mp4", 10000.0, 1000.0, 15.0);
    fail_opts.cpu_count_override = Some(1);
    let runs = AtomicUsize::new(0);
    let mut fail_chunk_cb = |_d: usize, _t: usize, _eta: f64| panic!("must not fire on error");
    let mut fail_cbs = GpuScanCallbacks {
        chunk_progress: Some(&mut fail_chunk_cb),
        ..GpuScanCallbacks::default()
    };
    let err = scan_gpu_with_runner(&fail_opts, &mut fail_cbs, |_| {
        runs.fetch_add(1, Ordering::SeqCst);
        Err(AllaganEyeError::video_processing("boom"))
    })
    .expect_err("failure must propagate");
    assert_eq!(err.message(), "GPU decode failed, falling back to CPU");
    assert_eq!(runs.load(Ordering::SeqCst), 1);

    let mut conc_opts = GpuScanOptions::new("test.mp4", 100.0, 1.0, 15.0);
    conc_opts.cpu_count_override = Some(2);
    let barrier = Barrier::new(2);
    let order = AtomicUsize::new(0);
    let err = scan_gpu_with_runner(&conc_opts, &mut GpuScanCallbacks::default(), |_| {
        let my = order.fetch_add(1, Ordering::SeqCst);
        if my < 2 {
            barrier.wait();
        }
        if my == 0 {
            Err(AllaganEyeError::video_processing("fail"))
        } else {
            Ok((vec![(0.0, 128.0)], String::new()))
        }
    })
    .expect_err("concurrent fail");
    assert_eq!(err.kind(), ErrorKind::VideoProcessing);
}

#[test]
fn decode_chunk_missing_binary_and_invalid_fps() {
    let grid = [0.0, 5.0];
    let missing = Path::new("/nonexistent-dir-pr3-2c1/missing-ffmpeg");
    let err = decode_chunk_with_bin(
        &decode_params(Path::new("test.mp4"), 0.0, 10.0, 1.0, None, None, &grid),
        missing,
    )
    .expect_err("missing ffmpeg");
    assert_eq!(err.kind(), ErrorKind::VideoProcessing);
    assert!(err.message().contains("ffmpeg not found"));

    let mut bad_fps = decode_params(Path::new("test.mp4"), 0.0, 10.0, 1.0, None, None, &grid);
    bad_fps.source_fps_num = None;
    bad_fps.source_fps_den = None;
    let err = decode_chunk_with_bin(&bad_fps, missing).expect_err("bad fps");
    assert_eq!(err.kind(), ErrorKind::VideoProcessing);

    let nonexistent = Path::new("/nonexistent-dir-pr3-2c1/no-such-video.mp4");
    let err = decode_chunk(&decode_params(nonexistent, 0.0, 10.0, 1.0, None, None, &grid))
        .expect_err("decode_chunk nonexistent");
    assert_eq!(err.kind(), ErrorKind::VideoProcessing);

    let scan_opts = GpuScanOptions::new(nonexistent, 10.0, 5.0, 15.0);
    let err = scan_gpu(&scan_opts, &mut GpuScanCallbacks::default())
        .expect_err("scan_gpu nonexistent");
    assert_eq!(err.kind(), ErrorKind::VideoProcessing);
}

#[test]
fn scan_gpu_with_runner_vendor_eta_and_exact_completion() {
    for (vendor, stderr, expected_dec) in [
        ("intel", "Using h264_qsv", "h264_qsv"),
        ("apple", "Using h264_cuvid", "h264_cuvid"),
    ] {
        let mut opts = GpuScanOptions::new("test.mp4", 4.0, 2.0, 15.0);
        opts.cpu_count_override = Some(1);
        opts.vendor = Some(vendor.into());
        opts.codec = Some("h264".into());
        let mut usage = Vec::new();
        let mut usage_cb = |s: &GpuUsageStatus| usage.push(s.clone());
        let mut prog_count = 0usize;
        let mut prog_cb = |_c: usize, _t: usize, _bc: usize| prog_count += 1;
        let mut drop_cb = |_c: usize, _t: usize, _d: usize| panic!("no boundary drop expected");
        let mut cbs = GpuScanCallbacks {
            progress: Some(&mut prog_cb),
            gpu_usage: Some(&mut usage_cb),
            boundary_drop: Some(&mut drop_cb),
            ..GpuScanCallbacks::default()
        };
        let out = scan_gpu_with_runner(&opts, &mut cbs, |spec| {
            Ok((
                spec.chunk_timestamps.iter().map(|&t| (t, 100.0)).collect(),
                stderr.into(),
            ))
        })
        .expect("exact completion ok");
        assert_eq!(out.len(), 2);
        assert_eq!(prog_count, 2);
        assert_eq!(
            usage,
            vec![GpuUsageStatus::Active {
                decoder: expected_dec.into()
            }]
        );
    }

    let mut eta_opts = GpuScanOptions::new("test.mp4", 360.0, 90.0, 15.0);
    eta_opts.cpu_count_override = Some(1);
    let mut etas = Vec::new();
    let mut chunk_cb = |_d: usize, _t: usize, eta: f64| etas.push(eta);
    let mut cbs = GpuScanCallbacks {
        chunk_progress: Some(&mut chunk_cb),
        ..GpuScanCallbacks::default()
    };
    scan_gpu_with_runner(&eta_opts, &mut cbs, |spec| {
        std::thread::sleep(std::time::Duration::from_millis(15));
        Ok((
            spec.chunk_timestamps.iter().map(|&t| (t, 100.0)).collect(),
            String::new(),
        ))
    })
    .expect("eta scan ok");
    let first = etas[0];
    let third = etas[2];
    assert!(
        first > third && third > 0.0 && third < first * 0.6 && first < 1.0,
        "etas={etas:?}"
    );
    assert_eq!(*etas.last().unwrap(), 0.0);
}

proptest! {
    #[test]
    fn plan_gpu_chunks_invariants(
        duration in 0.1f64..15000.0,
        interval in 0.5f64..10.0,
        cpu_count in 0usize..64,
    ) {
        let plan = plan_gpu_chunks(duration, interval, cpu_count).unwrap();
        let expected = generate_timestamps(duration, interval).unwrap();
        prop_assert!((1..=16).contains(&plan.max_parallel));
        prop_assert!(plan.chunks.len() <= MAX_CHUNKS);
        let mut union = Vec::new();
        for c in &plan.chunks {
            prop_assert!(!c.chunk_timestamps.is_empty());
            union.extend_from_slice(&c.chunk_timestamps);
        }
        let uniq: BTreeSet<u64> = union.iter().map(|t| t.to_bits()).collect();
        prop_assert_eq!(uniq.len(), union.len());
        union.sort_by(|a, b| a.total_cmp(b));
        prop_assert_eq!(union, expected);
    }

    #[test]
    fn deadline_floor_and_monotonic(a in -1e6f64..1e6, b in -1e6f64..1e6) {
        let da = chunk_decode_deadline_secs(a);
        let db = chunk_decode_deadline_secs(b);
        prop_assert!(da >= 300);
        prop_assert!(db >= 300);
        if a <= b {
            prop_assert!(da <= db);
        }
    }
}

#[cfg(unix)]
mod unix_subprocess_tests {
    use super::*;
    use allaganeye_core::error::STDERR_TAIL_BYTES;
    use allaganeye_core::video::gpu_detector::{decode_chunk_with_bin_and_deadline, scan_gpu_with_bin};
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::time::Duration;
    use tempfile::TempDir;

    fn write_script(dir: &Path, name: &str, body: &str) -> PathBuf {
        let path = dir.join(name);
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("write script");
        let mut perms = fs::metadata(&path).expect("metadata").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&path, perms).expect("chmod");
        path
    }

    fn write_bytes_script(dir: &Path, name: &str, data: &[u8], stderr: &str, rc: i32) -> PathBuf {
        let bin = dir.join(format!("{name}.bin"));
        fs::write(&bin, data).expect("write data");
        write_script(
            dir,
            name,
            &format!("cat '{}'\nprintf '%s' '{stderr}' >&2\nexit {rc}", bin.display()),
        )
    }

    #[test]
    fn decode_chunk_parses_frames_off_grid_and_band_region() {
        let dir = TempDir::new().unwrap();
        let mut raw = vec![100u8; FRAME_SIZE * 3];
        raw[FRAME_SIZE..FRAME_SIZE * 2].fill(5);
        raw[FRAME_SIZE * 2..].fill(200);
        let script = write_bytes_script(dir.path(), "frames.sh", &raw, "Using h264_cuvid", 0);
        let grid = [321.0, 324.0, 327.0];
        let params = decode_params(Path::new("test.mp4"), 319.65, 330.0, 3.0, None, Some("h264"), &grid);
        let (res, stderr) = decode_chunk_with_bin(&params, &script).expect("decode ok");
        assert_eq!(res, vec![(321.0, 100.0), (324.0, 5.0), (327.0, 200.0)]);
        assert!(stderr.contains("h264_cuvid"));

        let band = CaptureRegion {
            x: 0.0,
            y: 0.0,
            w: 1.0,
            h: 0.5,
            confidence: 1.0,
            source: "band".to_string(),
        };
        let mut mixed = vec![0u8; FRAME_SIZE];
        mixed[FRAME_SIZE / 2..].fill(200);
        let band_script = write_bytes_script(dir.path(), "band.sh", &mixed, "", 0);
        let mut bp = decode_params(Path::new("test.mp4"), 0.0, 3.0, 3.0, None, None, &[0.0]);
        bp.region = band.clone();
        let (bres, _) = decode_chunk_with_bin(&bp, &band_script).expect("band ok");
        assert!((bres[0].1 - frame_brightness(&mixed, &band)).abs() < 1e-12);
        assert!((bres[0].1 - 0.0).abs() < 1e-12);
    }

    #[test]
    fn decode_chunk_nonzero_vfr_watchdog_wait_timeout_and_io() {
        let dir = TempDir::new().unwrap();
        let grid = [0.0, 5.0];

        let long_err = format!("{}{}", "a".repeat(200), "b".repeat(STDERR_TAIL_BYTES));
        let fail_script = write_bytes_script(dir.path(), "fail.sh", &vec![0u8; FRAME_SIZE * 2], &long_err, 1);
        let err = decode_chunk_with_bin(
            &decode_params(Path::new("test.mp4"), 0.0, 10.0, 1.0, None, None, &grid),
            &fail_script,
        )
        .expect_err("nonzero");
        assert_eq!(err.message(), "GPU decode v2 failed");
        let ctx = |k: &str| err.context().iter().find(|(ck, _)| ck == k).map(|(_, v)| v.as_str()).unwrap();
        assert_eq!(ctx("return_code"), "1");
        assert_eq!(ctx("chunk"), "0.0-10.0");
        assert_eq!(ctx("stderr_tail").chars().count(), STDERR_TAIL_BYTES);
        assert!(!ctx("stderr_tail").contains('a'));
        assert!(ctx("command").contains("fail.sh"));

        let vfr_grid: Vec<f64> = (0..100).map(|i| i as f64).collect();
        let empty = write_bytes_script(dir.path(), "empty.sh", b"", "", 0);
        let err = decode_chunk_with_bin(
            &decode_params(Path::new("test.mp4"), 0.0, 100.0, 1.0, None, None, &vfr_grid),
            &empty,
        )
        .expect_err("dynamic vfr");
        assert!(err.message().contains("Dynamic VFR"));

        let stall = write_script(dir.path(), "stall.sh", "exec sleep 5");
        for is_tail in [false, true] {
            let mut p = decode_params(Path::new("test.mp4"), 0.0, 100.0, 1.0, None, None, &vfr_grid);
            p.is_tail_chunk = is_tail;
            let err = decode_chunk_with_bin_and_deadline(&p, &stall, Some(Duration::from_millis(80)))
                .expect_err("watchdog timeout");
            assert!(err.message().contains("GPU decode v2 watchdog timed out for chunk 0"));
        }

        let data = dir.path().join("two.bin");
        fs::write(&data, vec![0u8; FRAME_SIZE * 2]).unwrap();
        let linger = write_script(
            dir.path(),
            "linger.sh",
            &format!("cat '{}'\nexec 1>&-\nexec sleep 5", data.display()),
        );
        let err = decode_chunk_with_bin_and_deadline(
            &decode_params(Path::new("test.mp4"), 0.0, 10.0, 1.0, None, None, &grid),
            &linger,
            Some(Duration::from_millis(120)),
        )
        .expect_err("post-read wait timeout");
        assert!(err.message().contains("timed out"));

        let non_exec = dir.path().join("noexec.sh");
        fs::write(&non_exec, "#!/bin/sh\nexit 0\n").unwrap();
        let mut perms = fs::metadata(&non_exec).unwrap().permissions();
        perms.set_mode(0o644);
        fs::set_permissions(&non_exec, perms).unwrap();
        let err = decode_chunk_with_bin(
            &decode_params(Path::new("test.mp4"), 0.0, 10.0, 1.0, None, None, &grid),
            &non_exec,
        )
        .expect_err("io error");
        assert!(err.message().contains("GPU decode v2 failed to spawn"));
    }

    #[test]
    fn scan_gpu_with_bin_end_to_end_fake_ffmpeg() {
        let dir = TempDir::new().unwrap();
        let mut raw = vec![100u8; FRAME_SIZE * 2];
        raw[FRAME_SIZE..].fill(5);
        let script = write_bytes_script(dir.path(), "e2e.sh", &raw, "Using h264_cuvid", 0);

        let mut opts = GpuScanOptions::new("test.mp4", 4.0, 2.0, 15.0);
        opts.codec = Some("h264".into());
        opts.source_fps_num = Some(60);
        opts.source_fps_den = Some(1);
        opts.cpu_count_override = Some(1);
        let mut usage = Vec::new();
        let mut usage_cb = |s: &GpuUsageStatus| usage.push(s.clone());
        let mut cbs = GpuScanCallbacks {
            gpu_usage: Some(&mut usage_cb),
            ..GpuScanCallbacks::default()
        };
        let out = scan_gpu_with_bin(&opts, &script, &mut cbs).expect("e2e scan ok");
        assert_eq!(out, vec![(0.0, 100.0), (2.0, 5.0)]);
        assert_eq!(usage, vec![GpuUsageStatus::Active { decoder: "h264_cuvid".into() }]);
    }

    #[test]
    fn wsl2_detection_cap_and_cancel_abort_behavior() {
        use allaganeye_core::video::gpu_detector::{
            decode_chunk_with_bin_and_cancel, scan_gpu_with_bin_and_cancel,
        };
        use std::sync::atomic::AtomicBool;
        use std::time::Instant;

        assert!(is_wsl2_kernel_version(
            "Linux version 6.18.58.1-microsoft-standard-WSL2 (gcc)"
        ));
        assert!(is_wsl2_kernel_version("Linux version 5.15.0-wsl-custom"));
        assert!(!is_wsl2_kernel_version("Linux version 6.8.0-45-generic (Ubuntu)"));
        assert_eq!(WSL2_MAX_PARALLEL_CAP, 4);
        let capped = plan_gpu_chunks_with_cap(100.0, 1.0, 16, WSL2_MAX_PARALLEL_CAP).unwrap();
        assert_eq!(capped.max_parallel, 4);

        // External cancel aborts an in-flight slow chunk promptly (< 1s) with ErrorKind::Cancelled.
        let dir = TempDir::new().unwrap();
        let slow = write_script(dir.path(), "slow.sh", "exec sleep 10");
        let grid = [0.0, 5.0];
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_bg = Arc::clone(&cancel);
        let t0 = Instant::now();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(80));
            cancel_bg.store(true, Ordering::Release);
        });
        let err = decode_chunk_with_bin_and_cancel(
            &decode_params(Path::new("test.mp4"), 0.0, 10.0, 1.0, None, None, &grid),
            &slow,
            Some(Duration::from_secs(10)),
            Some(&cancel),
        )
        .expect_err("cancel must abort slow child");
        assert_eq!(err.kind(), ErrorKind::Cancelled);
        assert!(t0.elapsed() < Duration::from_secs(2), "cancel took {:?}", t0.elapsed());

        // Sibling chunk failure immediately aborts an in-flight slow sibling chunk.
        let sibling_script = write_script(
            dir.path(),
            "sib.sh",
            "case \"$*\" in *\"-ss 0 \"*) exit 1;; *) exec sleep 10;; esac",
        );
        let mut opts = GpuScanOptions::new("test.mp4", 10.0, 5.0, 15.0);
        opts.source_fps_num = Some(60);
        opts.source_fps_den = Some(1);
        opts.cpu_count_override = Some(2);
        let t1 = Instant::now();
        let err_sib = scan_gpu_with_bin_and_cancel(
            &opts,
            &sibling_script,
            &mut GpuScanCallbacks::default(),
            None,
        )
        .expect_err("sibling failure must fail scan");
        assert_eq!(err_sib.kind(), ErrorKind::VideoProcessing);
        assert!(
            t1.elapsed() < Duration::from_secs(3),
            "sibling abort took {:?}",
            t1.elapsed()
        );
    }
}
