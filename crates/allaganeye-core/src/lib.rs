//! Allagan Eye core crate.
//!
//! Phase 3 migrates the Python domain logic here behind `FrameSource` and
//! stateful online detectors. `PR 3-1a` added `error`, `config`,
//! `export::paths`, and promoted `integrity`; `PR 3-1b` adds `detection`;
//! `PR 3-1c1` adds `ffmpeg_path` and `video::{probe_state, probe}`; `PR 3-1c2` adds `system_info`;
//! `PR 3-2a1` adds `video::{image_ops, capture_region}`;
//! `PR 3-2a2` adds `video::scorebar_eval`;
//! `PR 3-2b1` adds `video::detector_alg`;
//! `PR 3-2b2` adds `video::{frame_source, splitter}` and `probe::run_command_bytes_with_timeout`;
//! `PR 3-2c1` adds `video::gpu_detector`;
//! `PR 3-2c2` adds `video::scorebar`;
//! `PR 3-2d1` adds `video::detector` (CPU scan, Pass 2, trailing flag);
//! `PR 3-2d2` adds `video::detector::detect_match_boundaries*` orchestration and `PR 3-3` extension hooks;
//! `PR 3-2e1a` adds `pipeline::helpers` and `system_info::disk_free_bytes`;
//! `PR 3-2e1b` adds `pipeline::metadata`;
//! `PR 3-2e2a` adds `pipeline::{cache, display}`;
//! `PR 3-2e2b` adds `pipeline::split_matches` orchestration;
//! `PR 3-3a` adds `image_ops::connected_components_8` and full `video::capture_region` detectors;
//! `PR 3-3b1` adds `image_ops` morphology/Canny and `video::areamap`;
//! `PR 3-3b2` adds `video::presence` and its offline ground-truth harness;
//! `PR 3-3c1` adds pure `video::vtuber_timeline` V2-V3 algorithms;
//! `PR 3-3c2` completes `video::vtuber_timeline` V0-V4 I/O and orchestration;
//! `PR 3-3d` adds `video::masked` (Stage 0, masked fallback, Layer 2 validation) and wires production `detector` hooks;
//! `PR 3-4a` adds `export::{nvenc_probe, encoder, schema, wire}`;
//! `PR 3-4b1` adds `export::ffmpeg_runner` (failure patterns, argv, atomic partial lifecycle, progress parser);
//! `PR 3-4b2` completes `export::ffmpeg_runner` (bounded stderr ring pump, `run_single_attempt`, 3-tier fallback);
//! `PR 3-4c` adds `export::pool` (parallel match-export worker pool and `--name-pattern` sandbox);
//! `PR 3-5a` adds `export::clips` (proximity bundling, highlight clip planning, overlap splitting);
//! `PR 3-5b` adds `highlights::{scoring, selection}` (L6 streak scoring, L7 sanitization and ranking).

pub mod config;
pub mod detection;
pub mod error;
pub mod export;
pub mod ffmpeg_path;
pub mod highlights;
pub mod integrity;
pub mod pipeline;
pub mod system_info;
pub mod video;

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
