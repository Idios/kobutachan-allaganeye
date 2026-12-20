use std::fs;
use std::io::Write as _;
use std::path::PathBuf;

use allaganeye_core::integrity::{
    check, check_cli, check_install_dir_with_paths, load_manifest, write_log,
};
use tempfile::TempDir;

fn write_manifest(dir: &TempDir, body: &str) -> PathBuf {
    let p = dir.path().join("integrity-manifest.json");
    let mut f = fs::File::create(&p).unwrap();
    f.write_all(body.as_bytes()).unwrap();
    p
}

#[test]
fn load_manifest_parses_valid_json() {
    let dir = TempDir::new().unwrap();
    let path = write_manifest(
        &dir,
        r#"{"version": 1, "generated_at": "2026-05-08T00:00:00Z", "files": [{"path": "a.bin", "size": 100, "tolerance_bytes": 0}]}"#,
    );
    let m = load_manifest(&path).expect("should parse");
    assert_eq!(m.version, 1);
    assert_eq!(m.files.len(), 1);
    assert_eq!(m.files[0].path, "a.bin");
    assert_eq!(m.files[0].size, 100);
    assert_eq!(m.files[0].tolerance_bytes, 0);
}

#[test]
fn load_manifest_rejects_missing_invalid_bom_and_missing_files_key() {
    let dir = TempDir::new().unwrap();
    let missing = dir.path().join("no-such.json");
    assert!(load_manifest(&missing).unwrap_err().contains("read failed"));

    let bad = write_manifest(&dir, "not json");
    assert!(load_manifest(&bad).unwrap_err().contains("invalid JSON"));

    let no_files = write_manifest(&dir, r#"{"version": 1}"#);
    assert!(load_manifest(&no_files).unwrap_err().contains("files"));

    let bad_ver = write_manifest(&dir, r#"{"version": 99, "files": []}"#);
    assert!(load_manifest(&bad_ver).unwrap_err().contains("unsupported"));

    let bom_path = dir.path().join("bom.json");
    let mut f = fs::File::create(&bom_path).unwrap();
    f.write_all(&[0xEF, 0xBB, 0xBF]).unwrap();
    f.write_all(br#"{"version": 1, "files": []}"#).unwrap();
    assert!(load_manifest(&bom_path).unwrap_err().contains("invalid JSON"));
}

#[test]
fn check_happy_path_and_tolerance_default_zero() {
    let dir = TempDir::new().unwrap();
    let install = dir.path();
    let target = install.join("ffmpeg/ffmpeg.exe");
    fs::create_dir_all(target.parent().unwrap()).unwrap();
    fs::write(&target, vec![b'x'; 100]).unwrap();
    let manifest_path = write_manifest(
        &dir,
        r#"{"version": 1, "files": [{"path": "ffmpeg/ffmpeg.exe", "size": 100}]}"#,
    );
    check(&manifest_path, install).expect("should pass");
}

#[test]
fn check_aggregates_missing_and_detects_size_mismatch_and_tolerance() {
    let dir = TempDir::new().unwrap();
    let install = dir.path();
    fs::write(install.join("tiny.bin"), vec![b'x'; 50]).unwrap();
    fs::write(install.join("buffered.bin"), vec![b'x'; 105]).unwrap();
    let manifest_path = write_manifest(
        &dir,
        r#"{"version": 1, "files": [
            {"path": "absent_a.bin", "size": 10},
            {"path": "absent_b.bin", "size": 10},
            {"path": "tiny.bin", "size": 100, "tolerance_bytes": 0},
            {"path": "buffered.bin", "size": 100, "tolerance_bytes": 10}
        ]}"#,
    );
    let err = check(&manifest_path, install).unwrap_err();
    assert_eq!(err.missing, vec!["absent_a.bin", "absent_b.bin"]);
    assert_eq!(err.size_mismatch.len(), 1);
    assert_eq!(err.size_mismatch[0].path, "tiny.bin");
    assert_eq!(err.size_mismatch[0].expected, 100);
    assert_eq!(err.size_mismatch[0].actual, 50);
}

#[test]
fn write_log_and_check_install_dir_wrappers() {
    let dir = TempDir::new().unwrap();
    let install = dir.path();
    write_log(install, &["absent.bin".to_string()], &[]).unwrap();
    let log_files: Vec<_> = fs::read_dir(install.join("logs")).unwrap().collect();
    assert_eq!(log_files.len(), 1);
    let log_entry_path = log_files[0].as_ref().unwrap().path();
    let file_name = log_entry_path.file_name().unwrap().to_str().unwrap();
    assert!(file_name.starts_with("error-20"), "unexpected log filename: {file_name}");
    assert!(file_name.ends_with(".log"), "unexpected log filename: {file_name}");
    assert_eq!(file_name.len(), 18, "unexpected log filename length: {file_name}");
    let content = fs::read_to_string(&log_entry_path).unwrap();
    assert!(content.starts_with("20"), "unexpected timestamp prefix: {content}");
    let year: u32 = content[..4].parse().expect("ISO8601 year prefix");
    assert!(year >= 2020, "unexpected year: {year}");
    assert!(content.contains('T') && content.contains("Z [error] integrity check failed:"));
    assert!(content.contains("integrity check failed"));
    assert!(content.contains("\"absent.bin\""));

    let ok_dir = TempDir::new().unwrap();
    fs::write(ok_dir.path().join("a.bin"), b"x").unwrap();
    let ok_manifest = write_manifest(
        &ok_dir,
        r#"{"version": 1, "files": [{"path": "a.bin", "size": 1}]}"#,
    );
    assert!(check_install_dir_with_paths(&ok_manifest, ok_dir.path()).is_none());

    let fail_dir = TempDir::new().unwrap();
    let fail_manifest = write_manifest(
        &fail_dir,
        r#"{"version": 1, "files": [{"path": "absent.bin", "size": 1}]}"#,
    );
    let payload = check_install_dir_with_paths(&fail_manifest, fail_dir.path()).unwrap();
    assert_eq!(payload.missing, vec!["absent.bin"]);
    assert!(payload.log_path.contains("logs"));
    assert!(payload.manifest_error.is_none());

    let corrupt_dir = TempDir::new().unwrap();
    let corrupt_manifest = write_manifest(&corrupt_dir, "not json");
    let err = check(&corrupt_manifest, corrupt_dir.path()).unwrap_err();
    assert!(err.manifest_error.unwrap().contains("invalid JSON"));
}

#[test]
fn check_cli_skip_env_and_exit_code_7() {
    let dir = TempDir::new().unwrap();
    let missing_manifest = dir.path().join("missing.json");

    // Only literal "1" skips verification.
    assert!(check_cli(&missing_manifest, dir.path(), Some("1")).is_ok());

    let err_zero = check_cli(&missing_manifest, dir.path(), Some("0")).unwrap_err();
    assert_eq!(err_zero.exit_code(), 7);
    assert!(err_zero.verbose_detail().contains("manifest_path:"));

    let err_none = check_cli(&missing_manifest, dir.path(), None).unwrap_err();
    assert_eq!(err_none.exit_code(), 7);

    // Log file exists even when manifest is missing.
    let logs: Vec<_> = fs::read_dir(dir.path().join("logs")).unwrap().collect();
    assert_eq!(logs.len(), 1);

    // Broken logs path (regular file blocking dir creation) still returns exit 7.
    let blocked_dir = TempDir::new().unwrap();
    fs::write(blocked_dir.path().join("logs"), b"not a dir").unwrap();
    let blocked_manifest = write_manifest(
        &blocked_dir,
        r#"{"version": 1, "files": [{"path": "absent.bin", "size": 1}]}"#,
    );
    let err_blocked = check_cli(&blocked_manifest, blocked_dir.path(), None).unwrap_err();
    assert_eq!(err_blocked.exit_code(), 7);
    assert!(err_blocked.verbose_detail().contains("missing:"));
    assert!(err_blocked.verbose_detail().contains("size_mismatch:"));
}
