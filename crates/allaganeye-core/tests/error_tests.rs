use allaganeye_core::error::{truncate_stderr_tail, AllaganEyeError, ErrorKind, STDERR_TAIL_BYTES};
use proptest::prelude::*;

#[test]
fn context_defaults_to_empty() {
    let err = AllaganEyeError::general("boom");
    assert!(err.context().is_empty());
    assert_eq!(err.verbose_detail(), "");
    assert_eq!(err.exit_code(), 1);
}

#[test]
fn context_stored_and_rendered() {
    let err = AllaganEyeError::video_processing("ffmpeg failed")
        .with_context("command", "ffmpeg -i x.mp4")
        .with_context("return_code", "1");
    assert_eq!(
        err.context(),
        &[
            ("command".to_string(), "ffmpeg -i x.mp4".to_string()),
            ("return_code".to_string(), "1".to_string()),
        ]
    );
    let detail = err.verbose_detail();
    assert_eq!(
        detail,
        "  command: ffmpeg -i x.mp4\n  return_code: 1"
    );
}

#[test]
fn multiline_value_is_indented() {
    let err = AllaganEyeError::video_processing("x")
        .with_context("stderr_tail", "line1\nline2\nline3");
    let detail = err.verbose_detail();
    assert!(detail.contains("stderr_tail:\n"));
    assert!(detail.contains("    line1\n"));
    assert!(detail.contains("    line2\n"));
    assert!(detail.contains("    line3"));
}

#[test]
fn all_exit_codes_match_spec() {
    assert_eq!(ErrorKind::General.exit_code(), 1);
    assert_eq!(ErrorKind::InputFile.exit_code(), 2);
    assert_eq!(ErrorKind::VideoProcessing.exit_code(), 3);
    assert_eq!(ErrorKind::Detection.exit_code(), 4);
    assert_eq!(ErrorKind::ConfigValidation.exit_code(), 5);
    assert_eq!(ErrorKind::MetadataConflict.exit_code(), 6);
    assert_eq!(ErrorKind::Integrity.exit_code(), 7);
    assert_eq!(ErrorKind::Cancelled.exit_code(), 130);
}

#[test]
fn display_is_independent_of_context() {
    let err = AllaganEyeError::video_processing("ffmpeg failed")
        .with_context("stderr_tail", "junk");
    assert_eq!(err.to_string(), "ffmpeg failed");
    assert_eq!(err.message(), "ffmpeg failed");
}

#[test]
fn truncate_stderr_tail_handles_ascii_and_multibyte() {
    let ascii = format!("{}END", "x".repeat(STDERR_TAIL_BYTES + 3000));
    let tail = truncate_stderr_tail(&ascii);
    assert_eq!(tail.chars().count(), STDERR_TAIL_BYTES);
    assert!(tail.ends_with("END"));

    let short = "短いエラー🎮";
    assert_eq!(truncate_stderr_tail(short), short);

    let multibyte = format!("{}完了🎬", "あ".repeat(STDERR_TAIL_BYTES + 50));
    let mb_tail = truncate_stderr_tail(&multibyte);
    assert_eq!(mb_tail.chars().count(), STDERR_TAIL_BYTES);
    assert!(mb_tail.ends_with("完了🎬"));
}

#[test]
fn integrity_error_exit_code_and_context() {
    let err = AllaganEyeError::integrity("integrity check failed")
        .with_context("missing", "[\"ffmpeg/ffmpeg.exe\"]")
        .with_context("size_mismatch", "[]");
    assert_eq!(err.exit_code(), 7);
    let detail = err.verbose_detail();
    assert!(detail.contains("missing:"));
    assert!(detail.contains("size_mismatch:"));
}

proptest! {
    #[test]
    fn truncate_stderr_tail_never_panics_and_caps_chars(s in ".{0,2500}") {
        let tail = truncate_stderr_tail(&s);
        let count = tail.chars().count();
        prop_assert!(count <= STDERR_TAIL_BYTES);
        prop_assert!(s.ends_with(tail));
    }
}
