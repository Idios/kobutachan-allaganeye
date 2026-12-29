//! Single-match ffmpeg launcher, atomic `.allaganeye-part.*` lifecycle, bounded stderr ring pump,
//! and 3-tier fallback retry
//! (port of `allaganeye/export/ffmpeg_runner.py`, `#761` / `#791` / `#899` / `#1132` / `#1229`).

use std::collections::hash_map::RandomState;
use std::collections::{HashSet, VecDeque};
use std::ffi::{OsStr, OsString};
use std::fs::{self, OpenOptions};
use std::hash::{BuildHasher, Hasher};
use std::io::{self, BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::export::encoder::H264Encoder;
use crate::export::paths::{display_io_error, os_path, utf16_units};
use crate::export::schema::{ExportError, ExportResult};
use crate::ffmpeg_path::find_ffmpeg;
use crate::video::gpu_detector::configure_parent_death_signal;

/// Software H.264 fallback codec used when GPL `libx264` is absent (e.g. BtbN LGPLv3 builds).
pub const LIBOPENH264_CODEC: &str = "libopenh264";
/// Quality/rate-control arguments for `libopenh264` (`-crf` and `-preset` are unsupported).
pub const LIBOPENH264_QUALITY_ARGS: &[&str] =
    &["-pix_fmt", "yuv420p", "-rc_mode", "quality", "-b:v", "8M"];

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
const CANCEL_POLL_INTERVAL: Duration = Duration::from_millis(100);
const PROCESS_WAIT_TIMEOUT: Duration = Duration::from_secs(10);
const PROCESS_WAIT_POLL: Duration = Duration::from_millis(10);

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

/// True iff `stderr_text` reports that `libx264` is not compiled into the active `ffmpeg`.
pub fn is_libx264_unavailable(stderr_text: &str) -> bool {
    let lower = stderr_text.to_lowercase();
    lower.contains("unknown encoder 'libx264'") || lower.contains("encoder 'libx264' not found")
}

/// Construct FFmpeg argv for software H.264 encoding via `libopenh264` (no `-hwaccel` / `-crf`).
pub fn build_libopenh264_ffmpeg_args(params: &FfmpegArgsParams<'_>) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec![
        params.ffmpeg.to_os_string(),
        "-hide_banner".into(),
        "-loglevel".into(),
        "info".into(),
        "-progress".into(),
        "pipe:2".into(),
        "-y".into(),
        "-ss".into(),
        format!("{:.3}", params.start).into(),
        "-to".into(),
        format!("{:.3}", params.end).into(),
        "-i".into(),
        os_path(params.video).into_os_string(),
    ];
    if let Some(vf) = params.video_filter {
        args.extend(["-vf".into(), vf.into()]);
    }
    args.extend(["-c:v".into(), LIBOPENH264_CODEC.into()]);
    args.extend(LIBOPENH264_QUALITY_ARGS.iter().map(OsString::from));
    args.extend(["-c:a".into(), "copy".into()]);
    args.push(os_path(params.output).into_os_string());
    args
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
pub(crate) fn file_identity(path: &Path) -> Option<(u64, u64)> {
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
    pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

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
pub(crate) fn file_identity(path: &Path) -> Option<(u64, u64)> {
    win_ffi::windows_file_identity(&os_path(path))
}

#[cfg(not(any(unix, windows)))]
pub(crate) fn file_identity(_path: &Path) -> Option<(u64, u64)> {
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
        let fs_cand = os_path(&candidate);
        let Ok(link_meta) = fs::symlink_metadata(&fs_cand) else {
            continue;
        };
        // Never follow symlinks or remove directories; only regular files are eligible.
        if !link_meta.file_type().is_file() {
            continue;
        }
        if file_identity(&candidate).is_none_or(|id| protected.contains(&id)) {
            continue;
        }
        let Ok(mtime) = link_meta.modified() else {
            continue;
        };
        if now.duration_since(mtime).is_ok_and(|age| age >= min_age) {
            if let Err(err) = fs::remove_file(&fs_cand) {
                #[cfg(windows)]
                if err.kind() == io::ErrorKind::PermissionDenied
                    && !matches!(err.raw_os_error(), Some(32 | 33))
                    && link_meta.permissions().readonly()
                    && fs::symlink_metadata(&fs_cand).is_ok_and(|m| m.file_type().is_file())
                {
                    let mut perms = link_meta.permissions();
                    perms.set_readonly(false);
                    if fs::set_permissions(&fs_cand, perms).is_ok() {
                        let _ = fs::remove_file(&fs_cand);
                    }
                }
                #[cfg(not(windows))]
                let _ = err;
            }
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

struct RingState {
    lines: VecDeque<Vec<u8>>,
    closed: bool,
}

enum PopResult {
    Line(Vec<u8>),
    Timeout,
    Eof,
}

struct StderrRingQueue {
    state: Mutex<RingState>,
    cvar: Condvar,
    max_lines: usize,
}

impl StderrRingQueue {
    fn new(max_lines: usize) -> Self {
        Self {
            state: Mutex::new(RingState {
                lines: VecDeque::new(),
                closed: false,
            }),
            cvar: Condvar::new(),
            max_lines: max_lines.max(1),
        }
    }

    fn push(&self, line: Vec<u8>) {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if guard.lines.len() >= self.max_lines {
            guard.lines.pop_front();
        }
        guard.lines.push_back(line);
        self.cvar.notify_one();
    }

    fn close(&self) {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.closed = true;
        self.cvar.notify_all();
    }

    fn pop_timeout(&self, timeout: Duration) -> PopResult {
        let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let (mut guard, _) = self
            .cvar
            .wait_timeout_while(guard, timeout, |s| s.lines.is_empty() && !s.closed)
            .unwrap_or_else(|e| e.into_inner());
        if let Some(line) = guard.lines.pop_front() {
            PopResult::Line(line)
        } else if guard.closed {
            PopResult::Eof
        } else {
            PopResult::Timeout
        }
    }
}

struct StderrTailBuffer {
    chunks: VecDeque<Vec<u8>>,
    total_bytes: usize,
    max_tail: usize,
}

impl StderrTailBuffer {
    fn new(max_tail: usize) -> Self {
        Self {
            chunks: VecDeque::new(),
            total_bytes: 0,
            max_tail,
        }
    }

    fn push(&mut self, line: Vec<u8>) {
        self.total_bytes += line.len();
        self.chunks.push_back(line);
        if self.total_bytes > self.max_tail * 2 {
            while self.total_bytes > self.max_tail {
                let Some(front) = self.chunks.pop_front() else {
                    break;
                };
                self.total_bytes -= front.len();
            }
        }
    }

    fn finish(self) -> String {
        let mut combined = Vec::with_capacity(self.total_bytes);
        for chunk in self.chunks {
            combined.extend_from_slice(&chunk);
        }
        let text = String::from_utf8_lossy(&combined);
        let char_count = text.chars().count();
        if char_count <= self.max_tail {
            text.into_owned()
        } else {
            text.chars().skip(char_count - self.max_tail).collect()
        }
    }
}

/// Raw process exit code and bounded stderr tail returned by a single FFmpeg run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttemptOutcome {
    pub returncode: i32,
    pub stderr_tail: String,
}

/// Progress callback `(percent, stage)`.
pub type ProgressCb<'a> = dyn FnMut(f64, &str) + 'a;
/// Fallback notification callback `(from_codec, to_codec, message)`.
pub type FallbackCb<'a> = dyn FnMut(&str, &str, &str) + 'a;
/// Temporary partial-file creation callback invoked immediately after exclusive reservation.
pub type PartialCreatedCb<'a> = dyn FnMut(&Path) + 'a;

/// Pump a stderr stream on a background thread with ring-buffered overflow and 100ms cancel polling.
pub fn pump_attempt_io<R, K, W>(
    mut reader: R,
    duration_s: f64,
    progress_cb: &mut ProgressCb<'_>,
    cancel_flag: &AtomicBool,
    mut kill_fn: K,
    wait_fn: W,
) -> AttemptOutcome
where
    R: BufRead + Send + 'static,
    K: FnMut(),
    W: FnOnce() -> i32,
{
    let queue = Arc::new(StderrRingQueue::new(STDERR_QUEUE_MAX));
    let stop_reading = Arc::new(AtomicBool::new(false));
    let (q_clone, stop_clone) = (Arc::clone(&queue), Arc::clone(&stop_reading));
    let _reader_thread = std::thread::Builder::new()
        .name("ffmpeg-stderr".to_string())
        .spawn(move || {
            while !stop_clone.load(Ordering::Acquire) {
                let mut buf = Vec::new();
                match reader.read_until(b'\n', &mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => q_clone.push(buf),
                }
            }
            q_clone.close();
        });

    let mut tail = StderrTailBuffer::new(STDERR_MAX_TAIL);
    loop {
        if cancel_flag.load(Ordering::Acquire) {
            kill_fn();
            break;
        }
        match queue.pop_timeout(CANCEL_POLL_INTERVAL) {
            PopResult::Line(line) => {
                let line_str = String::from_utf8_lossy(&line);
                if let Some((percent, stage)) = parse_ffmpeg_progress_line(&line_str, duration_s) {
                    progress_cb(percent, stage);
                } else {
                    tail.push(line);
                }
            }
            PopResult::Timeout => continue,
            PopResult::Eof => break,
        }
    }
    stop_reading.store(true, Ordering::Release);
    AttemptOutcome {
        returncode: wait_fn(),
        stderr_tail: tail.finish(),
    }
}

/// Spawn one real FFmpeg process (optionally inside `current_dir`) with bounded stderr and cancel support.
pub fn run_single_attempt_in_dir(
    args: &[OsString],
    current_dir: Option<&Path>,
    duration_s: f64,
    progress_cb: &mut ProgressCb<'_>,
    cancel_flag: &AtomicBool,
) -> Result<AttemptOutcome, ExportError> {
    let Some((program, rest)) = args.split_first() else {
        return Err(ExportError::new("ffmpeg.spawn_failed", "empty ffmpeg argv", None::<&str>));
    };
    let prog_path = Path::new(program);
    let resolved_prog: OsString = if current_dir.is_some()
        && prog_path.is_relative()
        && prog_path.components().count() > 1
    {
        std::env::current_dir()
            .map(|cwd| cwd.join(prog_path).into_os_string())
            .unwrap_or_else(|_| program.clone())
    } else {
        program.clone()
    };
    let mut cmd = Command::new(&resolved_prog);
    cmd.args(rest).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    if let Some(dir) = current_dir {
        cmd.current_dir(os_path(dir));
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(win_ffi::CREATE_NO_WINDOW);
    }
    configure_parent_death_signal(&mut cmd);

    let mut child = cmd.spawn().map_err(|err| {
        ExportError::new(
            "ffmpeg.spawn_failed",
            format!(
                "failed to spawn ffmpeg: {}",
                display_io_error(&err, None, None)
            ),
            Some("Check ffmpeg installation and permissions."),
        )
    })?;
    let stderr = child.stderr.take().ok_or_else(|| {
        let _ = child.kill();
        let _ = child.wait();
        ExportError::new(
            "ffmpeg.spawn_failed",
            "ffmpeg stderr pipe was not captured",
            None::<&str>,
        )
    })?;

    let child_cell = Mutex::new(child);
    let outcome = pump_attempt_io(
        BufReader::new(stderr),
        duration_s,
        progress_cb,
        cancel_flag,
        || {
            if let Ok(mut guard) = child_cell.lock() {
                let _ = guard.kill();
            }
        },
        || {
            let mut guard = child_cell.lock().unwrap_or_else(|e| e.into_inner());
            let deadline = Instant::now() + PROCESS_WAIT_TIMEOUT;
            loop {
                match guard.try_wait() {
                    Ok(Some(status)) => return status.code().unwrap_or(-1),
                    Ok(None) if Instant::now() >= deadline => {
                        let _ = guard.kill();
                        return guard.wait().ok().and_then(|s| s.code()).unwrap_or(-9);
                    }
                    Ok(None) => std::thread::sleep(PROCESS_WAIT_POLL),
                    Err(_) => return -1,
                }
            }
        },
    );
    Ok(outcome)
}

/// Spawn one real FFmpeg process and wait for completion with bounded stderr and cancel support.
pub fn run_single_attempt(args: &[OsString], duration_s: f64, progress_cb: &mut ProgressCb<'_>, cancel_flag: &AtomicBool) -> Result<AttemptOutcome, ExportError> {
    run_single_attempt_in_dir(args, None, duration_s, progress_cb, cancel_flag)
}

/// Request parameters for [`run_export_attempt`] and [`run_export_attempt_with`].
#[derive(Debug, Clone, Copy)]
pub struct ExportAttemptRequest<'a> {
    pub video: &'a Path,
    pub start: f64,
    pub end: f64,
    pub output: &'a Path,
    pub codec: &'a str,
    pub encoder: H264Encoder,
    pub video_filter: Option<&'a str>,
}

fn validate_request(req: &ExportAttemptRequest<'_>) -> Result<(), ExportError> {
    if req.video_filter.is_some() && req.codec == "copy" {
        return Err(ExportError::new(
            "config.invalid",
            "video_filter cannot be used with codec='copy': stream-copy does not re-encode and therefore cannot apply a video filter.",
            None::<&str>,
        ));
    }
    Ok(())
}

fn invoke_and_check_cancel<P, F>(
    runner: &mut F,
    args: &[OsString],
    duration: f64,
    progress_cb: &mut P,
    cancel_flag: &AtomicBool,
    partial: &Path,
) -> Result<AttemptOutcome, ExportError>
where
    P: FnMut(f64, &str) + ?Sized,
    F: FnMut(&[OsString], f64, &mut P, &AtomicBool) -> Result<AttemptOutcome, ExportError>,
{
    let outcome = runner(args, duration, progress_cb, cancel_flag).inspect_err(|_| {
        unlink_partial(partial);
    })?;
    if cancel_flag.load(Ordering::Acquire) {
        unlink_partial(partial);
        return Err(ExportError::new(
            "cancelled",
            "export cancelled by user",
            None::<&str>,
        ));
    }
    Ok(outcome)
}

fn finish_published(
    partial: &Path,
    output: &Path,
    started: Instant,
    encoder_used: String,
    fallback_from: Option<String>,
) -> Result<ExportResult, ExportError> {
    publish_output(partial, output)?;
    Ok(ExportResult {
        match_index: 0,
        output_path: output.to_path_buf(),
        duration_ms: started.elapsed().as_millis() as u64,
        encoder_used,
        fallback_from,
    })
}

/// Encode directly into a caller-reserved `partial` path with 3-tier fallback (no double-wrap or publish).
pub fn run_export_into_partial_with<P, F>(
    req: &ExportAttemptRequest<'_>,
    partial: &Path,
    ffmpeg_bin: &OsStr,
    progress_cb: &mut P,
    fallback_cb: Option<&mut FallbackCb<'_>>,
    cancel_flag: &AtomicBool,
    runner: &mut F,
) -> Result<ExportResult, ExportError>
where
    P: FnMut(f64, &str) + ?Sized,
    F: FnMut(&[OsString], f64, &mut P, &AtomicBool) -> Result<AttemptOutcome, ExportError>,
{
    if let Err(err) = validate_request(req) {
        unlink_partial(partial);
        return Err(err);
    }
    let (duration, started) = (req.end - req.start, Instant::now());
    let mut fallback_cb = fallback_cb;
    let args_for = |encoder: H264Encoder, force_software_decode: bool| {
        build_ffmpeg_args(&FfmpegArgsParams {
            ffmpeg: ffmpeg_bin, video: req.video, start: req.start, end: req.end,
            output: partial, codec: req.codec, encoder, video_filter: req.video_filter,
            force_software_decode,
        })
    };
    let openh264_args = || {
        build_libopenh264_ffmpeg_args(&FfmpegArgsParams {
            ffmpeg: ffmpeg_bin, video: req.video, start: req.start, end: req.end,
            output: partial, codec: req.codec, encoder: H264Encoder::Libx264,
            video_filter: req.video_filter, force_software_decode: true,
        })
    };
    let result_for = |encoder_used: String, fallback_from: Option<String>| ExportResult {
        match_index: 0, output_path: partial.to_path_buf(),
        duration_ms: started.elapsed().as_millis() as u64, encoder_used, fallback_from,
    };
    let retry_openh264 = |fallback_from: &str,
                          original_stderr: &str,
                          runner: &mut F,
                          progress_cb: &mut P,
                          fallback_cb: &mut Option<&mut FallbackCb<'_>>|
     -> Result<ExportResult, ExportError> {
        if let Some(cb) = fallback_cb.as_deref_mut() {
            cb(
                fallback_from,
                LIBOPENH264_CODEC,
                "libx264 unavailable; retrying with libopenh264",
            );
        }
        let retry = invoke_and_check_cancel(
            runner,
            &openh264_args(),
            duration,
            progress_cb,
            cancel_flag,
            partial,
        )?;
        if retry.returncode == 0 {
            return Ok(result_for(
                LIBOPENH264_CODEC.to_string(),
                Some(fallback_from.to_string()),
            ));
        }
        unlink_partial(partial);
        Err(ExportError::new(
            "ffmpeg.exit_failed",
            format!(
                "libopenh264 retry after unavailable libx264 exited with {}: {} (original: {})",
                retry.returncode,
                retry.stderr_tail.trim(),
                original_stderr.trim(),
            ),
            Some("Check ffmpeg/codec installation or verify the input video."),
        ))
    };

    let mut outcome = invoke_and_check_cancel(runner, &args_for(req.encoder, false), duration, progress_cb, cancel_flag, partial)?;
    if outcome.returncode == 0 {
        let used = if req.codec == "copy" { "copy" } else { req.encoder.as_ffmpeg_codec() };
        return Ok(result_for(used.to_string(), None));
    }
    // Direct software path on LGPL builds without libx264 -> retry with libopenh264.
    if req.codec == "h264"
        && req.encoder == H264Encoder::Libx264
        && is_libx264_unavailable(&outcome.stderr_tail)
    {
        return retry_openh264(
            H264Encoder::Libx264.as_ffmpeg_codec(),
            &outcome.stderr_tail,
            runner,
            progress_cb,
            &mut fallback_cb,
        );
    }
    // #899 Tier 2: filtered NVENC NVDEC decode-stage failure -> silent software decode + NVENC retry.
    if req.codec == "h264" && req.encoder == H264Encoder::Nvenc && req.video_filter.is_some() && is_nvenc_decode_stage_failure(&outcome.stderr_tail) {
        outcome = invoke_and_check_cancel(runner, &args_for(req.encoder, true), duration, progress_cb, cancel_flag, partial)?;
        if outcome.returncode == 0 {
            return Ok(result_for(req.encoder.as_ffmpeg_codec().to_string(), None));
        }
    }
    // Tier 3: GPU encoder init failure -> libx264 retry (overwriting `partial` in place via `-y`).
    if req.codec == "h264" && req.encoder != H264Encoder::Libx264 && is_gpu_encoder_failure(&outcome.stderr_tail, req.encoder) {
        if let Some(cb) = fallback_cb.as_deref_mut() {
            cb(
                req.encoder.as_ffmpeg_codec(),
                H264Encoder::Libx264.as_ffmpeg_codec(),
                &format!("{} init failed; retrying with libx264", req.encoder.display_label()),
            );
        }
        let retry = invoke_and_check_cancel(runner, &args_for(H264Encoder::Libx264, false), duration, progress_cb, cancel_flag, partial)?;
        if retry.returncode == 0 {
            return Ok(result_for(H264Encoder::Libx264.as_ffmpeg_codec().to_string(), Some(req.encoder.as_ffmpeg_codec().to_string())));
        }
        if is_libx264_unavailable(&retry.stderr_tail) {
            return retry_openh264(
                req.encoder.as_ffmpeg_codec(),
                &retry.stderr_tail,
                runner,
                progress_cb,
                &mut fallback_cb,
            );
        }
        unlink_partial(partial);
        return Err(ExportError::new("ffmpeg.exit_failed", format!("libx264 retry exited with {}: {}", retry.returncode, retry.stderr_tail.trim()), Some("Check ffmpeg/codec installation or verify the input video.")));
    }
    let codec_label = if req.codec == "copy" { "copy" } else { req.encoder.as_ffmpeg_codec() };
    unlink_partial(partial);
    Err(ExportError::new("ffmpeg.exit_failed", format!("ffmpeg ({codec_label}) exited with {}: {}", outcome.returncode, outcome.stderr_tail.trim()), Some("Check ffmpeg/codec installation or verify the input video.")))
}

/// Encode directly into a caller-reserved `partial` path using auto-discovered `ffmpeg`.
pub fn run_export_into_partial(req: &ExportAttemptRequest<'_>, partial: &Path, progress_cb: &mut ProgressCb<'_>, fallback_cb: Option<&mut FallbackCb<'_>>, cancel_flag: &AtomicBool) -> Result<ExportResult, ExportError> {
    if let Err(err) = validate_request(req) {
        unlink_partial(partial);
        return Err(err);
    }
    let ffmpeg = find_ffmpeg().map_err(|err| {
        unlink_partial(partial);
        ExportError::new("ffmpeg.not_found", err.to_string(), Some("Install ffmpeg or set ALLAGANEYE_FFMPEG."))
    })?;
    let mut runner = |args: &[OsString], dur: f64, cb: &mut ProgressCb<'_>, cancel: &AtomicBool| run_single_attempt(args, dur, cb, cancel);
    run_export_into_partial_with(req, partial, ffmpeg.as_os_str(), progress_cb, fallback_cb, cancel_flag, &mut runner)
}

/// Execute one match export with atomic partial publishing, optional temp-path notification,
/// and 3-tier fallback using an injectable runner.
pub fn run_export_attempt_with_partial<P, F>(
    req: &ExportAttemptRequest<'_>,
    ffmpeg_bin: &OsStr,
    progress_cb: &mut P,
    fallback_cb: Option<&mut FallbackCb<'_>>,
    partial_cb: Option<&mut PartialCreatedCb<'_>>,
    cancel_flag: &AtomicBool,
    runner: &mut F,
) -> Result<ExportResult, ExportError>
where
    P: FnMut(f64, &str) + ?Sized,
    F: FnMut(&[OsString], f64, &mut P, &AtomicBool) -> Result<AttemptOutcome, ExportError>,
{
    validate_request(req)?;
    let started = Instant::now();
    assert_output_replaceable(req.output)?;
    let partial = reserve_partial_output_path(req.output, Some(req.video))?;
    if let Some(cb) = partial_cb { cb(&partial); }
    let res = run_export_into_partial_with(req, &partial, ffmpeg_bin, progress_cb, fallback_cb, cancel_flag, runner)?;
    finish_published(&partial, req.output, started, res.encoder_used, res.fallback_from)
}

/// Execute one match export with atomic partial publishing and 3-tier fallback using an injectable runner.
pub fn run_export_attempt_with<P, F>(
    req: &ExportAttemptRequest<'_>,
    ffmpeg_bin: &OsStr,
    progress_cb: &mut P,
    fallback_cb: Option<&mut FallbackCb<'_>>,
    cancel_flag: &AtomicBool,
    runner: &mut F,
) -> Result<ExportResult, ExportError>
where
    P: FnMut(f64, &str) + ?Sized,
    F: FnMut(&[OsString], f64, &mut P, &AtomicBool) -> Result<AttemptOutcome, ExportError>,
{
    run_export_attempt_with_partial(
        req,
        ffmpeg_bin,
        progress_cb,
        fallback_cb,
        None,
        cancel_flag,
        runner,
    )
}

/// Launch FFmpeg for one match using auto-discovered `ffmpeg` binary, optional temp-path hook,
/// and 3-tier fallback retry.
pub fn run_export_attempt_with_hook(
    req: &ExportAttemptRequest<'_>,
    progress_cb: &mut ProgressCb<'_>,
    fallback_cb: Option<&mut FallbackCb<'_>>,
    partial_cb: Option<&mut PartialCreatedCb<'_>>,
    cancel_flag: &AtomicBool,
) -> Result<ExportResult, ExportError> {
    validate_request(req)?;
    let ffmpeg = find_ffmpeg().map_err(|err| {
        ExportError::new(
            "ffmpeg.not_found",
            err.to_string(),
            Some("Install ffmpeg or set ALLAGANEYE_FFMPEG."),
        )
    })?;
    let mut runner = |args: &[OsString], dur: f64, cb: &mut ProgressCb<'_>, cancel: &AtomicBool| {
        run_single_attempt(args, dur, cb, cancel)
    };
    run_export_attempt_with_partial(
        req,
        ffmpeg.as_os_str(),
        progress_cb,
        fallback_cb,
        partial_cb,
        cancel_flag,
        &mut runner,
    )
}

/// Launch FFmpeg for one match using auto-discovered `ffmpeg` binary and 3-tier fallback retry.
pub fn run_export_attempt(
    req: &ExportAttemptRequest<'_>,
    progress_cb: &mut ProgressCb<'_>,
    fallback_cb: Option<&mut FallbackCb<'_>>,
    cancel_flag: &AtomicBool,
) -> Result<ExportResult, ExportError> {
    run_export_attempt_with_hook(req, progress_cb, fallback_cb, None, cancel_flag)
}
