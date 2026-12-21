use std::ffi::OsString;
use std::path::Path;

use allaganeye_core::video::frame_source::{
    build_gray_probe_args, build_rgb_hires_probe_args, build_rgb_lowres_probe_args,
    PROBE_FRAME_TIMEOUT,
};
use allaganeye_core::video::splitter::{
    build_ffmpeg_split_args, ffmpeg_split_with_bin, split_timeout_secs, SplitOptions,
};
use serde_json::Value;

fn load_fixture() -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/oracle/splitter_3_2b2.json"
    );
    let raw = std::fs::read_to_string(path).expect("read splitter_3_2b2.json");
    serde_json::from_str(&raw).expect("parse splitter_3_2b2.json")
}

fn as_string_vec(value: &Value) -> Vec<String> {
    value
        .as_array()
        .expect("array")
        .iter()
        .map(|v| v.as_str().expect("string token").to_string())
        .collect()
}

fn assert_argv_matches(actual: &[OsString], expected: &[String], numeric_flags: &[&str]) {
    assert_eq!(actual.len(), expected.len(), "argv length mismatch: {actual:?} vs {expected:?}");
    for i in 0..actual.len() {
        let act = actual[i].to_str().expect("utf-8 arg");
        let exp = &expected[i];
        let is_numeric = i > 0 && numeric_flags.contains(&expected[i - 1].as_str());
        if is_numeric {
            let a: f64 = act.parse().expect("actual numeric arg");
            let e: f64 = exp.parse().expect("expected numeric arg");
            assert!(
                (a - e).abs() < 1e-9,
                "numeric arg mismatch at index {i} (flag {}): {a} vs {e}",
                expected[i - 1]
            );
        } else {
            assert_eq!(act, exp, "arg mismatch at index {i}");
        }
    }
}

#[test]
fn oracle_splitter_and_probe_args_match_python() {
    let fixture = load_fixture();
    assert_eq!(fixture["schema_version"].as_u64(), Some(1));
    assert_eq!(fixture["domain"].as_str(), Some("splitter_3_2b2"));

    for case in fixture["split_cases"].as_array().expect("split_cases") {
        let start = case["start"].as_f64().expect("start");
        let end = case["end"].as_f64().expect("end");
        let expected_args = as_string_vec(&case["args"]);
        let expected_timeout = case["timeout"].as_u64().expect("timeout");

        let actual_args =
            build_ffmpeg_split_args(Path::new("input.mp4"), start, end, Path::new("match_001.mp4"));
        assert_argv_matches(&actual_args, &expected_args, &["-ss", "-to"]);
        assert_eq!(
            split_timeout_secs(end - start),
            expected_timeout,
            "timeout mismatch for ({start}, {end})"
        );
    }

    for case in fixture["probe_arg_cases"]
        .as_array()
        .expect("probe_arg_cases")
    {
        let kind = case["kind"].as_str().expect("kind");
        let ts = case["timestamp"].as_f64().expect("timestamp");
        let expected_args = as_string_vec(&case["args"]);
        let expected_timeout = case["timeout"].as_u64().expect("timeout");

        let actual_args = match kind {
            "gray" => build_gray_probe_args(Path::new("sample.mp4"), ts),
            "rgb_lowres" => build_rgb_lowres_probe_args(Path::new("sample.mp4"), ts),
            "rgb_hires" => build_rgb_hires_probe_args(Path::new("sample.mp4"), ts),
            other => panic!("unexpected probe kind: {other}"),
        };
        assert_argv_matches(&actual_args, &expected_args, &["-ss"]);
        assert_eq!(PROBE_FRAME_TIMEOUT.as_secs(), expected_timeout);
    }
}

#[test]
fn oracle_splitter_not_found_message_matches_python() {
    let fixture = load_fixture();
    let expected = fixture["error_messages"]["not_found"]
        .as_str()
        .expect("not_found message");

    let missing = Path::new("/nonexistent-dir-pr3-2b2/definitely-missing-ffmpeg");
    let err = ffmpeg_split_with_bin(
        Path::new("input.mp4"),
        0.0,
        10.0,
        Path::new("match_001.mp4"),
        missing,
        &SplitOptions::default(),
    )
    .expect_err("missing ffmpeg must fail");
    assert_eq!(err.message(), expected);
}

#[cfg(unix)]
#[test]
fn oracle_splitter_stderr_and_timeout_messages_match_python() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::time::Duration;
    use tempfile::TempDir;

    fn write_script(dir: &Path, name: &str, body: &str) -> std::path::PathBuf {
        let path = dir.join(name);
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("write script");
        let mut perms = fs::metadata(&path).expect("metadata").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&path, perms).expect("chmod");
        path
    }

    let fixture = load_fixture();
    let dir = TempDir::new().expect("tempdir");

    let ascii_stderr = format!("{}{}", "A".repeat(100), "B".repeat(500));
    let ascii_script = write_script(
        dir.path(),
        "fail_ascii.sh",
        &format!("printf '%s' '{ascii_stderr}' >&2\nexit 1"),
    );
    let err = ffmpeg_split_with_bin(
        Path::new("input.mp4"),
        0.0,
        10.0,
        Path::new("match_001.mp4"),
        &ascii_script,
        &SplitOptions::default(),
    )
    .expect_err("ascii nonzero must fail");
    assert_eq!(
        err.message(),
        fixture["error_messages"]["nonzero_ascii_tail"]
            .as_str()
            .expect("nonzero_ascii_tail")
    );

    let utf8_stderr = format!("{}{}", "あ".repeat(100), "い".repeat(500));
    let utf8_script = write_script(
        dir.path(),
        "fail_utf8.sh",
        &format!("printf '%s' '{utf8_stderr}' >&2\nexit 1"),
    );
    let err = ffmpeg_split_with_bin(
        Path::new("input.mp4"),
        0.0,
        10.0,
        Path::new("match_001.mp4"),
        &utf8_script,
        &SplitOptions::default(),
    )
    .expect_err("utf8 nonzero must fail");
    assert_eq!(
        err.message(),
        fixture["error_messages"]["nonzero_utf8_tail"]
            .as_str()
            .expect("nonzero_utf8_tail")
    );

    let sleep_script = write_script(dir.path(), "sleep.sh", "exec sleep 5");
    let opts = SplitOptions {
        timeout_override: Some(Duration::from_secs(1)),
        ..SplitOptions::default()
    };
    let err = ffmpeg_split_with_bin(
        Path::new("input.mp4"),
        0.0,
        10.0,
        Path::new("match_001.mp4"),
        &sleep_script,
        &opts,
    )
    .expect_err("sleep must time out");
    let expected_timed_out = fixture["error_messages"]["timed_out"]
        .as_str()
        .expect("timed_out")
        .replace("120s", "1s");
    assert_eq!(err.message(), expected_timed_out);
}
