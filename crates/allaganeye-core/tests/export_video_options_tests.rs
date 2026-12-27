//! Unit and FFmpeg integration tests for `allaganeye_core::export::video_options` (`#1228`).

use std::path::Path;
use std::process::Command;

use allaganeye_core::export::video_options::{ClipVideoOptions, VideoFpsCap, VideoResolution};
use allaganeye_core::ffmpeg_path::{find_ffmpeg, find_ffprobe};
use serde_json::Value;

struct EncodeCase<'a> {
    name: &'a str,
    input: &'a Path,
    src_fps: Option<f64>,
    opts: ClipVideoOptions,
    exp_w: i64,
    exp_h: i64,
    exp_fps: f64,
    exp_audio: bool,
}

fn has_libx264(ffmpeg: &Path) -> bool {
    Command::new(ffmpeg)
        .args(["-hide_banner", "-encoders"])
        .output()
        .is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).contains("libx264"))
}

fn ffprobe_video_info(ffprobe: &Path, path: &Path) -> (i64, i64, String, String, f64, bool) {
    let out = Command::new(ffprobe)
        .args([
            "-v",
            "error",
            "-show_entries",
            "stream=codec_type,width,height,pix_fmt,sample_aspect_ratio,avg_frame_rate",
            "-of",
            "json",
        ])
        .arg(path)
        .output()
        .expect("ffprobe must succeed");
    assert!(
        out.status.success(),
        "ffprobe stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let val: Value = serde_json::from_slice(&out.stdout).unwrap();
    let streams = val["streams"].as_array().unwrap();
    let has_audio = streams.iter().any(|s| s["codec_type"] == "audio");
    let vs = streams.iter().find(|s| s["codec_type"] == "video").unwrap();
    let w = vs["width"].as_i64().unwrap();
    let h = vs["height"].as_i64().unwrap();
    let pix = vs["pix_fmt"].as_str().unwrap().to_string();
    let sar = vs["sample_aspect_ratio"]
        .as_str()
        .unwrap_or("1:1")
        .to_string();
    let rate = vs["avg_frame_rate"].as_str().unwrap();
    let fps = match rate.split_once('/') {
        Some((n, d)) => {
            let n: f64 = n.parse().unwrap();
            let d: f64 = d.parse().unwrap();
            if d > 0.0 {
                n / d
            } else {
                0.0
            }
        }
        None => rate.parse().unwrap_or(0.0),
    };
    (w, h, pix, sar, fps, has_audio)
}

#[test]
fn video_options_parse_validate_filter_and_summary_label() {
    assert_eq!(
        VideoResolution::parse("original").unwrap(),
        VideoResolution::Original
    );
    assert_eq!(
        VideoResolution::parse("1080p").unwrap(),
        VideoResolution::P1080
    );
    assert_eq!(
        VideoResolution::parse("720p").unwrap(),
        VideoResolution::P720
    );
    assert_eq!(
        VideoResolution::parse("1080x1920").unwrap(),
        VideoResolution::Vertical1080x1920
    );
    assert_eq!(VideoResolution::parse("4k").unwrap_err().exit_code(), 5);

    assert_eq!(
        VideoFpsCap::parse("original").unwrap(),
        VideoFpsCap::Original
    );
    assert_eq!(VideoFpsCap::parse("60").unwrap(), VideoFpsCap::Fps60);
    assert_eq!(VideoFpsCap::parse("30").unwrap(), VideoFpsCap::Fps30);
    assert_eq!(VideoFpsCap::parse("120").unwrap_err().exit_code(), 5);

    // effective_cap follows DEFAULT_FPS=60 on absent/invalid source_fps
    assert_eq!(VideoFpsCap::Original.effective_cap(Some(120.0)), None);
    assert_eq!(VideoFpsCap::Fps60.effective_cap(Some(30.0)), None);
    assert_eq!(VideoFpsCap::Fps60.effective_cap(Some(60.0)), None);
    assert_eq!(VideoFpsCap::Fps60.effective_cap(Some(59.94)), None);
    assert_eq!(VideoFpsCap::Fps60.effective_cap(Some(60.001)), Some(60));
    assert_eq!(VideoFpsCap::Fps60.effective_cap(Some(120.0)), Some(60));
    assert_eq!(VideoFpsCap::Fps60.effective_cap(None), None);
    assert_eq!(VideoFpsCap::Fps60.effective_cap(Some(f64::NAN)), None);
    assert_eq!(VideoFpsCap::Fps60.effective_cap(Some(f64::INFINITY)), None);
    assert_eq!(
        VideoFpsCap::Fps60.effective_cap(Some(f64::NEG_INFINITY)),
        None
    );
    assert_eq!(VideoFpsCap::Fps60.effective_cap(Some(-1.0)), None);
    assert_eq!(VideoFpsCap::Fps30.effective_cap(Some(30.0)), None);
    assert_eq!(VideoFpsCap::Fps30.effective_cap(Some(29.97)), None);
    assert_eq!(VideoFpsCap::Fps30.effective_cap(Some(30.001)), Some(30));
    assert_eq!(VideoFpsCap::Fps30.effective_cap(Some(60.0)), Some(30));
    assert_eq!(VideoFpsCap::Fps30.effective_cap(None), Some(30));
    assert_eq!(VideoFpsCap::Fps30.effective_cap(Some(0.0)), Some(30));
    assert_eq!(VideoFpsCap::Fps30.effective_cap(Some(f64::NAN)), Some(30));
    assert_eq!(
        VideoFpsCap::Fps30.effective_cap(Some(f64::INFINITY)),
        Some(30)
    );
    assert_eq!(
        VideoFpsCap::Fps30.effective_cap(Some(f64::NEG_INFINITY)),
        Some(30)
    );
    assert_eq!(VideoFpsCap::Fps30.effective_cap(Some(-1.0)), Some(30));

    let default_opts = ClipVideoOptions::default();
    assert!(default_opts.validate_for_codec("copy").is_ok());
    assert_eq!(default_opts.build_video_filter(Some(60.0)), None);
    assert_eq!(
        default_opts.format_summary_label("copy", Some(60.0)),
        "copy"
    );
    assert_eq!(
        default_opts.format_summary_label("h264", Some(60.0)),
        "h264"
    );

    for bad_with_copy in [
        ClipVideoOptions {
            resolution: VideoResolution::P1080,
            fps: VideoFpsCap::Original,
        },
        ClipVideoOptions {
            resolution: VideoResolution::P720,
            fps: VideoFpsCap::Original,
        },
        ClipVideoOptions {
            resolution: VideoResolution::Vertical1080x1920,
            fps: VideoFpsCap::Original,
        },
        ClipVideoOptions {
            resolution: VideoResolution::Original,
            fps: VideoFpsCap::Fps60,
        },
        ClipVideoOptions {
            resolution: VideoResolution::Original,
            fps: VideoFpsCap::Fps30,
        },
    ] {
        assert_eq!(
            bad_with_copy
                .validate_for_codec("copy")
                .unwrap_err()
                .exit_code(),
            5
        );
        assert!(bad_with_copy.validate_for_codec("h264").is_ok());
    }

    let r1080 = ClipVideoOptions {
        resolution: VideoResolution::P1080,
        fps: VideoFpsCap::Fps60,
    };
    assert_eq!(
        r1080.build_video_filter(Some(120.0)).as_deref(),
        Some("fps=60,scale='min(1920,iw)':'min(1080,ih)':force_original_aspect_ratio=decrease:force_divisible_by=2,setsar=1,format=yuv420p")
    );
    let r720 = ClipVideoOptions {
        resolution: VideoResolution::P720,
        fps: VideoFpsCap::Fps30,
    };
    assert_eq!(
        r720.build_video_filter(Some(60.0)).as_deref(),
        Some("fps=30,scale='min(1280,iw)':'min(720,ih)':force_original_aspect_ratio=decrease:force_divisible_by=2,setsar=1,format=yuv420p")
    );
    let f60 = ClipVideoOptions {
        resolution: VideoResolution::Original,
        fps: VideoFpsCap::Fps60,
    };
    assert_eq!(
        f60.build_video_filter(Some(120.0)).as_deref(),
        Some("fps=60,format=yuv420p")
    );
    let vertical_no_fps = ClipVideoOptions {
        resolution: VideoResolution::Vertical1080x1920,
        fps: VideoFpsCap::Original,
    };
    let v_no_fps = vertical_no_fps.build_video_filter(Some(60.0)).unwrap();
    assert!(v_no_fps.starts_with("split[bg][fg];"));
    assert!(v_no_fps.contains(
        "scale='min(1080,iw)':'min(1920,ih)':force_original_aspect_ratio=decrease:force_divisible_by=2,setsar=1[f]"
    ));
    assert!(v_no_fps.ends_with(",format=yuv420p"));

    let vertical_30 = ClipVideoOptions {
        resolution: VideoResolution::Vertical1080x1920,
        fps: VideoFpsCap::Fps30,
    };
    assert!(vertical_30
        .build_video_filter(Some(60.0))
        .unwrap()
        .starts_with("fps=30,split[bg][fg];"));
    assert_eq!(
        vertical_30.format_summary_label("h264", Some(60.0)),
        "h264, 1080x1920, 30fps"
    );
    assert_eq!(
        vertical_30.format_summary_label("h264", Some(24.0)),
        "h264, 1080x1920"
    );
    assert_eq!(vertical_30.format_summary_label("copy", Some(60.0)), "copy");
}

#[test]
fn ffmpeg_encodes_all_resolution_and_fps_variants_including_no_upscale_and_audioless() {
    let (Ok(ffmpeg), Ok(ffprobe)) = (find_ffmpeg(), find_ffprobe()) else {
        return;
    };
    if !has_libx264(&ffmpeg) {
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    let src_1080 = dir.path().join("src_1080_60.mp4");
    let src_small = dir.path().join("src_640_30.mp4");
    let src_no_audio = dir.path().join("src_no_audio.mp4");
    let src_120 = dir.path().join("src_120.mp4");

    assert!(Command::new(&ffmpeg)
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=1920x1080:rate=60:duration=0.6",
            "-f",
            "lavfi",
            "-i",
            "anullsrc=r=48000:cl=stereo",
            "-t",
            "0.6",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
        ])
        .arg(&src_1080)
        .status()
        .unwrap()
        .success());
    assert!(Command::new(&ffmpeg)
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=640x360:rate=30:duration=0.6",
            "-t",
            "0.6",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
        ])
        .arg(&src_small)
        .status()
        .unwrap()
        .success());
    assert!(Command::new(&ffmpeg)
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=1281x721:rate=60:duration=0.4",
            "-t",
            "0.4",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
        ])
        .arg(&src_no_audio)
        .status()
        .unwrap()
        .success());
    assert!(Command::new(&ffmpeg)
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=640x360:rate=120:duration=0.4",
            "-t",
            "0.4",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
        ])
        .arg(&src_120)
        .status()
        .unwrap()
        .success());

    let cases = [
        EncodeCase {
            name: "1080p",
            input: &src_1080,
            src_fps: Some(60.0),
            opts: ClipVideoOptions {
                resolution: VideoResolution::P1080,
                fps: VideoFpsCap::Original,
            },
            exp_w: 1920,
            exp_h: 1080,
            exp_fps: 60.0,
            exp_audio: true,
        },
        EncodeCase {
            name: "720p_30",
            input: &src_1080,
            src_fps: Some(60.0),
            opts: ClipVideoOptions {
                resolution: VideoResolution::P720,
                fps: VideoFpsCap::Fps30,
            },
            exp_w: 1280,
            exp_h: 720,
            exp_fps: 30.0,
            exp_audio: true,
        },
        EncodeCase {
            name: "orig_30",
            input: &src_1080,
            src_fps: Some(60.0),
            opts: ClipVideoOptions {
                resolution: VideoResolution::Original,
                fps: VideoFpsCap::Fps30,
            },
            exp_w: 1920,
            exp_h: 1080,
            exp_fps: 30.0,
            exp_audio: true,
        },
        EncodeCase {
            name: "vert_30",
            input: &src_1080,
            src_fps: Some(60.0),
            opts: ClipVideoOptions {
                resolution: VideoResolution::Vertical1080x1920,
                fps: VideoFpsCap::Fps30,
            },
            exp_w: 1080,
            exp_h: 1920,
            exp_fps: 30.0,
            exp_audio: true,
        },
        EncodeCase {
            name: "small_1080p_no_upscale",
            input: &src_small,
            src_fps: Some(30.0),
            opts: ClipVideoOptions {
                resolution: VideoResolution::P1080,
                fps: VideoFpsCap::Fps60,
            },
            exp_w: 640,
            exp_h: 360,
            exp_fps: 30.0,
            exp_audio: false,
        },
        EncodeCase {
            name: "odd_dims_no_audio_vert",
            input: &src_no_audio,
            src_fps: Some(60.0),
            opts: ClipVideoOptions {
                resolution: VideoResolution::Vertical1080x1920,
                fps: VideoFpsCap::Fps30,
            },
            exp_w: 1080,
            exp_h: 1920,
            exp_fps: 30.0,
            exp_audio: false,
        },
        EncodeCase {
            name: "fps60_cap_from_120",
            input: &src_120,
            src_fps: Some(120.0),
            opts: ClipVideoOptions {
                resolution: VideoResolution::Original,
                fps: VideoFpsCap::Fps60,
            },
            exp_w: 640,
            exp_h: 360,
            exp_fps: 60.0,
            exp_audio: false,
        },
    ];

    for c in cases {
        let out_path = dir.path().join(format!("{}.mp4", c.name));
        let mut cmd = Command::new(&ffmpeg);
        cmd.args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
            .arg(c.input);
        if let Some(vf) = c.opts.build_video_filter(c.src_fps) {
            cmd.args(["-vf", &vf]);
        }
        cmd.args(["-c:v", "libx264", "-preset", "ultrafast", "-c:a", "copy"])
            .arg(&out_path);
        assert!(cmd.status().unwrap().success(), "case {} failed", c.name);
        let (w, h, pix, sar, fps, has_audio) = ffprobe_video_info(&ffprobe, &out_path);
        assert_eq!(
            (w, h, pix.as_str(), sar.as_str(), has_audio),
            (c.exp_w, c.exp_h, "yuv420p", "1:1", c.exp_audio),
            "case {}",
            c.name
        );
        assert!(
            (fps - c.exp_fps).abs() < 0.5,
            "case {}: expected fps {}, got {fps}",
            c.name,
            c.exp_fps
        );
    }
}
