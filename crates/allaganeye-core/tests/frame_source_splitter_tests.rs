use std::ffi::OsString;
use std::path::Path;
use std::sync::{Arc, Mutex};

use allaganeye_core::error::{AllaganEyeError, ErrorKind};
use allaganeye_core::video::detector_alg::MatchBoundary;
use allaganeye_core::video::frame_source::{
    build_gray_probe_args, build_rgb_hires_probe_args, build_rgb_lowres_probe_args,
    build_rgb_scaled_probe_args, FfmpegFrameSource, FrameSource, SyntheticFrameSource,
};
use allaganeye_core::video::scorebar_eval::{
    FRAME_SIZE, SAMPLE_HEIGHT, SAMPLE_WIDTH, SCOREBAR_V2_PROBE_HEIGHT, SCOREBAR_V2_PROBE_WIDTH,
};
use allaganeye_core::video::splitter::{
    build_ffmpeg_split_args, split_timeout_secs, split_video, split_video_with_bin, SplitOptions,
};
use proptest::prelude::*;
use tempfile::TempDir;

fn boundary(start: f64, end: f64) -> MatchBoundary {
    MatchBoundary {
        start,
        end,
        match_type: "unknown".to_string(),
        post_match: None,
    }
}

fn os_vec(items: &[&str]) -> Vec<OsString> {
    items.iter().map(OsString::from).collect()
}

#[test]
fn test_split_nonexistent_file() {
    let dir = TempDir::new().expect("tempdir");
    let fake = dir.path().join("nonexistent.mp4");
    let err = split_video(
        &fake,
        &[boundary(0.0, 10.0)],
        dir.path(),
        None::<&mut fn(usize, usize)>,
    )
    .expect_err("nonexistent video must fail");
    assert_eq!(err.kind(), ErrorKind::VideoProcessing);
}

#[test]
fn test_split_command_ss_before_i_and_values() {
    let args = build_ffmpeg_split_args(Path::new("input.mp4"), 600.0, 1200.0, Path::new("out.mp4"));
    assert_eq!(
        args,
        os_vec(&[
            "-y",
            "-ss",
            "600",
            "-i",
            "input.mp4",
            "-to",
            "600",
            "-c",
            "copy",
            "-avoid_negative_ts",
            "make_zero",
            "out.mp4",
        ])
    );
    let ss_idx = args.iter().position(|a| a == "-ss").expect("-ss");
    let i_idx = args.iter().position(|a| a == "-i").expect("-i");
    assert!(ss_idx < i_idx);

    let frac_args =
        build_ffmpeg_split_args(Path::new("input.mp4"), 120.5, 1380.2, Path::new("out.mp4"));
    let ss_val: f64 = frac_args[2].to_str().unwrap().parse().unwrap();
    let to_val: f64 = frac_args[6].to_str().unwrap().parse().unwrap();
    assert!((ss_val - 120.5).abs() < 1e-9);
    assert!((to_val - (1380.2 - 120.5)).abs() < 1e-9);
}

#[test]
fn test_split_empty_boundaries_skips_ffmpeg() {
    let dir = TempDir::new().expect("tempdir");
    let video = dir.path().join("input.mp4");
    let mut called = false;
    {
        let mut cb = |_done: usize, _total: usize| {
            called = true;
        };
        let res = split_video(&video, &[], dir.path(), Some(&mut cb)).expect("empty split_video");
        assert!(res.is_empty());
    }
    assert!(!called);

    let missing = Path::new("/nonexistent-dir-pr3-2b2/missing-ffmpeg");
    {
        let mut cb = |_done: usize, _total: usize| {
            called = true;
        };
        let res_bin = split_video_with_bin(
            &video,
            &[],
            dir.path(),
            missing,
            &SplitOptions::default(),
            Some(&mut cb),
        )
        .expect("empty split_video_with_bin");
        assert!(res_bin.is_empty());
    }
    assert!(!called);
}

#[test]
fn test_split_ffmpeg_not_found() {
    let dir = TempDir::new().expect("tempdir");
    let video = dir.path().join("input.mp4");
    let missing = Path::new("/nonexistent-dir-pr3-2b2/missing-ffmpeg");
    let err = split_video_with_bin(
        &video,
        &[boundary(0.0, 300.0)],
        dir.path(),
        missing,
        &SplitOptions::default(),
        None::<&mut fn(usize, usize)>,
    )
    .expect_err("missing binary must fail");
    assert_eq!(err.kind(), ErrorKind::VideoProcessing);
    assert!(err.message().contains("ffmpeg not found"));
}

#[test]
fn test_split_timeout_scales_with_duration_and_defaults() {
    assert_eq!(split_timeout_secs(-10.0), 120);
    assert_eq!(split_timeout_secs(0.0), 120);
    assert_eq!(split_timeout_secs(29.9), 120);
    assert_eq!(split_timeout_secs(30.0), 120);
    assert_eq!(split_timeout_secs(30.4), 120);
    assert_eq!(split_timeout_secs(30.5), 121);
    assert_eq!(split_timeout_secs(600.0), 1260);
    assert_eq!(split_timeout_secs(f64::NAN), 120);
    assert_eq!(split_timeout_secs(f64::INFINITY), u64::MAX);

    let opts = SplitOptions::default();
    assert!(opts.copy_mode_preferred);
    assert!(!opts.lower_process_priority);
    assert_eq!(opts.timeout_override, None);
}

#[test]
fn frame_source_probe_arg_builders_and_guards() {
    assert_eq!(
        build_gray_probe_args(Path::new("v.mp4"), 12.5),
        os_vec(&[
            "-threads",
            "1",
            "-ss",
            "12.5",
            "-i",
            "v.mp4",
            "-frames:v",
            "1",
            "-s",
            &format!("{SAMPLE_WIDTH}x{SAMPLE_HEIGHT}"),
            "-f",
            "rawvideo",
            "-pix_fmt",
            "gray",
            "pipe:1",
        ])
    );
    assert_eq!(
        build_rgb_lowres_probe_args(Path::new("v.mp4"), 12.5),
        os_vec(&[
            "-threads",
            "1",
            "-ss",
            "12.5",
            "-i",
            "v.mp4",
            "-frames:v",
            "1",
            "-vf",
            &format!("scale={SAMPLE_WIDTH}:-2,format=rgb24"),
            "-f",
            "rawvideo",
            "pipe:1",
        ])
    );
    assert_eq!(
        build_rgb_hires_probe_args(Path::new("v.mp4"), 12.5),
        os_vec(&[
            "-threads",
            "1",
            "-ss",
            "12.5",
            "-i",
            "v.mp4",
            "-frames:v",
            "1",
            "-vf",
            &format!("scale={SCOREBAR_V2_PROBE_WIDTH}:{SCOREBAR_V2_PROBE_HEIGHT},format=rgb24"),
            "-f",
            "rawvideo",
            "pipe:1",
        ])
    );
    assert_eq!(
        build_rgb_scaled_probe_args(Path::new("v.mp4"), 12.5, 480, 270),
        os_vec(&[
            "-threads",
            "1",
            "-ss",
            "12.5",
            "-i",
            "v.mp4",
            "-frames:v",
            "1",
            "-vf",
            "scale=480:270:flags=area,format=rgb24",
            "-f",
            "rawvideo",
            "pipe:1",
        ])
    );
    assert_eq!(
        build_rgb_scaled_probe_args(Path::new("v.mp4"), -5.0, 480, 270)[3],
        OsString::from("0")
    );
    assert_eq!(
        build_rgb_scaled_probe_args(Path::new("v.mp4"), f64::NAN, 480, 270)[3],
        OsString::from("0")
    );
    assert_eq!(
        build_rgb_scaled_probe_args(Path::new("v.mp4"), f64::INFINITY, 480, 270)[3],
        OsString::from("0")
    );

    let missing = Path::new("/nonexistent-dir-pr3-2b2/missing-ffmpeg");
    let src = FfmpegFrameSource::with_bin("v.mp4", missing);
    for err in [
        src.probe_gray_320x180(1.0).expect_err("gray missing"),
        src.probe_rgb_lowres(1.0, 180).expect_err("lowres missing"),
        src.probe_rgb_hires(1.0).expect_err("hires missing"),
        src.probe_rgb_scaled(1.0, 480, 270)
            .expect_err("scaled missing"),
    ] {
        assert_eq!(err.kind(), ErrorKind::VideoProcessing);
        assert!(err.message().contains("ffmpeg not found"));
    }

    assert_eq!(src.probe_rgb_lowres(1.0, 0).expect("height 0"), None);
    assert_eq!(
        src.probe_rgb_lowres(1.0, usize::MAX)
            .expect("height overflow"),
        None
    );
    assert_eq!(src.probe_rgb_scaled(1.0, 0, 270).expect("width 0"), None);
    assert_eq!(src.probe_rgb_scaled(1.0, 480, 0).expect("height 0"), None);
    assert_eq!(
        src.probe_rgb_scaled(1.0, usize::MAX, 2)
            .expect("dims overflow"),
        None
    );
    assert_eq!(src.probe_rgb_scaled(f64::NAN, 480, 270).expect("nan"), None);
    assert_eq!(
        src.probe_rgb_scaled(f64::INFINITY, 480, 270).expect("inf"),
        None
    );

    let dir = TempDir::new().expect("tempdir");
    let live = FfmpegFrameSource::new(dir.path().join("nonexistent.mp4"));
    match live.probe_gray_320x180(0.0) {
        Ok(None) => {}
        Err(e) => assert_eq!(e.kind(), ErrorKind::VideoProcessing),
        Ok(Some(_)) => panic!("nonexistent video cannot decode"),
    }
}

#[test]
fn synthetic_frame_source_defaults_and_hooks() {
    let empty = SyntheticFrameSource::new();
    assert_eq!(empty.probe_gray_320x180(1.0).unwrap(), None);
    assert_eq!(empty.probe_rgb_lowres(1.0, 180).unwrap(), None);
    assert_eq!(empty.probe_rgb_hires(1.0).unwrap(), None);

    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let s1 = Arc::clone(&seen);
    let s2 = Arc::clone(&seen);
    let s3 = Arc::clone(&seen);
    let src = SyntheticFrameSource::new()
        .with_gray(move |t| {
            s1.lock().unwrap().push(format!("g:{t}"));
            Ok(Some(vec![1; FRAME_SIZE]))
        })
        .with_rgb_lowres(move |t, h| {
            s2.lock().unwrap().push(format!("l:{t}:{h}"));
            Err(AllaganEyeError::video_processing("boom"))
        })
        .with_rgb_hires(move |t| {
            s3.lock().unwrap().push(format!("h:{t}"));
            Ok(Some(vec![9; 4]))
        });

    assert_eq!(
        src.probe_gray_320x180(2.5).unwrap().unwrap().len(),
        FRAME_SIZE
    );
    let err = src.probe_rgb_lowres(3.0, 90).expect_err("hook error");
    assert_eq!(err.message(), "boom");
    assert_eq!(src.probe_rgb_hires(4.5).unwrap(), Some(vec![9; 4]));
    assert_eq!(*seen.lock().unwrap(), vec!["g:2.5", "l:3:90", "h:4.5"]);
}

proptest! {
    #[test]
    fn split_timeout_is_at_least_120_and_monotonic(a in -1e6f64..1e6, b in -1e6f64..1e6) {
        let ta = split_timeout_secs(a);
        let tb = split_timeout_secs(b);
        prop_assert!(ta >= 120);
        prop_assert!(tb >= 120);
        if a <= b {
            prop_assert!(ta <= tb);
        } else {
            prop_assert!(tb <= ta);
        }
    }

    #[test]
    fn split_args_preserve_layout_and_duration(start in 0.0f64..1e5, dur in 0.0f64..1e5) {
        let end = start + dur;
        let args = build_ffmpeg_split_args(Path::new("in.mp4"), start, end, Path::new("out.mp4"));
        prop_assert_eq!(args.len(), 12);
        let ss_idx = args.iter().position(|a| a == "-ss").unwrap();
        let i_idx = args.iter().position(|a| a == "-i").unwrap();
        prop_assert!(ss_idx < i_idx);
        let to_val: f64 = args[6].to_str().unwrap().parse().unwrap();
        prop_assert!((to_val - (end - start)).abs() < 1e-9);
    }
}

#[cfg(unix)]
mod unix_subprocess_tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::time::Duration;

    fn write_script(dir: &Path, name: &str, body: &str) -> PathBuf {
        let path = dir.join(name);
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("write script");
        let mut perms = fs::metadata(&path).expect("metadata").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&path, perms).expect("chmod");
        path
    }

    #[test]
    fn split_single_and_multiple_boundaries_with_progress() {
        let dir = TempDir::new().expect("tempdir");
        let log = dir.path().join("args.log");
        let script = write_script(
            dir.path(),
            "fake_ffmpeg.sh",
            &format!("printf '%s\\n' \"$*\" >> '{}'\nexit 0", log.display()),
        );
        let video = dir.path().join("input.mp4");

        let mut single_progress = Vec::new();
        let mut single_cb = |d: usize, t: usize| single_progress.push((d, t));
        let single = split_video_with_bin(
            &video,
            &[boundary(10.0, 300.0)],
            dir.path(),
            &script,
            &SplitOptions::default(),
            Some(&mut single_cb),
        )
        .expect("single split");
        assert_eq!(single, vec![dir.path().join("match_001.mp4")]);
        assert_eq!(single_progress, vec![(1, 1)]);

        fs::write(&log, "").expect("clear log");
        let mut multi_progress = Vec::new();
        let mut multi_cb = |d: usize, t: usize| multi_progress.push((d, t));
        let multi = split_video_with_bin(
            &video,
            &[
                boundary(0.0, 600.0),
                boundary(610.0, 1200.0),
                boundary(1210.0, 1800.0),
            ],
            dir.path(),
            &script,
            &SplitOptions::default(),
            Some(&mut multi_cb),
        )
        .expect("multi split");
        assert_eq!(
            multi,
            vec![
                dir.path().join("match_001.mp4"),
                dir.path().join("match_002.mp4"),
                dir.path().join("match_003.mp4"),
            ]
        );
        assert_eq!(multi_progress, vec![(1, 3), (2, 3), (3, 3)]);

        let lines: Vec<String> = fs::read_to_string(&log)
            .expect("read log")
            .lines()
            .map(ToOwned::to_owned)
            .collect();
        assert_eq!(lines.len(), 3);
        assert!(lines[0].contains("-ss 0 -i"));
        assert!(lines[0].contains("-to 600 -c copy -avoid_negative_ts make_zero"));
        assert!(lines[2].ends_with("match_003.mp4"));
    }

    #[test]
    fn split_nonzero_truncates_stderr_to_500_chars() {
        let dir = TempDir::new().expect("tempdir");
        let stderr_body = format!("{}{}", "x".repeat(100), "y".repeat(500));
        let script = write_script(
            dir.path(),
            "fail.sh",
            &format!("printf '%s' '{stderr_body}' >&2\nexit 1"),
        );
        let err = split_video_with_bin(
            &dir.path().join("input.mp4"),
            &[boundary(0.0, 300.0)],
            dir.path(),
            &script,
            &SplitOptions::default(),
            None::<&mut fn(usize, usize)>,
        )
        .expect_err("nonzero must fail");
        assert_eq!(err.kind(), ErrorKind::VideoProcessing);
        assert!(err
            .message()
            .contains("ffmpeg split failed for match_001.mp4: "));
        assert!(err.message().contains(&"y".repeat(500)));
        assert!(!err.message().contains('x'));
        assert!(err
            .message()
            .contains("previous output files may remain in the output directory"));
    }

    #[test]
    fn split_partial_failure_stops_on_second_segment() {
        let dir = TempDir::new().expect("tempdir");
        let counter = dir.path().join("count.txt");
        let script = write_script(
            dir.path(),
            "partial.sh",
            &format!(
                "c=0\n[ -f '{p}' ] && c=$(cat '{p}')\nc=$((c + 1))\nprintf '%s' \"$c\" > '{p}'\n[ \"$c\" -eq 1 ] && exit 0\necho 'disk full' >&2\nexit 1",
                p = counter.display()
            ),
        );
        let mut progress = Vec::new();
        let mut cb = |d: usize, t: usize| progress.push((d, t));
        let err = split_video_with_bin(
            &dir.path().join("input.mp4"),
            &[boundary(0.0, 600.0), boundary(610.0, 1200.0)],
            dir.path(),
            &script,
            &SplitOptions::default(),
            Some(&mut cb),
        )
        .expect_err("second segment must fail");
        assert_eq!(err.kind(), ErrorKind::VideoProcessing);
        assert!(err
            .message()
            .contains("ffmpeg split failed for match_002.mp4"));
        assert!(err.message().contains("disk full"));
        assert_eq!(fs::read_to_string(&counter).unwrap(), "2");
        assert_eq!(progress, vec![(1, 2)]);
    }

    #[test]
    fn split_timeout_and_non_executable_io_error() {
        let dir = TempDir::new().expect("tempdir");
        let sleep_script = write_script(dir.path(), "sleep.sh", "exec sleep 5");
        let opts = SplitOptions {
            timeout_override: Some(Duration::from_millis(100)),
            ..SplitOptions::default()
        };
        let err = split_video_with_bin(
            &dir.path().join("input.mp4"),
            &[boundary(0.0, 600.0)],
            dir.path(),
            &sleep_script,
            &opts,
            None::<&mut fn(usize, usize)>,
        )
        .expect_err("timeout must fail");
        assert_eq!(err.kind(), ErrorKind::VideoProcessing);
        assert!(err.message().contains("timed out"));

        let non_exec = dir.path().join("not_exec.sh");
        fs::write(&non_exec, "#!/bin/sh\nexit 0\n").unwrap();
        let mut perms = fs::metadata(&non_exec).unwrap().permissions();
        perms.set_mode(0o644);
        fs::set_permissions(&non_exec, perms).unwrap();
        let err = split_video_with_bin(
            &dir.path().join("input.mp4"),
            &[boundary(0.0, 10.0)],
            dir.path(),
            &non_exec,
            &SplitOptions::default(),
            None::<&mut fn(usize, usize)>,
        )
        .expect_err("non-executable must fail");
        assert_eq!(err.kind(), ErrorKind::VideoProcessing);
        assert!(err
            .message()
            .contains("ffmpeg split failed for match_001.mp4"));
    }

    #[test]
    fn frame_source_gray_exact_oversized_short_nonzero_timeout_io() {
        let dir = TempDir::new().expect("tempdir");
        let exact = write_script(
            dir.path(),
            "gray_exact.sh",
            "printf 'X'\ndd if=/dev/zero bs=57599 count=1 2>/dev/null",
        );
        let frame = FfmpegFrameSource::with_bin("v.mp4", &exact)
            .probe_gray_320x180(0.0)
            .expect("ok")
            .expect("some");
        assert_eq!(frame.len(), FRAME_SIZE);
        assert_eq!(frame[0], b'X');
        assert_eq!(frame[FRAME_SIZE - 1], 0);

        let over = write_script(
            dir.path(),
            "gray_over.sh",
            "printf 'X'\ndd if=/dev/zero bs=57599 count=1 2>/dev/null\nprintf 'ZZZZZZZZZZ'",
        );
        let frame_over = FfmpegFrameSource::with_bin("v.mp4", &over)
            .probe_gray_320x180(0.0)
            .expect("ok")
            .expect("some");
        assert_eq!(frame_over.len(), FRAME_SIZE);
        assert_eq!(frame_over[0], b'X');
        assert_eq!(frame_over[FRAME_SIZE - 1], 0);

        let short = write_script(
            dir.path(),
            "gray_short.sh",
            "dd if=/dev/zero bs=57599 count=1 2>/dev/null",
        );
        assert_eq!(
            FfmpegFrameSource::with_bin("v.mp4", &short)
                .probe_gray_320x180(0.0)
                .unwrap(),
            None
        );

        let nonzero = write_script(
            dir.path(),
            "gray_nonzero.sh",
            "dd if=/dev/zero bs=57600 count=1 2>/dev/null\nexit 1",
        );
        assert_eq!(
            FfmpegFrameSource::with_bin("v.mp4", &nonzero)
                .probe_gray_320x180(0.0)
                .unwrap(),
            None
        );

        let slow = write_script(dir.path(), "gray_slow.sh", "exec sleep 5");
        assert_eq!(
            FfmpegFrameSource::with_bin_and_timeout("v.mp4", &slow, Duration::from_millis(80))
                .probe_gray_320x180(0.0)
                .unwrap(),
            None
        );

        let non_exec = dir.path().join("gray_noexec.sh");
        fs::write(&non_exec, "#!/bin/sh\nexit 0\n").unwrap();
        let mut perms = fs::metadata(&non_exec).unwrap().permissions();
        perms.set_mode(0o644);
        fs::set_permissions(&non_exec, perms).unwrap();
        assert_eq!(
            FfmpegFrameSource::with_bin("v.mp4", &non_exec)
                .probe_gray_320x180(0.0)
                .unwrap(),
            None
        );
    }

    #[test]
    fn frame_source_rgb_lowres_and_hires_exact_oversized_short() {
        let dir = TempDir::new().expect("tempdir");
        let lo_exact = write_script(
            dir.path(),
            "lo_exact.sh",
            "printf 'L'\ndd if=/dev/zero bs=9599 count=1 2>/dev/null",
        );
        let lo = FfmpegFrameSource::with_bin("v.mp4", &lo_exact)
            .probe_rgb_lowres(0.0, 10)
            .unwrap()
            .unwrap();
        assert_eq!(lo.len(), 9_600);
        assert_eq!(lo[0], b'L');

        let lo_over = write_script(
            dir.path(),
            "lo_over.sh",
            "dd if=/dev/zero bs=9650 count=1 2>/dev/null",
        );
        assert_eq!(
            FfmpegFrameSource::with_bin("v.mp4", &lo_over)
                .probe_rgb_lowres(0.0, 10)
                .unwrap()
                .unwrap()
                .len(),
            9_600
        );

        let lo_short = write_script(
            dir.path(),
            "lo_short.sh",
            "dd if=/dev/zero bs=9599 count=1 2>/dev/null",
        );
        assert_eq!(
            FfmpegFrameSource::with_bin("v.mp4", &lo_short)
                .probe_rgb_lowres(0.0, 10)
                .unwrap(),
            None
        );

        let hi_size = SCOREBAR_V2_PROBE_WIDTH * SCOREBAR_V2_PROBE_HEIGHT * 3;
        let hi_exact = write_script(
            dir.path(),
            "hi_exact.sh",
            "dd if=/dev/zero bs=5760 count=1080 2>/dev/null",
        );
        assert_eq!(
            FfmpegFrameSource::with_bin("v.mp4", &hi_exact)
                .probe_rgb_hires(0.0)
                .unwrap()
                .unwrap()
                .len(),
            hi_size
        );

        let hi_over = write_script(
            dir.path(),
            "hi_over.sh",
            "dd if=/dev/zero bs=5760 count=1081 2>/dev/null",
        );
        assert_eq!(
            FfmpegFrameSource::with_bin("v.mp4", &hi_over)
                .probe_rgb_hires(0.0)
                .unwrap()
                .unwrap()
                .len(),
            hi_size
        );

        let hi_short = write_script(
            dir.path(),
            "hi_short.sh",
            "dd if=/dev/zero bs=5760 count=1079 2>/dev/null",
        );
        assert_eq!(
            FfmpegFrameSource::with_bin("v.mp4", &hi_short)
                .probe_rgb_hires(0.0)
                .unwrap(),
            None
        );

        let sc_exact = write_script(
            dir.path(),
            "sc_exact.sh",
            "printf 'S'\ndd if=/dev/zero bs=299 count=1 2>/dev/null",
        );
        let sc = FfmpegFrameSource::with_bin("v.mp4", &sc_exact)
            .probe_rgb_scaled(0.0, 10, 10)
            .unwrap()
            .unwrap();
        assert_eq!(sc.len(), 300);
        assert_eq!(sc[0], b'S');

        let sc_short = write_script(
            dir.path(),
            "sc_short.sh",
            "dd if=/dev/zero bs=299 count=1 2>/dev/null",
        );
        assert_eq!(
            FfmpegFrameSource::with_bin("v.mp4", &sc_short)
                .probe_rgb_scaled(0.0, 10, 10)
                .unwrap(),
            None
        );
    }
}
