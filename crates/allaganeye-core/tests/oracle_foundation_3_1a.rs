use std::fs;
use std::path::{Path, PathBuf};

use allaganeye_core::config::{SplitConfig, SUPPORTED_EXTENSIONS};
use allaganeye_core::error::{AllaganEyeError, ErrorKind, STDERR_TAIL_BYTES};
use allaganeye_core::export::paths::{path_error_note, strip_extended_prefix, utf16_units};
use allaganeye_core::integrity::check_cli;
use serde_json::Value;
use tempfile::TempDir;

fn load_fixture() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/oracle/foundation_3_1a.json");
    let text = fs::read_to_string(&path).expect("oracle fixture must exist");
    serde_json::from_str(&text).expect("valid oracle JSON")
}

#[test]
fn oracle_errors_parity() {
    let fx = load_fixture();
    let errs = &fx["errors"];
    assert_eq!(errs["stderr_tail_bytes"].as_u64().unwrap() as usize, STDERR_TAIL_BYTES);

    let codes = errs["exit_codes"].as_object().unwrap();
    for (name, kind) in [
        ("general", ErrorKind::General),
        ("input_file", ErrorKind::InputFile),
        ("video_processing", ErrorKind::VideoProcessing),
        ("detection", ErrorKind::Detection),
        ("config_validation", ErrorKind::ConfigValidation),
        ("metadata_conflict", ErrorKind::MetadataConflict),
        ("integrity", ErrorKind::Integrity),
    ] {
        assert_eq!(
            kind.exit_code() as u64,
            codes[name].as_u64().unwrap(),
            "exit code mismatch for {name}"
        );
    }

    for case in errs["verbose_cases"].as_array().unwrap() {
        let mut err = AllaganEyeError::general(case["message"].as_str().unwrap());
        let ctx = case["context"].as_object().unwrap();
        for (k, v) in ctx {
            err = err.with_context(k.clone(), v.as_str().unwrap());
        }
        assert_eq!(
            err.verbose_detail(),
            case["expected"].as_str().unwrap(),
            "verbose_detail mismatch for {}",
            case["name"]
        );
    }
}

#[test]
fn oracle_config_parity() {
    let fx = load_fixture();
    let cfg_fx = &fx["config"];
    let mut expected_exts: Vec<&str> = cfg_fx["supported_extensions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    expected_exts.sort();
    let mut actual_exts: Vec<&str> = SUPPORTED_EXTENSIONS.to_vec();
    actual_exts.sort();
    assert_eq!(actual_exts, expected_exts);

    for case in cfg_fx["cases"].as_array().unwrap() {
        let mut cfg = SplitConfig::default();
        let ov = case["overrides"].as_object().unwrap();
        if let Some(v) = ov.get("sample_interval").and_then(Value::as_f64) {
            cfg.sample_interval = v;
        }
        if let Some(v) = ov.get("blackout_threshold").and_then(Value::as_f64) {
            cfg.blackout_threshold = v;
        }
        if let Some(v) = ov.get("min_match_duration").and_then(Value::as_f64) {
            cfg.min_match_duration = v;
        }
        if let Some(v) = ov.get("min_blackout_duration").and_then(Value::as_f64) {
            cfg.min_blackout_duration = v;
        }
        if let Some(v) = ov.get("workers").and_then(Value::as_i64) {
            cfg.workers = Some(v as i32);
        }
        if let Some(v) = ov.get("gpu_vendor").and_then(Value::as_str) {
            cfg.gpu_vendor = Some(v.to_string());
        }
        let valid = case["valid"].as_bool().unwrap();
        match cfg.validate() {
            Ok(()) => assert!(valid, "expected failure for {}", case["name"]),
            Err(err) => {
                assert!(!valid, "unexpected failure for {}: {err}", case["name"]);
                assert_eq!(
                    err.exit_code() as u64,
                    case["exit_code"].as_u64().unwrap(),
                    "exit code mismatch for {}",
                    case["name"]
                );
            }
        }
    }
}

#[test]
fn oracle_paths_parity() {
    let fx = load_fixture();
    let paths_fx = &fx["paths"];

    for case in paths_fx["strip_extended_prefix_cases"].as_array().unwrap() {
        let input = case["input"].as_str().unwrap();
        let expected = case["expected"].as_str().unwrap();
        assert_eq!(
            strip_extended_prefix(Path::new(input)).to_string_lossy(),
            expected,
            "strip_extended_prefix mismatch for {input}"
        );
    }

    for case in paths_fx["utf16_units_cases"].as_array().unwrap() {
        let input = case["input"].as_str().unwrap();
        let expected = case["expected"].as_u64().unwrap() as usize;
        assert_eq!(utf16_units(input), expected, "utf16_units mismatch for {input}");
    }

    for case in paths_fx["path_error_note_cases"].as_array().unwrap() {
        let p = Path::new(case["path"].as_str().unwrap());
        let raw_code = case["winerror"]
            .as_i64()
            .or_else(|| case["errno"].as_i64())
            .map(|v| v as i32);
        let is_win = case["winerror"].is_i64();
        let got = path_error_note(p, raw_code, is_win, None);
        assert_eq!(
            got,
            case["expected"].as_str().unwrap(),
            "path_error_note mismatch for {}",
            case["name"]
        );
    }
}

#[test]
fn oracle_integrity_parity() {
    let fx = load_fixture();
    for case in fx["integrity"]["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let dir = TempDir::new().unwrap();
        let manifest = dir.path().join("integrity-manifest.json");
        match name {
            "happy_path" => {
                fs::write(dir.path().join("a.bin"), vec![b'x'; 100]).unwrap();
                fs::write(
                    &manifest,
                    r#"{"version": 1, "files": [{"path": "a.bin", "size": 100}]}"#,
                )
                .unwrap();
            }
            "within_tolerance" => {
                fs::write(dir.path().join("b.bin"), vec![b'x'; 105]).unwrap();
                fs::write(
                    &manifest,
                    r#"{"version": 1, "files": [{"path": "b.bin", "size": 100, "tolerance_bytes": 10}]}"#,
                )
                .unwrap();
            }
            "missing_file" => {
                fs::write(
                    &manifest,
                    r#"{"version": 1, "files": [{"path": "absent.bin", "size": 10}]}"#,
                )
                .unwrap();
            }
            "size_mismatch" => {
                fs::write(dir.path().join("tiny.bin"), vec![b'x'; 50]).unwrap();
                fs::write(
                    &manifest,
                    r#"{"version": 1, "files": [{"path": "tiny.bin", "size": 100, "tolerance_bytes": 0}]}"#,
                )
                .unwrap();
            }
            "missing_files_key" => {
                fs::write(&manifest, r#"{"version": 1}"#).unwrap();
            }
            "bom_rejected" => {
                let mut bytes = vec![0xEF, 0xBB, 0xBF];
                bytes.extend_from_slice(br#"{"version": 1, "files": []}"#);
                fs::write(&manifest, bytes).unwrap();
            }
            other => panic!("unexpected oracle integrity case: {other}"),
        }

        let expected_ok = case["ok"].as_bool().unwrap();
        match check_cli(&manifest, dir.path(), None) {
            Ok(()) => assert!(expected_ok, "expected failure for {name}"),
            Err(err) => {
                assert!(!expected_ok, "unexpected failure for {name}: {err}");
                assert_eq!(err.exit_code() as u64, case["exit_code"].as_u64().unwrap());
                if let Some(needle) = case.get("error_contains").and_then(Value::as_str) {
                    assert!(
                        err.message().contains(needle),
                        "case {name}: expected {needle:?} in {:?}",
                        err.message()
                    );
                }
            }
        }
    }
}
