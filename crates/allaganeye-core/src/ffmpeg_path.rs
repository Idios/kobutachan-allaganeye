//! Resolve `ffmpeg` / `ffprobe` binary paths with auto-discovery (port of `allaganeye/ffmpeg_path.py`).

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::SystemTime;

use crate::error::{AllaganEyeError, Result};

/// Environment variable pointing to a directory containing `ffmpeg` / `ffprobe`.
pub const FFMPEG_ENV_VAR: &str = "ALLAGANEYE_FFMPEG";

static FFMPEG_CACHE: OnceLock<PathBuf> = OnceLock::new();
static FFPROBE_CACHE: OnceLock<PathBuf> = OnceLock::new();

/// Target OS family for discovery rules and setup guidance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Windows,
    MacOs,
    Linux,
}

impl Platform {
    pub const fn current() -> Self {
        if cfg!(target_os = "windows") {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::MacOs
        } else {
            Self::Linux
        }
    }
}

/// Check whether `<directory>/<name>` or `<directory>/<name>.exe` exists as a file.
pub fn check_dir(directory: &Path, name: &str) -> Option<PathBuf> {
    [directory.join(name), directory.join(format!("{name}.exe"))]
        .into_iter()
        .find(|candidate| candidate.is_file())
}

/// Search an explicit `PATH`-style value for `name` (or `name.exe`).
pub fn find_in_path(name: &str, path_var: Option<&OsStr>) -> Option<PathBuf> {
    let raw = path_var?;
    std::env::split_paths(raw).find_map(|dir| check_dir(&dir, name))
}

/// Search `<local_app_data>/Microsoft/WinGet/Packages/Gyan.FFmpeg*/ffmpeg-*/bin/<name>.exe`,
/// selecting the most recently modified match.
pub fn search_windows_known_paths(local_app_data: Option<&Path>, name: &str) -> Option<PathBuf> {
    let pkgs = local_app_data?.join("Microsoft").join("WinGet").join("Packages");
    let exe_name = format!("{name}.exe");
    let mut best: Option<(SystemTime, PathBuf)> = None;
    let Ok(pkg_entries) = fs::read_dir(pkgs) else {
        return None;
    };
    for pkg in pkg_entries.flatten() {
        if !pkg.file_name().to_string_lossy().starts_with("Gyan.FFmpeg") {
            continue;
        }
        let Ok(ver_entries) = fs::read_dir(pkg.path()) else {
            continue;
        };
        for ver in ver_entries.flatten() {
            if !ver.file_name().to_string_lossy().starts_with("ffmpeg-") {
                continue;
            }
            let cand = ver.path().join("bin").join(&exe_name);
            if !cand.is_file() {
                continue;
            }
            let mtime = fs::metadata(&cand)
                .and_then(|m| m.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            if best.as_ref().is_none_or(|(t, _)| mtime > *t) {
                best = Some((mtime, cand));
            }
        }
    }
    best.map(|(_, p)| p)
}

/// Search Homebrew prefixes for `name`.
pub fn search_macos_known_paths_in(prefixes: &[&Path], name: &str) -> Option<PathBuf> {
    prefixes.iter().find_map(|p| {
        let cand = p.join(name);
        cand.is_file().then_some(cand)
    })
}

/// Search default macOS Homebrew installation paths (`/opt/homebrew/bin`, `/usr/local/bin`).
pub fn search_macos_known_paths(name: &str) -> Option<PathBuf> {
    search_macos_known_paths_in(
        &[Path::new("/opt/homebrew/bin"), Path::new("/usr/local/bin")],
        name,
    )
}

/// Build the user-facing installation error message matching `allaganeye/ffmpeg_path.py`.
pub fn error_message(name: &str, platform: Platform) -> String {
    let mut lines = vec![
        format!("{name} not found. Install ffmpeg (LGPL build recommended) and ensure it is accessible."),
        String::new(),
        "Options:".to_string(),
        "  1. Add ffmpeg to PATH".to_string(),
        format!("  2. Set {FFMPEG_ENV_VAR} environment variable to the directory containing {name}"),
    ];
    match platform {
        Platform::Windows => {
            lines.push(
                "  3. Download BtbN LGPL build from https://github.com/BtbN/FFmpeg-Builds/releases (ffmpeg-nX.Y-...-win64-lgpl-shared-X.Y.zip, recommended to match the Portable ZIP)".to_string(),
            );
            lines.push(
                "  4. Existing winget Gyan.FFmpeg (GPL) installs are still auto-discovered as a fallback".to_string(),
            );
        }
        Platform::MacOs => {
            lines.push("  3. Install via Homebrew: brew install ffmpeg (auto-discovered)".to_string());
        }
        Platform::Linux => {}
    }
    lines.join("\n")
}

/// 4-stage binary discovery (PATH -> `ALLAGANEYE_FFMPEG` -> OS known paths -> exit 3).
pub fn find_binary_with(
    name: &str,
    path_lookup: Option<PathBuf>,
    env_dir: Option<&Path>,
    local_app_data: Option<&Path>,
    platform: Platform,
) -> Result<PathBuf> {
    if let Some(found) = path_lookup.filter(|p| !p.as_os_str().is_empty()) {
        return Ok(found);
    }
    if let Some(dir) = env_dir.filter(|p| !p.as_os_str().is_empty()) {
        if let Some(found) = check_dir(dir, name) {
            return Ok(found);
        }
    }
    let known = match platform {
        Platform::Windows => search_windows_known_paths(local_app_data, name),
        Platform::MacOs => search_macos_known_paths(name),
        Platform::Linux => None,
    };
    known.ok_or_else(|| AllaganEyeError::video_processing(error_message(name, platform)))
}

/// Uncached lookup using the current process environment.
pub fn resolve_binary_uncached(name: &str) -> Result<PathBuf> {
    let path_var = std::env::var_os("PATH");
    let env_dir = std::env::var_os(FFMPEG_ENV_VAR).map(PathBuf::from);
    let local_app_data = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    find_binary_with(
        name,
        find_in_path(name, path_var.as_deref()),
        env_dir.as_deref(),
        local_app_data.as_deref(),
        Platform::current(),
    )
}

/// Cached lookup for `ffmpeg`.
pub fn find_ffmpeg() -> Result<PathBuf> {
    if let Some(p) = FFMPEG_CACHE.get() {
        return Ok(p.clone());
    }
    let found = resolve_binary_uncached("ffmpeg")?;
    Ok(FFMPEG_CACHE.get_or_init(|| found).clone())
}

/// Cached lookup for `ffprobe`.
pub fn find_ffprobe() -> Result<PathBuf> {
    if let Some(p) = FFPROBE_CACHE.get() {
        return Ok(p.clone());
    }
    let found = resolve_binary_uncached("ffprobe")?;
    Ok(FFPROBE_CACHE.get_or_init(|| found).clone())
}
