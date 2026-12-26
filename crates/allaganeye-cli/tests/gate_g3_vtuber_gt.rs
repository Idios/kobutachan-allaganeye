//! G3 VTuber timeline GT regression gate (port of `tests/test_vtuber_gt_regression.py`, `#895`).
//!
//! All unit/corpus tests run on every PR in `cargo nextest`.
//! The 6 real-VOD GT tests are `#[ignore = "real video: G3 VTuber GT"]` for Windows execution.

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use assert_cmd::cargo::cargo_bin_cmd;
use serde_json::{json, Value};

const EXPECTED_GT_STEMS: &[&str] = &["gyawa", "kyuma", "meteor", "shikke", "shinryu", "shirurori"];

const REQUIRED_GT_FIELDS: &[&str] = &[
    "source_file",
    "source_size_bytes",
    "source_dir_label",
    "source_env_var",
    "tolerance_sec",
    "inclusive_slack_sec",
    "matches",
];

const REQUIRED_MATCH_FIELDS: &[&str] = &["index", "start_time", "end_time", "type"];
const REQUIRE_ALL_ENV: &str = "ALLAGANEYE_VTUBER_GT_REQUIRE_ALL";
const FALSE_LITERALS: &[&str] = &["", "0", "false", "no", "off"];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

fn gt_dir() -> PathBuf {
    repo_root().join("tests/baselines/v0.3.0/vtuber-gt")
}

fn source_root_spec(label: &str) -> Option<(&'static str, PathBuf)> {
    let test_data = repo_root().join("test-data");
    match label {
        "vtuber-samples" => Some(("ALLAGANEYE_SAMPLE_VIDEO_DIR_VTUBER", test_data)),
        "gyawa_vatos" => Some(("ALLAGANEYE_SAMPLE_VIDEO_DIR_GYAWA", test_data)),
        _ => None,
    }
}

fn env_flag(environ: &BTreeMap<String, String>, name: &str) -> bool {
    let val = environ.get(name).map(|s| s.trim().to_ascii_lowercase()).unwrap_or_default();
    !FALSE_LITERALS.contains(&val.as_str())
}

fn apply_expected_merge(matches: &[Value]) -> Result<Vec<Value>, String> {
    let mut result = Vec::new();
    let mut i = 0;
    let n = matches.len();
    while i < n {
        let mut last = i;
        while matches[last]
            .get("expected_merge_with_next")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            if last + 1 >= n {
                return Err(format!(
                    "expected_merge_with_next=true on last match (index {})",
                    matches[last]["index"]
                ));
            }
            last += 1;
        }
        let mut merged = matches[i].as_object().cloned().ok_or("match must be object")?;
        if last > i {
            merged.insert("end_time".into(), matches[last]["end_time"].clone());
            merged.remove("expected_merge_with_next");
            let indices: Vec<Value> = matches[i..=last].iter().map(|m| m["index"].clone()).collect();
            merged.insert("merged_indices".into(), Value::Array(indices));
        }
        result.push(Value::Object(merged));
        i = last + 1;
    }
    Ok(result)
}

#[derive(Debug, PartialEq)]
struct Violation {
    index: Value,
    start_err: f64,
    end_err: f64,
    direction: &'static str,
}

#[derive(Debug)]
struct ComparisonReport {
    matched: usize,
    missed: Vec<Value>,
    spurious: Vec<f64>,
    boundary_errors: Vec<(Value, f64, f64)>,
    max_abs_error: f64,
    violations: Vec<Violation>,
}

fn compare_detection_to_gt(
    detected: &[Value],
    gt_matches: &[Value],
    tolerance_sec: f64,
    inclusive_slack_sec: f64,
) -> ComparisonReport {
    let mut unmatched_det: Vec<usize> = (0..detected.len()).collect();
    let mut matched_pairs: Vec<(usize, usize)> = Vec::new();
    for (gi, g) in gt_matches.iter().enumerate() {
        let g_start = g["start_time"].as_f64().unwrap();
        let g_end = g["end_time"].as_f64().unwrap();
        let mut best: Option<(usize, usize, f64)> = None;
        for (pos, &di) in unmatched_det.iter().enumerate() {
            let d = &detected[di];
            let d_start = d["start_time"].as_f64().unwrap();
            let d_end = d["end_time"].as_f64().unwrap();
            let ov = d_end.min(g_end) - d_start.max(g_start);
            if ov > 0.0 && best.is_none_or(|b| ov > b.2) {
                best = Some((pos, di, ov));
            }
        }
        if let Some((pos, di, _)) = best {
            matched_pairs.push((gi, di));
            unmatched_det.remove(pos);
        }
    }
    let matched_gt: BTreeSet<usize> = matched_pairs.iter().map(|&(gi, _)| gi).collect();
    let missed: Vec<Value> = gt_matches
        .iter()
        .enumerate()
        .filter(|(gi, _)| !matched_gt.contains(gi))
        .map(|(_, g)| g["index"].clone())
        .collect();
    let spurious: Vec<f64> = unmatched_det
        .iter()
        .map(|&di| detected[di]["start_time"].as_f64().unwrap())
        .collect();
    let mut boundary_errors = Vec::new();
    let mut violations = Vec::new();
    let mut max_abs_error = 0.0f64;
    for (gi, di) in &matched_pairs {
        let g = &gt_matches[*gi];
        let d = &detected[*di];
        let start_err = d["start_time"].as_f64().unwrap() - g["start_time"].as_f64().unwrap();
        let end_err = d["end_time"].as_f64().unwrap() - g["end_time"].as_f64().unwrap();
        max_abs_error = max_abs_error.max(start_err.abs()).max(end_err.abs());
        boundary_errors.push((g["index"].clone(), start_err, end_err));
        let direction = if start_err > tolerance_sec {
            Some("start_loss")
        } else if start_err < -inclusive_slack_sec {
            Some("start_excess")
        } else if end_err < -tolerance_sec {
            Some("end_loss")
        } else if end_err > inclusive_slack_sec {
            Some("end_excess")
        } else {
            None
        };
        if let Some(direction) = direction {
            violations.push(Violation {
                index: g["index"].clone(),
                start_err,
                end_err,
                direction,
            });
        }
    }
    ComparisonReport {
        matched: matched_pairs.len(),
        missed,
        spurious,
        boundary_errors,
        max_abs_error,
        violations,
    }
}

fn resolve_source_dir(gt: &Value, environ: &BTreeMap<String, String>) -> Result<PathBuf, String> {
    let label = gt
        .get("source_dir_label")
        .and_then(Value::as_str)
        .ok_or_else(|| "source_dir_label must be a string".to_string())?;
    let (env_var, default_dir) = source_root_spec(label)
        .ok_or_else(|| format!("unknown source_dir_label {label:?}"))?;
    let declared = gt.get("source_env_var").and_then(Value::as_str);
    if declared != Some(env_var) {
        return Err(format!(
            "source_env_var {declared:?} does not match source_dir_label {label:?} (expected {env_var:?})"
        ));
    }
    Ok(match environ.get(env_var).filter(|v| !v.is_empty()) {
        Some(v) => PathBuf::from(v),
        None => default_dir,
    })
}

fn validate_gt_document(gt: &Value) -> Result<(), String> {
    let obj = gt.as_object().ok_or("GT json must be object")?;
    let missing: Vec<&str> = REQUIRED_GT_FIELDS
        .iter()
        .copied()
        .filter(|k| !obj.contains_key(*k))
        .collect();
    if !missing.is_empty() {
        return Err(format!("GT json missing required field(s): {missing:?}"));
    }
    let source_file = obj["source_file"].as_str().unwrap_or("");
    if source_file.trim().is_empty() {
        return Err("source_file must be a non-empty string".into());
    }
    let size_val = &obj["source_size_bytes"];
    if size_val.is_boolean() || size_val.as_i64().is_none_or(|n| n <= 0) {
        return Err(format!("source_size_bytes must be positive int, got {size_val}"));
    }
    for name in ["tolerance_sec", "inclusive_slack_sec"] {
        let v = &obj[name];
        if v.is_boolean() || v.as_f64().is_none_or(|n| !n.is_finite() || n <= 0.0) {
            return Err(format!("{name} must be positive number, got {v}"));
        }
    }
    resolve_source_dir(gt, &BTreeMap::new())?;
    let matches = obj["matches"]
        .as_array()
        .filter(|a| !a.is_empty())
        .ok_or("matches must be a non-empty list")?;
    let mut prev_end: Option<f64> = None;
    for (pos, m) in matches.iter().enumerate() {
        let mo = m.as_object().ok_or_else(|| format!("matches[{pos}] must be object"))?;
        let mk: Vec<&str> = REQUIRED_MATCH_FIELDS
            .iter()
            .copied()
            .filter(|k| !mo.contains_key(*k))
            .collect();
        if !mk.is_empty() {
            return Err(format!("matches[{pos}] missing field(s): {mk:?}"));
        }
        if mo["index"].as_u64() != Some((pos + 1) as u64) {
            return Err(format!("matches[{pos}] index is not 1-origin sequential"));
        }
        let start = mo["start_time"].as_f64().ok_or("start_time must be number")?;
        let end = mo["end_time"].as_f64().ok_or("end_time must be number")?;
        if start >= end {
            return Err(format!("matches[{pos}] start_time {start} must be < end_time {end}"));
        }
        if let Some(pe) = prev_end {
            if start <= pe {
                return Err(format!("matches[{pos}] overlaps previous end_time {pe}"));
            }
        }
        prev_end = Some(end);
        if let Some(flag) = mo.get("expected_merge_with_next") {
            if !flag.is_boolean() {
                return Err(format!("matches[{pos}] expected_merge_with_next must be bool"));
            }
        }
    }
    apply_expected_merge(matches)?;
    Ok(())
}

enum SourceCheck {
    Found(PathBuf),
    Missing(String),
}

fn require_gt_source(gt: &Value, environ: &BTreeMap<String, String>) -> Result<SourceCheck, String> {
    let video = resolve_source_dir(gt, environ)?.join(gt["source_file"].as_str().unwrap());
    if !video.is_file() {
        let msg = format!("sample video not found: {}", video.display());
        if env_flag(environ, REQUIRE_ALL_ENV) {
            return Err(format!("{msg} ({REQUIRE_ALL_ENV} set; 6 source gate must not degrade)"));
        }
        return Ok(SourceCheck::Missing(msg));
    }
    let actual_size = fs::metadata(&video).unwrap().len();
    let expected_size = gt["source_size_bytes"].as_u64().unwrap();
    if actual_size != expected_size {
        return Err(format!(
            "source size mismatch for {}: actual {actual_size} != GT source_size_bytes {expected_size}",
            video.display()
        ));
    }
    Ok(SourceCheck::Found(video))
}

fn run_vtuber_gt(stem: &str) {
    let gt_path = gt_dir().join(format!("{stem}.json"));
    let gt: Value = serde_json::from_str(&fs::read_to_string(&gt_path).unwrap()).unwrap();
    validate_gt_document(&gt).unwrap();
    let environ: BTreeMap<String, String> = env::vars().collect();
    let video = match require_gt_source(&gt, &environ).unwrap() {
        SourceCheck::Found(p) => p,
        SourceCheck::Missing(msg) => panic!("{msg}"),
    };
    let tmp = tempfile::tempdir().unwrap();
    let out_dir = tmp.path().join("out");
    cargo_bin_cmd!("allaganeye")
        .args([
            "detect",
            video.to_str().unwrap(),
            "--vtuber",
            "-o",
            out_dir.to_str().unwrap(),
            "--no-cache",
            "--no-indicators",
        ])
        .assert()
        .success();
    let meta: Value =
        serde_json::from_str(&fs::read_to_string(out_dir.join("metadata.json")).unwrap()).unwrap();
    let detected = meta["matches"].as_array().expect("matches array");
    let gt_merged = apply_expected_merge(gt["matches"].as_array().unwrap()).unwrap();
    let report = compare_detection_to_gt(
        detected,
        &gt_merged,
        gt["tolerance_sec"].as_f64().unwrap(),
        gt["inclusive_slack_sec"].as_f64().unwrap(),
    );
    assert!(
        report.missed.is_empty() && report.spurious.is_empty() && report.violations.is_empty(),
        "VTuber GT mismatch for {stem}: missed={:?}, spurious={:?}, violations={:?}, max_abs_error={}",
        report.missed,
        report.spurious,
        report.violations,
        report.max_abs_error
    );
}

fn stub_gt() -> Value {
    json!({
        "source_file": "sample.mp4",
        "source_size_bytes": 1234,
        "source_dir_label": "vtuber-samples",
        "source_env_var": "ALLAGANEYE_SAMPLE_VIDEO_DIR_VTUBER",
        "tolerance_sec": 15.0,
        "inclusive_slack_sec": 300.0,
        "matches": [
            { "index": 1, "start_time": 100.0, "end_time": 500.0, "type": "fl_match" },
            { "index": 2, "start_time": 600.0, "end_time": 1000.0, "type": "fl_match" }
        ]
    })
}

// --- Fast unit & corpus tests ---

#[test]
fn apply_expected_merge_cases() {
    let no_flags = vec![
        json!({ "index": 1, "start_time": 100.0, "end_time": 500.0 }),
        json!({ "index": 2, "start_time": 600.0, "end_time": 1000.0 }),
    ];
    let r = apply_expected_merge(&no_flags).unwrap();
    assert_eq!(r.len(), 2);
    assert_eq!(r[0]["index"], 1);

    let pair = vec![
        json!({ "index": 1, "start_time": 100.0, "end_time": 500.0, "type": "fl_match", "expected_merge_with_next": true }),
        json!({ "index": 2, "start_time": 510.0, "end_time": 1000.0, "type": "unknown" }),
    ];
    let rp = apply_expected_merge(&pair).unwrap();
    assert_eq!(rp.len(), 1);
    assert_eq!(rp[0]["start_time"], 100.0);
    assert_eq!(rp[0]["end_time"], 1000.0);
    assert_eq!(rp[0]["type"], "fl_match");
    assert!(rp[0].get("expected_merge_with_next").is_none());
    assert_eq!(rp[0]["merged_indices"], json!([1, 2]));

    let chain4 = vec![
        json!({ "index": 1, "start_time": 10.0, "end_time": 20.0, "expected_merge_with_next": true }),
        json!({ "index": 2, "start_time": 25.0, "end_time": 35.0, "expected_merge_with_next": true }),
        json!({ "index": 3, "start_time": 40.0, "end_time": 50.0, "expected_merge_with_next": true }),
        json!({ "index": 4, "start_time": 55.0, "end_time": 65.0 }),
        json!({ "index": 5, "start_time": 100.0, "end_time": 200.0 }),
    ];
    let rc = apply_expected_merge(&chain4).unwrap();
    assert_eq!(rc.len(), 2);
    assert_eq!(rc[0]["end_time"], 65.0);
    assert_eq!(rc[0]["merged_indices"], json!([1, 2, 3, 4]));
    assert_eq!(rc[1]["index"], 5);

    let trailing = vec![
        json!({ "index": 1, "start_time": 10.0, "end_time": 20.0, "expected_merge_with_next": true }),
    ];
    assert!(apply_expected_merge(&trailing).is_err());

    let chain_trailing = vec![
        json!({ "index": 1, "start_time": 10.0, "end_time": 20.0, "expected_merge_with_next": true }),
        json!({ "index": 2, "start_time": 25.0, "end_time": 35.0, "expected_merge_with_next": true }),
    ];
    assert!(apply_expected_merge(&chain_trailing).is_err());
    assert!(apply_expected_merge(&[]).unwrap().is_empty());
}

#[test]
fn compare_unit_and_asymmetric_tolerance() {
    let gt = vec![
        json!({ "index": 1, "start_time": 100.0, "end_time": 500.0 }),
        json!({ "index": 2, "start_time": 600.0, "end_time": 1000.0 }),
    ];
    let exact = compare_detection_to_gt(&gt, &gt, 15.0, 300.0);
    assert_eq!(exact.matched, 2);
    assert!(exact.missed.is_empty());
    assert!(exact.spurious.is_empty());
    assert!(exact.violations.is_empty());
    assert_eq!(exact.max_abs_error, 0.0);

    let det_ms = vec![
        json!({ "start_time": 102.0, "end_time": 495.0 }),
        json!({ "start_time": 2000.0, "end_time": 2500.0 }),
    ];
    let ms = compare_detection_to_gt(&det_ms, &gt, 15.0, 300.0);
    assert_eq!(ms.matched, 1);
    assert_eq!(ms.missed, vec![json!(2)]);
    assert_eq!(ms.spurious, vec![2000.0]);
    assert_eq!(ms.boundary_errors, vec![(json!(1), 2.0, -5.0)]);

    let single_gt = vec![json!({ "index": 1, "start_time": 1000.0, "end_time": 2000.0 })];
    let loss = compare_detection_to_gt(
        &[json!({ "start_time": 1016.0, "end_time": 2000.0 })],
        &single_gt,
        15.0,
        300.0,
    );
    assert_eq!(loss.violations[0].direction, "start_loss");

    let excess_ok = compare_detection_to_gt(
        &[json!({ "start_time": 750.0, "end_time": 2000.0 })],
        &single_gt,
        15.0,
        300.0,
    );
    assert!(excess_ok.violations.is_empty());
    assert_eq!(excess_ok.max_abs_error, 250.0);

    let excess_fail = compare_detection_to_gt(
        &[json!({ "start_time": 699.0, "end_time": 2000.0 })],
        &single_gt,
        15.0,
        300.0,
    );
    assert_eq!(excess_fail.violations[0].direction, "start_excess");

    let tighter = compare_detection_to_gt(
        &[json!({ "start_time": 900.0, "end_time": 2000.0 })],
        &single_gt,
        15.0,
        50.0,
    );
    assert_eq!(tighter.violations[0].direction, "start_excess");
}

#[test]
fn env_flag_and_resolve_source_dir() {
    for v in ["1", "true", "TRUE", "yes", "on"] {
        let env = BTreeMap::from([(REQUIRE_ALL_ENV.to_string(), v.to_string())]);
        assert!(env_flag(&env, REQUIRE_ALL_ENV));
    }
    for v in ["", "0", "false", "no", "off", "  "] {
        let env = BTreeMap::from([(REQUIRE_ALL_ENV.to_string(), v.to_string())]);
        assert!(!env_flag(&env, REQUIRE_ALL_ENV));
    }
    assert!(!env_flag(&BTreeMap::new(), REQUIRE_ALL_ENV));

    let gt = stub_gt();
    let custom = BTreeMap::from([(
        "ALLAGANEYE_SAMPLE_VIDEO_DIR_VTUBER".to_string(),
        "/custom/dir".to_string(),
    )]);
    assert_eq!(resolve_source_dir(&gt, &custom).unwrap(), PathBuf::from("/custom/dir"));
    assert_eq!(resolve_source_dir(&gt, &BTreeMap::new()).unwrap(), repo_root().join("test-data"));

    let gyawa = json!({
        "source_dir_label": "gyawa_vatos",
        "source_env_var": "ALLAGANEYE_SAMPLE_VIDEO_DIR_GYAWA"
    });
    let gyawa_env = BTreeMap::from([(
        "ALLAGANEYE_SAMPLE_VIDEO_DIR_GYAWA".to_string(),
        "/gyawa/dir".to_string(),
    )]);
    assert_eq!(resolve_source_dir(&gyawa, &gyawa_env).unwrap(), PathBuf::from("/gyawa/dir"));

    let null_env = json!({ "source_dir_label": "vtuber-samples", "source_env_var": null });
    assert!(resolve_source_dir(&null_env, &BTreeMap::new()).is_err());

    let bad_label = json!({ "source_dir_label": "unknown", "source_env_var": "X" });
    assert!(resolve_source_dir(&bad_label, &BTreeMap::new()).is_err());
}

#[test]
fn require_gt_source_handles_match_size_mismatch_and_missing() {
    let tmp = tempfile::tempdir().unwrap();
    let video = tmp.path().join("sample.mp4");
    fs::write(&video, b"abcd").unwrap();
    let mut gt = stub_gt();
    gt["source_size_bytes"] = json!(4);
    let env = BTreeMap::from([(
        "ALLAGANEYE_SAMPLE_VIDEO_DIR_VTUBER".to_string(),
        tmp.path().to_string_lossy().into_owned(),
    )]);
    assert!(matches!(require_gt_source(&gt, &env).unwrap(), SourceCheck::Found(p) if p == video));

    gt["source_size_bytes"] = json!(99);
    assert!(require_gt_source(&gt, &env).is_err());

    gt["source_file"] = json!("absent.mp4");
    gt["source_size_bytes"] = json!(4);
    assert!(matches!(require_gt_source(&gt, &env).unwrap(), SourceCheck::Missing(_)));

    let mut strict_env = env;
    strict_env.insert(REQUIRE_ALL_ENV.to_string(), "1".to_string());
    assert!(require_gt_source(&gt, &strict_env).is_err());
}

#[test]
fn gt_corpus_and_validation_rules() {
    let files: Vec<PathBuf> = fs::read_dir(gt_dir())
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("json"))
        .collect();
    let stems: BTreeSet<String> = files
        .iter()
        .map(|p| p.file_stem().unwrap().to_string_lossy().into_owned())
        .collect();
    let expected: BTreeSet<String> = EXPECTED_GT_STEMS.iter().map(|s| (*s).to_string()).collect();
    assert_eq!(stems, expected);

    for path in files {
        let gt: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        validate_gt_document(&gt).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        resolve_source_dir(&gt, &BTreeMap::new()).unwrap();
    }

    assert!(validate_gt_document(&stub_gt()).is_ok());
    for &field in REQUIRED_GT_FIELDS {
        let mut bad = stub_gt();
        bad.as_object_mut().unwrap().remove(field);
        assert!(validate_gt_document(&bad).is_err(), "missing {field} must fail");
    }
    let mut zero_size = stub_gt();
    zero_size["source_size_bytes"] = json!(0);
    assert!(validate_gt_document(&zero_size).is_err());

    let mut bad_slack = stub_gt();
    bad_slack["inclusive_slack_sec"] = json!(0.0);
    assert!(validate_gt_document(&bad_slack).is_err());

    let mut overlap = stub_gt();
    overlap["matches"][1]["start_time"] = json!(499.0);
    assert!(validate_gt_document(&overlap).is_err());

    let mut bad_idx = stub_gt();
    bad_idx["matches"][1]["index"] = json!(3);
    assert!(validate_gt_document(&bad_idx).is_err());

    let mut trailing = stub_gt();
    trailing["matches"][1]["expected_merge_with_next"] = json!(true);
    assert!(validate_gt_document(&trailing).is_err());

    let mut inverted = stub_gt();
    inverted["matches"][0]["end_time"] = json!(50.0);
    assert!(validate_gt_document(&inverted).is_err());
}

// --- Real-VOD G3 tests (Windows execution via `--run-ignored ignored-only`) ---

#[test]
#[ignore = "real video: G3 VTuber GT"]
fn g3_vtuber_gt_gyawa() {
    run_vtuber_gt("gyawa");
}

#[test]
#[ignore = "real video: G3 VTuber GT"]
fn g3_vtuber_gt_kyuma() {
    run_vtuber_gt("kyuma");
}

#[test]
#[ignore = "real video: G3 VTuber GT"]
fn g3_vtuber_gt_meteor() {
    run_vtuber_gt("meteor");
}

#[test]
#[ignore = "real video: G3 VTuber GT"]
fn g3_vtuber_gt_shikke() {
    run_vtuber_gt("shikke");
}

#[test]
#[ignore = "real video: G3 VTuber GT"]
fn g3_vtuber_gt_shinryu() {
    run_vtuber_gt("shinryu");
}

#[test]
#[ignore = "real video: G3 VTuber GT"]
fn g3_vtuber_gt_shirurori() {
    run_vtuber_gt("shirurori");
}
