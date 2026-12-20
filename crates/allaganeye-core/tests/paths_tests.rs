use std::io;
use std::path::{Path, PathBuf};

use allaganeye_core::export::paths::{
    display_io_error, os_path_windows_with_cwd, path_error_note, path_error_note_for_os,
    resolve_for_check, strip_extended_prefix, utf16_units,
};
use proptest::prelude::*;
use tempfile::TempDir;

#[test]
fn utf16_units_counts_surrogate_pairs_as_two() {
    assert_eq!(utf16_units("abc"), 3);
    assert_eq!(utf16_units("日本語"), 3);
    assert_eq!(utf16_units("a🎮b🎬c"), 7);
}

#[test]
fn os_path_windows_handles_short_long_unc_and_idempotence() {
    let cwd = Path::new(r"C:\work");
    let short = Path::new(r"C:\work\out\a.mp4");
    assert_eq!(os_path_windows_with_cwd(short, cwd), short);

    let already = Path::new(r"\\?\C:\already\prefixed.mp4");
    assert_eq!(os_path_windows_with_cwd(already, cwd), already);

    let long_seg = "a".repeat(250);
    let long_drive = PathBuf::from(format!(r"C:\{long_seg}\out.mp4"));
    let got_drive = os_path_windows_with_cwd(&long_drive, cwd);
    assert_eq!(
        got_drive,
        PathBuf::from(format!(r"\\?\C:\{long_seg}\out.mp4"))
    );
    assert_eq!(strip_extended_prefix(&got_drive), long_drive);

    let long_unc = PathBuf::from(format!(r"\\server\share\{long_seg}\out.mp4"));
    let got_unc = os_path_windows_with_cwd(&long_unc, cwd);
    assert_eq!(
        got_unc,
        PathBuf::from(format!(r"\\?\UNC\server\share\{long_seg}\out.mp4"))
    );
    assert_eq!(strip_extended_prefix(&got_unc), long_unc);

    // Exact UTF-16 threshold boundary (239 unchanged, 240 prefixed).
    let at_239 = PathBuf::from(format!(r"C:\{}", "a".repeat(236)));
    assert_eq!(utf16_units(at_239.to_str().unwrap()), 239);
    assert_eq!(os_path_windows_with_cwd(&at_239, cwd), at_239);

    let at_240 = PathBuf::from(format!(r"C:\{}", "a".repeat(237)));
    assert_eq!(utf16_units(at_240.to_str().unwrap()), 240);
    assert_eq!(
        os_path_windows_with_cwd(&at_240, cwd),
        PathBuf::from(format!(r"\\?\C:\{}", "a".repeat(237)))
    );

    // Emoji UTF-16 boundary: 125 emoji = 250 UTF-16 code units (>= 240), though < 240 chars.
    let emoji_dir = "🎮".repeat(125);
    let emoji_path = PathBuf::from(format!(r"C:\{emoji_dir}"));
    assert!(emoji_path.to_str().unwrap().chars().count() < 240);
    let got_emoji = os_path_windows_with_cwd(&emoji_path, cwd);
    assert!(got_emoji.to_str().unwrap().starts_with(r"\\?\"));
    assert_eq!(strip_extended_prefix(&got_emoji), emoji_path);
}

#[test]
fn strip_extended_prefix_cases() {
    assert_eq!(
        strip_extended_prefix(Path::new(r"\\?\C:\v\m.mp4")),
        Path::new(r"C:\v\m.mp4")
    );
    assert_eq!(
        strip_extended_prefix(Path::new(r"\\?\UNC\srv\sh\m.mp4")),
        Path::new(r"\\srv\sh\m.mp4")
    );
    assert_eq!(
        strip_extended_prefix(Path::new("/tmp/plain.mp4")),
        Path::new("/tmp/plain.mp4")
    );
}

#[test]
fn resolve_for_check_handles_existing_missing_and_parent_segments() {
    let dir = TempDir::new().unwrap();
    let sub = dir.path().join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    let canonical_root = std::fs::canonicalize(dir.path()).unwrap();

    let missing = sub.join("..").join("new_dir").join("clip.mp4");
    assert_eq!(
        resolve_for_check(&missing),
        strip_extended_prefix(&canonical_root.join("new_dir").join("clip.mp4"))
    );
}

#[test]
fn display_io_error_strips_extended_prefixes() {
    let err = io::Error::from_raw_os_error(2);
    let rendered = display_io_error(
        &err,
        Some(Path::new(r"\\?\C:\src\a.mp4")),
        Some(Path::new(r"\\?\UNC\srv\sh\b.mp4")),
    );
    assert!(!rendered.contains(r"\\?\"));
    assert!(rendered.contains(r"C:\src\a.mp4 -> \\srv\sh\b.mp4"));
    #[cfg(windows)]
    assert!(rendered.contains("[WinError 2]"));
    #[cfg(not(windows))]
    assert!(rendered.contains("[Errno 2]"));
}

#[test]
fn os_path_windows_relative_drive_and_lexical_normalization() {
    let long_cwd_seg = "d".repeat(240);
    let long_cwd = PathBuf::from(format!(r"C:\{long_cwd_seg}"));

    assert_eq!(
        os_path_windows_with_cwd(Path::new("sub/out.mp4"), &long_cwd),
        PathBuf::from(format!(r"\\?\C:\{long_cwd_seg}\sub\out.mp4"))
    );

    for rel in ["a", r"1:\foo", r"ab\foo", "C:foo"] {
        assert_eq!(
            os_path_windows_with_cwd(Path::new(rel), &long_cwd),
            PathBuf::from(format!(r"\\?\C:\{long_cwd_seg}\{rel}")),
            "expected {rel} to be treated as relative"
        );
    }

    let long_a = "a".repeat(250);
    let fwd_drive = PathBuf::from(format!("C:/{long_a}/out.mp4"));
    assert_eq!(
        os_path_windows_with_cwd(&fwd_drive, &long_cwd),
        PathBuf::from(format!(r"\\?\C:\{long_a}\out.mp4"))
    );

    let norm_seg = "a".repeat(240);
    let messy = PathBuf::from(format!(r"C:\{norm_seg}\.\sub\\out.mp4"));
    assert_eq!(
        os_path_windows_with_cwd(&messy, Path::new(r"C:\work")),
        PathBuf::from(format!(r"\\?\C:\{norm_seg}\sub\out.mp4"))
    );
}

#[test]
fn path_error_note_for_os_reports_too_long_and_empty_for_other() {
    #[cfg(unix)]
    {
        let err_long = io::Error::from_raw_os_error(36);
        assert_eq!(
            path_error_note_for_os(Path::new("/videos/x"), &err_long),
            " (path is too long; shorten the output directory path)"
        );
        let err_other = io::Error::from_raw_os_error(13);
        assert_eq!(path_error_note_for_os(Path::new("/videos/x"), &err_other), "");
    }
    #[cfg(windows)]
    {
        let err_long = io::Error::from_raw_os_error(206);
        assert_eq!(
            path_error_note_for_os(Path::new(r"C:\x"), &err_long),
            " (path is too long; shorten the output directory path)"
        );
        let err_other = io::Error::from_raw_os_error(13);
        assert_eq!(path_error_note_for_os(Path::new(r"C:\x"), &err_other), "");
    }
}

#[test]
fn path_error_note_distinguishes_length_and_invalid_chars() {
    assert_eq!(
        path_error_note(Path::new("x"), Some(206), true, None),
        " (path is too long; shorten the output directory path)"
    );
    assert_eq!(
        path_error_note(Path::new("x"), Some(36), false, None),
        " (path is too long; shorten the output directory path)"
    );
    assert_eq!(
        path_error_note(Path::new(r"C:\bad?name"), Some(123), true, None),
        " (path contains invalid characters for Windows file names)"
    );
    let long = PathBuf::from(format!(r"C:\{}", "z".repeat(265)));
    assert_eq!(
        path_error_note(&long, Some(123), true, None),
        " (path is too long; shorten the output directory path)"
    );
    assert_eq!(path_error_note(Path::new("/dev/sr0"), Some(123), false, None), "");
    assert_eq!(path_error_note(Path::new("x"), Some(13), false, None), "");
}

#[cfg(unix)]
#[test]
fn non_utf8_osstr_is_preserved_without_lossy_replacement() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let raw = [b'\\', b'\\', b'?', b'\\', b'C', b':', b'\\', 0xff, 0xfe];
    let p = Path::new(OsStr::from_bytes(&raw));
    let stripped = strip_extended_prefix(p);
    assert_eq!(stripped.as_os_str().as_bytes(), &[b'C', b':', b'\\', 0xff, 0xfe]);

    let cwd = Path::new(r"C:\work");
    assert_eq!(os_path_windows_with_cwd(p, cwd), p);
}

proptest! {
    #[test]
    fn strip_inverts_os_path_for_drive_paths(seg in "[a-zA-Z0-9_-]{1,280}") {
        let p = PathBuf::from(format!(r"C:\dir\{seg}"));
        let converted = os_path_windows_with_cwd(&p, Path::new(r"C:\work"));
        prop_assert_eq!(strip_extended_prefix(&converted), p);
    }
}
