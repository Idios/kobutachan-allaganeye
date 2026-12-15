//! Cross-platform process-related helpers.
//!
//! Originally the only inhabitant was [`apply_no_window`] (#679), which sets
//! Windows' `CREATE_NO_WINDOW` flag on a `tokio::process::Command` so that
//! the `windows_subsystem = "windows"` release bundle doesn't spawn a
//! console window for each ffmpeg / ffprobe / allaganeye child.
//!
//! #756 added [`job_object`] (Windows-only): a wrapper around Win32 Job
//! Objects with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` so that closing the
//! Job handle kills the assigned process AND every descendant it has
//! spawned. Used by `start_detect` to reap the Python CLI plus the N
//! ffmpeg children the GPU detector spawns when the user cancels detection
//! or closes the GUI (`kill_tracked_processes`).

#[cfg(windows)]
pub mod job_object;

/// Apply `CREATE_NO_WINDOW` (`0x0800_0000`) on Windows so that the spawned
/// child doesn't get its own console window. No-op on other platforms.
///
/// Returns the mutable reference so the caller can chain. Designed to be
/// inserted into existing builder chains just before `.spawn()` /
/// `.output()` / `.status()`.
///
/// #679: `windows_subsystem = "windows"` 親プロセスが console を持たない
/// release で、子プロセスを spawn する際 Windows が自動で console window
/// を割り当てる挙動を抑止する。`CREATE_NO_WINDOW` は winbase.h 由来の定数
/// (0x0800_0000)。`tokio::process::Command::creation_flags(u32)` は tokio
/// 1.x で `std::os::windows::process::CommandExt::creation_flags` 相当の
/// 専用 method を提供している ([tokio 1.52 docs](https://docs.rs/tokio/1.52.1/tokio/process/struct.Command.html#method.creation_flags))。
#[cfg(target_os = "windows")]
pub(crate) fn apply_no_window(cmd: &mut tokio::process::Command) -> &mut tokio::process::Command {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW)
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn apply_no_window(cmd: &mut tokio::process::Command) -> &mut tokio::process::Command {
    cmd
}

/// Put the child into its own process group on Unix so cancel can signal the
/// whole tree (`kill(-pgid, SIGKILL)`), matching the Windows Job Object
/// behavior. No-op on Windows (Job Objects are assigned after spawn instead).
///
/// Returns the mutable reference so the caller can chain, matching
/// [`apply_no_window`].
#[cfg(unix)]
pub(crate) fn apply_process_group(
    cmd: &mut tokio::process::Command,
) -> &mut tokio::process::Command {
    cmd.process_group(0)
}

#[cfg(not(unix))]
pub(crate) fn apply_process_group(
    cmd: &mut tokio::process::Command,
) -> &mut tokio::process::Command {
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apply_no_window_does_not_panic_on_default_command() {
        // Smoke test: helper must not panic when applied to a freshly
        // constructed Command. Helper's `&mut Command -> &mut Command`
        // return type (= chain support) is enforced by the type system
        // at call sites such as `process_util::apply_no_window(&mut cmd);`
        // followed by `cmd.arg(...)`. On Windows the helper calls
        // `cmd.creation_flags(CREATE_NO_WINDOW)`; on non-Windows it's a
        // no-op identity. We pin the compilable + non-panicking smoke
        // here; the `lib_rs_applies_apply_no_window_at_all_spawn_sites`
        // test below pins adoption at the call sites.
        let mut cmd = tokio::process::Command::new("true");
        apply_no_window(&mut cmd);
    }

    #[test]
    fn apply_no_window_does_not_panic_on_realistic_invocation() {
        // Verify the helper can be applied to a typical Command chain
        // without panicking. Exit status is irrelevant -- we only need
        // the configuration call to succeed.
        let mut cmd = tokio::process::Command::new("ffprobe");
        cmd.arg("-version");
        apply_no_window(&mut cmd);
        // Don't actually spawn (might not exist in CI); just confirm
        // the builder accepted the configuration mutation.
    }

    /// #679 spec §5.4 Option a: adoption の retention を CI で pin する。
    /// 将来の merge で各 spawn site のいずれかから `apply_no_window`
    /// 呼び出しが落ちると、本 test が source 文字列マッチで気付ける。
    ///
    /// 各 spawn 経路の **関数名直後** ~ **`.spawn()` / `.output()`**
    /// の間に `apply_no_window` 文字列が現れることを assert する。
    /// 関数定義の境界判定は次の関数定義 `fn NAME(` まで、または `}\n\n`
    /// など緩い heuristic ではなく、関数名の出現位置から固定 window
    /// (5000 char) を見ることで誤検出を避ける。
    ///
    /// #645 で `extract_brightness_window_impl` を 5 番目の spawn site
    /// として追加。`impl` 関数は `pub` (integration test から呼ぶため)
    /// なので `pub async fn ...` で match する。
    /// #761 で `start_export` (Job Object + apply_no_window) と
    /// `enumerate_h264_encoders` (apply_no_window のみ) を追加。
    /// Extract one top-level function body from lib.rs up to the next function
    /// definition / `#[tauri::command]` attribute. Fixed-size windows can spill
    /// into the next function and falsely pass after a regression.
    fn function_body<'a>(src: &'a str, header: &str) -> &'a str {
        let pos = src
            .find(header)
            .unwrap_or_else(|| panic!("function `{header}` not found in lib.rs"));
        let rest = &src[pos + header.len()..];
        let markers = [
            "\n#[tauri::command]",
            "\nasync fn ",
            "\npub async fn ",
            "\nfn ",
            "\npub fn ",
        ];
        let end = markers
            .iter()
            .filter_map(|marker| rest.find(marker))
            .min()
            .unwrap_or(rest.len());
        &rest[..end]
    }

    #[test]
    fn apply_process_group_does_not_panic_on_default_command() {
        let mut cmd = tokio::process::Command::new("true");
        apply_process_group(&mut cmd);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn apply_process_group_places_child_in_its_own_group() {
        let mut cmd = tokio::process::Command::new("sleep");
        cmd.arg("5");
        apply_process_group(&mut cmd);
        let mut child = cmd.spawn().expect("spawn sleep");
        let pid = child.id().expect("child pid") as libc::pid_t;
        assert!(pid > 1, "child pid must be safe to signal, got {pid}");
        // SAFETY: getpgid only reads the process group of `pid`.
        let pgid = unsafe { libc::getpgid(pid) };
        assert_eq!(
            pgid, pid,
            "apply_process_group must make the child its own group leader"
        );
        // Reap the child and its group so the test leaves nothing behind.
        // SAFETY: negative pid targets the group we just asserted we own.
        let _ = unsafe { libc::kill(-pid, libc::SIGKILL) };
        let _ = child.wait().await;
    }

    #[test]
    fn lib_rs_applies_process_group_at_all_tracked_spawn_sites() {
        let src = include_str!("../lib.rs");
        for func in [
            "async fn start_detect(",
            "async fn start_export(",
            "async fn start_minimap(",
            "async fn detect_minimap_regions(",
            "async fn start_indicators(",
            "async fn start_clips(",
        ] {
            let body = function_body(src, func);
            assert!(
                body.contains("apply_process_group"),
                "function `{}` no longer calls apply_process_group. \
                 Unix process-tree kill has regressed.",
                func
            );
            assert!(
                body.contains("process_group,"),
                "function `{}` no longer stores process_group on TrackedChild. \
                 Unix process-tree kill has regressed.",
                func
            );
        }
    }

    #[test]
    fn lib_rs_applies_apply_no_window_at_all_spawn_sites() {
        // #756 -- after `process_util.rs` was promoted to a directory module
        // (`process_util/mod.rs` + `process_util/job_object.rs`), `lib.rs`
        // lives one level up.
        let src = include_str!("../lib.rs");
        for func in [
            "fn probe_video_with",
            "async fn ensure_thumbnail_exists",
            "async fn start_detect",
            "pub async fn extract_brightness_window_impl",
            "async fn start_export",            // #761 new
            "async fn enumerate_h264_encoders", // #761 new
            "async fn start_clips",             // #1131 new
        ] {
            let body = function_body(src, func);
            assert!(
                body.contains("apply_no_window"),
                "function `{}` no longer calls `apply_no_window`. \
                 #679 fix has regressed -- re-apply the helper at the spawn site.",
                func
            );
        }
    }
}
