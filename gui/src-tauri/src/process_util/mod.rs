//! Cross-platform process-related helpers.
//!
//! Originally the only inhabitant was [`apply_no_window`] (#679), which sets
//! Windows' `CREATE_NO_WINDOW` flag on a `tokio::process::Command` so that
//! the `windows_subsystem = "windows"` release bundle doesn't spawn a
//! console window for each ffmpeg / ffprobe / allaganeye child.
//!
//! #756 added [`job_object`] (Windows-only) and [`apply_process_group`]
//! (Unix): Windows uses Win32 Job Objects with
//! `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, and Unix places the child in its own
//! process group (`kill(-pgid, SIGKILL)`), so cancelling or closing the GUI
//! (`kill_tracked_processes`) reaps both the Python CLI and every ffmpeg
//! descendant across all 6 tracked CLI spawn sites (`start_detect`,
//! `start_export`, `start_minimap`, `detect_minimap_regions`,
//! `start_indicators`, `start_clips`).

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
/// 専用 method を提供している ([tokio 1.54 docs](https://docs.rs/tokio/1.54.2/tokio/process/struct.Command.html#method.creation_flags))。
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

    /// Strip Rust comments and string/char literals while preserving newlines
    /// so brace matching and `Command::new(` / `track_child(` scans ignore
    /// prose and test fixtures embedded in strings or comments.
    fn strip_comments_and_strings(src: &str) -> String {
        let bytes = src.as_bytes();
        let len = bytes.len();
        let mut out = String::with_capacity(len);
        let mut i = 0;

        while i < len {
            // Line comment: // ... \n
            if i + 1 < len && bytes[i] == b'/' && bytes[i + 1] == b'/' {
                out.push_str("  ");
                i += 2;
                while i < len && bytes[i] != b'\n' {
                    out.push(' ');
                    i += 1;
                }
                continue;
            }
            // Nested block comment: /* ... */
            if i + 1 < len && bytes[i] == b'/' && bytes[i + 1] == b'*' {
                out.push_str("  ");
                i += 2;
                let mut depth = 1usize;
                while i < len && depth > 0 {
                    if i + 1 < len && bytes[i] == b'/' && bytes[i + 1] == b'*' {
                        depth += 1;
                        out.push_str("  ");
                        i += 2;
                    } else if i + 1 < len && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                        depth -= 1;
                        out.push_str("  ");
                        i += 2;
                    } else if bytes[i] == b'\n' {
                        out.push('\n');
                        i += 1;
                    } else {
                        out.push(' ');
                        i += 1;
                    }
                }
                continue;
            }
            // Raw string literal: r"...", r#"..."#, br#"..."#, cr#"..."#
            let raw_prefix = if bytes[i] == b'r' {
                Some(1usize)
            } else if i + 1 < len
                && (bytes[i] == b'b' || bytes[i] == b'c')
                && bytes[i + 1] == b'r'
            {
                Some(2usize)
            } else {
                None
            };
            if let Some(plen) = raw_prefix {
                // Ensure `r` / `br` / `cr` is not the tail of an identifier.
                let prev_ident = i > 0
                    && (bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
                if !prev_ident {
                    let mut j = i + plen;
                    let mut hashes = 0usize;
                    while j < len && bytes[j] == b'#' {
                        hashes += 1;
                        j += 1;
                    }
                    if j < len && bytes[j] == b'"' {
                        for _ in i..=j {
                            out.push(' ');
                        }
                        i = j + 1;
                        while i < len {
                            if bytes[i] == b'"' {
                                let mut k = i + 1;
                                let mut matched = 0usize;
                                while k < len && matched < hashes && bytes[k] == b'#' {
                                    matched += 1;
                                    k += 1;
                                }
                                if matched == hashes {
                                    for _ in i..k {
                                        out.push(' ');
                                    }
                                    i = k;
                                    break;
                                }
                            }
                            if bytes[i] == b'\n' {
                                out.push('\n');
                            } else {
                                out.push(' ');
                            }
                            i += 1;
                        }
                        continue;
                    }
                }
            }
            // Normal string literal: "..."
            if bytes[i] == b'"' {
                out.push(' ');
                i += 1;
                while i < len {
                    if bytes[i] == b'\\' && i + 1 < len {
                        out.push(' ');
                        if bytes[i + 1] == b'\n' {
                            out.push('\n');
                        } else {
                            out.push(' ');
                        }
                        i += 2;
                    } else if bytes[i] == b'"' {
                        out.push(' ');
                        i += 1;
                        break;
                    } else if bytes[i] == b'\n' {
                        out.push('\n');
                        i += 1;
                    } else {
                        out.push(' ');
                        i += 1;
                    }
                }
                continue;
            }
            // Char literal: 'x', '\'', '\\', '\x7f', '\u{...}' (do not swallow lifetimes like `'a`)
            if bytes[i] == b'\'' {
                if i + 2 < len && bytes[i + 1] == b'\\' {
                    let mut j = i + 2;
                    if j < len {
                        j += 1;
                        while j < len && bytes[j] != b'\'' && bytes[j] != b'\n' {
                            j += 1;
                        }
                        if j < len && bytes[j] == b'\'' {
                            for _ in i..=j {
                                out.push(' ');
                            }
                            i = j + 1;
                            continue;
                        }
                    }
                } else if i + 2 < len && bytes[i + 1] != b'\'' && bytes[i + 1] != b'\n' {
                    // Handle single UTF-8 char literal `'c'`
                    if let Some(ch) = src[i + 1..].chars().next() {
                        let end_quote = i + 1 + ch.len_utf8();
                        if end_quote < len && bytes[end_quote] == b'\'' {
                            for _ in i..=end_quote {
                                out.push(' ');
                            }
                            i = end_quote + 1;
                            continue;
                        }
                    }
                }
            }

            // Copy non-comment/non-string UTF-8 char verbatim.
            let ch = src[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
        out
    }

    /// Remove every `#[cfg(test)]`-annotated item (modules, helper functions,
    /// impl blocks, etc.) from comment/string-stripped Rust source while
    /// preserving newlines.
    fn strip_cfg_test_items(cleaned: &str) -> String {
        let bytes = cleaned.as_bytes();
        let len = bytes.len();
        let mut out = String::with_capacity(len);
        let mut pos = 0usize;

        while pos < len {
            let line_end = cleaned[pos..]
                .find('\n')
                .map(|off| pos + off)
                .unwrap_or(len);
            let line = &cleaned[pos..line_end];
            let trimmed = line.trim();

            if trimmed.starts_with("#[") && trimmed.contains("cfg(test)") {
                // Blank out the attribute line itself.
                for _ in pos..line_end {
                    out.push(' ');
                }
                if line_end < len {
                    out.push('\n');
                }
                pos = (line_end + 1).min(len);

                // Skip any following attributes / blank lines until the annotated item body.
                let mut i = pos;
                while i < len {
                    let le = cleaned[i..].find('\n').map(|off| i + off).unwrap_or(len);
                    let tr = cleaned[i..le].trim();
                    if tr.is_empty() || tr.starts_with("#[") {
                        for _ in i..le {
                            out.push(' ');
                        }
                        if le < len {
                            out.push('\n');
                        }
                        i = (le + 1).min(len);
                    } else {
                        break;
                    }
                }

                // Consume the item up to its matching closing `}` or terminating `;`.
                let mut depth = 0usize;
                let mut seen_brace = false;
                while i < len {
                    let b = bytes[i];
                    if b == b'\n' {
                        out.push('\n');
                    } else {
                        out.push(' ');
                    }
                    i += 1;
                    if b == b'{' {
                        seen_brace = true;
                        depth += 1;
                    } else if b == b'}' && seen_brace {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    } else if b == b';' && !seen_brace {
                        break;
                    }
                }
                pos = i;
                continue;
            }

            out.push_str(line);
            if line_end < len {
                out.push('\n');
            }
            pos = (line_end + 1).min(len);
        }

        out
    }

    /// Return comment/string-stripped production source with all `#[cfg(test)]`
    /// items removed.
    fn cleaned_production_source(src: &str) -> String {
        strip_cfg_test_items(&strip_comments_and_strings(src))
    }

    /// Parse a function signature line at any indentation (top-level, inside
    /// `impl` blocks, or inside nested `mod` blocks) and return the function
    /// name if the line starts a `fn` item.
    fn parse_fn_name(line: &str) -> Option<String> {
        let mut rest = line.trim_start();
        if let Some(after_pub) = rest.strip_prefix("pub") {
            if let Some(after_ws) = after_pub.strip_prefix(' ') {
                rest = after_ws.trim_start();
            } else if after_pub.starts_with('(') {
                let close = after_pub.find(')')?;
                rest = after_pub[close + 1..].trim_start();
            } else {
                return None;
            }
        }
        if let Some(after_const) = rest.strip_prefix("const ") {
            rest = after_const.trim_start();
        }
        if let Some(after_async) = rest.strip_prefix("async ") {
            rest = after_async.trim_start();
        }
        if let Some(after_unsafe) = rest.strip_prefix("unsafe ") {
            rest = after_unsafe.trim_start();
        }
        let after_fn = rest.strip_prefix("fn ")?;
        let name: String = after_fn
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        if name.is_empty() {
            None
        } else {
            Some(name)
        }
    }

    /// Extract all production function/method `(name, body)` pairs from
    /// `prod_cleaned` (including methods inside `impl` blocks and functions
    /// inside nested `mod` blocks). Function bodies are consumed as a whole so
    /// nested local helpers do not double-count occurrences inside their parent.
    fn production_functions(prod_cleaned: &str) -> Vec<(String, String)> {
        let mut results = Vec::new();
        let bytes = prod_cleaned.as_bytes();
        let len = bytes.len();
        let mut line_start = 0usize;

        while line_start < len {
            let line_end = prod_cleaned[line_start..]
                .find('\n')
                .map(|off| line_start + off)
                .unwrap_or(len);
            let line = &prod_cleaned[line_start..line_end];

            if let Some(name) = parse_fn_name(line) {
                // Find the opening `{` of the function body (skipping trait
                // method declarations ending in `;` before any `{`).
                let rest = &prod_cleaned[line_start..];
                let open_rel = rest.find('{');
                let semi_rel = rest.find(';');
                if let Some(open_off) = open_rel {
                    if semi_rel.is_none_or(|s| open_off < s) {
                        let open_idx = line_start + open_off;
                        let mut depth = 0usize;
                        let mut close_idx = len;
                        for (off, &b) in bytes[open_idx..].iter().enumerate() {
                            if b == b'{' {
                                depth += 1;
                            } else if b == b'}' {
                                depth -= 1;
                                if depth == 0 {
                                    close_idx = open_idx + off + 1;
                                    break;
                                }
                            }
                        }
                        results.push((name, prod_cleaned[open_idx..close_idx].to_string()));
                        line_start = close_idx;
                        continue;
                    }
                }
            }

            line_start = (line_end + 1).min(len);
        }

        results
    }

    const EXPECTED_APPLY_NO_WINDOW_SITES: &[&str] = &[
        "probe_video_with",
        "ensure_thumbnail_exists",
        "extract_brightness_window_impl",
        "start_detect",
        "enumerate_h264_encoders",
        "start_export",
        "start_minimap",
        "detect_minimap_regions",
        "start_indicators",
        "start_clips",
    ];

    /// `open_folder_in_explorer` launches a Win32 GUI subsystem app
    /// (`explorer.exe`) / Linux `xdg-open`, so `CREATE_NO_WINDOW` does not
    /// apply and it is intentionally excluded.
    const EXEMPT_APPLY_NO_WINDOW_SITES: &[&str] = &["open_folder_in_explorer"];

    const EXPECTED_TRACKED_SPAWN_SITES: &[&str] = &[
        "start_detect",
        "start_export",
        "start_minimap",
        "detect_minimap_regions",
        "start_indicators",
        "start_clips",
    ];

    fn verify_apply_no_window_coverage_sources(sources: &[(&str, &str)]) -> Result<(), String> {
        use std::collections::{BTreeMap, BTreeSet};

        let mut funcs: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut total_occurrences = 0usize;
        for (_path, src) in sources {
            let prod_cleaned = cleaned_production_source(src);
            total_occurrences += prod_cleaned.matches("Command::new(").count();
            for (name, body) in production_functions(&prod_cleaned) {
                funcs.entry(name).or_default().push(body);
            }
        }

        let actual_spawn_sites: BTreeSet<String> = funcs
            .iter()
            .filter(|(_, bodies)| bodies.iter().any(|b| b.contains("Command::new(")))
            .map(|(name, _)| name.clone())
            .collect();

        let expected_apply: BTreeSet<String> = EXPECTED_APPLY_NO_WINDOW_SITES
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        let expected_exempt: BTreeSet<String> = EXEMPT_APPLY_NO_WINDOW_SITES
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        let expected_all: BTreeSet<String> =
            expected_apply.union(&expected_exempt).cloned().collect();

        let unregistered: Vec<&String> = actual_spawn_sites.difference(&expected_all).collect();
        if !unregistered.is_empty() {
            return Err(format!(
                "unregistered Command::new spawn site(s) in production code: {:?}. \
                 Apply `process_util::apply_no_window(&mut cmd)`, add the function to \
                 EXPECTED_APPLY_NO_WINDOW_SITES, and update docs/process-tree-orphan-audit.md.",
                unregistered
            ));
        }

        let stale: Vec<&String> = expected_all.difference(&actual_spawn_sites).collect();
        if !stale.is_empty() {
            return Err(format!(
                "stale spawn site(s) no longer calling Command::new: {:?}. \
                 Sync EXPECTED_APPLY_NO_WINDOW_SITES and docs/process-tree-orphan-audit.md.",
                stale
            ));
        }

        // Cross-check total `Command::new(` occurrences across all production
        // sources so a spawn hidden outside parsed functions (e.g. inside a
        // macro or static initializer) can never slip past unnoticed.
        let accounted_occurrences: usize = expected_all
            .iter()
            .filter_map(|name| funcs.get(name))
            .flat_map(|bodies| bodies.iter())
            .map(|body| body.matches("Command::new(").count())
            .sum();
        if total_occurrences != accounted_occurrences {
            return Err(format!(
                "unaccounted Command::new( occurrence(s) in production code: \
                 total={total_occurrences}, accounted_in_expected_fns={accounted_occurrences}."
            ));
        }

        for name in &expected_apply {
            let bodies = funcs
                .get(name)
                .ok_or_else(|| format!("expected spawn site `{name}` not found"))?;
            if bodies.len() != 1 {
                return Err(format!(
                    "expected unique function `{name}`, found {} definitions",
                    bodies.len()
                ));
            }
            if !bodies[0].contains("apply_no_window") {
                return Err(format!(
                    "function `{name}` calls Command::new but does not call `apply_no_window`. \
                     #679 fix has regressed -- re-apply the helper at the spawn site."
                ));
            }
        }

        for name in &expected_exempt {
            let bodies = funcs
                .get(name)
                .ok_or_else(|| format!("exempt spawn site `{name}` not found"))?;
            if bodies.len() != 1 {
                return Err(format!(
                    "expected unique exempt function `{name}`, found {} definitions",
                    bodies.len()
                ));
            }
            if bodies.iter().any(|b| b.contains("apply_no_window")) {
                return Err(format!(
                    "exempt function `{name}` unexpectedly calls `apply_no_window`."
                ));
            }
        }

        Ok(())
    }

    /// Count occurrences of `<ident>(` where the character immediately
    /// preceding `<ident>` is not an ASCII identifier character (`[A-Za-z0-9_]`),
    /// so `untrack_child(` is never confused with `track_child(`.
    fn count_ident_calls(haystack: &str, ident: &str) -> usize {
        let needle = format!("{ident}(");
        let bytes = haystack.as_bytes();
        let mut count = 0usize;
        let mut start = 0usize;
        while let Some(rel) = haystack[start..].find(&needle) {
            let pos = start + rel;
            let prev_is_ident =
                pos > 0 && (bytes[pos - 1].is_ascii_alphanumeric() || bytes[pos - 1] == b'_');
            if !prev_is_ident {
                count += 1;
            }
            start = pos + needle.len();
        }
        count
    }

    fn verify_tracked_spawn_site_coverage_sources(sources: &[(&str, &str)]) -> Result<(), String> {
        use std::collections::{BTreeMap, BTreeSet};

        let mut funcs: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut total_track_tokens = 0usize;
        let mut decl_tokens = 0usize;
        for (_path, src) in sources {
            let prod_cleaned = cleaned_production_source(src);
            total_track_tokens += count_ident_calls(&prod_cleaned, "track_child");
            decl_tokens += prod_cleaned.matches("fn track_child(").count();
            for (name, body) in production_functions(&prod_cleaned) {
                funcs.entry(name).or_default().push(body);
            }
        }

        let actual_tracked: BTreeSet<String> = funcs
            .iter()
            .filter(|(name, bodies)| {
                name.as_str() != "track_child"
                    && bodies.iter().any(|b| count_ident_calls(b, "track_child") > 0)
            })
            .map(|(name, _)| name.clone())
            .collect();

        let expected_tracked: BTreeSet<String> = EXPECTED_TRACKED_SPAWN_SITES
            .iter()
            .map(|s| (*s).to_string())
            .collect();

        if actual_tracked != expected_tracked {
            return Err(format!(
                "tracked spawn sites drifted: actual={:?}, expected={:?}. \
                 Ensure new tracked subprocesses apply both Windows ProcessJob and Unix \
                 apply_process_group, then update EXPECTED_TRACKED_SPAWN_SITES and \
                 docs/process-tree-orphan-audit.md.",
                actual_tracked, expected_tracked
            ));
        }

        // Cross-check total `track_child(` call sites across all production
        // sources (subtracting `fn track_child(` declaration(s), ignoring `untrack_child(`).
        let total_track_calls = total_track_tokens.saturating_sub(decl_tokens);
        let accounted_calls: usize = expected_tracked
            .iter()
            .filter_map(|name| funcs.get(name))
            .flat_map(|bodies| bodies.iter())
            .map(|body| count_ident_calls(body, "track_child"))
            .sum();
        if total_track_calls != accounted_calls {
            return Err(format!(
                "unaccounted track_child( call(s) in production code: \
                 total={total_track_calls}, accounted_in_expected_fns={accounted_calls}."
            ));
        }

        for name in &expected_tracked {
            let bodies = funcs
                .get(name)
                .ok_or_else(|| format!("tracked spawn site `{name}` not found"))?;
            if bodies.len() != 1 {
                return Err(format!(
                    "expected unique tracked function `{name}`, found {} definitions",
                    bodies.len()
                ));
            }
            let body = &bodies[0];
            if !body.contains("apply_process_group") {
                return Err(format!(
                    "function `{name}` no longer calls apply_process_group. \
                     Unix process-tree kill has regressed."
                ));
            }
            // Allow both shorthand (`process_group,`) and explicit (`process_group: ...`) field init.
            let sets_process_group_field =
                body.contains("process_group,") || body.contains("process_group:");
            if !sets_process_group_field || !body.contains("unix_process_group_of_child") {
                return Err(format!(
                    "function `{name}` no longer records unix_process_group_of_child on TrackedChild. \
                     Unix process-tree kill has regressed."
                ));
            }
            if !body.contains("ProcessJob::new()") {
                return Err(format!(
                    "function `{name}` no longer assigns a Windows ProcessJob. \
                     Windows process-tree kill (#756) has regressed."
                ));
            }
        }

        Ok(())
    }

    fn collect_rs_files_recursively(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        let mut entries: Vec<std::path::PathBuf> = std::fs::read_dir(dir)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", dir.display()))
            .map(|e| e.expect("dir entry").path())
            .collect();
        entries.sort();
        for path in entries {
            if path.is_dir() {
                collect_rs_files_recursively(&path, out);
            } else if path.extension().and_then(|s| s.to_str()) == Some("rs") {
                out.push(path);
            }
        }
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

    fn collect_all_src_rs_sources() -> Vec<(String, String)> {
        let src_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut rs_files = Vec::new();
        collect_rs_files_recursively(&src_dir, &mut rs_files);
        assert!(
            rs_files.len() >= 7,
            "expected at least 7 .rs files under {}, scanned {}",
            src_dir.display(),
            rs_files.len()
        );
        rs_files
            .into_iter()
            .map(|path| {
                let rel = path
                    .strip_prefix(&src_dir)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                let content = std::fs::read_to_string(&path)
                    .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
                (rel, content)
            })
            .collect()
    }

    fn as_source_refs(sources: &[(String, String)]) -> Vec<(&str, &str)> {
        sources
            .iter()
            .map(|(path, content)| (path.as_str(), content.as_str()))
            .collect()
    }

    #[test]
    fn all_tauri_sources_apply_process_group_at_all_tracked_spawn_sites() {
        let sources = collect_all_src_rs_sources();
        let refs = as_source_refs(&sources);
        verify_tracked_spawn_site_coverage_sources(&refs)
            .expect("tracked spawn site policy check failed");
    }

    #[test]
    fn all_tauri_sources_apply_no_window_at_all_spawn_sites() {
        // #679 / #742 -- covers all 10 non-UI spawn sites across
        // gui/src-tauri/src/**/*.rs plus intentional exclusion of
        // `open_folder_in_explorer`, and fails automatically whenever a new
        // `Command::new(` site is introduced in any module.
        let sources = collect_all_src_rs_sources();
        let refs = as_source_refs(&sources);
        verify_apply_no_window_coverage_sources(&refs)
            .expect("apply_no_window spawn site check failed");
    }

    #[test]
    fn verify_apply_no_window_coverage_rejects_unregistered_spawn_site() {
        let mut sources = collect_all_src_rs_sources();
        sources.push((
            "rogue_module.rs".to_string(),
            "\nasync fn rogue_unregistered_spawn() {\n    let _ = tokio::process::Command::new(\"ffmpeg\");\n}\n".to_string(),
        ));
        let refs = as_source_refs(&sources);
        let err = verify_apply_no_window_coverage_sources(&refs)
            .expect_err("unregistered Command::new site must fail verification");
        assert!(
            err.contains("rogue_unregistered_spawn"),
            "error should name the unregistered function, got: {err}"
        );
    }

    #[test]
    fn verify_apply_no_window_coverage_rejects_spawn_inside_impl_and_nested_mod() {
        let base_sources = collect_all_src_rs_sources();

        let mut with_impl = base_sources.clone();
        with_impl.push((
            "rogue_impl.rs".to_string(),
            "\nimpl VideoServer {\n    fn rogue_impl_spawn() {\n        let _ = tokio::process::Command::new(\"ffmpeg\");\n    }\n}\n".to_string(),
        ));
        let impl_refs = as_source_refs(&with_impl);
        let err_impl = verify_apply_no_window_coverage_sources(&impl_refs)
            .expect_err("Command::new inside impl method must fail verification");
        assert!(
            err_impl.contains("rogue_impl_spawn"),
            "error should name rogue_impl_spawn, got: {err_impl}"
        );

        let mut with_mod = base_sources;
        with_mod.push((
            "rogue_mod.rs".to_string(),
            "\nmod rogue_submod {\n    pub fn nested_spawn() {\n        let _ = tokio::process::Command::new(\"ffprobe\");\n    }\n}\n".to_string(),
        ));
        let mod_refs = as_source_refs(&with_mod);
        let err_mod = verify_apply_no_window_coverage_sources(&mod_refs)
            .expect_err("Command::new inside nested mod must fail verification");
        assert!(
            err_mod.contains("nested_spawn"),
            "error should name nested_spawn, got: {err_mod}"
        );
    }

    #[test]
    fn verify_apply_no_window_coverage_rejects_missing_apply_no_window() {
        let mut sources = collect_all_src_rs_sources();
        let (_path, src) = sources
            .iter_mut()
            .find(|(_, content)| content.contains("async fn start_indicators("))
            .expect("source defining start_indicators");
        let start = src
            .find("async fn start_indicators(")
            .expect("start_indicators");
        let call_rel = src[start..]
            .find("process_util::apply_no_window(&mut cmd);")
            .expect("apply_no_window in start_indicators");
        let call_pos = start + call_rel;
        let mut mutated = String::with_capacity(src.len());
        mutated.push_str(&src[..call_pos]);
        mutated.push_str(&src[call_pos + "process_util::apply_no_window(&mut cmd);".len()..]);
        *src = mutated;

        let refs = as_source_refs(&sources);
        let err = verify_apply_no_window_coverage_sources(&refs)
            .expect_err("missing apply_no_window in start_indicators must fail");
        assert!(
            err.contains("start_indicators"),
            "error should name start_indicators, got: {err}"
        );
    }

    #[test]
    fn verify_apply_no_window_coverage_ignores_command_new_in_comments_and_strings() {
        let mut sources = collect_all_src_rs_sources();
        sources.push((
            "doc_only.rs".to_string(),
            "\nfn doc_mention_only() {\n    // tokio::process::Command::new(\"fake\")\n    let _s = \"Command::new(fake)\";\n    let _r = r#\"Command::new(raw)\"#;\n}\n".to_string(),
        ));
        let refs = as_source_refs(&sources);
        verify_apply_no_window_coverage_sources(&refs)
            .expect("comments and string literals must not trigger false positives");
    }

    #[test]
    fn verify_tracked_spawn_site_coverage_rejects_unregistered_or_incomplete_tracked_site() {
        let base_sources = collect_all_src_rs_sources();

        let mut with_unregistered = base_sources.clone();
        with_unregistered.push((
            "rogue_tracked.rs".to_string(),
            "\nimpl VideoServer {\n    async fn rogue_tracked_site() {\n        let _ = track_child(TrackedChild::no_job(todo!())).await;\n    }\n}\n".to_string(),
        ));
        let unregistered_refs = as_source_refs(&with_unregistered);
        let err = verify_tracked_spawn_site_coverage_sources(&unregistered_refs)
            .expect_err("unregistered track_child site inside impl must fail");
        assert!(
            err.contains("rogue_tracked_site"),
            "error should name rogue_tracked_site, got: {err}"
        );

        let mut without_job_sources = base_sources;
        let (_path, src) = without_job_sources
            .iter_mut()
            .find(|(_, content)| content.contains("async fn start_minimap("))
            .expect("source defining start_minimap");
        let start = src.find("async fn start_minimap(").expect("start_minimap");
        let job_rel = src[start..]
            .find("ProcessJob::new()")
            .expect("ProcessJob::new in start_minimap");
        let job_pos = start + job_rel;
        let mut without_job = String::with_capacity(src.len());
        without_job.push_str(&src[..job_pos]);
        without_job.push_str("None::<process_util::job_object::ProcessJob>");
        without_job.push_str(&src[job_pos + "ProcessJob::new()".len()..]);
        *src = without_job;

        let without_job_refs = as_source_refs(&without_job_sources);
        let err_job = verify_tracked_spawn_site_coverage_sources(&without_job_refs)
            .expect_err("missing ProcessJob::new() in start_minimap must fail");
        assert!(
            err_job.contains("start_minimap"),
            "error should name start_minimap, got: {err_job}"
        );
    }
}
