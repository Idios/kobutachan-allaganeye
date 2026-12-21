use std::path::{Path, PathBuf};

use allaganeye_core::config::SplitConfig;
use allaganeye_core::error::ErrorKind;
use allaganeye_core::pipeline::helpers::Gap;
use allaganeye_core::pipeline::metadata::{
    build_brightness_samples, build_metadata_payload, build_system_info, build_system_info_with,
    is_valid_capture_region, lexical_abspath, lexical_abspath_with_cwd, output_file_field,
    output_file_field_with_cwd, relpath_posix, sanitize_brightness_samples,
    sanitize_capture_regions, MetadataBuildInput,
};
use allaganeye_core::video::detector_alg::MatchBoundary;
use proptest::prelude::*;
use serde_json::{json, Value};

fn seg(start: f64, end: f64, match_type: &str, post_match: Option<bool>) -> MatchBoundary {
    MatchBoundary {
        start,
        end,
        match_type: match_type.into(),
        post_match,
    }
}

fn base_region() -> Value {
    json!({"x": 0.0, "y": 0.0, "w": 1.0, "h": 1.0, "confidence": 1.0, "source": "ok"})
}

#[test]
fn brightness_samples_edge_cases_and_sanitizer() {
    assert_eq!(build_brightness_samples(&[(f64::NAN, 10.0)], 512), None);
    let dedup = build_brightness_samples(&[(10.0, 1.0), (0.0, 2.0), (10.0, 3.0)], 512).unwrap();
    assert_eq!(dedup.values, vec![2.0, 3.0]);
    assert_eq!(dedup.interval_s, 10.0);
    let shifted = build_brightness_samples(&[(5.0, 1.0), (15.0, 2.0)], 512).unwrap();
    assert_eq!(shifted.interval_s, 10.0);

    // Negative zero key collapses to 0.0; negative sample rounds to +0.0 (not -0.0).
    let nz = build_brightness_samples(&[(-0.0, 5.0), (0.0, -0.0001)], 512).unwrap();
    assert_eq!(nz.values, vec![0.0]);
    assert!(nz.values[0].is_sign_positive());
    assert_eq!(nz.interval_s, 1.0);

    // Single sample at t < 0 falls back to interval_s = 1.0; t > 0 uses last_t.
    assert_eq!(build_brightness_samples(&[(-5.0, 12.0)], 512).unwrap().interval_s, 1.0);
    assert_eq!(build_brightness_samples(&[(7.5, 12.0)], 512).unwrap().interval_s, 7.5);
    // target_samples == 0 guards via max(1).
    let t0 = build_brightness_samples(&[(0.0, 1.0), (2.0, 2.0), (4.0, 3.0)], 0).unwrap();
    assert_eq!(t0.values, vec![1.0]);
    // Exact CPython decimal rounding tie check: 42.1235 -> 42.123.
    let tie = build_brightness_samples(&[(0.0, 42.1235)], 512).unwrap();
    assert_eq!(tie.values, vec![42.123]);

    // Sanitizer exact boundaries and rejections.
    let valid_empty = sanitize_brightness_samples(&json!({"interval_s": 0.001, "values": []}));
    assert!(valid_empty.is_some());
    assert!(sanitize_brightness_samples(&json!({"interval_s": 1.0, "values": [0.0, 255.0]})).is_some());
    assert!(sanitize_brightness_samples(&json!({"interval_s": 1.0, "values": [true]})).is_none());
    assert!(sanitize_brightness_samples(&json!({"interval_s": 1.0, "values": ["x"]})).is_none());
    assert!(sanitize_brightness_samples(&json!({"interval_s": "1.0", "values": []})).is_none());
    assert!(sanitize_brightness_samples(&json!({"interval_s": 0.0, "values": []})).is_none());
}

#[test]
fn capture_region_and_sanitizer_boundaries() {
    assert!(is_valid_capture_region(&base_region()));
    assert!(!is_valid_capture_region(&json!("not-an-object")));
    assert!(!is_valid_capture_region(&json!({"x": 0.0, "y": 0.0, "w": 1.0, "h": 1.0, "confidence": 1.0})));
    assert!(!is_valid_capture_region(&json!({"x": 0.0, "y": 0.0, "w": 1.0, "h": 1.0, "confidence": 1.0, "source": "ok", "extra": 1})));

    for key in ["x", "y", "w", "h", "confidence"] {
        let mut below = base_region();
        below[key] = json!(-0.001);
        assert!(!is_valid_capture_region(&below), "key={key}");
        let mut above = base_region();
        above[key] = json!(1.001);
        assert!(!is_valid_capture_region(&above), "key={key}");
        let mut exact_zero = base_region();
        exact_zero[key] = json!(0.0);
        assert!(is_valid_capture_region(&exact_zero), "key={key}");
        let mut exact_one = base_region();
        exact_one[key] = json!(1.0);
        assert!(is_valid_capture_region(&exact_one), "key={key}");
    }

    assert!(sanitize_capture_regions(&json!("not-an-object")).is_none());
    assert!(sanitize_capture_regions(&json!({
        "coarse": base_region(),
        "segments": [{"time_range": [0.0, 1.0], "region": base_region()}],
        "fallback_reason": null
    }))
    .is_some());
    assert!(sanitize_capture_regions(&json!({
        "coarse": base_region(),
        "segments": [{"time_range": [0.0, 1.0], "region": base_region(), "extra": 1}],
        "fallback_reason": null
    }))
    .is_none());
    assert!(sanitize_capture_regions(&json!({
        "coarse": base_region(),
        "segments": [{"time_range": [0.0, 1.0], "region": {"x": 0.0, "y": 0.0, "w": 1.0, "h": 1.0, "confidence": 1.0, "source": ""}}],
        "fallback_reason": null
    }))
    .is_none());
    assert!(sanitize_capture_regions(&json!({
        "coarse": base_region(),
        "segments": ["bad"],
        "fallback_reason": null
    }))
    .is_none());
    assert!(sanitize_capture_regions(&json!({
        "coarse": base_region(),
        "segments": "bad",
        "fallback_reason": null
    }))
    .is_none());
    assert!(sanitize_capture_regions(&json!({
        "coarse": base_region(),
        "segments": [{"time_range": [-0.1, 1.0], "region": base_region()}],
        "fallback_reason": null
    }))
    .is_none());
    assert!(sanitize_capture_regions(&json!({
        "coarse": base_region(),
        "segments": [{"time_range": [0.0, 1.0], "region": base_region()}],
        "fallback_reason": 99
    }))
    .is_none());
}

#[test]
fn system_info_and_path_helpers() {
    let sys = build_system_info_with(vec!["nvidia".into()], Some("nvidia".into()), vec!["GPU0".into()]);
    assert_eq!(sys.vendor_preference, vec!["nvidia", "amd", "intel"]);
    assert_eq!(sys.gpu, vec!["GPU0"]);
    let live = build_system_info(vec![], None);
    assert_eq!(live.vendor_preference, vec!["nvidia", "amd", "intel"]);

    assert_eq!(relpath_posix(Path::new("/a/b/c.mp4"), Path::new("/a/d")), Some("../b/c.mp4".into()));
    assert_eq!(relpath_posix(Path::new("/a/b"), Path::new("/a/b/c")), Some("..".into()));
    assert_eq!(relpath_posix(Path::new("/a/b/c"), Path::new("/a/b")), Some("c".into()));
    assert_eq!(relpath_posix(Path::new("/a/b"), Path::new("/a/b")), Some(".".into()));
    assert_eq!(relpath_posix(Path::new("/a/b"), Path::new("rel/b")), None);
    assert_eq!(relpath_posix(Path::new("rel/b"), Path::new("/a/b")), None);
    assert_eq!(
        lexical_abspath_with_cwd(Path::new("sub/../x.mp4"), Path::new("/work/dir")),
        PathBuf::from("/work/dir/x.mp4")
    );
    assert_eq!(
        lexical_abspath_with_cwd(Path::new("/../x.mp4"), Path::new("/work/dir")),
        PathBuf::from("/x.mp4")
    );
    assert_eq!(
        lexical_abspath_with_cwd(Path::new("../x.mp4"), Path::new("rel")),
        PathBuf::from("x.mp4")
    );
    assert_eq!(
        lexical_abspath_with_cwd(Path::new("../../x.mp4"), Path::new("rel")),
        PathBuf::from("../x.mp4")
    );
    assert!(lexical_abspath(Path::new("foo.mp4")).is_absolute());
    assert_eq!(
        output_file_field_with_cwd(Path::new("sub/match_001.mp4"), Path::new("out"), Path::new("/work")),
        "sub/match_001.mp4"
    );
    assert_eq!(
        output_file_field_with_cwd(Path::new("./out/match_001.mp4"), Path::new("./out"), Path::new("/work")),
        "match_001.mp4"
    );
    assert_eq!(output_file_field(Path::new("match_001.mp4"), Path::new("out")), "match_001.mp4");

    #[cfg(windows)]
    {
        assert_eq!(
            lexical_abspath_with_cwd(Path::new(r"C:\..\x.mp4"), Path::new(r"C:\work\dir")),
            PathBuf::from(r"C:\x.mp4")
        );
        assert_eq!(relpath_posix(Path::new(r"C:\a\b.mp4"), Path::new(r"D:\out")), None);
        assert_eq!(
            output_file_field_with_cwd(Path::new(r"C:\a\b.mp4"), Path::new(r"D:\out"), Path::new(r"D:\work")),
            "C:/a/b.mp4"
        );
    }
}

#[test]
fn build_metadata_payload_errors_and_post_match_types() {
    let sys = build_system_info_with(vec!["nvidia".into()], Some("nvidia".into()), vec![]);
    let cfg = SplitConfig::default();

    let err = build_metadata_payload(&MetadataBuildInput {
        video_path: Path::new("/v.mp4"),
        source_duration: 100.0,
        source_fps: 30.0,
        detected_at: "2026-12-22T00:00:00Z",
        detection_started_at: "2026-12-22T00:00:00Z",
        detection_completed_at: "2026-12-22T00:00:01Z",
        effective_interval: 1.0,
        config: &cfg,
        boundaries: &[seg(0.0, 10.0, "fl_match", None)],
        post_match_boundaries: &[],
        output_files: &[],
        gaps: &[],
        system_info: &sys,
        brightness_samples: None,
        masked_fallback_used: false,
        warnings: None,
        capture_regions: None,
        cwd_override: Some(Path::new("/")),
    })
    .expect_err("length mismatch");
    assert_eq!(err.kind(), ErrorKind::General);

    let err_nan = build_metadata_payload(&MetadataBuildInput {
        video_path: Path::new("/v.mp4"),
        source_duration: f64::NAN,
        source_fps: 30.0,
        detected_at: "2026-12-22T00:00:00Z",
        detection_started_at: "2026-12-22T00:00:00Z",
        detection_completed_at: "2026-12-22T00:00:01Z",
        effective_interval: 1.0,
        config: &cfg,
        boundaries: &[],
        post_match_boundaries: &[],
        output_files: &[],
        gaps: &[],
        system_info: &sys,
        brightness_samples: None,
        masked_fallback_used: false,
        warnings: None,
        capture_regions: None,
        cwd_override: None,
    })
    .expect_err("NaN source_duration");
    assert_eq!(err_nan.kind(), ErrorKind::General);

    // post_match preserves fl_match and normalizes other -> unknown; cwd_override=None works.
    let ok = build_metadata_payload(&MetadataBuildInput {
        video_path: Path::new("rel.mp4"),
        source_duration: 1200.0,
        source_fps: 60.0,
        detected_at: "2026-12-22T00:00:00Z",
        detection_started_at: "2026-12-22T00:00:00Z",
        detection_completed_at: "2026-12-22T00:00:01Z",
        effective_interval: 1.0,
        config: &cfg,
        boundaries: &[seg(0.0, 300.0, "fl_match", None)],
        post_match_boundaries: &[
            seg(310.0, 600.0, "fl_match", Some(true)),
            seg(610.0, 900.0, "other", Some(true)),
        ],
        output_files: &[PathBuf::from("match_001.mp4")],
        gaps: &[Gap { start: 300.0, end: 600.0, duration: 300.0 }],
        system_info: &sys,
        brightness_samples: None,
        masked_fallback_used: false,
        warnings: None,
        capture_regions: None,
        cwd_override: None,
    })
    .expect("valid payload");
    let matches = ok["matches"].as_array().unwrap();
    assert_eq!(matches.len(), 3);
    assert_eq!(matches[1]["type"], "fl_match");
    assert_eq!(matches[1]["post_match"], true);
    assert!(matches[1].get("output_file").is_none());
    assert_eq!(matches[2]["type"], "unknown");
    assert_eq!(matches[2]["index"], 3);
    assert!(Path::new(ok["source"].as_str().unwrap()).is_absolute());
}

proptest! {
    #[test]
    fn prop_brightness_samples_bounded_and_sanitizable(
        vals in proptest::collection::vec(0.0f64..255.0, 1..600)
    ) {
        let raw: Vec<(f64, f64)> = vals.into_iter().enumerate().map(|(i, v)| (i as f64, v)).collect();
        let bs = build_brightness_samples(&raw, 64).unwrap();
        prop_assert!(bs.interval_s > 0.0 && bs.interval_s.is_finite());
        prop_assert!(!bs.values.is_empty());
        prop_assert!(bs.values.iter().all(|v| v.is_finite() && (0.0..=255.0).contains(v)));
        let as_json = serde_json::to_value(&bs).unwrap();
        prop_assert_eq!(sanitize_brightness_samples(&as_json), Some(bs));
    }

    #[test]
    fn prop_lexical_abspath_idempotent(seg_name in "[a-zA-Z0-9_-]{1,12}") {
        let cwd = Path::new("/work/base");
        let p = PathBuf::from(format!("sub/../{seg_name}.mp4"));
        let once = lexical_abspath_with_cwd(&p, cwd);
        let twice = lexical_abspath_with_cwd(&once, cwd);
        prop_assert_eq!(once, twice);
    }

    #[test]
    fn prop_output_file_field_no_backslash(name in "[a-zA-Z0-9_-]{1,12}") {
        let cwd = Path::new("/work");
        let out_dir = Path::new("/work/out");
        let p = PathBuf::from(format!("/work/out/{name}.mp4"));
        let field = output_file_field_with_cwd(&p, out_dir, cwd);
        prop_assert!(!field.contains('\\'));
        prop_assert_eq!(field, format!("{name}.mp4"));
    }
}
