//! Layer 1 Golden Fixture differential test for PR 3-4b (`export::ffmpeg_runner`).

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use allaganeye_core::export::encoder::H264Encoder;
use allaganeye_core::export::ffmpeg_runner::{
    build_ffmpeg_args, is_gpu_encoder_failure, is_nvenc_decode_stage_failure, name_utf16_units,
    partial_suffix, FfmpegArgsParams,
};
use serde_json::Value;

fn fixture_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/oracle/export_ffmpeg_runner_3_4b.json")
}

fn parse_encoder(raw: &str) -> H264Encoder {
    match raw {
        "libx264" => H264Encoder::Libx264,
        "h264_nvenc" => H264Encoder::Nvenc,
        "h264_qsv" => H264Encoder::Qsv,
        "h264_amf" => H264Encoder::Amf,
        other => panic!("unexpected encoder {other}"),
    }
}

#[test]
fn export_ffmpeg_runner_matches_python_oracle() {
    let raw = std::fs::read_to_string(fixture_path()).expect("read fixture");
    let doc: Value = serde_json::from_str(&raw).expect("parse fixture");
    assert_eq!(doc["domain"], "export_ffmpeg_runner_3_4b");

    let gpu_cases = doc["is_gpu_encoder_failure"].as_array().unwrap();
    assert!(!gpu_cases.is_empty());
    for case in gpu_cases {
        let stderr = case["stderr"].as_str().unwrap();
        let enc = parse_encoder(case["encoder"].as_str().unwrap());
        let expected = case["matched"].as_bool().unwrap();
        assert_eq!(
            is_gpu_encoder_failure(stderr, enc),
            expected,
            "is_gpu_encoder_failure({stderr:?}, {enc:?})"
        );
    }

    let dec_cases = doc["is_nvenc_decode_stage_failure"].as_array().unwrap();
    assert!(!dec_cases.is_empty());
    for case in dec_cases {
        let stderr = case["stderr"].as_str().unwrap();
        let expected = case["matched"].as_bool().unwrap();
        assert_eq!(
            is_nvenc_decode_stage_failure(stderr),
            expected,
            "is_nvenc_decode_stage_failure({stderr:?})"
        );
    }

    for case in doc["partial_suffix"].as_array().unwrap() {
        let path = case["path"].as_str().unwrap();
        let expected = case["suffix"].as_str().unwrap();
        assert_eq!(partial_suffix(Path::new(path)), expected, "path={path}");
    }

    for case in doc["name_utf16_units"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let expected = case["units"].as_u64().unwrap() as usize;
        assert_eq!(name_utf16_units(name), expected, "name={name:?}");
    }

    for case in doc["build_ffmpeg_args"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let enc = parse_encoder(case["encoder"].as_str().unwrap());
        let actual: Vec<String> = build_ffmpeg_args(&FfmpegArgsParams {
            ffmpeg: OsStr::new("ffmpeg"),
            video: Path::new(case["video"].as_str().unwrap()),
            start: case["start"].as_f64().unwrap(),
            end: case["end"].as_f64().unwrap(),
            output: Path::new(case["output"].as_str().unwrap()),
            codec: case["codec"].as_str().unwrap(),
            encoder: enc,
            video_filter: case["video_filter"].as_str(),
            force_software_decode: case["force_software_decode"].as_bool().unwrap(),
        })
        .into_iter()
        .map(|s| s.to_string_lossy().into_owned())
        .collect();
        let expected: Vec<String> = case["args"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        assert_eq!(actual, expected, "build_ffmpeg_args case={name}");
    }
}
