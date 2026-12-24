//! Unit and property tests for `video::indicators::layout`, bundled templates, and `video::image_ops`
//! (port of `tests/test_indicators_events.py` 12 + layout/event/payload/grouping tests of `tests/test_indicators.py`).

use std::collections::BTreeSet;
use std::path::Path;

use allaganeye_core::error::ErrorKind;
use allaganeye_core::video::image_ops::{
    box_blur_f32, match_template_ccoeff_normed_f32, match_template_ccorr_f32, resize_area_f32,
    resize_area_u8,
};
use allaganeye_core::video::indicators::{
    band_crop_rect, bundled_templates, event_to_payload, group_detections, kind_to_signal_id,
    layout_from_bar_region, layout_from_payload, layout_to_payload, validate_layout_for_frame,
    IndicatorEvent, IndicatorLayout, Rect, DEFAULT_MAX_GAP, DEFAULT_MIN_SAMPLES,
};
use proptest::prelude::*;
use serde_json::{json, Value};

fn load_metadata_schema() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/metadata.schema.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

// ---------------------------------------------------------------------------
// 1. L4 HighlightEvent schema & producer contracts (test_indicators_events.py: 12 tests)
// ---------------------------------------------------------------------------

#[test]
fn event_payload_matches_metadata_schema_contract() {
    let schema = load_metadata_schema();
    let event_def = &schema["$defs"]["HighlightEvent"];
    let required: BTreeSet<&str> = event_def["required"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();

    // Producer emits exact documented keys
    let ko = event_to_payload(
        &IndicatorEvent {
            kind: "ko".into(),
            start: 493.4,
            end: 494.9,
            score: 0.93,
            samples: 15,
        },
        Some(1),
    )
    .unwrap();
    let ko_keys: BTreeSet<&str> = ko.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(ko_keys, required);
    assert_eq!(ko["signal_id"], "ko_indicator");
    assert_eq!(ko["match_index"], 1);
    assert_eq!(ko["evidence"], json!({"samples": 15}));

    // assist mapping + null match_index
    let assist = event_to_payload(
        &IndicatorEvent {
            kind: "assist".into(),
            start: 1.0,
            end: 2.0,
            score: 0.9,
            samples: 10,
        },
        None,
    )
    .unwrap();
    assert_eq!(assist["signal_id"], "assist_indicator");
    assert!(assist["match_index"].is_null());
    assert_eq!(kind_to_signal_id("ko"), Some("ko_indicator"));
    assert_eq!(kind_to_signal_id("assist"), Some("assist_indicator"));
    assert_eq!(kind_to_signal_id("other"), None);
    assert!(event_to_payload(
        &IndicatorEvent {
            kind: "unknown".into(),
            start: 0.0,
            end: 1.0,
            score: 0.5,
            samples: 2,
        },
        None,
    )
    .is_err());

    // Rounding: timestamp/end 2 decimals, score 3 decimals
    let rounded = event_to_payload(
        &IndicatorEvent {
            kind: "ko".into(),
            start: 1.2345,
            end: 2.3456,
            score: 0.12345,
            samples: 3,
        },
        Some(2),
    )
    .unwrap();
    assert_eq!(rounded["timestamp"], 1.23);
    assert_eq!(rounded["end"], 2.35);
    assert_eq!(rounded["score"], 0.123);

    // Schema compatibility rules (#127): additionalProperties=true, signal_id not an enum, events optional at root
    assert_eq!(event_def["additionalProperties"], json!(true));
    assert_eq!(event_def["properties"]["signal_id"]["type"], "string");
    assert!(event_def["properties"]["signal_id"].get("enum").is_none());
    assert_eq!(schema["properties"]["events"]["type"], "array");
    assert_eq!(
        schema["properties"]["events"]["items"],
        json!({"$ref": "#/$defs/HighlightEvent"})
    );
    let root_req: Vec<&str> = schema["required"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert!(!root_req.contains(&"events"));
}

// ---------------------------------------------------------------------------
// 2. Geometry, bar-region inversion, crop rect, and validation
// ---------------------------------------------------------------------------

#[test]
fn text_band_geometry_scaling_and_rect_dimensions() {
    let rect = Rect::new(10.0, 20.0, 40.0, 60.0);
    assert_eq!(rect.width(), 30.0);
    assert_eq!(rect.height(), 40.0);

    let base = IndicatorLayout::new(1.0, 618.0, 614.0).text_band();
    assert!((base.x0 - 549.5).abs() < 1e-9);
    assert!((base.x1 - 801.95).abs() < 1e-9);
    assert!((base.y0 - 623.35).abs() < 1e-9);
    assert!((base.y1 - 676.9).abs() < 1e-9);

    let big = IndicatorLayout::new(2.0, 618.0, 614.0).text_band();
    assert!((big.width() - base.width() * 2.0).abs() < 1e-9);
    assert!((big.height() - base.height() * 2.0).abs() < 1e-9);
}

#[test]
fn layout_from_bar_region_inverts_and_rejects_invalid_inputs() {
    let ref_lay = layout_from_bar_region(626.0, 618.0, 153.0, 13.0).unwrap();
    assert!((ref_lay.scale - 1.0).abs() < 1e-9);
    assert!((ref_lay.x - 618.0).abs() < 1e-9);
    assert!((ref_lay.y - 614.0).abs() < 1e-9);
    assert_eq!(ref_lay.source, "user");

    let scaled = layout_from_bar_region(621.0 + 8.0 * 0.8, 289.0 + 4.0 * 0.8, 153.0 * 0.8, 13.0 * 0.8)
        .unwrap();
    assert!((scaled.scale - 0.8).abs() < 1e-9);
    assert!((scaled.x - 621.0).abs() < 1e-6);
    assert!((scaled.y - 289.0).abs() < 1e-6);
    assert_eq!(scaled.text_band(), IndicatorLayout::new(0.8, 621.0, 289.0).text_band());

    for (x, y, w, h, expected_msg) in [
        (0.0, 0.0, 0.0, 13.0, "small"),
        (-1.0, 0.0, 153.0, 13.0, "origin"),
        (0.0, -1.0, 153.0, 13.0, "origin"),
        (0.0, 0.0, 19.0, 13.0, "small"),
        (0.0, 0.0, 153.0, 1.5, "small"),
        (0.0, 0.0, 153.0, 200.0, "aspect"),
        (626.0, 0.0, 153.0, 13.0, "frame edge"),
        (0.0, 618.0, 153.0, 13.0, "frame edge"),
        (0.0, 0.0, f64::NAN, 13.0, "finite"),
        (0.0, 0.0, 153.0, f64::INFINITY, "finite"),
    ] {
        let err = layout_from_bar_region(x, y, w, h).unwrap_err();
        assert!(
            err.to_string().contains(expected_msg),
            "region ({x},{y},{w},{h}) err={err} missing '{expected_msg}'"
        );
    }
}

#[test]
fn band_crop_rect_and_validate_layout_for_frame_enforce_exact_endpoint_rounding() {
    let lay = IndicatorLayout::new(1.0, 618.0, 614.0);
    let band = lay.text_band();
    let (x, y, w, h) = band_crop_rect(&lay, 1920, 1080).unwrap();
    assert_eq!((x, y), (band.x0.round_ties_even() as usize, band.y0.round_ties_even() as usize));
    assert_eq!(
        (w, h),
        (
            band.x1.round_ties_even() as usize - band.x0.round_ties_even() as usize,
            band.y1.round_ties_even() as usize - band.y0.round_ties_even() as usize
        )
    );
    validate_layout_for_frame(&lay, 1920, 1080).unwrap();
    validate_layout_for_frame(&IndicatorLayout::new(0.8, 621.0, 289.0), 1920, 1080).unwrap();

    // Out-of-frame band -> InputFileError (validate) / ConfigValidation (band_crop_rect)
    let oof = IndicatorLayout::new(1.0, 0.0, 0.0);
    let err = validate_layout_for_frame(&oof, 1920, 1080).unwrap_err();
    assert_eq!(err.exit_code(), ErrorKind::InputFile.exit_code());
    assert!(err.to_string().contains("収まっていません"));
    assert!(band_crop_rect(&oof, 1920, 1080).is_err());
    assert!(band_crop_rect(&lay, 640, 650).is_err());

    // Endpoint rounding boundary: scale 0.29 yields height 15.53 -> round(y1)-round(y0) == 15 < 16
    let tiny = IndicatorLayout::new(0.29, 100.0, 100.0);
    let err = validate_layout_for_frame(&tiny, 1920, 1080).unwrap_err();
    assert_eq!(err.exit_code(), ErrorKind::InputFile.exit_code());
    assert!(err.to_string().contains("小さすぎます"));
    assert!(band_crop_rect(&tiny, 1920, 1080).is_err());

    // Non-positive frame size rejected
    assert!(validate_layout_for_frame(&lay, 0, 1080).is_err());
    assert!(validate_layout_for_frame(&lay, 1920, 0).is_err());
}

// ---------------------------------------------------------------------------
// 3. Layout payload round-trip and strict validation
// ---------------------------------------------------------------------------

#[test]
fn layout_payload_round_trip_scaling_and_rejection() {
    let lay = IndicatorLayout {
        scale: 1.0,
        x: 618.0,
        y: 614.0,
        support: 6,
        confidence: 0.95,
        source: "anchor".into(),
    };
    let payload = layout_to_payload(&lay, 1920, 1080).unwrap();
    assert_eq!(layout_from_payload(&payload, 1920, 1080).unwrap(), lay);

    // Scales cleanly across resolutions
    let scaled_4k = layout_from_payload(&payload, 3840, 2160).unwrap();
    assert!((scaled_4k.x - 1236.0).abs() < 1e-9);
    assert!((scaled_4k.y - 1228.0).abs() < 1e-9);
    assert_eq!(scaled_4k.scale, 1.0);

    // Forward-compatible custom source string accepted
    let mut custom_src = payload.clone();
    custom_src["source"] = json!("user");
    assert_eq!(layout_from_payload(&custom_src, 1920, 1080).unwrap().source, "user");

    // Non-object & zero frame dimensions rejected
    assert_eq!(
        layout_from_payload(&json!([]), 1920, 1080).unwrap_err().exit_code(),
        ErrorKind::InputFile.exit_code()
    );
    assert!(layout_to_payload(&lay, 0, 1080).is_err());
    assert!(layout_from_payload(&payload, 1920, 0).is_err());

    // Invalid field values rejected with field name
    for (field, bad_val) in [
        ("anchor_x", json!(1.5)),
        ("anchor_x", json!(-0.1)),
        ("anchor_y", json!(-0.1)),
        ("anchor_y", json!(1.1)),
        ("scale", json!(0.0)),
        ("scale", json!(-1.0)),
        ("support", json!(0)),
        ("support", json!(3.5)),
        ("support", json!(true)),
        ("confidence", json!(1.5)),
        ("confidence", json!(-0.01)),
        ("source", json!("")),
        ("anchor_x", json!("0.3")),
        ("anchor_x", json!(false)),
    ] {
        let mut p = payload.clone();
        p[field] = bad_val;
        let err = layout_from_payload(&p, 1920, 1080).unwrap_err();
        assert_eq!(err.exit_code(), ErrorKind::InputFile.exit_code());
        assert!(err.to_string().contains(field), "err={err} missing {field}");
    }

    // Missing required keys rejected
    for missing in ["anchor_x", "anchor_y", "scale", "confidence", "support", "source"] {
        let mut p = payload.clone();
        p.as_object_mut().unwrap().remove(missing);
        let err = layout_from_payload(&p, 1920, 1080).unwrap_err();
        assert!(err.to_string().contains(missing));
    }
}

// ---------------------------------------------------------------------------
// 4. Temporal detection grouping & image_ops FFT vs direct parity
// ---------------------------------------------------------------------------

#[test]
fn group_detections_merges_drops_blips_and_splits_on_kind_change() {
    let merged = group_detections(
        vec![
            (0.0, None, 0.2),
            (0.1, Some("assist".into()), 0.9),
            (0.2, Some("assist".into()), 0.95),
            (0.3, Some("assist".into()), 0.8),
            (0.4, None, 0.3),
        ],
        DEFAULT_MAX_GAP,
        DEFAULT_MIN_SAMPLES,
    );
    assert_eq!(
        merged,
        vec![IndicatorEvent {
            kind: "assist".into(),
            start: 0.1,
            end: 0.3,
            score: 0.95,
            samples: 3,
        }]
    );

    // Single-sample blips dropped
    assert!(group_detections(
        vec![
            (0.0, Some("ko".into()), 0.6),
            (0.5, None, 0.1),
            (1.0, Some("ko".into()), 0.7),
        ],
        DEFAULT_MAX_GAP,
        DEFAULT_MIN_SAMPLES,
    )
    .is_empty());

    // Splits cleanly on kind change
    let split = group_detections(
        vec![
            (0.0, Some("ko".into()), 0.7),
            (0.1, Some("ko".into()), 0.7),
            (0.2, Some("assist".into()), 0.9),
            (0.3, Some("assist".into()), 0.9),
        ],
        DEFAULT_MAX_GAP,
        DEFAULT_MIN_SAMPLES,
    );
    let kinds: Vec<&str> = split.iter().map(|e| e.kind.as_str()).collect();
    assert_eq!(kinds, vec!["ko", "assist"]);
}

#[test]
fn image_ops_fft_path_matches_embedded_anchor_and_edge_cases() {
    // Exercise FFT correlation path (ops > 4_000_000): 160x120 image with 42x20 bundled anchor (~8M ops)
    let tpls = bundled_templates();
    let (img_h, img_w) = (120usize, 160usize);
    let mut img = vec![0.0f32; img_h * img_w];
    for (i, v) in img.iter_mut().enumerate() {
        *v = ((i * 37 + 13) % 60) as f32;
    }
    let anchor_f32: Vec<f32> = tpls.anchor.data.iter().map(|&b| f32::from(b)).collect();
    let (px, py) = (53usize, 41usize);
    for y in 0..tpls.anchor.height {
        for x in 0..tpls.anchor.width {
            img[(py + y) * img_w + (px + x)] = anchor_f32[y * tpls.anchor.width + x];
        }
    }
    let map = match_template_ccoeff_normed_f32(
        &img,
        img_h,
        img_w,
        &anchor_f32,
        tpls.anchor.height,
        tpls.anchor.width,
    );
    let res_w = img_w - tpls.anchor.width + 1;
    let (best_idx, &best_val) = map
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .unwrap();
    assert_eq!((best_idx % res_w, best_idx / res_w), (px, py));
    assert!(best_val > 0.999, "expected ~1.0 peak, got {best_val}");

    // Edge cases: empty/oversized template, constant template (zero variance), ksize <= 1 blur, identity resize
    assert!(box_blur_f32(&[], 0, 0, 3).is_empty());
    assert_eq!(box_blur_f32(&[1.0, 2.0, 3.0, 4.0], 2, 2, 1), vec![1.0, 2.0, 3.0, 4.0]);
    assert!(resize_area_u8(&[], 0, 0, 4, 4).is_empty());
    assert_eq!(resize_area_u8(&[10, 20, 30, 40], 2, 2, 2, 2), vec![10, 20, 30, 40]);
    assert_eq!(resize_area_f32(&[1.0, 2.0, 3.0, 4.0], 2, 2, 2, 2), vec![1.0, 2.0, 3.0, 4.0]);
    assert!(match_template_ccorr_f32(&[1.0; 4], 2, 2, &[1.0; 9], 3, 3).is_empty());
    assert!(match_template_ccoeff_normed_f32(&[1.0; 4], 2, 2, &[1.0; 9], 3, 3).is_empty());
    // Checked dimension multiplication prevents usize overflow panic on malformed huge dims.
    assert!(resize_area_u8(&[], usize::MAX, 2, 2, 2).is_empty());
    assert!(resize_area_f32(&[], 2, 2, usize::MAX, 2).is_empty());
    assert!(match_template_ccorr_f32(&[], usize::MAX, 2, &[1.0], 1, 1).is_empty());
    assert!(match_template_ccoeff_normed_f32(&[], usize::MAX, 2, &[1.0], 1, 1).is_empty());
    // Independent zero-dim, short-slice, oversized-slice, and single-axis resize guards.
    assert!(resize_area_u8(&[], 0, 2, 2, 2).is_empty());
    assert!(resize_area_u8(&[], 2, 0, 2, 2).is_empty());
    assert!(resize_area_u8(&[1, 2, 3, 4], 2, 2, 0, 2).is_empty());
    assert!(resize_area_u8(&[1, 2, 3, 4], 2, 2, 2, 0).is_empty());
    assert!(resize_area_u8(&[1, 2], 2, 2, 1, 1).is_empty());
    assert_eq!(resize_area_u8(&[10, 20, 30, 40, 99], 2, 2, 2, 2), vec![10, 20, 30, 40]);
    assert_eq!(resize_area_u8(&[10, 20, 30, 40, 50, 60, 70, 80], 4, 2, 2, 2).len(), 4);
    assert_eq!(resize_area_u8(&[10, 20, 30, 40, 50, 60, 70, 80], 2, 4, 2, 2).len(), 4);
    // Independent ccorr / ccoeff_normed dimension & buffer-length guards.
    assert!(match_template_ccorr_f32(&[1.0; 6], 3, 2, &[1.0; 6], 2, 3).is_empty());
    assert!(match_template_ccorr_f32(&[1.0; 2], 2, 2, &[1.0], 1, 1).is_empty());
    assert!(match_template_ccorr_f32(&[1.0; 4], 2, 2, &[1.0; 2], 2, 2).is_empty());
    assert_eq!(match_template_ccorr_f32(&[1.0; 5], 2, 2, &[2.0; 2], 1, 1), vec![2.0; 4]);
    let exact_same_dim =
        match_template_ccoeff_normed_f32(&[1.0, 2.0, 3.0, 4.0], 2, 2, &[1.0, 2.0, 3.0, 4.0], 2, 2);
    assert_eq!(exact_same_dim.len(), 1);
    assert!((exact_same_dim[0] - 1.0).abs() < 1e-6);
    assert!(match_template_ccoeff_normed_f32(&[1.0; 6], 3, 2, &[1.0; 6], 2, 3).is_empty());
    assert!(match_template_ccoeff_normed_f32(&[1.0; 2], 2, 2, &[1.0], 1, 1).is_empty());
    assert!(match_template_ccoeff_normed_f32(&[1.0; 4], 2, 2, &[1.0; 2], 2, 2).is_empty());
    let over_buf = match_template_ccoeff_normed_f32(
        &[1.0, 2.0, 3.0, 4.0, 9.0],
        2,
        2,
        &[1.0, 2.0, 3.0, 4.0, 9.0],
        2,
        2,
    );
    assert_eq!(over_buf.len(), 1);
    assert!((over_buf[0] - 1.0).abs() < 1e-6);
    // Direct-loop (ops <= 4_000_000) accumulates in f64: 2^24 + 16*1.0 would stall at 2^24 in f32.
    let mut tpl_hi = vec![1.0f32; 17];
    tpl_hi[0] = 16_777_216.0;
    let img_ones = vec![1.0f32; 17];
    let ccorr_hi = match_template_ccorr_f32(&img_ones, 1, 17, &tpl_hi, 1, 17);
    assert_eq!(ccorr_hi, vec![16_777_232.0f32]);
    let flat_tpl = match_template_ccoeff_normed_f32(&[1.0, 2.0, 3.0, 4.0], 2, 2, &[5.0], 1, 1);
    assert_eq!(flat_tpl, vec![0.0; 4]);
}

#[test]
fn indicators_layout_mutation_hardening_boundaries() {
    // 1. layout_from_bar_region: NaN x/y independently, exact min bounds (w=20, h=2, anchor=0), and aspect low/high
    assert!(layout_from_bar_region(f64::NAN, 50.0, 153.0, 13.0).is_err());
    assert!(layout_from_bar_region(50.0, f64::NAN, 153.0, 13.0).is_err());

    let min_scale = 20.0 / 153.0;
    let exact_min = layout_from_bar_region(8.0 * min_scale, 4.0 * min_scale, 20.0, 2.0).unwrap();
    assert!(exact_min.x.abs() < 1e-12);
    assert!(exact_min.y.abs() < 1e-12);

    // Aspect ratio below expected_h / 4 (wide bar, short height >= 2.0) rejected; within 3.5x accepted
    assert!(layout_from_bar_region(100.0, 100.0, 306.0, 5.0).is_err());
    assert!(layout_from_bar_region(100.0, 100.0, 306.0, 90.0).is_ok());

    // 2. payload_number exact inclusive bounds [0.0, 1.0]
    for (ax, ay, conf) in [(0.0, 1.0, 0.0), (1.0, 0.0, 1.0)] {
        let p = json!({
            "anchor_x": ax,
            "anchor_y": ay,
            "scale": 1.0,
            "support": 1,
            "confidence": conf,
            "source": "anchor",
        });
        assert!(layout_from_payload(&p, 1920, 1080).is_ok());
    }

    // 3. band_crop_rect & validate_layout_for_frame: each of the 4 frame edges independently + exact touch
    // band offsets at scale=1.0: x0 = x - 68.5, x1 = x + 183.95, y0 = y + 9.35, y1 = y + 62.9
    let only_x0_neg = IndicatorLayout::new(1.0, 50.0, 500.0);
    let only_y0_neg = IndicatorLayout::new(1.0, 500.0, -20.0);
    let only_x1_over = IndicatorLayout::new(1.0, 1800.0, 500.0);
    let only_y1_over = IndicatorLayout::new(1.0, 500.0, 1050.0);
    for bad in [&only_x0_neg, &only_y0_neg, &only_x1_over, &only_y1_over] {
        assert!(band_crop_rect(bad, 1920, 1080).is_err());
        assert!(validate_layout_for_frame(bad, 1920, 1080).is_err());
    }

    // Exact frame boundary touches (band.x0 == 0, band.y0 == 0) and (band.x1 == fw, band.y1 == fh)
    let touch_top_left = IndicatorLayout::new(1.0, 68.5, -9.35);
    assert!(band_crop_rect(&touch_top_left, 1920, 1080).is_ok());
    assert!(validate_layout_for_frame(&touch_top_left, 1920, 1080).is_ok());
    let touch_bottom_right = IndicatorLayout::new(1.0, 1920.0 - 183.95, 1080.0 - 62.9);
    assert!(band_crop_rect(&touch_bottom_right, 1920, 1080).is_ok());
    assert!(validate_layout_for_frame(&touch_bottom_right, 1920, 1080).is_ok());

    // Exact MIN_BAND_PX (16 px) height boundary accepted (scale 0.30 -> y0=102.805->103, y1=118.87->119 => h=16)
    let exact_min_band = IndicatorLayout::new(0.30, 100.0, 100.0);
    let (_, _, w16, h16) = band_crop_rect(&exact_min_band, 1920, 1080).unwrap();
    assert_eq!(h16, 16);
    assert!(w16 >= 16);
    validate_layout_for_frame(&exact_min_band, 1920, 1080).unwrap();
}

proptest! {
    #[test]
    fn layout_payload_roundtrip_preserves_coordinates(
        scale in 0.3f64..3.0f64,
        ax in 0.05f64..0.8f64,
        ay in 0.05f64..0.8f64,
        support in 1usize..20usize,
        confidence in 0.0f64..=1.0f64
    ) {
        let lay = IndicatorLayout {
            scale,
            x: ax * 1920.0,
            y: ay * 1080.0,
            support,
            confidence,
            source: "anchor".into(),
        };
        let payload = layout_to_payload(&lay, 1920, 1080).unwrap();
        let restored = layout_from_payload(&payload, 1920, 1080).unwrap();
        prop_assert!((restored.x - lay.x).abs() < 1e-9);
        prop_assert!((restored.y - lay.y).abs() < 1e-9);
        prop_assert_eq!(restored.scale, lay.scale);
        prop_assert_eq!(restored.support, lay.support);
        prop_assert_eq!(restored.confidence, lay.confidence);
    }
}
