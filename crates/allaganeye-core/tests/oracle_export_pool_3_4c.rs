//! Layer 1 Golden Fixture differential test for PR 3-4c (`export::pool`).

use std::path::{Component, PathBuf};

use allaganeye_core::export::pool::{
    format_filename_with_date, format_start_for_filename, identity_key_for,
    is_win32_reserved_name, ExportMatch,
};
use serde_json::Value;

fn fixture_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/oracle/export_pool_3_4c.json")
}

#[test]
fn export_pool_matches_python_oracle() {
    let raw = std::fs::read_to_string(fixture_path()).expect("read fixture");
    let doc: Value = serde_json::from_str(&raw).expect("parse fixture");
    assert_eq!(doc["domain"], "export_pool_3_4c");

    for case in doc["format_start_for_filename"].as_array().unwrap() {
        let label = case["label"].as_str().unwrap();
        let val = match case["kind"].as_str().unwrap() {
            "nan" => f64::NAN,
            "pos_inf" => f64::INFINITY,
            "neg_inf" => f64::NEG_INFINITY,
            _ => case["seconds"].as_f64().unwrap(),
        };
        let expected = case["formatted"].as_str().unwrap();
        assert_eq!(format_start_for_filename(val), expected, "label={label}");
    }

    for case in doc["format_filename"].as_array().unwrap() {
        let m = ExportMatch {
            index: case["index"].as_u64().unwrap() as usize,
            start: case["start"].as_f64().unwrap(),
            end: 0.0,
            type_label: case["type_label"].as_str().unwrap().to_string(),
            video_filter: None,
        };
        let pat = case["pattern"].as_str().unwrap();
        let expected = case["rendered"].as_str().unwrap();
        assert_eq!(
            format_filename_with_date(&m, pat, "2026-12-22"),
            expected,
            "pattern={pat}"
        );
    }

    for case in doc["identity_key"].as_array().unwrap() {
        let mut p = PathBuf::from("/sandbox");
        for seg in case["parts"].as_array().unwrap() {
            p.push(seg.as_str().unwrap());
        }
        let extract_normal = |path: &PathBuf| -> Vec<String> {
            path.components()
                .filter_map(|c| match c {
                    Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
                    _ => None,
                })
                .collect()
        };
        let win_actual = extract_normal(&identity_key_for(&p, true));
        let posix_actual = extract_normal(&identity_key_for(&p, false));
        let win_expected: Vec<String> = case["windows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        let posix_expected: Vec<String> = case["posix"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        assert_eq!(win_actual, win_expected);
        assert_eq!(posix_actual, posix_expected);
    }

    for case in doc["win32_reserved_names"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let expected = case["reserved"].as_bool().unwrap();
        assert_eq!(is_win32_reserved_name(name), expected, "name={name}");
    }
}
