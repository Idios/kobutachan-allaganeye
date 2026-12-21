use allaganeye_core::video::capture_region::{
    band_region_from_localization, iou, region_mean, top_edge_error_px, CaptureRegion,
    ScorebarLocalization,
};
use allaganeye_core::video::image_ops::{
    cvt_rgb_to_gray_u8, cvt_rgb_to_hsv_sv_u8, reflect101, sobel_3x3_f64,
};
use proptest::prelude::*;

#[test]
fn image_ops_edge_guards_and_exact_values() {
    assert_eq!(reflect101(-5, 0), 0);
    assert_eq!(reflect101(42, 1), 0);
    assert_eq!(reflect101(-1, 3), 1);
    assert_eq!(reflect101(-2, 3), 2);
    assert_eq!(reflect101(0, 3), 0);
    assert_eq!(reflect101(2, 3), 2);
    assert_eq!(reflect101(3, 3), 1);
    assert_eq!(reflect101(4, 3), 0);
    assert_eq!(reflect101(isize::MIN, 5), reflect101(0, 5));

    assert_eq!(cvt_rgb_to_gray_u8(&[10, 20]), Vec::<u8>::new());
    assert_eq!(cvt_rgb_to_gray_u8(&[0, 0, 0, 255, 255, 255]), vec![0, 255]);
    assert_eq!(cvt_rgb_to_gray_u8(&[255, 0, 0]), vec![76]);
    assert_eq!(cvt_rgb_to_gray_u8(&[0, 255, 0]), vec![150]);
    assert_eq!(cvt_rgb_to_gray_u8(&[0, 0, 255]), vec![29]);

    let (s, v) = cvt_rgb_to_hsv_sv_u8(&[0, 0, 0, 255, 0, 0, 128, 128, 128, 100, 50, 50]);
    assert_eq!(s, vec![0, 255, 0, 128]);
    assert_eq!(v, vec![0, 255, 128, 100]);

    assert_eq!(sobel_3x3_f64(&[], 0, 4), (vec![], vec![]));
    assert_eq!(sobel_3x3_f64(&[1, 2], 4, 0), (vec![], vec![]));
    assert_eq!(sobel_3x3_f64(&[1, 2], 2, 2), (vec![], vec![]));
    assert_eq!(sobel_3x3_f64(&[1], usize::MAX, 2), (vec![], vec![]));
    let (sx_ok, sy_ok) = sobel_3x3_f64(&[0, 10, 0, 10], 2, 2);
    assert_eq!(sx_ok.len(), 4);
    assert_eq!(sy_ok.len(), 4);
}

#[test]
fn capture_region_edge_guards_and_geometry() {
    let ff = CaptureRegion::full_frame();
    assert!(ff.is_full_frame());
    assert!(!(CaptureRegion { x: 0.1, ..ff.clone() }).is_full_frame());
    assert!(!(CaptureRegion { y: 0.1, ..ff.clone() }).is_full_frame());
    assert!(!(CaptureRegion { w: 0.9, ..ff.clone() }).is_full_frame());
    assert!(!(CaptureRegion { h: 0.9, ..ff.clone() }).is_full_frame());

    assert_eq!(region_mean(&[], 0, 10, &ff), 0.0);
    assert_eq!(region_mean(&[10; 4], 10, 0, &ff), 0.0);
    assert_eq!(region_mean(&[1, 2], 10, 10, &ff), 0.0);
    assert_eq!(region_mean(&[42], usize::MAX, 2, &ff), 0.0);

    // Exact 4x4 grid check: bottom-right quadrant mean.
    let grid: Vec<u8> = (0..16u8).collect();
    let br = CaptureRegion {
        x: 0.5,
        y: 0.5,
        w: 0.5,
        h: 0.5,
        confidence: 1.0,
        source: "band".into(),
    };
    assert_eq!(region_mean(&grid, 4, 4, &br), (10.0 + 11.0 + 14.0 + 15.0) / 4.0);
    // Zero-width / zero-height region at non-zero origin must still crop at least 1x1.
    let zero_wh = CaptureRegion {
        x: 0.25,
        y: 0.25,
        w: 0.0,
        h: 0.0,
        confidence: 1.0,
        source: "band".into(),
    };
    assert_eq!(region_mean(&grid, 4, 4, &zero_wh), 5.0);

    let loc = ScorebarLocalization {
        x_left: 20,
        x_right: 10,
        y_top: 5,
        y_bottom: 2,
        confidence: 0.5,
    };
    assert!(band_region_from_localization(&loc, 0, 1080).is_full_frame());
    assert!(band_region_from_localization(&loc, 1920, 0).is_full_frame());
    let clamped = band_region_from_localization(&loc, 100, 100);
    assert_eq!(clamped.w, 0.0);
    assert_eq!(clamped.h, 0.0);
    assert_eq!(clamped.source, "band");

    // NaN coordinates must never panic and must clamp safely to 0.0.
    let nan_all = CaptureRegion {
        x: f64::NAN,
        y: f64::NAN,
        w: f64::NAN,
        h: f64::NAN,
        confidence: 1.0,
        source: "fallback".into(),
    };
    let safe = nan_all.clamp();
    assert_eq!((safe.x, safe.y, safe.w, safe.h), (0.0, 0.0, 0.0, 0.0));
    let _ = region_mean(&[100u8; 16], 4, 4, &nan_all);

    // Disjoint and zero-area IoU + top_edge_error_px.
    let left = CaptureRegion {
        x: 0.0,
        y: 0.1,
        w: 0.2,
        h: 0.2,
        confidence: 1.0,
        source: "fallback".into(),
    };
    let right = CaptureRegion {
        x: 0.5,
        y: 0.6,
        w: 0.2,
        h: 0.2,
        confidence: 1.0,
        source: "fallback".into(),
    };
    assert_eq!(iou(&left, &right), 0.0);
    let empty = CaptureRegion {
        x: 0.5,
        y: 0.5,
        w: 0.0,
        h: 0.0,
        confidence: 1.0,
        source: "fallback".into(),
    };
    assert_eq!(iou(&empty, &empty), 0.0);
    assert_eq!(top_edge_error_px(&ff, &empty, 1000), 500.0);
    assert_eq!(top_edge_error_px(&left, &left, 1080), 0.0);

    // serde defaults when confidence/source omitted.
    let parsed: CaptureRegion =
        serde_json::from_str(r#"{"x":0.0,"y":0.0,"w":1.0,"h":1.0}"#).unwrap();
    assert_eq!(parsed.confidence, 1.0);
    assert_eq!(parsed.source, "fallback");
}

proptest! {
    #[test]
    fn reflect101_stays_in_bounds(idx in -10_000isize..10_000, len in 1usize..500) {
        prop_assert!(reflect101(idx, len) < len);
    }

    #[test]
    fn capture_region_clamp_is_bounded_and_idempotent(
        x in -2.0f64..2.0,
        y in -2.0f64..2.0,
        w in -2.0f64..2.0,
        h in -2.0f64..2.0,
    ) {
        let r = CaptureRegion { x, y, w, h, confidence: 0.9, source: "tierA".into() };
        let c = r.clamp();
        prop_assert!((0.0..=1.0).contains(&c.x));
        prop_assert!((0.0..=1.0).contains(&c.y));
        prop_assert!(c.w >= 0.0 && c.x + c.w <= 1.0 + 1e-12);
        prop_assert!(c.h >= 0.0 && c.y + c.h <= 1.0 + 1e-12);
        prop_assert_eq!(c.clamp(), c);
    }

    #[test]
    fn iou_is_symmetric_and_unit_on_self(
        ax in 0.0f64..0.8, ay in 0.0f64..0.8, aw in 0.01f64..0.2, ah in 0.01f64..0.2,
        bx in 0.0f64..0.8, by in 0.0f64..0.8, bw in 0.01f64..0.2, bh in 0.01f64..0.2,
    ) {
        let a = CaptureRegion { x: ax, y: ay, w: aw, h: ah, confidence: 1.0, source: "fallback".into() };
        let b = CaptureRegion { x: bx, y: by, w: bw, h: bh, confidence: 1.0, source: "fallback".into() };
        let ab = iou(&a, &b);
        let ba = iou(&b, &a);
        prop_assert!((0.0..=1.0).contains(&ab));
        prop_assert!((ab - ba).abs() <= 1e-12);
        prop_assert!((iou(&a, &a) - 1.0).abs() <= 1e-12);
    }
}
