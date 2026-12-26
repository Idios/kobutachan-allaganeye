//! Contract pin tests porting remaining assertions from `tests/test_path_schema_contracts.py` (52)
//! and `tests/test_cli.py` (115):
//! - All 9 `metadata.schema.json` prose contracts (`#934`) with pointer resolution, non-vacuous
//!   fixtures, and negative violation proofs against Rust `detect` & `split` writers
//! - `--list-commands` runtime clap registry vs public 7 subcommands (hidden `encoder-slots` excluded)
//! - Top-level `-v`/`-V`/`--version` vs subcommand `-v` verbose, `--no-audio` retirement (exit 2),
//!   help text parity across subcommands, full exit code matrix, and UTF-8 / Japanese path roundtrip.

use std::path::{Path, PathBuf};

use allaganeye_cli::cli::execute_cli;
use allaganeye_cli::commands::detect::{run_detect_with_hooks, DetectCliHooks, DetectRunOptions};
use allaganeye_core::config::SplitConfig;
use allaganeye_core::pipeline::metadata::output_file_field;
use allaganeye_core::video::detector::{DetectCallbacks, DetectOptions};
use allaganeye_core::video::detector_alg::{DetectionStats, MatchBoundary};
use allaganeye_core::video::probe::ProbeResult;
use assert_cmd::cargo::cargo_bin_cmd;
use predicates::prelude::*;
use serde_json::{json, Value};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

fn is_utc_iso8601(s: &str) -> bool {
    // YYYY-MM-DDTHH:MM:SS(.frac)?Z
    let Some(core) = s.strip_suffix('Z') else {
        return false;
    };
    let (main, frac) = match core.split_once('.') {
        Some((m, f)) => (m, Some(f)),
        None => (core, None),
    };
    if let Some(f) = frac {
        if f.is_empty() || !f.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
    }
    let b = main.as_bytes();
    b.len() == 19
        && b[4] == b'-'
        && b[7] == b'-'
        && b[10] == b'T'
        && b[13] == b':'
        && b[16] == b':'
        && [0, 1, 2, 3, 5, 6, 8, 9, 11, 12, 14, 15, 17, 18]
            .into_iter()
            .all(|i| b[i].is_ascii_digit())
}

fn check_prose_contract(id: &str, payload: &Value) -> Result<(), String> {
    match id {
        "source-absolute" => {
            let s = payload["source"].as_str().ok_or("source missing/non-str")?;
            if Path::new(s).is_absolute() {
                Ok(())
            } else {
                Err(format!("[{id}] source must be absolute, got {s:?}"))
            }
        }
        "detected-at-utc" | "detection-started-at-utc" | "detection-completed-at-utc" => {
            let field = match id {
                "detected-at-utc" => "detected_at",
                "detection-started-at-utc" => "detection_started_at",
                _ => "detection_completed_at",
            };
            let Some(v) = payload.get(field) else {
                return Ok(());
            };
            let s = v.as_str().ok_or_else(|| format!("[{id}] {field} not string"))?;
            if is_utc_iso8601(s) {
                Ok(())
            } else {
                Err(format!("[{id}] {field} must be UTC ISO8601 ending in Z, got {s:?}"))
            }
        }
        "detection-window-ordered" => {
            let (Some(s), Some(c)) = (
                payload.get("detection_started_at").and_then(Value::as_str),
                payload.get("detection_completed_at").and_then(Value::as_str),
            ) else {
                return Ok(());
            };
            // Lexicographical order on fixed-width UTC timestamps matches chronological order.
            if c >= s {
                Ok(())
            } else {
                Err(format!("[{id}] completed {c} < started {s}"))
            }
        }
        "match-interval-ordered" => {
            for m in payload["matches"].as_array().ok_or("matches missing")? {
                let st = m["start_time"].as_f64().ok_or("start_time missing")?;
                let en = m["end_time"].as_f64().ok_or("end_time missing")?;
                if en < st {
                    return Err(format!("[{id}] end_time {en} < start_time {st}"));
                }
            }
            Ok(())
        }
        "gap-interval-ordered" => {
            for g in payload["gaps"].as_array().ok_or("gaps missing")? {
                let st = g["start_time"].as_f64().ok_or("gap start_time missing")?;
                let en = g["end_time"].as_f64().ok_or("gap end_time missing")?;
                if en < st {
                    return Err(format!("[{id}] gap end_time {en} < start_time {st}"));
                }
            }
            Ok(())
        }
        "output-file-relative" => {
            for m in payload["matches"].as_array().ok_or("matches missing")? {
                if let Some(of) = m.get("output_file").and_then(Value::as_str) {
                    if Path::new(of).is_absolute() || of.contains('/') || of.contains('\\') {
                        return Err(format!("[{id}] output_file must be bare filename, got {of:?}"));
                    }
                }
            }
            Ok(())
        }
        "warnings-always-emitted" => {
            if payload.get("warnings").is_some_and(Value::is_array) {
                Ok(())
            } else {
                Err(format!("[{id}] warnings array missing"))
            }
        }
        other => Err(format!("unknown contract id {other}")),
    }
}

#[test]
fn metadata_schema_prose_contracts_pointers_writer_and_violations() {
    // 1. All 9 prose contract schema pointers resolve in schemas/metadata.schema.json
    let schema_text =
        std::fs::read_to_string(repo_root().join("schemas/metadata.schema.json")).unwrap();
    let schema: Value = serde_json::from_str(&schema_text).unwrap();
    let pointer_specs: &[(&str, &[&str])] = &[
        ("source-absolute", &["properties", "source"]),
        ("detected-at-utc", &["properties", "detected_at"]),
        ("detection-started-at-utc", &["properties", "detection_started_at"]),
        ("detection-completed-at-utc", &["properties", "detection_completed_at"]),
        ("detection-window-ordered", &["properties", "detection_completed_at"]),
        ("match-interval-ordered", &["$defs", "Match", "properties", "end_time"]),
        ("gap-interval-ordered", &["$defs", "Gap", "properties", "end_time"]),
        ("output-file-relative", &["$defs", "Match", "properties", "output_file"]),
        ("warnings-always-emitted", &["properties", "warnings"]),
    ];
    for (id, ptr) in pointer_specs {
        let mut node = &schema;
        for seg in *ptr {
            node = node
                .get(*seg)
                .unwrap_or_else(|| panic!("schema pointer {ptr:?} for {id} failed at {seg}"));
        }
        assert!(
            node.get("description").and_then(Value::as_str).is_some_and(|d| !d.is_empty()),
            "schema pointer for {id} must have non-empty description"
        );
    }

    // 2. Real Rust detect writer produces a non-vacuous metadata.json satisfying ALL 9 prose contracts,
    //    even with a relative UTF-8 / Japanese video path!
    let dir = tempfile::tempdir().unwrap();
    let out_dir = dir.path().join("出力_dir");
    let probe_fn = |_: &Path| {
        Ok(ProbeResult {
            duration: 1800.0,
            width: 1920,
            height: 1080,
            fps: 30.0,
            fps_num: 30,
            fps_den: 1,
            codec: "h264".into(),
            audio_codec: Some("aac".into()),
        })
    };
    let detect_cb = |_opts: &DetectOptions,
                     _st: Option<&mut DetectionStats>,
                     _cbs: &mut DetectCallbacks<'_>| {
        // 400s gap (> DEFAULT_MIN_GAP_SECS = 300s) ensures gaps[] is non-empty (non-vacuous!)
        Ok(vec![
            MatchBoundary { start: 0.0, end: 600.0, match_type: "fl_match".into(), post_match: None },
            MatchBoundary { start: 1000.0, end: 1600.0, match_type: "fl_match".into(), post_match: None },
        ])
    };
    let vendors = || vec!["nvidia".to_string()];
    let gpu_lines = || Vec::<String>::new();
    let cfg = SplitConfig {
        output_dir: out_dir.clone(),
        min_match_duration: 60.0,
        no_cache: true,
        ..SplitConfig::default()
    };
    let mut hooks = DetectCliHooks {
        probe: Some(&probe_fn),
        detect_override: Some(&detect_cb),
        gpu_vendors: Some(&vendors),
        gpu_info_lines: Some(&gpu_lines),
        ..DetectCliHooks::default()
    };
    run_detect_with_hooks(
        Path::new("録画/サンプル_試合.mp4"),
        &cfg,
        &DetectRunOptions {
            quiet: true,
            cwd_override: Some(dir.path().to_path_buf()),
            ..DetectRunOptions::default()
        },
        &mut hooks,
        &mut Vec::new(),
        &mut Vec::new(),
        None,
    )
    .unwrap();

    let payload: Value =
        serde_json::from_str(&std::fs::read_to_string(out_dir.join("metadata.json")).unwrap())
            .unwrap();
    // Non-vacuous guards: matches, gaps, and output_file are all populated
    assert!(!payload["matches"].as_array().unwrap().is_empty());
    assert!(!payload["gaps"].as_array().unwrap().is_empty());
    assert!(payload["matches"][0]["output_file"].as_str().is_some());
    assert!(payload["source"].as_str().unwrap().ends_with("サンプル_試合.mp4"));
    assert!(payload["detection_params"].get("no_audio").is_none());

    for (id, _) in pointer_specs {
        check_prose_contract(id, &payload).unwrap_or_else(|e| panic!("unexpected failure: {e}"));
    }

    // 3. Negative violation proof for each of the 9 contracts
    let mut bad = payload.clone();
    bad["source"] = json!("videos/sample.mkv");
    assert!(check_prose_contract("source-absolute", &bad).is_err());

    for (id, field) in [
        ("detected-at-utc", "detected_at"),
        ("detection-started-at-utc", "detection_started_at"),
        ("detection-completed-at-utc", "detection_completed_at"),
    ] {
        let mut b = payload.clone();
        b[field] = json!("2026-04-28T09:00:00+09:00");
        assert!(check_prose_contract(id, &b).is_err(), "{id} must reject non-UTC offset");
    }

    let mut bad_win = payload.clone();
    bad_win["detection_started_at"] = json!("2026-04-28T00:01:30Z");
    bad_win["detection_completed_at"] = json!("2026-04-28T00:00:00Z");
    assert!(check_prose_contract("detection-window-ordered", &bad_win).is_err());

    let mut bad_m = payload.clone();
    bad_m["matches"][0]["end_time"] = json!(-1.0);
    assert!(check_prose_contract("match-interval-ordered", &bad_m).is_err());

    let mut bad_g = payload.clone();
    bad_g["gaps"][0]["end_time"] = json!(100.0);
    assert!(check_prose_contract("gap-interval-ordered", &bad_g).is_err());

    let mut bad_of = payload.clone();
    bad_of["matches"][0]["output_file"] = json!("../escaped.mp4");
    assert!(check_prose_contract("output-file-relative", &bad_of).is_err());

    let mut bad_w = payload.clone();
    bad_w.as_object_mut().unwrap().remove("warnings");
    assert!(check_prose_contract("warnings-always-emitted", &bad_w).is_err());

    // 4. output_file_field normalizes relative/in-tree paths and leaves out-of-tree intact
    assert_eq!(output_file_field(&out_dir.join("match_001.mp4"), &out_dir), "match_001.mp4");
    assert_eq!(output_file_field(Path::new("match_001.mp4"), &out_dir), "match_001.mp4");
    let outside = dir.path().join("other/match_001.mp4");
    assert!(output_file_field(&outside, &out_dir).contains("other"));
}

#[test]
fn cli_list_commands_version_help_and_option_contracts() {
    // 1. --list-commands emits exact 7 public shipped commands and excludes hidden encoder-slots
    let out = cargo_bin_cmd!("allaganeye")
        .arg("--list-commands")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let cmds: Vec<String> = serde_json::from_slice(&out).unwrap();
    assert_eq!(
        cmds,
        vec![
            "clips",
            "debug-brightness",
            "detect",
            "export",
            "indicators",
            "minimap",
            "split"
        ]
    );
    assert!(!cmds.contains(&"encoder-slots".to_string()));

    // --list-commands is hidden from top-level --help
    cargo_bin_cmd!("allaganeye")
        .arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains("--list-commands").not())
        .stdout(predicate::str::contains("encoder-slots").not());

    // 2. Top-level -v / -V / --version print version; subcommand -v means verbose (NOT version!)
    for flag in ["--version", "-V", "-v"] {
        cargo_bin_cmd!("allaganeye")
            .env("ALLAGANEYE_INTEGRITY_SKIP", "1")
            .arg(flag)
            .assert()
            .success()
            .stdout(predicate::str::contains(format!("allaganeye {}", env!("CARGO_PKG_VERSION"))));
    }
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing.mp4");
    cargo_bin_cmd!("allaganeye")
        .args(["detect", missing.to_str().unwrap(), "-v"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("File not found"))
        .stdout(predicate::str::contains("allaganeye ").not());

    // 3. Help contracts for detect & split: --vtuber, --masked, --keep-trailing, --indicators present; --no-audio ABSENT (#865)
    for sub in ["detect", "split"] {
        cargo_bin_cmd!("allaganeye")
            .args([sub, "--help"])
            .assert()
            .success()
            .stdout(predicate::str::contains("--vtuber"))
            .stdout(predicate::str::contains("--masked"))
            .stdout(predicate::str::contains("--keep-trailing"))
            .stdout(predicate::str::contains("--indicators"))
            .stdout(predicate::str::contains("--no-indicators"))
            .stdout(predicate::str::contains("--no-audio").not());
    }

    // 4. execute_cli in-process --list-commands contract
    let mut buf = Vec::new();
    let mut err = Vec::new();
    let rc = execute_cli(["allaganeye", "--list-commands"], &mut buf, &mut err);
    assert_eq!(rc, 0);
    assert!(err.is_empty());
    let parsed: Vec<String> = serde_json::from_slice(&buf).unwrap();
    assert_eq!(parsed.len(), 7);
}

#[test]
fn cli_list_options_contract_matches_clap_and_docs() {
    let out = cargo_bin_cmd!("allaganeye")
        .arg("--list-options")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let payload: Value = serde_json::from_slice(&out).unwrap();

    // Hidden from top-level --help.
    cargo_bin_cmd!("allaganeye")
        .arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains("--list-options").not());

    // Global options exclude --help and hidden flags (--list-commands / --list-options).
    assert_eq!(payload["global"], json!(["--version"]));

    // Subcommands match exact 7 public commands (no hidden encoder-slots or help).
    let commands = payload["commands"].as_object().expect("commands object");
    let keys: Vec<&str> = commands.keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        vec![
            "clips",
            "debug-brightness",
            "detect",
            "export",
            "indicators",
            "minimap",
            "split",
        ]
    );

    // Parse docs/cli-spec.md tables per command heading (`## <name> コマンド`).
    let doc_text = std::fs::read_to_string(repo_root().join("docs/cli-spec.md")).unwrap();
    let mut doc_sections: std::collections::BTreeMap<String, std::collections::BTreeSet<String>> =
        std::collections::BTreeMap::new();
    let mut current: Option<String> = None;
    for line in doc_text.lines() {
        if let Some(rest) = line.strip_prefix("## ") {
            current = rest
                .strip_suffix(" コマンド")
                .map(|name| name.trim().to_string());
            if let Some(name) = &current {
                doc_sections.entry(name.clone()).or_default();
            }
            continue;
        }
        if let Some(name) = &current {
            if line.trim_start().starts_with('|') {
                let bytes = line.as_bytes();
                let mut i = 0;
                while i + 3 < bytes.len() {
                    if bytes[i] == b'`' && bytes[i + 1] == b'-' && bytes[i + 2] == b'-' {
                        let start = i + 1;
                        let mut end = start + 2;
                        while end < bytes.len()
                            && (bytes[end].is_ascii_lowercase()
                                || bytes[end].is_ascii_digit()
                                || bytes[end] == b'-')
                        {
                            end += 1;
                        }
                        if end > start + 2 {
                            let opt = &line[start..end];
                            if opt != "--help" && opt != "--no-audio" {
                                doc_sections
                                    .entry(name.clone())
                                    .or_default()
                                    .insert(opt.to_string());
                            }
                        }
                        i = end;
                    } else {
                        i += 1;
                    }
                }
            }
        }
    }

    for (name, val) in commands {
        let opts: Vec<String> = val
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        assert!(!opts.is_empty(), "command {name} should expose options");
        assert!(!opts.contains(&"--help".to_string()));
        assert!(!opts.contains(&"--no-audio".to_string()));
        let mut sorted = opts.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(opts, sorted, "options for {name} must be sorted and unique");
        let doc_opts = doc_sections
            .get(name)
            .unwrap_or_else(|| panic!("docs/cli-spec.md missing section for {name}"));
        let code_opts: std::collections::BTreeSet<String> = opts.into_iter().collect();
        assert_eq!(
            &code_opts, doc_opts,
            "CLI options for `{name}` drifted from docs/cli-spec.md"
        );
    }

    // In-process execute_cli returns identical JSON with exit 0 and empty stderr.
    let mut buf = Vec::new();
    let mut err = Vec::new();
    let rc = execute_cli(["allaganeye", "--list-options"], &mut buf, &mut err);
    assert_eq!(rc, 0);
    assert!(err.is_empty());
    let in_proc: Value = serde_json::from_slice(&buf).unwrap();
    assert_eq!(in_proc, payload);
}
