//! Integration tests for hidden `allaganeye encoder-slots` CLI
//! (port of `tests/test_encoder_slots_cli.py`, 3 tests).

use assert_cmd::cargo::cargo_bin_cmd;
use serde_json::{json, Value};

#[test]
fn encoder_slots_outputs_json_array_for_nvenc() {
    let output = cargo_bin_cmd!("allaganeye")
        .env_remove("ALLAGANEYE_EXPORT_CONCURRENCY")
        .args([
            "encoder-slots",
            "--vendors",
            "nvidia",
            "--preference",
            "nvidia,amd,intel",
            "--gpu-models",
            "NVIDIA GeForce RTX 5090",
        ])
        .assert()
        .success()
        .get_output()
        .clone();
    let parsed: Vec<Value> = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(parsed.len(), 3);
    assert!(parsed.iter().all(|s| s["encoder_kind"] == "Nvenc"));
    let indices: Vec<u64> = parsed.iter().map(|s| s["slot_index"].as_u64().unwrap()).collect();
    assert_eq!(indices, vec![0, 1, 2]);
    let labels: Vec<&str> = parsed.iter().map(|s| s["display_label"].as_str().unwrap()).collect();
    assert_eq!(labels, vec!["NVENC #1", "NVENC #2", "NVENC #3"]);
}

#[test]
fn encoder_slots_libx264_when_no_vendors() {
    let output = cargo_bin_cmd!("allaganeye")
        .env_remove("ALLAGANEYE_EXPORT_CONCURRENCY")
        .args([
            "encoder-slots",
            "--vendors",
            "",
            "--preference",
            "nvidia,amd,intel",
            "--gpu-models",
            "",
        ])
        .assert()
        .success()
        .get_output()
        .clone();
    let parsed: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        parsed,
        json!([{"slot_index": 0, "encoder_kind": "Libx264", "display_label": "libx264 (CPU)"}])
    );
}

#[test]
fn encoder_slots_multiple_vendors_first_pref_wins() {
    let output = cargo_bin_cmd!("allaganeye")
        .env_remove("ALLAGANEYE_EXPORT_CONCURRENCY")
        .args([
            "encoder-slots",
            "--vendors",
            "nvidia,amd",
            "--preference",
            "amd,nvidia",
            "--gpu-models",
            "AMD Radeon,NVIDIA RTX 4060",
        ])
        .assert()
        .success()
        .get_output()
        .clone();
    let parsed: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        parsed,
        json!([{"slot_index": 0, "encoder_kind": "Amf", "display_label": "AMF"}])
    );
}
