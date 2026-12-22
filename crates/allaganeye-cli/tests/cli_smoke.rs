//! CLI integration & smoke tests (`--version` / `-V` / `-v`, integrity exit 7,
//! single-dash typo hints `#440`, `--no-audio` retirement `#865`, mutex checks, error matrix).

use allaganeye_cli::cli::{execute_cli, Cli, INTEGRITY_MANIFEST_ENV};
use allaganeye_cli::error_report::{
    report_app_error, suggest_long_option_hint, writeln_tolerant, VERBOSE_HINT,
};
use allaganeye_core::error::AllaganEyeError;
use allaganeye_core::integrity::INTEGRITY_SKIP_ENV;
use assert_cmd::cargo::cargo_bin_cmd;
use clap::CommandFactory;
use predicates::prelude::*;

#[test]
fn version_flags_print_version_line_and_exit_0() {
    for flag in ["--version", "-V", "-v"] {
        let output = cargo_bin_cmd!("allaganeye")
            .arg(flag)
            .assert()
            .success()
            .get_output()
            .clone();
        let stdout = String::from_utf8(output.stdout).expect("stdout must be UTF-8");
        assert_eq!(stdout, format!("{}\n", allaganeye_core::version_line()));
        if flag == "--version" {
            insta::assert_snapshot!(stdout.trim_end(), @"allaganeye 0.5.0");
        }
    }
}

#[test]
fn version_flag_enforces_integrity_exit_7_and_honors_skip_env() {
    let dir = tempfile::tempdir().unwrap();
    let manifest = dir.path().join("integrity-manifest.json");
    std::fs::write(
        &manifest,
        r#"{"version":1,"files":[{"path":"missing.bin","size":10,"tolerance_bytes":0}]}"#,
    )
    .unwrap();

    // Missing bundled file -> exit 7 + stderr error + context
    cargo_bin_cmd!("allaganeye")
        .env_remove(INTEGRITY_SKIP_ENV)
        .env(INTEGRITY_MANIFEST_ENV, &manifest)
        .arg("--version")
        .assert()
        .code(7)
        .stderr(predicate::str::contains("integrity check failed"))
        .stderr(predicate::str::contains("missing.bin"));

    // ALLAGANEYE_INTEGRITY_SKIP=1 bypasses check -> exit 0
    cargo_bin_cmd!("allaganeye")
        .env(INTEGRITY_SKIP_ENV, "1")
        .env(INTEGRITY_MANIFEST_ENV, &manifest)
        .arg("--version")
        .assert()
        .success()
        .stdout(predicate::eq(format!("{}\n", allaganeye_core::version_line())));
}

#[test]
fn help_lists_public_subcommands_and_hides_encoder_slots() {
    cargo_bin_cmd!("allaganeye")
        .arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains("split"))
        .stdout(predicate::str::contains("detect"))
        .stdout(predicate::str::contains("debug-brightness"))
        .stdout(predicate::str::contains("export"))
        .stdout(predicate::str::contains("minimap"))
        .stdout(predicate::str::contains("indicators"))
        .stdout(predicate::str::contains("clips"))
        .stdout(predicate::str::contains("encoder-slots").not());
}

#[test]
fn single_dash_long_option_typo_suggests_double_dash_and_exits_2() {
    cargo_bin_cmd!("allaganeye")
        .arg("-version")
        .assert()
        .code(2)
        .stderr(predicate::str::contains("Did you mean --version?"));

    cargo_bin_cmd!("allaganeye")
        .arg("--unknown-flag")
        .assert()
        .code(2)
        .stderr(predicate::str::contains("Usage: allaganeye"))
        .stderr(predicate::str::contains("Did you mean").not());
}

#[test]
fn retired_no_audio_option_is_rejected_with_exit_2() {
    cargo_bin_cmd!("allaganeye")
        .args(["split", "video.mp4", "--no-audio"])
        .assert()
        .code(2);

    cargo_bin_cmd!("allaganeye")
        .args(["detect", "video.mp4", "--no-audio"])
        .assert()
        .code(2);
}

#[test]
fn split_and_detect_mutex_and_input_validation_exit_codes() {
    let dir = tempfile::tempdir().unwrap();
    let mp4 = dir.path().join("sample.mp4");
    std::fs::write(&mp4, b"\x00").unwrap();
    let bad_ext = dir.path().join("notes.txt");
    std::fs::write(&bad_ext, b"hello").unwrap();
    let meta = dir.path().join("metadata.json");
    std::fs::write(&meta, b"{}").unwrap();

    // Mutex flags -> exit 5 (ConfigValidation)
    for argv in [
        vec!["allaganeye", "split", "--quiet", "--verbose", mp4.to_str().unwrap()],
        vec!["allaganeye", "split", "--gpu", "--no-gpu", mp4.to_str().unwrap()],
        vec!["allaganeye", "split", "--vtuber", "--masked", mp4.to_str().unwrap()],
        vec!["allaganeye", "split"],
        vec!["allaganeye", "split", mp4.to_str().unwrap(), "--from-metadata", meta.to_str().unwrap()],
        vec!["allaganeye", "split", "--from-metadata", meta.to_str().unwrap(), "--dry-run"],
        vec!["allaganeye", "split", "--from-metadata", meta.to_str().unwrap(), "--indicators"],
        vec!["allaganeye", "detect", mp4.to_str().unwrap(), "--quiet", "--verbose"],
        vec!["allaganeye", "detect", mp4.to_str().unwrap(), "--gpu", "--no-gpu"],
        vec!["allaganeye", "detect", mp4.to_str().unwrap(), "--vtuber", "--masked"],
        vec!["allaganeye", "detect", mp4.to_str().unwrap(), "--progress-format", "xml"],
    ] {
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = execute_cli(argv.iter().copied(), &mut out, &mut err);
        assert_eq!(code, 5, "expected exit 5 for {argv:?}, stderr={}", String::from_utf8_lossy(&err));
    }

    // Missing file & unsupported extension -> exit 2 (InputFile)
    for argv in [
        vec!["allaganeye", "split", "/nonexistent/video.mp4"],
        vec!["allaganeye", "split", bad_ext.to_str().unwrap()],
        vec!["allaganeye", "split", "--from-metadata", "/nonexistent/metadata.json"],
        vec!["allaganeye", "detect", "/nonexistent/video.mp4"],
        vec!["allaganeye", "detect", bad_ext.to_str().unwrap()],
        vec!["allaganeye", "debug-brightness", "/nonexistent/video.mp4"],
        vec!["allaganeye", "debug-brightness", bad_ext.to_str().unwrap()],
    ] {
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = execute_cli(argv.iter().copied(), &mut out, &mut err);
        assert_eq!(code, 2, "expected exit 2 for {argv:?}, stderr={}", String::from_utf8_lossy(&err));
    }
}

#[test]
fn report_app_error_follows_matrix_v2_verbose_default_quiet() {
    let exc = AllaganEyeError::video_processing("ffmpeg failed")
        .with_context("return_code", "1")
        .with_context("stderr_tail", "line1\nline2");

    // 19b default: Error + -v hint, no context
    let mut default_buf = Vec::new();
    report_app_error(&mut default_buf, &exc, false, false, true);
    let default_s = String::from_utf8(default_buf).unwrap();
    assert!(default_s.contains("Error: ffmpeg failed"));
    assert!(default_s.contains(VERBOSE_HINT));
    assert!(!default_s.contains("return_code"));

    // 19b default without hint (e.g. debug-brightness)
    let mut no_hint_buf = Vec::new();
    report_app_error(&mut no_hint_buf, &exc, false, false, false);
    let no_hint_s = String::from_utf8(no_hint_buf).unwrap();
    assert!(no_hint_s.contains("Error: ffmpeg failed"));
    assert!(!no_hint_s.contains(VERBOSE_HINT));

    // 19a verbose: Error + context detail, no hint
    let mut verbose_buf = Vec::new();
    report_app_error(&mut verbose_buf, &exc, true, false, true);
    let verbose_s = String::from_utf8(verbose_buf).unwrap();
    assert!(verbose_s.contains("Error: ffmpeg failed"));
    assert!(verbose_s.contains("return_code: 1"));
    assert!(verbose_s.contains("    line1"));
    assert!(!verbose_s.contains(VERBOSE_HINT));

    // 19c quiet: Error only
    let mut quiet_buf = Vec::new();
    report_app_error(&mut quiet_buf, &exc, false, true, true);
    let quiet_s = String::from_utf8(quiet_buf).unwrap();
    assert_eq!(quiet_s, "Error: ffmpeg failed\n");

    // Closed-pipe writer is tolerated (#652), while other IO errors propagate
    struct ErrWriter(std::io::ErrorKind);
    impl std::io::Write for ErrWriter {
        fn write(&mut self, _buf: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::new(self.0, "io err"))
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    assert!(writeln_tolerant(&mut ErrWriter(std::io::ErrorKind::BrokenPipe), "hi").is_ok());
    assert!(writeln_tolerant(&mut ErrWriter(std::io::ErrorKind::PermissionDenied), "hi").is_err());

    // suggest_long_option_hint ignores plain tokens, double-dash flags, and 1-char short flags
    let cmd = Cli::command();
    assert_eq!(suggest_long_option_hint(&cmd, &["version".into(), "-v".into(), "--version".into()]), None);
    assert_eq!(suggest_long_option_hint(&cmd, &["-version".into()]).as_deref(), Some("--version"));
}
