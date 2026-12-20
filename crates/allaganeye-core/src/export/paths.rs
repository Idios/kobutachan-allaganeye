//! Long Windows path and display path helpers (port of `allaganeye/export/paths.py`).
//!
//! Non-UTF-8 `OsString` paths are preserved untouched without lossy replacement.

use std::ffi::OsStr;
use std::io;
use std::path::{Component, Path, PathBuf};

const LONG_PATH_OS_THRESHOLD_UTF16: usize = 240;
const WINERROR_123_LONG_THRESHOLD_UTF16: usize = 260;
const EXTENDED_PREFIX: &str = r"\\?\";
const EXTENDED_UNC_PREFIX: &str = r"\\?\UNC\";
const TOO_LONG_NOTE: &str = " (path is too long; shorten the output directory path)";
const INVALID_CHARS_NOTE: &str = " (path contains invalid characters for Windows file names)";

/// Count UTF-16 code units (matching Windows `MAX_PATH` measurement; emoji count as 2).
pub fn utf16_units(text: &str) -> usize {
    text.encode_utf16().count()
}

fn is_windows_drive_abs(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
}

fn normalize_windows_lexical(path_text: &str, cwd_text: &str) -> String {
    let replaced = path_text.replace('/', "\\");
    let combined = if replaced.starts_with(r"\\") || is_windows_drive_abs(&replaced) {
        replaced
    } else {
        let base = cwd_text.replace('/', "\\");
        let trimmed = base.trim_end_matches('\\');
        format!(r"{trimmed}\{replaced}")
    };

    let (prefix, rest) = if let Some(after_unc) = combined.strip_prefix(r"\\") {
        let mut parts = after_unc.splitn(3, '\\');
        let server = parts.next().unwrap_or("");
        let share = parts.next().unwrap_or("");
        let tail = parts.next().unwrap_or("");
        (format!(r"\\{server}\{share}"), tail)
    } else if is_windows_drive_abs(&combined) {
        (combined[..2].to_string(), &combined[3..])
    } else {
        (String::new(), combined.as_str())
    };

    let mut stack: Vec<&str> = Vec::new();
    for seg in rest.split('\\') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            stack.pop();
        } else {
            stack.push(seg);
        }
    }

    if prefix.is_empty() {
        stack.join("\\")
    } else if stack.is_empty() {
        format!(r"{prefix}\")
    } else {
        format!(r"{prefix}\{}", stack.join("\\"))
    }
}

/// Pure, cross-platform testable Windows `\\?\` / `\\?\UNC\` conversion.
///
/// Leaves paths untouched if they are non-UTF-8, already start with `\\?\`, or
/// measure fewer than 240 UTF-16 code units once resolved against `cwd`.
pub fn os_path_windows_with_cwd(path: &Path, cwd: &Path) -> PathBuf {
    let Some(text) = path.to_str() else {
        return path.to_path_buf();
    };
    if text.starts_with(EXTENDED_PREFIX) {
        return path.to_path_buf();
    }
    let Some(cwd_text) = cwd.to_str() else {
        return path.to_path_buf();
    };
    let absolute = normalize_windows_lexical(text, cwd_text);
    if utf16_units(&absolute) < LONG_PATH_OS_THRESHOLD_UTF16 {
        return path.to_path_buf();
    }
    if let Some(unc_tail) = absolute.strip_prefix(r"\\") {
        PathBuf::from(format!("{EXTENDED_UNC_PREFIX}{unc_tail}"))
    } else {
        PathBuf::from(format!("{EXTENDED_PREFIX}{absolute}"))
    }
}

/// Convert long Windows paths to `\\?\` (or `\\?\UNC\`) form for filesystem syscalls.
///
/// Returns `path` unchanged on POSIX or when shorter than 240 UTF-16 code units.
pub fn os_path(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        if let Ok(cwd) = std::env::current_dir() {
            return os_path_windows_with_cwd(path, &cwd);
        }
        path.to_path_buf()
    }
    #[cfg(not(windows))]
    {
        path.to_path_buf()
    }
}

/// Strip `\\?\UNC\` (restoring `\\`) or `\\?\` prefixes for display and comparison.
///
/// Preserves non-UTF-8 `OsString` bytes untouched without lossy replacement.
pub fn strip_extended_prefix(path: &Path) -> PathBuf {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let raw = path.as_os_str().as_bytes();
        let unc_prefix = EXTENDED_UNC_PREFIX.as_bytes();
        let ext_prefix = EXTENDED_PREFIX.as_bytes();
        if let Some(rest) = raw.strip_prefix(unc_prefix) {
            let mut out = Vec::with_capacity(2 + rest.len());
            out.extend_from_slice(br"\\");
            out.extend_from_slice(rest);
            return PathBuf::from(OsStr::from_bytes(&out));
        }
        if let Some(rest) = raw.strip_prefix(ext_prefix) {
            return PathBuf::from(OsStr::from_bytes(rest));
        }
        path.to_path_buf()
    }
    #[cfg(not(unix))]
    {
        let Some(text) = path.to_str() else {
            return path.to_path_buf();
        };
        if let Some(rest) = text.strip_prefix(EXTENDED_UNC_PREFIX) {
            return PathBuf::from(format!(r"\\{rest}"));
        }
        if let Some(rest) = text.strip_prefix(EXTENDED_PREFIX) {
            return PathBuf::from(rest);
        }
        path.to_path_buf()
    }
}

fn push_normalized_tail(base: &mut PathBuf, tail: &[Component<'_>]) {
    for comp in tail {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                base.pop();
            }
            other => base.push(other.as_os_str()),
        }
    }
}

/// Resolve `path` via `os_path`, canonicalizing the longest existing ancestor (matching
/// Python's `Path.resolve(strict=False)`), then stripping any extended-length prefix.
pub fn resolve_for_check(path: &Path) -> PathBuf {
    let os_p = os_path(path);
    if let Ok(canonical) = std::fs::canonicalize(&os_p) {
        return strip_extended_prefix(&canonical);
    }

    let mut ancestor = os_p.as_path();
    let mut missing: Vec<Component<'_>> = Vec::new();
    let resolved = loop {
        if let Ok(canonical) = std::fs::canonicalize(ancestor) {
            let mut buf = canonical;
            missing.reverse();
            push_normalized_tail(&mut buf, &missing);
            break buf;
        }
        let Some(file_comp) = ancestor.components().next_back() else {
            let mut buf = if os_p.is_absolute() {
                PathBuf::new()
            } else {
                std::env::current_dir().unwrap_or_default()
            };
            let comps: Vec<Component<'_>> = os_p.components().collect();
            push_normalized_tail(&mut buf, &comps);
            break buf;
        };
        if matches!(file_comp, Component::RootDir | Component::Prefix(_)) {
            let mut buf = ancestor.to_path_buf();
            missing.reverse();
            push_normalized_tail(&mut buf, &missing);
            break buf;
        }
        missing.push(file_comp);
        match ancestor.parent() {
            Some(parent) if parent != ancestor => ancestor = parent,
            _ => {
                let mut buf = std::env::current_dir().unwrap_or_default();
                missing.reverse();
                push_normalized_tail(&mut buf, &missing);
                break buf;
            }
        }
    };
    strip_extended_prefix(&resolved)
}

/// Format an `io::Error` for user-facing messages with `\\?\` prefixes stripped.
pub fn display_io_error(err: &io::Error, path1: Option<&Path>, path2: Option<&Path>) -> String {
    let head = match err.raw_os_error() {
        Some(code) if cfg!(windows) => format!("[WinError {code}] {err}"),
        Some(code) => format!("[Errno {code}] {err}"),
        None => err.to_string(),
    };
    match (path1, path2) {
        (Some(p1), Some(p2)) => format!(
            "{head}: {} -> {}",
            strip_extended_prefix(p1).display(),
            strip_extended_prefix(p2).display()
        ),
        (Some(p1), None) => format!("{head}: {}", strip_extended_prefix(p1).display()),
        (None, Some(p2)) => format!("{head}: {}", strip_extended_prefix(p2).display()),
        (None, None) => head,
    }
}

/// Return a short cause hint for directory-creation OS errors (pure cross-platform helper).
pub fn path_error_note(
    path: &Path,
    raw_os_error: Option<i32>,
    is_windows: bool,
    cwd: Option<&Path>,
) -> &'static str {
    match raw_os_error {
        Some(206) | Some(36) => TOO_LONG_NOTE,
        Some(123) if is_windows => {
            if let Some(text) = path.to_str() {
                let abs = match cwd.and_then(|c| c.to_str()) {
                    Some(cwd_text) => normalize_windows_lexical(text, cwd_text),
                    None => text.replace('/', "\\"),
                };
                if utf16_units(&abs) >= WINERROR_123_LONG_THRESHOLD_UTF16 {
                    return TOO_LONG_NOTE;
                }
            }
            INVALID_CHARS_NOTE
        }
        _ => "",
    }
}

/// Platform convenience wrapper around [`path_error_note`].
pub fn path_error_note_for_os(path: &Path, err: &io::Error) -> &'static str {
    let cwd = std::env::current_dir().ok();
    path_error_note(path, err.raw_os_error(), cfg!(windows), cwd.as_deref())
}

// Keep unused-import-free on non-unix targets.
#[allow(dead_code)]
fn _keep_osstr(_: &OsStr) {}
