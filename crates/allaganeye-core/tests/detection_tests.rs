use std::collections::HashMap;
use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};

use allaganeye_core::detection::format::{
    format_duration, format_hms, format_indicator_summary, format_timestamp, iso_utc_now,
};
use allaganeye_core::detection::metadata_writer::{
    file_mtime_ms, guard_expected_mtime, guard_read_mtime, read_metadata, resolve_source_path,
    write_metadata_atomic, write_metadata_cas,
};
use allaganeye_core::detection::migrations::{
    apply_migrations, apply_migrations_with_registry, check_schema_version,
    check_schema_version_with_registry, MigrationFn, CURRENT_SCHEMA_VERSION,
};
use allaganeye_core::detection::progress::{disabled_emitter, ProgressEmitter};
use allaganeye_core::detection::warnings::{
    build_warnings, default_warning_message, sanitize_warnings, Severity, WARNING_CODES,
};
use allaganeye_core::error::ErrorKind;
use proptest::prelude::*;
use serde_json::{json, Map, Value};
use tempfile::TempDir;

fn minimal_payload(version: Option<Value>) -> Map<String, Value> {
    let mut map = Map::new();
    map.insert("source".to_string(), json!("a.mkv"));
    map.insert("matches".to_string(), json!([]));
    map.insert("gaps".to_string(), json!([]));
    if let Some(v) = version {
        map.insert("schema_version".to_string(), v);
    }
    map
}

fn migrate_v0_to_v1(mut p: Map<String, Value>) -> Map<String, Value> {
    p.insert("schema_version".to_string(), json!("1"));
    p.insert("migrated".to_string(), json!(true));
    p
}

fn migrate_v_neg1_to_v0(mut p: Map<String, Value>) -> Map<String, Value> {
    p.insert("schema_version".to_string(), json!("0"));
    p
}

fn migrate_noop(mut p: Map<String, Value>) -> Map<String, Value> {
    p.insert("schema_version".to_string(), json!("0"));
    p
}

fn migrate_cycle_a(mut p: Map<String, Value>) -> Map<String, Value> {
    p.insert("schema_version".to_string(), json!("b"));
    p
}

fn migrate_cycle_b(mut p: Map<String, Value>) -> Map<String, Value> {
    p.insert("schema_version".to_string(), json!("a"));
    p
}

#[test]
fn format_helpers_and_iso_utc_now() {
    assert_eq!(format_timestamp(0.0), "00:00");
    assert_eq!(format_timestamp(3723.0), "1:02:03");
    assert_eq!(format_timestamp(f64::NAN), "00:00");
    assert_eq!(format_timestamp(f64::INFINITY), "00:00");
    assert_eq!(format_timestamp(-10.0), "00:00");

    assert_eq!(format_duration(12.0), "0m12s");
    assert_eq!(format_duration(3900.0), "1h05m");

    assert_eq!(format_hms(-3.0), "00:00:00");
    assert_eq!(format_hms(3723.9), "01:02:03");

    let events = vec![
        json!({"signal_id": "ko_indicator"}),
        json!({"signal_id": "assist_indicator"}),
        json!({"signal_id": "other"}),
    ];
    assert_eq!(format_indicator_summary(&events), "KO: 1 / ASSIST: 1 (3 intervals)");

    let ts = iso_utc_now();
    assert_eq!(ts.len(), 20);
    assert!(ts.ends_with('Z'));
    assert_eq!(ts.as_bytes()[10], b'T');
    let year: u32 = ts[..4].parse().unwrap();
    assert!(year >= 2020);
}

#[test]
fn check_schema_version_cases() {
    assert!(check_schema_version(&minimal_payload(None), Path::new("t.json")).is_ok());
    assert!(check_schema_version(&minimal_payload(Some(json!(null))), Path::new("t.json")).is_ok());
    assert!(
        check_schema_version(&minimal_payload(Some(json!(CURRENT_SCHEMA_VERSION))), Path::new("t.json"))
            .is_ok()
    );

    let err_future =
        check_schema_version(&minimal_payload(Some(json!("99"))), Path::new("t.json")).unwrap_err();
    assert_eq!(err_future.exit_code(), 2);
    assert!(err_future.message().contains("unsupported schema_version"));

    for (bad, label) in [
        (json!(1), "number"),
        (json!(true), "bool"),
        (json!([]), "array"),
        (json!({}), "object"),
    ] {
        let err = check_schema_version(&minimal_payload(Some(bad)), Path::new("t.json")).unwrap_err();
        assert_eq!(err.exit_code(), 2);
        assert!(err.message().contains("non-string schema_version"));
        assert!(err.message().contains(&format!("({label})")));
    }

    let mut reg: HashMap<&str, MigrationFn> = HashMap::new();
    reg.insert("0", migrate_v0_to_v1);
    assert!(check_schema_version_with_registry(
        &minimal_payload(Some(json!("0"))),
        Path::new("t.json"),
        &reg
    )
    .is_ok());
}

#[test]
fn apply_migrations_cases_and_guards() {
    let cur = minimal_payload(Some(json!(CURRENT_SCHEMA_VERSION)));
    let res = apply_migrations(&cur).unwrap();
    assert_eq!(res["schema_version"], json!(CURRENT_SCHEMA_VERSION));
    assert_eq!(res["source"], cur["source"]);

    let missing = minimal_payload(None);
    let migrated_missing = apply_migrations(&missing).unwrap();
    assert_eq!(migrated_missing["schema_version"], json!(CURRENT_SCHEMA_VERSION));
    assert!(!missing.contains_key("schema_version"));

    for (bad, label) in [
        (json!(42), "number"),
        (json!(null), "null"),
        (json!(true), "bool"),
        (json!([]), "array"),
        (json!({}), "object"),
    ] {
        let err = apply_migrations(&minimal_payload(Some(bad))).unwrap_err();
        assert_eq!(err.exit_code(), 2);
        assert!(err.message().contains("schema_version must be a string"));
        assert!(err.message().contains(&format!("got {label}")));
    }

    let err_no_path = apply_migrations(&minimal_payload(Some(json!("0")))).unwrap_err();
    assert_eq!(err_no_path.exit_code(), 2);
    assert!(err_no_path.message().contains("no migration path"));

    let mut reg: HashMap<&str, MigrationFn> = HashMap::new();
    reg.insert("-1", migrate_v_neg1_to_v0);
    reg.insert("0", migrate_v0_to_v1);
    let upgraded = apply_migrations_with_registry(&minimal_payload(Some(json!("-1"))), &reg).unwrap();
    assert_eq!(upgraded["schema_version"], json!("1"));
    assert_eq!(upgraded["migrated"], json!(true));

    let mut noop_reg: HashMap<&str, MigrationFn> = HashMap::new();
    noop_reg.insert("0", migrate_noop);
    let err_noop =
        apply_migrations_with_registry(&minimal_payload(Some(json!("0"))), &noop_reg).unwrap_err();
    assert_eq!(err_noop.exit_code(), 2);
    assert!(err_noop.message().contains("did not advance"));

    let mut cycle_reg: HashMap<&str, MigrationFn> = HashMap::new();
    cycle_reg.insert("a", migrate_cycle_a);
    cycle_reg.insert("b", migrate_cycle_b);
    let err_cycle =
        apply_migrations_with_registry(&minimal_payload(Some(json!("a"))), &cycle_reg).unwrap_err();
    assert_eq!(err_cycle.exit_code(), 2);
    assert!(err_cycle.message().contains("did not advance"));
}

#[test]
fn warnings_registry_and_sanitizer() {
    assert!(build_warnings().is_empty());
    let mut a = build_warnings();
    a.push(allaganeye_core::detection::warnings::MetadataWarning {
        code: "x".to_string(),
        message_en: None,
        severity: None,
        context: None,
    });
    assert!(build_warnings().is_empty());
    assert!(WARNING_CODES
        .iter()
        .any(|(k, _)| *k == "post_match_trailing_dropped"));
    assert!(default_warning_message("indicators_failed").is_some());
    assert!(default_warning_message("nonexistent").is_none());

    let raw = json!([
        {"code": 123},
        {"code": ""},
        {"code": "x", "severity": "bad"},
        {"code": "y", "context": "oops"},
        {"code": "z", "message_en": 5},
        {"code": "i", "severity": "info"},
        {"code": "e", "severity": "error"},
        {"code": "ok", "severity": "warn", "context": {"start": 1.0}, "message_en": "m", "extra": 1},
        42,
        "s",
        {"no_code": true}
    ]);
    let got = sanitize_warnings(&raw);
    assert_eq!(got.len(), 6);
    assert_eq!(got[0].code, "x");
    assert_eq!(got[0].severity, None);
    assert_eq!(got[3].severity, Some(Severity::Info));
    assert_eq!(got[4].severity, Some(Severity::Error));
    assert_eq!(got[5].code, "ok");
    assert_eq!(got[5].severity, Some(Severity::Warn));
    assert_eq!(got[5].message_en.as_deref(), Some("m"));
    assert!(got[5].context.is_some());

    for non_list in [json!("oops"), json!(null), json!({"code": "x"}), json!(42)] {
        assert!(sanitize_warnings(&non_list).is_empty());
    }
}

#[test]
fn progress_emitter_behavior_and_broken_pipe() {
    struct SharedBuf(Arc<Mutex<Vec<u8>>>);
    impl Write for SharedBuf {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    struct BrokenWriter;
    impl Write for BrokenWriter {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::Error::new(io::ErrorKind::BrokenPipe, "hung up"))
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    let now = Arc::new(Mutex::new(10.0f64));
    let nc = Arc::clone(&now);
    let buf = Arc::new(Mutex::new(Vec::new()));
    let mut e = ProgressEmitter::with_writer_and_clock(true, SharedBuf(Arc::clone(&buf)), move || {
        *nc.lock().unwrap()
    });
    assert!(e.is_enabled());
    *now.lock().unwrap() = 11.25;
    assert!((e.elapsed_s() - 1.25).abs() < 1e-9);
    e.emit("scan", &[("completed", json!(1)), ("eta_s", Value::Null)]);
    let line: Value =
        serde_json::from_slice(buf.lock().unwrap().as_slice()).expect("single valid JSON line");
    assert_eq!(line["phase"], json!("scan"));
    assert_eq!(line["elapsed_s"], json!(1.25));
    assert!(line.get("eta_s").is_none());

    buf.lock().unwrap().clear();
    *now.lock().unwrap() = 9.9999;
    e.emit("tiny_neg", &[]);
    let raw_neg = String::from_utf8(buf.lock().unwrap().clone()).unwrap();
    assert!(raw_neg.contains("\"elapsed_s\":0.0"), "got {raw_neg}");
    assert!(!raw_neg.contains("-0.0"), "got {raw_neg}");

    let off_buf = Arc::new(Mutex::new(Vec::new()));
    let mut off = ProgressEmitter::with_writer_and_clock(false, SharedBuf(Arc::clone(&off_buf)), || 0.0);
    assert!(!off.is_enabled());
    off.emit("scan", &[]);
    off.emit_progress("refine", 1, 2, &[]);
    assert!(off_buf.lock().unwrap().is_empty());

    let mut broken = ProgressEmitter::with_writer_and_clock(true, BrokenWriter, || 0.0);
    broken.emit("scan", &[("completed", json!(1))]);

    let mut sink = disabled_emitter();
    assert!(!sink.is_enabled());
    sink.emit("noop", &[]);
    let stdout_off = ProgressEmitter::stdout(false);
    assert!(!stdout_off.is_enabled());
}

#[test]
fn metadata_writer_atomic_cas_read_and_cleanup() {
    let dir = TempDir::new().unwrap();
    let meta = dir.path().join("nested").join("metadata.json");
    let payload = json!({"schema_version": "1", "source": "a.mp4", "note": "日本語メモ"});
    write_metadata_atomic(&meta, &payload).unwrap();
    assert!(meta.exists());
    let text = fs::read_to_string(&meta).unwrap();
    assert!(text.contains("日本語メモ"));
    let leftovers: Vec<_> = fs::read_dir(meta.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".tmp"))
        .collect();
    assert!(leftovers.is_empty());

    let loaded = read_metadata(&meta).unwrap();
    assert_eq!(loaded["note"], json!("日本語メモ"));

    let mtime = file_mtime_ms(&meta).expect("mtime must exist");
    assert!(file_mtime_ms(&dir.path().join("absent.json")).is_none());
    assert!(guard_expected_mtime(&meta, None).is_ok());
    assert!(guard_expected_mtime(&meta, Some(mtime)).is_ok());
    let err_cas = guard_expected_mtime(&meta, Some(mtime.wrapping_add(1))).unwrap_err();
    assert_eq!(err_cas.kind(), ErrorKind::MetadataConflict);
    assert_eq!(err_cas.exit_code(), 6);

    assert!(guard_read_mtime(&meta, None, None, None).is_ok());
    assert!(guard_read_mtime(&meta, Some(mtime), Some(mtime), Some(mtime)).is_ok());
    assert_eq!(
        guard_read_mtime(&meta, Some(mtime), Some(mtime), Some(mtime + 1))
            .unwrap_err()
            .exit_code(),
        6
    );
    assert_eq!(
        guard_read_mtime(&meta, Some(mtime), Some(mtime + 1), Some(mtime))
            .unwrap_err()
            .exit_code(),
        6
    );

    let updated = json!({"schema_version": "1", "source": "b.mp4"});
    let err_write_cas = write_metadata_cas(&meta, &updated, Some(mtime + 5)).unwrap_err();
    assert_eq!(err_write_cas.exit_code(), 6);
    assert_eq!(read_metadata(&meta).unwrap()["source"], json!("a.mp4"));
    write_metadata_cas(&meta, &updated, Some(mtime)).unwrap();
    assert_eq!(read_metadata(&meta).unwrap()["source"], json!("b.mp4"));

    // Rename failure (target is an existing directory) cleans up `.tmp` and returns exit 1.
    let dir_target = dir.path().join("is_a_dir");
    fs::create_dir(&dir_target).unwrap();
    let err_dir = write_metadata_atomic(&dir_target, &payload).unwrap_err();
    assert_eq!(err_dir.exit_code(), 1);
    assert!(!dir.path().join("is_a_dir.tmp").exists());

    // Parent creation failure (regular file blocking dir creation) returns exit 1.
    let blocker = dir.path().join("blocker");
    fs::write(&blocker, b"x").unwrap();
    assert_eq!(
        write_metadata_atomic(&blocker.join("child.json"), &payload)
            .unwrap_err()
            .exit_code(),
        1
    );
}

#[test]
fn resolve_source_path_relative_absolute_and_errors() {
    let dir = TempDir::new().unwrap();
    let sub = dir.path().join("sub");
    fs::create_dir(&sub).unwrap();
    let video = dir.path().join("clip.mp4");
    fs::write(&video, b"v").unwrap();
    let meta = sub.join("metadata.json");

    let rel = json!({"source": "../clip.mp4"}).as_object().unwrap().clone();
    assert_eq!(resolve_source_path(&rel, Some(&meta)).unwrap(), video);

    let abs = json!({"source": video.to_str().unwrap()}).as_object().unwrap().clone();
    assert_eq!(resolve_source_path(&abs, None).unwrap(), video);

    for bad in [json!({}), json!({"source": ""}), json!({"source": 123}), json!({"source": "missing.mp4"})] {
        assert_eq!(
            resolve_source_path(bad.as_object().unwrap(), Some(&meta))
                .unwrap_err()
                .exit_code(),
            2
        );
    }
    assert_eq!(
        resolve_source_path(&json!({}).as_object().unwrap().clone(), None)
            .unwrap_err()
            .message(),
        "metadata payload missing required field 'source'"
    );

    #[cfg(unix)]
    {
        let link = sub.join("link.mp4");
        std::os::unix::fs::symlink(&video, &link).unwrap();
        let sym_payload = json!({"source": "link.mp4"}).as_object().unwrap().clone();
        assert_eq!(resolve_source_path(&sym_payload, Some(&meta)).unwrap(), link);
    }
}

proptest! {
    #[test]
    fn formatters_never_panic_on_any_f64(x in prop::num::f64::ANY) {
        let _ = format_timestamp(x);
        let _ = format_duration(x);
        let hms = format_hms(x);
        prop_assert!(hms.len() >= 8);
        prop_assert!(hms.contains(':'));
    }

    #[test]
    fn sanitize_warnings_never_keeps_empty_code(code in ".{0,16}") {
        let got = sanitize_warnings(&json!([{"code": code, "severity": "warn"}]));
        if code.is_empty() {
            prop_assert!(got.is_empty());
        } else {
            prop_assert_eq!(got.len(), 1);
            prop_assert_eq!(&got[0].code, &code);
        }
    }

    #[test]
    fn atomic_write_read_roundtrip(note in "[a-zA-Z0-9あいう🎮 ]{0,40}") {
        let dir = TempDir::new().unwrap();
        let meta = dir.path().join("m.json");
        let payload = json!({"schema_version": "1", "note": note});
        write_metadata_atomic(&meta, &payload).unwrap();
        let loaded = read_metadata(&meta).unwrap();
        prop_assert_eq!(loaded["note"].as_str(), Some(note.as_str()));
    }
}
