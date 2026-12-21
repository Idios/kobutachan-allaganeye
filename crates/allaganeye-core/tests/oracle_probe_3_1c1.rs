use std::fs;
use std::path::PathBuf;

use allaganeye_core::ffmpeg_path::{error_message, Platform};
use allaganeye_core::video::probe::{
    parse_ffprobe_output, parse_frame_rate, parse_frame_rate_rational,
};
use allaganeye_core::video::probe_state::{PresenceState, ProbeFailurePolicy};
use serde_json::Value;

fn load_fixture() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/oracle/probe_3_1c1.json");
    let text = fs::read_to_string(&path).expect("oracle fixture must exist");
    serde_json::from_str(&text).expect("valid oracle JSON")
}

#[test]
fn oracle_ffmpeg_error_messages_parity() {
    let fx = load_fixture();
    let msgs = fx["ffmpeg_path"]["error_messages"].as_object().unwrap();
    for (key, plat) in [
        ("windows", Platform::Windows),
        ("macos", Platform::MacOs),
        ("linux", Platform::Linux),
    ] {
        assert_eq!(
            error_message("ffmpeg", plat),
            msgs[key].as_str().unwrap(),
            "error_message mismatch for {key}"
        );
    }
}

#[test]
fn oracle_probe_state_parity() {
    let fx = load_fixture();
    let states: Vec<Value> = [
        PresenceState::Present,
        PresenceState::Absent,
        PresenceState::Unknown,
    ]
    .iter()
    .map(|s| serde_json::to_value(s).unwrap())
    .collect();
    assert_eq!(Value::Array(states), fx["probe_state"]["presence_states"]);

    let policies: Vec<Value> = [ProbeFailurePolicy::Raise, ProbeFailurePolicy::Isolate]
        .iter()
        .map(|p| serde_json::to_value(p).unwrap())
        .collect();
    assert_eq!(
        Value::Array(policies),
        fx["probe_state"]["failure_policies"]
    );
}

#[test]
fn oracle_probe_frame_rates_and_json_parity() {
    let fx = load_fixture();
    for c in fx["probe"]["frame_rate_cases"].as_array().unwrap() {
        let rate = c["rate"].as_str().unwrap();
        let expected_fps = c["fps"].as_f64().unwrap();
        let got_fps = parse_frame_rate(rate);
        assert!(
            (got_fps - expected_fps).abs() < 1e-12,
            "fps mismatch for {rate:?}: got {got_fps}, expected {expected_fps}"
        );
        let exp_rat = c["rational"].as_array().unwrap();
        assert_eq!(
            parse_frame_rate_rational(rate),
            (
                exp_rat[0].as_u64().unwrap(),
                exp_rat[1].as_u64().unwrap()
            ),
            "rational mismatch for {rate:?}"
        );
    }

    for c in fx["probe"]["ffprobe_json_cases"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let stdout = c["stdout"].as_str().unwrap();
        let ok = c["ok"].as_bool().unwrap();
        match parse_ffprobe_output(stdout) {
            Ok(res) => {
                assert!(ok, "expected failure for {name}");
                let exp = &c["result"];
                assert!((res.duration - exp["duration"].as_f64().unwrap()).abs() < 1e-9);
                assert_eq!(res.width as u64, exp["width"].as_u64().unwrap());
                assert_eq!(res.height as u64, exp["height"].as_u64().unwrap());
                assert!((res.fps - exp["fps"].as_f64().unwrap()).abs() < 1e-9);
                assert_eq!(res.fps_num, exp["fps_num"].as_u64().unwrap());
                assert_eq!(res.fps_den, exp["fps_den"].as_u64().unwrap());
                assert_eq!(res.codec, exp["codec"].as_str().unwrap());
                assert_eq!(res.audio_codec.as_deref(), exp["audio_codec"].as_str());
            }
            Err(err) => {
                assert!(!ok, "unexpected failure for {name}: {err}");
                assert_eq!(
                    err.exit_code() as u64,
                    c["exit_code"].as_u64().unwrap(),
                    "exit code mismatch for {name}"
                );
            }
        }
    }
}
