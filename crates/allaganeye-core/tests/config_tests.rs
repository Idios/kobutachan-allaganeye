use std::path::Path;

use allaganeye_core::config::{
    is_supported_extension, GpuVendor, SplitConfig, DETECTION_CACHE_VERSION, SUPPORTED_EXTENSIONS,
};
use proptest::prelude::*;

#[test]
fn valid_defaults() {
    let cfg = SplitConfig::default();
    assert!(cfg.validate().is_ok());
    assert_eq!(cfg.output_dir, Path::new("./output"));
    assert_eq!(cfg.sample_interval, 1.0);
    assert_eq!(cfg.blackout_threshold, 15.0);
    assert_eq!(cfg.min_match_duration, 300.0);
    assert_eq!(cfg.min_blackout_duration, 3.0);
    assert!(!cfg.dry_run);
    assert_eq!(cfg.use_gpu, None);
    assert_eq!(cfg.gpu_vendor, None);
    assert_eq!(cfg.workers, None);
    assert!(!cfg.no_cache);
    assert!(!cfg.vtuber);
    assert!(!cfg.masked);
    assert!(!cfg.keep_trailing);
}

#[test]
fn cache_version_exceeds_python_v4() {
    // Spec §7.2: pre-0.5.0 Python cache version is 4.
    const { assert!(DETECTION_CACHE_VERSION > 4) };
}

#[test]
fn supported_extensions_match_spec() {
    assert_eq!(SUPPORTED_EXTENSIONS, &[".mp4", ".mkv", ".avi", ".mov"]);
    assert!(is_supported_extension(Path::new("match.MP4")));
    assert!(is_supported_extension(Path::new("match.mkv")));
    assert!(!is_supported_extension(Path::new("notes.txt")));
    assert!(!is_supported_extension(Path::new("no_ext")));
}

#[test]
fn validation_boundaries_and_errors() {
    let mut cfg = SplitConfig {
        sample_interval: 0.5,
        blackout_threshold: 0.0,
        min_match_duration: 60.0,
        min_blackout_duration: 0.0,
        workers: Some(4),
        gpu_vendor: Some("nvidia".to_string()),
        vtuber: true,
        masked: true,
        ..SplitConfig::default()
    };
    assert!(cfg.validate().is_ok());
    assert_eq!(cfg.parsed_gpu_vendor().unwrap(), Some(GpuVendor::Nvidia));

    cfg.blackout_threshold = 255.0;
    assert!(cfg.validate().is_ok());

    for bad in [
        SplitConfig { sample_interval: 0.0, ..SplitConfig::default() },
        SplitConfig { sample_interval: -1.0, ..SplitConfig::default() },
        SplitConfig { sample_interval: f64::NAN, ..SplitConfig::default() },
        SplitConfig { sample_interval: f64::INFINITY, ..SplitConfig::default() },
        SplitConfig { blackout_threshold: -1.0, ..SplitConfig::default() },
        SplitConfig { blackout_threshold: 256.0, ..SplitConfig::default() },
        SplitConfig { blackout_threshold: f64::NAN, ..SplitConfig::default() },
        SplitConfig { min_match_duration: 0.0, ..SplitConfig::default() },
        SplitConfig { min_match_duration: -100.0, ..SplitConfig::default() },
        SplitConfig { min_blackout_duration: -1.0, ..SplitConfig::default() },
        SplitConfig { workers: Some(0), ..SplitConfig::default() },
        SplitConfig { workers: Some(-1), ..SplitConfig::default() },
        SplitConfig { gpu_vendor: Some("invalid".into()), ..SplitConfig::default() },
    ] {
        let err = bad.validate().expect_err("expected validation failure");
        assert_eq!(err.exit_code(), 5);
    }
}

#[test]
fn gpu_vendor_roundtrip() {
    for vendor in [GpuVendor::Auto, GpuVendor::Nvidia, GpuVendor::Amd, GpuVendor::Intel] {
        assert_eq!(GpuVendor::parse_str(vendor.as_str()).unwrap(), vendor);
    }
}

proptest! {
    #[test]
    fn valid_parameter_ranges_pass(
        sample_interval in 0.01f64..60.0,
        blackout_threshold in 0.0f64..=255.0,
        min_match_duration in 1.0f64..7200.0,
        min_blackout_duration in 0.0f64..60.0,
        workers in 1i32..64,
    ) {
        let cfg = SplitConfig {
            sample_interval,
            blackout_threshold,
            min_match_duration,
            min_blackout_duration,
            workers: Some(workers),
            ..SplitConfig::default()
        };
        prop_assert!(cfg.validate().is_ok());
    }

    #[test]
    fn invalid_workers_always_fail_with_exit_5(workers in -100i32..=0) {
        let cfg = SplitConfig {
            workers: Some(workers),
            ..SplitConfig::default()
        };
        let err = cfg.validate().expect_err("workers <= 0 must fail");
        prop_assert_eq!(err.exit_code(), 5);
    }
}
