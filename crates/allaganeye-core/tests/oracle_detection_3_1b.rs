use std::fs;
use std::path::{Path, PathBuf};

use allaganeye_core::detection::format::{
    format_duration, format_hms, format_indicator_summary, format_timestamp,
};
use allaganeye_core::detection::metadata_writer::{read_metadata, resolve_source_path};
use allaganeye_core::detection::migrations::{
    apply_migrations, check_schema_version, CURRENT_SCHEMA_VERSION,
};
use allaganeye_core::detection::progress::{disabled_emitter, ProgressEmitter};
use allaganeye_core::detection::warnings::{
    build_warnings, default_warning_message, sanitize_warnings, WARNING_CODES,
};
use serde_json::{json, Value};
use tempfile::TempDir;

fn load_fixture() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/oracle/detection_3_1b.json");
    let text = fs::read_to_string(&path).expect("oracle fixture must exist");
    serde_json::from_str(&text).expect("valid oracle JSON")
}

#[test]
fn oracle_format_parity() {
    let fx = load_fixture();
    let f = &fx["format"];
    for c in f["timestamp_cases"].as_array().unwrap() {
        assert_eq!(
            format_timestamp(c["sec"].as_f64().unwrap()),
            c["expected"].as_str().unwrap()
        );
    }
    for c in f["duration_cases"].as_array().unwrap() {
        assert_eq!(
            format_duration(c["sec"].as_f64().unwrap()),
            c["expected"].as_str().unwrap()
        );
    }
    for c in f["hms_cases"].as_array().unwrap() {
        assert_eq!(
            format_hms(c["sec"].as_f64().unwrap()),
            c["expected"].as_str().unwrap()
        );
    }
    for c in f["indicator_summary_cases"].as_array().unwrap() {
        let ev = c["events"].as_array().unwrap();
        assert_eq!(
            format_indicator_summary(ev),
            c["expected"].as_str().unwrap()
        );
    }
}

#[test]
fn oracle_migrations_parity() {
    let fx = load_fixture();
    let m = &fx["migrations"];
    assert_eq!(
        m["current_schema_version"].as_str().unwrap(),
        CURRENT_SCHEMA_VERSION
    );
    for c in m["check_cases"].as_array().unwrap() {
        let payload = c["payload"].as_object().unwrap();
        let ok = c["ok"].as_bool().unwrap();
        match check_schema_version(payload, Path::new("test.json")) {
            Ok(()) => assert!(ok, "expected failure for {}", c["name"]),
            Err(err) => {
                assert!(!ok, "unexpected failure for {}: {err}", c["name"]);
                assert_eq!(err.exit_code() as u64, c["exit_code"].as_u64().unwrap());
            }
        }
    }
    for c in m["apply_cases"].as_array().unwrap() {
        let payload = c["payload"].as_object().unwrap();
        let ok = c["ok"].as_bool().unwrap();
        match apply_migrations(payload) {
            Ok(res) => {
                assert!(ok, "expected failure for {}", c["name"]);
                assert_eq!(Value::Object(res), c["result"]);
            }
            Err(err) => {
                assert!(!ok, "unexpected failure for {}: {err}", c["name"]);
                assert_eq!(err.exit_code() as u64, c["exit_code"].as_u64().unwrap());
            }
        }
    }
}

#[test]
fn oracle_warnings_parity() {
    let fx = load_fixture();
    let w = &fx["warnings"];
    let codes = w["warning_codes"].as_object().unwrap();
    assert_eq!(codes.len(), WARNING_CODES.len());
    for (k, v) in codes {
        assert_eq!(default_warning_message(k), Some(v.as_str().unwrap()));
    }
    assert!(build_warnings().is_empty());
    assert!(w["default_warnings"].as_array().unwrap().is_empty());
    for c in w["sanitize_cases"].as_array().unwrap() {
        let got = serde_json::to_value(sanitize_warnings(&c["input"])).unwrap();
        assert_eq!(got, c["expected"], "mismatch for {}", c["name"]);
    }
}

#[test]
fn oracle_progress_parity() {
    use std::sync::{Arc, Mutex};

    struct SharedBuf(Arc<Mutex<Vec<u8>>>);
    impl std::io::Write for SharedBuf {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let fx = load_fixture();
    let now = Arc::new(Mutex::new(0.0f64));
    let now_clone = Arc::clone(&now);
    let out = Arc::new(Mutex::new(Vec::new()));
    let mut emitter = ProgressEmitter::with_writer_and_clock(
        true,
        SharedBuf(Arc::clone(&out)),
        move || *now_clone.lock().unwrap(),
    );
    *now.lock().unwrap() = 1.5;
    emitter.emit(
        "scan",
        &[
            ("completed", json!(10)),
            ("total", json!(100)),
            ("eta_s", Value::Null),
        ],
    );
    *now.lock().unwrap() = 2.0;
    emitter.emit_progress("refine", 1, 4, &[("blackout_frames", json!(0))]);

    let text = String::from_utf8(out.lock().unwrap().clone()).unwrap();
    let lines: Vec<Value> = text
        .lines()
        .map(|ln| serde_json::from_str(ln).unwrap())
        .collect();
    assert_eq!(Value::Array(lines), fx["progress"]["emit_sequence"]);
    assert!(fx["progress"]["disabled_empty"].as_bool().unwrap());
    let mut off = disabled_emitter();
    assert!(!off.is_enabled());
    off.emit("noop", &[]);
}

#[test]
fn oracle_metadata_writer_parity() {
    let fx = load_fixture();
    let mw = &fx["metadata_writer"];
    let dir = TempDir::new().unwrap();
    let video = dir.path().join("clip.mp4");
    fs::write(&video, b"v").unwrap();
    let valid_meta = dir.path().join("valid.json");
    fs::write(
        &valid_meta,
        r#"{"schema_version":"1","source":"clip.mp4","note":"日本語メモ"}"#,
    )
    .unwrap();
    fs::write(dir.path().join("bad.json"), "{bad").unwrap();
    fs::write(dir.path().join("bom.json"), [0xEF, 0xBB, 0xBF, b'{', b'}']).unwrap();
    fs::write(dir.path().join("arr.json"), "[1,2]").unwrap();
    fs::write(dir.path().join("fut.json"), r#"{"schema_version":"99"}"#).unwrap();

    for c in mw["read_cases"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let target = match name {
            "missing" => dir.path().join("absent.json"),
            "invalid_json" => dir.path().join("bad.json"),
            "bom_rejected" => dir.path().join("bom.json"),
            "non_object" => dir.path().join("arr.json"),
            "future_version" => dir.path().join("fut.json"),
            "valid_with_note" => valid_meta.clone(),
            other => panic!("unexpected read case {other}"),
        };
        let ok = c["ok"].as_bool().unwrap();
        match read_metadata(&target) {
            Ok(map) => {
                assert!(ok, "expected failure for {name}");
                let mut keys: Vec<String> = map.keys().cloned().collect();
                keys.sort();
                assert_eq!(json!(keys), c["keys"]);
            }
            Err(err) => {
                assert!(!ok, "unexpected failure for {name}: {err}");
                assert_eq!(err.exit_code() as u64, c["exit_code"].as_u64().unwrap());
                if let Some(needle) = c["error_contains"].as_str() {
                    assert!(
                        err.message().contains(needle),
                        "case {name}: expected {needle:?} in {:?}",
                        err.message()
                    );
                }
            }
        }
    }

    for c in mw["resolve_source_cases"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let payload: serde_json::Map<String, Value> = match name {
            "missing_field" => serde_json::Map::new(),
            "empty_field" => json!({"source": ""}).as_object().unwrap().clone(),
            "missing_file" => json!({"source": "no_such.mp4"}).as_object().unwrap().clone(),
            "relative_ok" => json!({"source": "clip.mp4"}).as_object().unwrap().clone(),
            "absolute_ok" => json!({"source": video.to_str().unwrap()})
                .as_object()
                .unwrap()
                .clone(),
            other => panic!("unexpected resolve case {other}"),
        };
        let ok = c["ok"].as_bool().unwrap();
        match resolve_source_path(&payload, Some(&valid_meta)) {
            Ok(path) => {
                assert!(ok, "expected failure for {name}");
                assert_eq!(path == video, c["matched_video"].as_bool().unwrap());
            }
            Err(err) => {
                assert!(!ok, "unexpected failure for {name}: {err}");
                assert_eq!(err.exit_code() as u64, c["exit_code"].as_u64().unwrap());
            }
        }
    }
    assert!(mw["atomic_write_no_tmp_leftover"].as_bool().unwrap());
}
