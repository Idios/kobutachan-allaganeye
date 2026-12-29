//! Unit and property tests for `export::ffmpeg_runner` (PR 3-4b1 primitives:
//! GPU/NVDEC failure classification, argv building, progress parser, and atomic partial lifecycle).

use std::ffi::OsStr;
use std::fs::{self, FileTimes};
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime};

use allaganeye_core::export::encoder::H264Encoder;
use allaganeye_core::export::ffmpeg_runner::{
    assert_output_replaceable, build_ffmpeg_args, build_libopenh264_ffmpeg_args,
    cleanup_stale_partials_at, decode_hwaccel_args, is_gpu_encoder_failure,
    is_libx264_unavailable, is_managed_partial_name, is_nvenc_decode_stage_failure,
    name_utf16_units, parse_ffmpeg_progress_line, partial_suffix, publish_output,
    publish_output_with, reserve_partial_output_path, reserve_partial_output_path_with,
    unlink_partial, FfmpegArgsParams, LIBOPENH264_CODEC, LIBOPENH264_QUALITY_ARGS,
    MAX_FILENAME_UTF16_UNITS, STALE_PARTIAL_MIN_AGE_SECS,
};
use proptest::prelude::*;
use tempfile::TempDir;

// --- GPU & NVDEC failure classification ---

#[test]
fn gpu_encoder_failure_patterns_and_backward_compat() {
    assert!(is_gpu_encoder_failure(
        "[h264_nvenc @ 0xfff] No NVENC capable devices found",
        H264Encoder::Nvenc
    ));
    assert!(is_gpu_encoder_failure(
        "Cannot load CUDA driver",
        H264Encoder::Nvenc
    ));
    assert!(is_gpu_encoder_failure(
        "[h264_qsv @ 0xfff] Error creating a MFX session: -3 (unsupported)",
        H264Encoder::Qsv
    ));
    assert!(is_gpu_encoder_failure(
        "DLL amfrt64.dll failed to open",
        H264Encoder::Amf
    ));
    assert!(!is_gpu_encoder_failure("anything", H264Encoder::Libx264));
    assert!(!is_gpu_encoder_failure(
        "Conversion failed!",
        H264Encoder::Nvenc
    ));

    for msg in [
        "[h264_cuvid @ 0x...] cuvidCreateDecoder failed: invalid argument",
        "Failed to create CUDA context (1)",
        "hwaccel transfer data failed",
        "Could not dynamically load CUDA",
        "Device creation failed: out of memory",
        "Device setup failed for decoder on input stream #0:0",
        "No device available for decoder: device type cuda needed",
    ] {
        assert!(is_gpu_encoder_failure(msg, H264Encoder::Nvenc), "msg={msg}");
        assert!(is_nvenc_decode_stage_failure(msg), "msg={msg}");
    }

    assert!(!is_nvenc_decode_stage_failure(
        "... No NVENC capable devices found ..."
    ));
    assert!(!is_nvenc_decode_stage_failure(
        "... OpenEncodeSessionEx failed ..."
    ));
}

// --- build_ffmpeg_args (#791 / #481 / #899) ---

fn args_as_strings(params: &FfmpegArgsParams<'_>) -> Vec<String> {
    build_ffmpeg_args(params)
        .into_iter()
        .map(|s| s.to_string_lossy().into_owned())
        .collect()
}

#[test]
fn build_args_hwaccel_positions_and_filter_modes() {
    let base = FfmpegArgsParams {
        ffmpeg: OsStr::new("ffmpeg"),
        video: Path::new("in.mkv"),
        start: 1.5,
        end: 12.5,
        output: Path::new("out.mp4"),
        codec: "h264",
        encoder: H264Encoder::Nvenc,
        video_filter: None,
        force_software_decode: false,
    };

    let nvenc = args_as_strings(&base);
    let idx_hw = nvenc.iter().position(|a| a == "-hwaccel").unwrap();
    assert_eq!(
        &nvenc[idx_hw..idx_hw + 4],
        &["-hwaccel", "cuda", "-hwaccel_output_format", "cuda"]
    );
    assert!(idx_hw < nvenc.iter().position(|a| a == "-ss").unwrap());
    assert!(idx_hw < nvenc.iter().position(|a| a == "-to").unwrap());
    assert!(idx_hw < nvenc.iter().position(|a| a == "-i").unwrap());
    assert!(!nvenc.contains(&"-vf".to_string()));

    let filtered = args_as_strings(&FfmpegArgsParams {
        video_filter: Some("crop=534:392:24:22"),
        ..base
    });
    let idx_fhw = filtered.iter().position(|a| a == "-hwaccel").unwrap();
    assert_eq!(filtered[idx_fhw + 1], "cuda");
    assert!(!filtered.contains(&"-hwaccel_output_format".to_string()));
    let idx_vf = filtered.iter().position(|a| a == "-vf").unwrap();
    assert_eq!(filtered[idx_vf + 1], "crop=534:392:24:22");
    assert!(idx_vf < filtered.iter().position(|a| a == "-c:v").unwrap());
    assert!(idx_fhw < filtered.iter().position(|a| a == "-i").unwrap());

    let sw = args_as_strings(&FfmpegArgsParams {
        video_filter: Some("crop=100:100:0:0"),
        force_software_decode: true,
        ..base
    });
    assert!(!sw.contains(&"-hwaccel".to_string()));
    assert!(sw.contains(&"-vf".to_string()));

    for (codec, enc, expected_tok) in [
        ("h264", H264Encoder::Qsv, "h264_qsv"),
        ("h264", H264Encoder::Amf, "h264_amf"),
        ("h264", H264Encoder::Libx264, "libx264"),
        ("copy", H264Encoder::Nvenc, "copy"),
    ] {
        let a = args_as_strings(&FfmpegArgsParams {
            codec,
            encoder: enc,
            ..base
        });
        assert!(!a.contains(&"-hwaccel".to_string()));
        assert!(!a.contains(&"-hwaccel_output_format".to_string()));
        assert!(a.contains(&expected_tok.to_string()));
    }

    assert_eq!(
        decode_hwaccel_args(H264Encoder::Nvenc, false),
        &["-hwaccel", "cuda", "-hwaccel_output_format", "cuda"]
    );
    assert_eq!(
        decode_hwaccel_args(H264Encoder::Nvenc, true),
        &["-hwaccel", "cuda"]
    );
    assert!(decode_hwaccel_args(H264Encoder::Libx264, false).is_empty());
}

// --- Progress parsing ---

#[test]
fn parse_ffmpeg_progress_line_covers_boundaries() {
    assert_eq!(
        parse_ffmpeg_progress_line("out_time_ms=1000000\n", 10.0),
        Some((10.0, "encoding"))
    );
    assert_eq!(
        parse_ffmpeg_progress_line("out_time_ms=20000000\r\n", 10.0),
        Some((100.0, "encoding"))
    );
    assert_eq!(
        parse_ffmpeg_progress_line("out_time_ms=-5000\n", 10.0),
        Some((0.0, "encoding"))
    );
    assert_eq!(
        parse_ffmpeg_progress_line("out_time_ms=N/A\n", 10.0),
        Some((0.0, "encoding"))
    );
    assert_eq!(
        parse_ffmpeg_progress_line("out_time_ms=1000000\n", 0.0),
        Some((0.0, "encoding"))
    );
    assert_eq!(
        parse_ffmpeg_progress_line("progress=end\n", 10.0),
        Some((100.0, "done"))
    );
    assert_eq!(parse_ffmpeg_progress_line("progress=continue\n", 10.0), None);
    assert_eq!(
        parse_ffmpeg_progress_line("frame= 100 fps=30\n", 10.0),
        None
    );
}

// --- Partial naming, UTF-16 limit, stale cleanup, atomic reserve/publish ---

#[test]
fn managed_partial_name_regex_equivalence() {
    assert!(is_managed_partial_name(
        ".allaganeye-part.out.deadbeef1234.part.mp4",
        ".part.mp4"
    ));
    assert!(is_managed_partial_name(
        ".allaganeye-part.my.clip.012345abcdef.part.mp4",
        ".part.mp4"
    ));
    assert!(is_managed_partial_name(
        ".allaganeye-part.out.0123456789ab.part",
        ".part"
    ));
    assert!(!is_managed_partial_name(
        ".my holiday video.0a1b2c3d4e5f.part.mp4",
        ".part.mp4"
    ));
    assert!(!is_managed_partial_name(
        ".allaganeye-part..012345abcdef.part.mp4",
        ".part.mp4"
    ));
    assert!(!is_managed_partial_name(
        ".allaganeye-part.out.012345ABCDEF.part.mp4",
        ".part.mp4"
    ));
    assert!(!is_managed_partial_name(
        ".allaganeye-part.out.012345abcde.part.mp4",
        ".part.mp4"
    ));
    assert!(!is_managed_partial_name(
        ".allaganeye-part.out.012345abcdef.part.mkv",
        ".part.mp4"
    ));
}

#[test]
fn filename_utf16_limit_and_long_stem_truncation() {
    let tmp = TempDir::new().unwrap();

    let over = tmp.path().join(format!("{}.mp4", "a".repeat(256)));
    let err = reserve_partial_output_path(&over, None).unwrap_err();
    assert_eq!(err.kind, "output.temp_create_failed");
    assert!(err.message.contains("too long"));
    assert!(err.hint.as_deref().unwrap_or("").contains("Shorten"));

    let emoji = tmp.path().join(format!("{}.mp4", "\u{1F600}".repeat(128)));
    let err2 = reserve_partial_output_path(&emoji, None).unwrap_err();
    assert_eq!(err2.kind, "output.temp_create_failed");
    assert!(err2.message.contains("260 units"));

    let exact_255 = tmp.path().join(format!("{}.mp4", "a".repeat(251)));
    let p255 = reserve_partial_output_path(&exact_255, None).unwrap();
    let pname = p255.file_name().unwrap().to_str().unwrap();
    assert!(name_utf16_units(pname) <= MAX_FILENAME_UTF16_UNITS);
    assert!(pname.starts_with(".allaganeye-part."));
    assert!(pname.ends_with(".part.mp4"));
    // Stem truncated to 64 chars: prefix(17) + stem(64) + dot(1) + hex(12) + .part.mp4(9) = 103
    assert_eq!(pname.len(), 103);
    unlink_partial(&p255);

    // Subfolder creation (#1229 review 1-4c)
    let sub_out = tmp.path().join("sub").join("nested").join("out.mp4");
    let sub_p = reserve_partial_output_path(&sub_out, None).unwrap();
    assert!(sub_p.exists());
    unlink_partial(&sub_p);
}

#[test]
fn reserve_partial_retries_already_exists_but_fails_fast_on_permission_error() {
    let tmp = TempDir::new().unwrap();
    let output = tmp.path().join("out.mp4");

    let calls = AtomicUsize::new(0);
    let err = reserve_partial_output_path_with(&output, None, |_| {
        calls.fetch_add(1, Ordering::SeqCst);
        Err(io::Error::from(io::ErrorKind::PermissionDenied))
    })
    .unwrap_err();
    assert_eq!(err.kind, "output.temp_create_failed");
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    let dup_calls = AtomicUsize::new(0);
    let err2 = reserve_partial_output_path_with(&output, None, |_| {
        dup_calls.fetch_add(1, Ordering::SeqCst);
        Err(io::Error::from(io::ErrorKind::AlreadyExists))
    })
    .unwrap_err();
    assert_eq!(err2.kind, "output.temp_create_failed");
    assert_eq!(dup_calls.load(Ordering::SeqCst), 8);
    assert!(err2.message.contains("unique temp name"));

    let seq = AtomicUsize::new(0);
    let p = reserve_partial_output_path_with(&output, None, |cand| {
        if seq.fetch_add(1, Ordering::SeqCst) < 2 {
            Err(io::Error::from(io::ErrorKind::AlreadyExists))
        } else {
            fs::write(cand, b"")
        }
    })
    .unwrap();
    assert_eq!(seq.load(Ordering::SeqCst), 3);
    assert!(p.exists());
    unlink_partial(&p);
}

fn set_file_mtime(path: &Path, when: SystemTime) {
    let f = fs::OpenOptions::new().write(true).open(path).unwrap();
    f.set_times(FileTimes::new().set_modified(when)).unwrap();
}

#[test]
fn stale_partial_cleanup_respects_prefix_age_and_file_identity() {
    let tmp = TempDir::new().unwrap();
    let now = SystemTime::now();
    let old = now - Duration::from_secs(STALE_PARTIAL_MIN_AGE_SECS + 3600);
    let exact_boundary = now - Duration::from_secs(STALE_PARTIAL_MIN_AGE_SECS);
    let boundary_fresh = now - Duration::from_secs(STALE_PARTIAL_MIN_AGE_SECS - 60);

    let output = tmp.path().join("new-name.mp4");
    let stale_same = tmp
        .path()
        .join(".allaganeye-part.new-name.deadbeef1234.part.mp4");
    let stale_exact = tmp
        .path()
        .join(".allaganeye-part.exact.deadbeef0000.part.mp4");
    let stale_renamed = tmp
        .path()
        .join(".allaganeye-part.old-name.deadbeef5678.part.mp4");
    let recent = tmp
        .path()
        .join(".allaganeye-part.new-name.cafebabe1234.part.mp4");
    let user_file = tmp.path().join(".my holiday video.0a1b2c3d4e5f.part.mp4");
    let decoy = tmp.path().join(".out.backup.part.mp4");
    let source = tmp
        .path()
        .join(".allaganeye-part.recording.012345abcdef.part.mp4");

    for p in [
        &stale_same,
        &stale_exact,
        &stale_renamed,
        &recent,
        &user_file,
        &decoy,
        &source,
    ] {
        fs::write(p, b"keep").unwrap();
    }
    set_file_mtime(&stale_same, old);
    set_file_mtime(&stale_exact, exact_boundary);
    set_file_mtime(&stale_renamed, old);
    set_file_mtime(&user_file, old);
    set_file_mtime(&source, old);
    set_file_mtime(&recent, boundary_fresh);

    let real_src = tmp.path().join("source.mp4");
    fs::write(&real_src, b"REAL_SRC").unwrap();
    let hardlink_alias = tmp
        .path()
        .join(".allaganeye-part.alias.abcdef123456.part.mp4");
    let has_hardlink = fs::hard_link(&real_src, &hardlink_alias).is_ok();
    if has_hardlink {
        set_file_mtime(&real_src, old);
    }

    cleanup_stale_partials_at(&output, Some(&source), now);
    assert!(!stale_same.exists());
    assert!(!stale_exact.exists());
    assert!(!stale_renamed.exists());
    assert!(recent.exists());
    assert!(user_file.exists());
    assert!(decoy.exists());
    assert!(source.exists(), "source matching pattern must be protected");

    if has_hardlink {
        fs::write(&hardlink_alias, b"REAL_SRC").unwrap();
        set_file_mtime(&real_src, old);
        cleanup_stale_partials_at(&output, Some(&real_src), now);
        assert!(hardlink_alias.exists());
    }

    let matching_out = tmp
        .path()
        .join(".allaganeye-part.out.abcdef123456.part.mp4");
    fs::write(&matching_out, b"previous").unwrap();
    set_file_mtime(&matching_out, old);
    cleanup_stale_partials_at(&matching_out, None, now);
    assert_eq!(fs::read(&matching_out).unwrap(), b"previous");
}

fn clear_readonly(path: &Path) {
    #[cfg(windows)]
    {
        let mut perms = fs::metadata(path).unwrap().permissions();
        perms.set_readonly(false);
        fs::set_permissions(path, perms).unwrap();
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
    }
}

#[test]
fn stale_partial_cleanup_handles_readonly_future_mtime_and_symlinks() {
    let tmp = TempDir::new().unwrap();
    let now = SystemTime::now();
    let old = now - Duration::from_secs(STALE_PARTIAL_MIN_AGE_SECS + 600);
    let fresh = now - Duration::from_secs(60);
    let future = now + Duration::from_secs(3600);
    let output = tmp.path().join("target.mp4");

    let stale_ro = tmp
        .path()
        .join(".allaganeye-part.ro.012345abcdef.part.mp4");
    fs::write(&stale_ro, b"stale-ro").unwrap();
    set_file_mtime(&stale_ro, old);
    let mut ro_perms = fs::metadata(&stale_ro).unwrap().permissions();
    ro_perms.set_readonly(true);
    fs::set_permissions(&stale_ro, ro_perms).unwrap();

    let fresh_ro = tmp
        .path()
        .join(".allaganeye-part.fresh.012345abcdef.part.mp4");
    fs::write(&fresh_ro, b"fresh-ro").unwrap();
    set_file_mtime(&fresh_ro, fresh);
    let mut fresh_perms = fs::metadata(&fresh_ro).unwrap().permissions();
    fresh_perms.set_readonly(true);
    fs::set_permissions(&fresh_ro, fresh_perms).unwrap();

    let future_file = tmp
        .path()
        .join(".allaganeye-part.fut.012345abcdef.part.mp4");
    fs::write(&future_file, b"future").unwrap();
    set_file_mtime(&future_file, future);

    let ro_source = tmp
        .path()
        .join(".allaganeye-part.src.012345abcdef.part.mp4");
    fs::write(&ro_source, b"source").unwrap();
    set_file_mtime(&ro_source, old);
    let mut src_perms = fs::metadata(&ro_source).unwrap().permissions();
    src_perms.set_readonly(true);
    fs::set_permissions(&ro_source, src_perms).unwrap();

    #[cfg(unix)]
    let (symlink_target, symlink_path) = {
        let target = tmp.path().join("victim.mp4");
        fs::write(&target, b"keep-victim").unwrap();
        set_file_mtime(&target, old);
        let link = tmp
            .path()
            .join(".allaganeye-part.lnk.012345abcdef.part.mp4");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        (target, link)
    };

    cleanup_stale_partials_at(&output, Some(&ro_source), now);

    assert!(!stale_ro.exists(), "stale read-only partial must be removed");
    assert!(fresh_ro.exists(), "fresh read-only partial must be kept");
    assert!(future_file.exists(), "future-mtime partial must be kept");
    assert!(ro_source.exists(), "read-only source must be preserved");

    clear_readonly(&fresh_ro);
    clear_readonly(&ro_source);

    #[cfg(unix)]
    {
        assert!(symlink_path.symlink_metadata().is_ok(), "symlink must not be deleted");
        assert_eq!(fs::read(&symlink_target).unwrap(), b"keep-victim");
    }
}

#[test]
fn assert_output_replaceable_and_publish_output_contracts() {
    let tmp = TempDir::new().unwrap();

    assert_output_replaceable(&tmp.path().join("missing.mp4")).unwrap();

    let over = tmp.path().join(format!("{}.mp4", "a".repeat(256)));
    assert_output_replaceable(&over).unwrap();

    let existing = tmp.path().join("out.mp4");
    fs::write(&existing, b"keep-bytes").unwrap();
    assert_output_replaceable(&existing).unwrap();
    assert_eq!(fs::read(&existing).unwrap(), b"keep-bytes");

    let dir_target = tmp.path().join("dir.mp4");
    fs::create_dir(&dir_target).unwrap();
    let err = assert_output_replaceable(&dir_target).unwrap_err();
    assert_eq!(err.kind, "output.locked");

    let partial = tmp
        .path()
        .join(".allaganeye-part.out.0123456789ab.part.mp4");
    fs::write(&partial, b"tmp").unwrap();
    let err2 = publish_output_with(&partial, &existing, |_, _| {
        Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            r"Permission denied: \\?\E:\very\long\out.mp4",
        ))
    })
    .unwrap_err();
    assert_eq!(err2.kind, "output.rename_failed");
    assert!(!err2.message.contains(r"\\?\"));
    assert!(err2.message.contains("Permission denied"));
    assert!(!partial.exists(), "partial must be unlinked on rename error");

    fs::write(&partial, b"fresh-output").unwrap();
    publish_output(&partial, &existing).unwrap();
    assert_eq!(fs::read(&existing).unwrap(), b"fresh-output");
    assert!(!partial.exists());
}

#[test]
fn ffmpeg_runner_mutation_hardening_boundaries() {
    let tmp = TempDir::new().unwrap();

    // 1. stem_like_python strips `.mp4` for normal files and preserves trailing dot for `out.`
    let normal = tmp.path().join("clip.mp4");
    let p_norm = reserve_partial_output_path(&normal, None).unwrap();
    let p_norm_name = p_norm.file_name().unwrap().to_str().unwrap();
    assert!(p_norm_name.starts_with(".allaganeye-part.clip."));
    assert!(!p_norm_name.starts_with(".allaganeye-part.clip.mp4."));
    unlink_partial(&p_norm);

    let dot_trail = tmp.path().join("clip.");
    let p_dot = reserve_partial_output_path(&dot_trail, None).unwrap();
    let p_dot_name = p_dot.file_name().unwrap().to_str().unwrap();
    assert!(p_dot_name.starts_with(".allaganeye-part.clip.."));
    assert!(p_dot_name.ends_with(".part"));
    unlink_partial(&p_dot);

    // 2. reserve_partial_output_path calls cleanup_stale_partials automatically
    let stale = tmp
        .path()
        .join(".allaganeye-part.old.deadbeef1234.part.mp4");
    fs::write(&stale, b"stale").unwrap();
    set_file_mtime(
        &stale,
        SystemTime::now() - Duration::from_secs(STALE_PARTIAL_MIN_AGE_SECS + 600),
    );
    let p_clean = reserve_partial_output_path(&normal, None).unwrap();
    assert!(!stale.exists(), "reserve_partial_output_path must clean stale orphans");
    unlink_partial(&p_clean);

    // 3. Relative bare filename (parent == Some("")) resolves parent_dir_for to "."
    let mut seen_parent = None;
    let rel_p = reserve_partial_output_path_with(Path::new("bare.mp4"), None, |cand| {
        seen_parent = cand.parent().map(Path::to_path_buf);
        Ok(())
    })
    .unwrap();
    assert_eq!(rel_p.parent(), Some(Path::new(".")));
    assert_eq!(seen_parent.as_deref(), Some(Path::new(".")));

    // 4. Non-absent stat error (EACCES on 0o000 parent dir) returns output.locked on Unix
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let locked_dir = tmp.path().join("no_exec");
        fs::create_dir(&locked_dir).unwrap();
        let target = locked_dir.join("out.mp4");
        fs::write(&target, b"x").unwrap();
        fs::set_permissions(&locked_dir, fs::Permissions::from_mode(0o000)).unwrap();
        let stat_failed_with_eacces = fs::metadata(&target).is_err();
        let res = assert_output_replaceable(&target);
        fs::set_permissions(&locked_dir, fs::Permissions::from_mode(0o755)).unwrap();
        if stat_failed_with_eacces {
            let err = res.unwrap_err();
            assert_eq!(err.kind, "output.locked");
        }
    }
}

#[cfg(windows)]
#[test]
fn windows_readonly_output_fails_precheck() {
    let tmp = TempDir::new().unwrap();
    let output = tmp.path().join("readonly.mp4");
    fs::write(&output, b"prior").unwrap();
    let mut perms = fs::metadata(&output).unwrap().permissions();
    perms.set_readonly(true);
    fs::set_permissions(&output, perms.clone()).unwrap();

    let res = assert_output_replaceable(&output);
    perms.set_readonly(false);
    fs::set_permissions(&output, perms).unwrap();

    let err = res.unwrap_err();
    assert_eq!(err.kind, "output.locked");
    assert!(err.message.contains("read-only"));
}

proptest! {
    #[test]
    fn partial_suffix_always_starts_with_dot_part(stem in "[a-zA-Z0-9_-]{1,20}", ext in "[a-z0-9]{0,5}") {
        let name = if ext.is_empty() {
            stem
        } else {
            format!("{stem}.{ext}")
        };
        let suf = partial_suffix(Path::new(&name));
        prop_assert!(suf.starts_with(".part"));
        if ext.is_empty() {
            prop_assert_eq!(suf, ".part");
        } else {
            prop_assert_eq!(suf, format!(".part.{ext}"));
        }
    }

    #[test]
    fn managed_partial_name_matches_generated_pattern(
        stem in "[a-zA-Z0-9_-]{1,32}",
        hex in "[0-9a-f]{12}",
        ext in "[a-z0-9]{1,4}"
    ) {
        let suf = format!(".part.{ext}");
        let fname = format!(".allaganeye-part.{stem}.{hex}{suf}");
        prop_assert!(is_managed_partial_name(&fname, &suf));
        prop_assert!(!is_managed_partial_name(&fname[1..], &suf));
    }

    #[test]
    fn progress_percent_is_always_clamped_to_0_100(us in -10_000_000i64..100_000_000i64, dur in -5.0f64..60.0f64) {
        let line = format!("out_time_ms={us}\n");
        let (pct, stage) = parse_ffmpeg_progress_line(&line, dur).unwrap();
        prop_assert_eq!(stage, "encoding");
        prop_assert!((0.0..=100.0).contains(&pct));
    }
}

#[test]
fn libopenh264_detection_and_argv_builder() {
    assert!(is_libx264_unavailable("Unknown encoder 'libx264'"));
    assert!(is_libx264_unavailable("ERROR: encoder 'libx264' not found"));
    assert!(!is_libx264_unavailable("Conversion failed!"));

    let params = FfmpegArgsParams {
        ffmpeg: OsStr::new("ffmpeg"),
        video: Path::new("in.mp4"),
        start: 1.5,
        end: 4.0,
        output: Path::new("out.mp4"),
        codec: "h264",
        encoder: H264Encoder::Libx264,
        video_filter: Some("crop=300:300:10:20"),
        force_software_decode: true,
    };
    let args: Vec<String> = build_libopenh264_ffmpeg_args(&params)
        .into_iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    assert!(!args.iter().any(|a| a == "-hwaccel"));
    assert!(!args.iter().any(|a| a == "-crf"));
    assert!(!args.iter().any(|a| a == "-preset"));
    assert!(args.windows(2).any(|w| w == ["-c:v", LIBOPENH264_CODEC]));
    assert!(args.windows(2).any(|w| w == ["-vf", "crop=300:300:10:20"]));
    for pair in LIBOPENH264_QUALITY_ARGS.chunks(2) {
        assert!(args.windows(2).any(|w| w == pair), "missing {pair:?} in {args:?}");
    }
}
