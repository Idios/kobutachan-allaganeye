//! Allagan Eye core crate.
//!
//! Phase 3 (`PR 3-1` onward) migrates the Python domain logic here behind
//! `FrameSource` and stateful online detectors. During `PR 2-3a`, this crate
//! establishes the workspace layout and test stack (`proptest` + `insta`).

/// Package version baked in from `[workspace.package].version`.
pub const CRATE_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Formats the CLI `--version` output line for the given version string.
pub fn format_cli_version(version: &str) -> String {
    format!("allaganeye {version}")
}

/// Returns the CLI `--version` output line for this crate's version.
pub fn version_line() -> String {
    format_cli_version(CRATE_VERSION)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn version_line_matches_crate_version() {
        assert_eq!(version_line(), format!("allaganeye {CRATE_VERSION}"));
    }

    #[test]
    fn format_cli_version_snapshot() {
        insta::assert_snapshot!(format_cli_version("0.5.0"), @"allaganeye 0.5.0");
    }

    proptest! {
        #[test]
        fn format_cli_version_prefixes_with_allaganeye(v in "[0-9]+\\.[0-9]+\\.[0-9]+") {
            let line = format_cli_version(&v);
            prop_assert!(line.starts_with("allaganeye "));
            prop_assert_eq!(&line["allaganeye ".len()..], v.as_str());
        }
    }
}
