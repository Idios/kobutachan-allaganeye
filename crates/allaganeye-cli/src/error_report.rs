//! CLI error reporting (matrix v2 19a/19b/19c), single-dash typo hints (#440),
//! and closed-stdout pipe tolerance (#652).

use std::collections::BTreeSet;
use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use allaganeye_core::error::AllaganEyeError;

/// Standard verbose hint appended in default (non-verbose, non-quiet) error output.
pub const VERBOSE_HINT: &str = "  (Run with -v / --verbose for full details)";

static CANCEL_FLAG: OnceLock<Arc<AtomicBool>> = OnceLock::new();

/// Install a process-wide Ctrl-C (SIGINT) handler and return its shared cancellation flag.
///
/// Safe to call multiple times; subsequent calls return a handle to the same flag.
pub fn install_cancel_flag() -> Arc<AtomicBool> {
    Arc::clone(CANCEL_FLAG.get_or_init(|| {
        let flag = Arc::new(AtomicBool::new(false));
        let handler_flag = Arc::clone(&flag);
        let _ = ctrlc::set_handler(move || {
            handler_flag.store(true, Ordering::Release);
        });
        flag
    }))
}

/// Write a line to `out`, swallowing closed-pipe errors (`BrokenPipe` / Windows `EINVAL`) (#652).
pub fn writeln_tolerant(out: &mut impl Write, line: &str) -> io::Result<()> {
    match writeln!(out, "{line}") {
        Ok(()) => Ok(()),
        Err(err) if is_closed_pipe_error(&err) => Ok(()),
        Err(err) => Err(err),
    }
}

/// Check whether an `io::Error` represents a closed downstream pipe (e.g. `| head -20`).
pub fn is_closed_pipe_error(err: &io::Error) -> bool {
    if err.kind() == io::ErrorKind::BrokenPipe {
        return true;
    }
    #[cfg(windows)]
    {
        // Windows CRT reports EINVAL (22) or ERROR_NO_DATA (232) on closed pipes.
        if matches!(err.raw_os_error(), Some(22 | 232)) {
            return true;
        }
    }
    false
}

/// Render an [`AllaganEyeError`] according to matrix v2 (19a verbose / 19b default / 19c quiet).
pub fn report_app_error(
    err: &mut impl Write,
    exc: &AllaganEyeError,
    verbose: bool,
    quiet: bool,
    show_hint: bool,
) {
    let _ = writeln!(err, "Error: {}", exc.message());
    if quiet {
        return;
    }
    if verbose {
        let detail = exc.verbose_detail();
        if !detail.is_empty() {
            let _ = writeln!(err, "{detail}");
        }
        return;
    }
    if show_hint {
        let _ = writeln!(err, "{VERBOSE_HINT}");
    }
}

/// Collect every known long option name (without leading `--`) from a `clap::Command` tree.
pub fn collect_known_long_options(cmd: &clap::Command) -> BTreeSet<String> {
    let mut known = BTreeSet::new();
    known.insert("help".to_string());
    known.insert("version".to_string());
    for arg in cmd.get_arguments() {
        if let Some(long) = arg.get_long() {
            known.insert(long.to_string());
        }
        if let Some(aliases) = arg.get_all_aliases() {
            for alias in aliases {
                known.insert(alias.to_string());
            }
        }
    }
    for sub in cmd.get_subcommands() {
        for arg in sub.get_arguments() {
            if let Some(long) = arg.get_long() {
                known.insert(long.to_string());
            }
            if let Some(aliases) = arg.get_all_aliases() {
                for alias in aliases {
                    known.insert(alias.to_string());
                }
            }
        }
    }
    known
}

/// Suggest `--<name>` when argv contains a single-dash long-option typo like `-version` (#440).
pub fn suggest_long_option_hint(cmd: &clap::Command, argv: &[String]) -> Option<String> {
    let known = collect_known_long_options(cmd);
    for token in argv {
        if !token.starts_with('-') || token.starts_with("--") {
            continue;
        }
        let stripped = token.trim_start_matches('-');
        let name = stripped.split('=').next().unwrap_or("");
        if name.len() >= 2 && known.contains(name) {
            return Some(format!("--{name}"));
        }
    }
    None
}
