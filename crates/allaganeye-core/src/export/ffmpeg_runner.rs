//! Single-match ffmpeg launcher primitives: GPU/NVDEC failure classification, argv builder,
//! atomic `.allaganeye-part.*` lifecycle, and `-progress pipe:2` parser
//! (port of `allaganeye/export/ffmpeg_runner.py`, `#761` / `#791` / `#899` / `#1132` / `#1229`).
//!
//! Process pumping and 3-tier fallback orchestration follow in `PR 3-4b2`.

use std::collections::hash_map::RandomState;
use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::fs::{self, OpenOptions};
use std::hash::{BuildHasher, Hasher};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::export::encoder::H264Encoder;
use crate::export::paths::{display_io_error, os_path, utf16_units};
use crate::export::schema::ExportError;

/// Maximum queued stderr lines from the reader thread (ring buffer evicts oldest on flood, P2-40).
pub const STDERR_QUEUE_MAX: usize = 4096;
/// Maximum retained trailing characters in process stderr tails.
pub const STDERR_MAX_TAIL: usize = 2048;
/// Minimum age in seconds before an orphaned `.allaganeye-part.*` file may be deleted (`#1132`).
pub const STALE_PARTIAL_MIN_AGE_SECS: u64 = 3600;
/// Maximum NTFS/Windows single-component filename length in UTF-16 code units.
pub const MAX_FILENAME_UTF16_UNITS: usize = 255;
/// Stem truncation limit so `.allaganeye-part.<stem>.<12hex>.part<ext>` stays under 255 units.
pub const PARTIAL_STEM_MAX_CHARS: usize = 64;

const PARTIAL_PREFIX: &str = ".allaganeye-part.";
const PARTIAL_RESERVE_MAX_ATTEMPTS: usize = 8;

static TOKEN_COUNTER: AtomicU64 = AtomicU64::new(0);

/// NVENC encode-init stderr patterns (`#899`): encoder unusable -> skip straight to tier 3 (`libx264`).
pub const NVENC_ENCODE_STAGE_PATTERNS: &[&str] = &[
    "no nvenc capable devices found",
    "cannot load cuda driver",
    "openencodesessionex failed",
];

/// NVDEC decode-stage stderr patterns (`#791` / `#899`): `-hwaccel cuda` failed -> tier 2 software decode.
pub const NVENC_DECODE_STAGE_PATTERNS: &[&str] = &[
    "could not dynamically load cuda",
    "cannot load libcuda",
    "device creation failed",
    "device setup failed for decoder",
    "no device available for decoder",
    "failed to create cuda context",
    "cannot init cuda",
    "cuvidcreatedecoder",
    "hwaccel transfer data failed",
    "cuvid: failed",
    "could not allocate hardware frames",
];

/// QSV encoder initialization failure patterns (FFmpeg 8.1+ and pre-8.1).
pub const QSV_FAILURE_PATTERNS: &[&str] = &[
    "error creating a mfx session",
    "error initializing an internal mfx session",
    "no device available for encoder",
];

/// AMF encoder initialization failure patterns.
pub const AMF_FAILURE_PATTERNS: &[&str] = &[
    "dll amfrt64.dll failed to open",
    "amf failed",
    "no opencl-supported device",
];

/// True iff `stderr_text` indicates a GPU encoder (or NVDEC decode-stage) initialization failure.
pub fn is_gpu_encoder_failure(stderr_text: &str, encoder: H264Encoder) -> bool {
    if encoder == H264Encoder::Libx264 {
        return false;
    }
    let lower = stderr_text.to_lowercase();
    match encoder {
        H264Encoder::Nvenc => NVENC_ENCODE_STAGE_PATTERNS
            .iter()
            .chain(NVENC_DECODE_STAGE_PATTERNS.iter())
            .any(|p| lower.contains(p)),
        H264Encoder::Qsv => QSV_FAILURE_PATTERNS.iter().any(|p| lower.contains(p)),
        H264Encoder::Amf => AMF_FAILURE_PATTERNS.iter().any(|p| lower.contains(p)),
        H264Encoder::Libx264 => false,
    }
}

/// True iff `stderr_text` matches an NVDEC decode-stage (`-hwaccel cuda`) failure (`#899`).
pub fn is_nvenc_decode_stage_failure(stderr_text: &str) -> bool {
    let lower = stderr_text.to_lowercase();
    NVENC_DECODE_STAGE_PATTERNS
        .iter()
        .any(|p| lower.contains(p))
}

/// Hardware decode flags prepended before `-i` for H.264 re-encodes (`#791` / `#899`).
pub const fn decode_hwaccel_args(encoder: H264Encoder, filtered: bool) -> &'static [&'static str] {
    match (encoder, filtered) {
        (H264Encoder::Nvenc, false) => &["-hwaccel", "cuda", "-hwaccel_output_format", "cuda"],
        (H264Encoder::Nvenc, true) => &["-hwaccel", "cuda"],
        _ => &[],
    }
}

/// Parameters for [`build_ffmpeg_args`].
#[derive(Debug, Clone, Copy)]
pub struct FfmpegArgsParams<'a> {
    pub ffmpeg: &'a OsStr,
    pub video: &'a Path,
    pub start: f64,
    pub end: f64,
    pub output: &'a Path,
    pub codec: &'a str,
    pub encoder: H264Encoder,
    pub video_filter: Option<&'a str>,
    pub force_software_decode: bool,
}

/// Construct the FFmpeg argv list preserving OS-native path encoding (`OsString` / `\\?\`).
pub fn build_ffmpeg_args(params: &FfmpegArgsParams<'_>) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec![
        params.ffmpeg.to_os_string(),
        "-hide_banner".into(),
        "-loglevel".into(),
        "info".into(),
        "-progress".into(),
        "pipe:2".into(),
        "-y".into(),
    ];
    if params.codec != "copy" && !params.force_software_decode {
        let flags = decode_hwaccel_args(params.encoder, params.video_filter.is_some());
        args.extend(flags.iter().map(OsString::from));
    }
    args.extend([
        "-ss".into(),
        format!("{:.3}", params.start).into(),
        "-to".into(),
        format!("{:.3}", params.end).into(),
        "-i".into(),
        os_path(params.video).into_os_string(),
    ]);
    if params.codec == "copy" {
        args.extend(["-c".into(), "copy".into()]);
    } else {
        if let Some(vf) = params.video_filter {
            args.extend(["-vf".into(), vf.into()]);
        }
        args.extend(["-c:v".into(), params.encoder.as_ffmpeg_codec().into()]);
        args.extend(params.encoder.quality_args().iter().map(OsString::from));
        args.extend(["-c:a".into(), "copy".into()]);
    }
    args.push(os_path(params.output).into_os_string());
    args
}

/// Count UTF-16 code units of a single filename component (surrogate pairs count as 2).
pub fn name_utf16_units(name: &str) -> usize {
    utf16_units(name)
}

/// Compute `.part<suffix>` preserving the final file extension (matches Python `Path.suffix`).
pub fn partial_suffix(output: &Path) -> String {
    match output.extension().and_then(OsStr::to_str) {
        Some(ext) if !ext.is_empty() => format!(".part.{ext}"),
        _ => ".part".to_string(),
    }
}

/// True iff `file_name` matches `^\.allaganeye-part\..+\.[0-9a-f]{12}<suffix>$`.
pub fn is_managed_partial_name(file_name: &str, suffix: &str) -> bool {
    let Some(body) = file_name
        .strip_prefix(PARTIAL_PREFIX)
        .and_then(|rest| rest.strip_suffix(suffix))
    else {
        return false;
    };
    let Some((stem, hex)) = body.rsplit_once('.') else {
        return false;
    };
    !stem.is_empty()
        && hex.len() == 12
        && hex
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn stem_like_python(output: &Path) -> String {
    let fname = output
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if let Some(ext) = output.extension().and_then(OsStr::to_str) {
        if !ext.is_empty() {
            if let Some(stripped) = fname.strip_suffix(&format!(".{ext}")) {
                return stripped.to_string();
            }
        }
    }
    fname
}

fn random_hex_12() -> String {
    let mut hasher = RandomState::new().build_hasher();
    hasher.write_u32(std::process::id());
    hasher.write_u64(TOKEN_COUNTER.fetch_add(1, Ordering::Relaxed));
    if let Ok(d) = SystemTime::now().duration_since(UNIX_EPOCH) {
        hasher.write_u128(d.as_nanos());
    }
    format!("{:012x}", hasher.finish() & 0xFFFF_FFFF_FFFF)
}

#[cfg(unix)]
fn file_identity(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let meta = fs::metadata(os_path(path)).ok()?;
    let ino = meta.ino();
    (ino != 0).then_some((meta.dev(), ino))
}

#[cfg(windows)]
mod win_ffi {
    use std::ffi::c_void;
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    pub type Handle = *mut c_void;
    pub const INVALID_HANDLE_VALUE: Handle = (-1isize) as Handle;

    #[repr(C)]
    #[derive(Default)]
    struct FileTime {
        lo: u32,
        hi: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct ByHandleFileInformation {
        attrs: u32,
        ct: FileTime,
        at: FileTime,
        wt: FileTime,
        vol_serial: u32,
        size_hi: u32,
        size_lo: u32,
        links: u32,
        idx_hi: u32,
        idx_lo: u32,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateFileW(
            name: *const u16,
            access: u32,
            share: u32,
            sec: *mut c_void,
            disp: u32,
            flags: u32,
            tmpl: Handle,
        ) -> Handle;
        fn GetFileInformationByHandle(h: Handle, info: *mut ByHandleFileInformation) -> i32;
        fn CloseHandle(h: Handle) -> i32;
        fn GetLastError() -> u32;
    }

    fn to_wide_null(path: &Path) -> Vec<u16> {
        path.as_os_str().encode_wide().chain(Some(0)).collect()
    }

    pub fn windows_file_identity(path: &Path) -> Option<(u64, u64)> {
        let wide = to_wide_null(path);
        // SAFETY: NUL-terminated UTF-16 buffer; handle is closed before returning.
        unsafe {
            let h = CreateFileW(
                wide.as_ptr(),
                0,
                0x1 | 0x2 | 0x4,
                std::ptr::null_mut(),
                3,
                0x0200_0000,
                std::ptr::null_mut(),
            );
            if h.is_null() || h == INVALID_HANDLE_VALUE {
                return None;
            }
            let mut info = ByHandleFileInformation::default();
            let ok = GetFileInformationByHandle(h, &mut info);
            CloseHandle(h);
            let idx = ((info.idx_hi as u64) << 32) | (info.idx_lo as u64);
            (ok != 0 && idx != 0).then_some((info.vol_serial as u64, idx))
        }
    }

    pub fn windows_replace_blocked(path: &Path) -> Option<io::Error> {
        let wide = to_wide_null(path);
        // SAFETY: NUL-terminated UTF-16 buffer; valid handle is closed immediately.
        unsafe {
            let h = CreateFileW(
                wide.as_ptr(),
                0x0001_0000, // DELETE
                0x1 | 0x2,   // FILE_SHARE_READ | FILE_SHARE_WRITE
                std::ptr::null_mut(),
                3,    // OPEN_EXISTING
                0x80, // FILE_ATTRIBUTE_NORMAL
                std::ptr::null_mut(),
            );
            if h.is_null() || h == INVALID_HANDLE_VALUE {
                return Some(io::Error::from_raw_os_error(GetLastError() as i32));
            }
            CloseHandle(h);
            None
        }
    }
}

#[cfg(windows)]
fn file_identity(path: &Path) -> Option<(u64, u64)> {
    win_ffi::windows_file_identity(&os_path(path))
}

#[cfg(not(any(unix, windows)))]
fn file_identity(_path: &Path) -> Option<(u64, u64)> {
    None
}

fn parent_dir_for(output: &Path) -> &Path {
    match output.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    }
}

/// Delete orphaned `.allaganeye-part.*` files older than [`STALE_PARTIAL_MIN_AGE_SECS`] in
/// `output`'s parent directory, protecting both `output` and `source` by OS file identity.
pub fn cleanup_stale_partials_at(output: &Path, source: Option<&Path>, now: SystemTime) {
    let suffix = partial_suffix(output);
    let Ok(entries) = fs::read_dir(os_path(parent_dir_for(output))) else {
        return;
    };
    let mut protected: HashSet<(u64, u64)> = HashSet::new();
    for p in [Some(output), source].into_iter().flatten() {
        if let Some(id) = file_identity(p) {
            protected.insert(id);
        }
    }
    let min_age = Duration::from_secs(STALE_PARTIAL_MIN_AGE_SECS);
    for entry in entries.flatten() {
        let name_os = entry.file_name();
        let Some(name) = name_os.to_str() else {
            continue;
        };
        if !is_managed_partial_name(name, &suffix) {
            continue;
        }
        let candidate = entry.path();
        if file_identity(&candidate).is_none_or(|id| protected.contains(&id)) {
            continue;
        }
        let fs_cand = os_path(&candidate);
        let Ok(mtime) = fs::metadata(&fs_cand).and_then(|m| m.modified()) else {
            continue;
        };
        if now.duration_since(mtime).is_ok_and(|age| age >= min_age) {
            let _ = fs::remove_file(&fs_cand);
        }
    }
}

/// Delete stale `.allaganeye-part.*` orphans relative to [`SystemTime::now`].
pub fn cleanup_stale_partials(output: &Path, source: Option<&Path>) {
    cleanup_stale_partials_at(output, source, SystemTime::now());
}

fn create_exclusive_file(path: &Path) -> io::Result<()> {
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(path).map(|_| ())
}

/// Reserve a unique `.allaganeye-part.*` path using an injectable exclusive file opener.
pub fn reserve_partial_output_path_with<F>(
    output: &Path,
    source: Option<&Path>,
    mut create_excl: F,
) -> Result<PathBuf, ExportError>
where
    F: FnMut(&Path) -> io::Result<()>,
{
    let out_name = output
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let units = name_utf16_units(&out_name);
    if units > MAX_FILENAME_UTF16_UNITS {
        return Err(ExportError::new(
            "output.temp_create_failed",
            format!("output file name is too long ({units} units; Windows allows at most 255 per file name)"),
            Some("Shorten the output file name and retry."),
        ));
    }

    let suffix = partial_suffix(output);
    let parent = parent_dir_for(output);
    fs::create_dir_all(os_path(parent)).map_err(|err| {
        ExportError::new(
            "output.temp_create_failed",
            format!(
                "cannot create output directory {}: {}",
                parent.display(),
                display_io_error(&err, None, None)
            ),
            Some("Check that the output directory is writable."),
        )
    })?;
    cleanup_stale_partials(output, source);

    let temp_stem: String = stem_like_python(output)
        .chars()
        .take(PARTIAL_STEM_MAX_CHARS)
        .collect();
    let safe_stem = if temp_stem.is_empty() {
        "out"
    } else {
        &temp_stem
    };

    for _ in 0..PARTIAL_RESERVE_MAX_ATTEMPTS {
        let candidate = parent.join(format!(
            "{PARTIAL_PREFIX}{safe_stem}.{}{suffix}",
            random_hex_12()
        ));
        match create_excl(&os_path(&candidate)) {
            Ok(()) => return Ok(candidate),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => {
                return Err(ExportError::new(
                    "output.temp_create_failed",
                    format!(
                        "cannot create a temporary file in {}: {}",
                        parent.display(),
                        display_io_error(&err, None, None)
                    ),
                    Some("Check that the output directory is writable."),
                ));
            }
        }
    }

    Err(ExportError::new(
        "output.temp_create_failed",
        format!("cannot reserve a unique temp name in {}", parent.display()),
        Some("Remove stale .part files and retry."),
    ))
}

/// Exclusively reserve a unique `.allaganeye-part.*` temp path in `output`'s parent directory.
pub fn reserve_partial_output_path(
    output: &Path,
    source: Option<&Path>,
) -> Result<PathBuf, ExportError> {
    reserve_partial_output_path_with(output, source, create_exclusive_file)
}

fn is_absent_or_overlong_stat_error(err: &io::Error) -> bool {
    if matches!(
        err.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::InvalidInput
    ) {
        return true;
    }
    match err.raw_os_error() {
        #[cfg(target_os = "linux")]
        Some(20 | 22 | 36) => true,
        #[cfg(target_os = "macos")]
        Some(20 | 22 | 63) => true,
        #[cfg(windows)]
        Some(2 | 3 | 22 | 123 | 206 | 267) => true,
        _ => false,
    }
}

/// Verify before encoding that an existing `output` path can be replaced (`#1229`).
pub fn assert_output_replaceable(output: &Path) -> Result<(), ExportError> {
    let fs_output = os_path(output);
    let out_name = output
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();

    let meta = match fs::metadata(&fs_output) {
        Ok(m) => m,
        Err(err) if is_absent_or_overlong_stat_error(&err) => return Ok(()),
        Err(err) => {
            return Err(ExportError::new(
                "output.locked",
                format!(
                    "cannot replace {out_name}: {}",
                    display_io_error(&err, None, None)
                ),
                Some("Check that the output file is accessible and retry."),
            ));
        }
    };

    #[cfg(windows)]
    {
        if meta.is_dir() {
            return Err(ExportError::new(
                "output.locked",
                format!("cannot replace {out_name}: target is a directory"),
                Some("Choose a different output name or remove the directory."),
            ));
        }
        if meta.permissions().readonly() {
            return Err(ExportError::new(
                "output.locked",
                format!("cannot replace {out_name}: file is read-only"),
                Some("Clear the read-only attribute in the file properties and retry."),
            ));
        }
        if let Some(blocked) = win_ffi::windows_replace_blocked(&fs_output) {
            let hint = if blocked.raw_os_error() == Some(32) {
                "Close the file in other applications (or stop playback) and retry."
            } else {
                "Check that the output file and folder permissions allow replacing it, then retry."
            };
            return Err(ExportError::new(
                "output.locked",
                format!("cannot replace {out_name}: {blocked}"),
                Some(hint),
            ));
        }
        Ok(())
    }

    #[cfg(not(windows))]
    {
        let _ = meta;
        OpenOptions::new()
            .write(true)
            .open(&fs_output)
            .map(|_| ())
            .map_err(|err| {
                ExportError::new(
                    "output.locked",
                    format!(
                        "cannot replace {out_name}: {}",
                        display_io_error(&err, None, None)
                    ),
                    Some("Check that the output file is accessible and retry."),
                )
            })
    }
}

/// Best-effort deletion of a temporary partial file.
pub fn unlink_partial(partial: &Path) {
    let _ = fs::remove_file(os_path(partial));
}

/// Atomically publish `partial` to `output` using an injectable rename operation.
pub fn publish_output_with<F>(
    partial: &Path,
    output: &Path,
    rename_fn: F,
) -> Result<(), ExportError>
where
    F: FnOnce(&Path, &Path) -> io::Result<()>,
{
    rename_fn(&os_path(partial), &os_path(output)).map_err(|err| {
        unlink_partial(partial);
        let p_name = partial
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let o_name = output
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let reason = err.to_string().replace(r"\\?\", "");
        ExportError::new(
            "output.rename_failed",
            format!("cannot move {p_name} to {o_name}: {reason}"),
            Some("Check that the output directory is writable and the file is not in use."),
        )
    })
}

/// Atomically move `partial` to `output`; unlinks `partial` and raises `output.rename_failed` on error.
pub fn publish_output(partial: &Path, output: &Path) -> Result<(), ExportError> {
    publish_output_with(partial, output, |src, dst| fs::rename(src, dst))
}

/// Parse one FFmpeg `-progress pipe:2` line into `(percent, stage)`.
pub fn parse_ffmpeg_progress_line(line: &str, duration_s: f64) -> Option<(f64, &'static str)> {
    let stripped = line.trim_end_matches(['\r', '\n']);
    if let Some(raw) = stripped.strip_prefix("out_time_ms=") {
        let us = raw.trim().parse::<i64>().unwrap_or(0);
        let percent = if duration_s > 0.0 {
            ((us as f64 / 1_000_000.0) / duration_s * 100.0).clamp(0.0, 100.0)
        } else {
            0.0
        };
        return Some((percent, "encoding"));
    }
    (stripped.trim() == "progress=end").then_some((100.0, "done"))
}
