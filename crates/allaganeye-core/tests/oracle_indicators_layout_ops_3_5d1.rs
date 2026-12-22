//! Layer 1 Golden Oracle verification for PR 3-5d1
//! (`video::indicators::layout`, bundled templates, and `video::image_ops` OpenCV parity).

use std::path::Path;

use allaganeye_core::video::image_ops::{
    box_blur_f32, match_template_ccoeff_normed_f32, match_template_ccorr_f32, resize_area_f32,
    resize_area_u8,
};
use allaganeye_core::video::indicators::{
    band_crop_rect, bundled_templates, event_to_payload, group_detections, layout_from_bar_region,
    layout_from_payload, layout_to_payload, IndicatorEvent, IndicatorLayout,
};
use serde_json::Value;

fn load_fixture() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/oracle/indicators_layout_ops_3_5d1.json");
    let raw = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
    serde_json::from_str(&raw).expect("valid oracle JSON")
}

/// Minimal pure-Rust SHA-256 hex digest for bundled template byte verification (zero extra crates).
fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut msg = data.to_vec();
    let bit_len = (data.len() as u64) * 8;
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for block in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for (i, ch) in block.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*ch);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (dst, add) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *dst = dst.wrapping_add(add);
        }
    }
    h.iter().map(|v| format!("{v:08x}")).collect()
}

#[test]
fn oracle_bundled_templates_match_npz_byte_for_byte() {
    let fx = load_fixture();
    let tpls = bundled_templates();
    for (name, frame) in [
        ("anchor", &tpls.anchor),
        ("ko", &tpls.ko),
        ("assist", &tpls.assist),
    ] {
        let meta = &fx["templates"][name];
        assert_eq!(frame.width, meta["width"].as_u64().unwrap() as usize);
        assert_eq!(frame.height, meta["height"].as_u64().unwrap() as usize);
        assert_eq!(
            sha256_hex(&frame.data),
            meta["sha256"].as_str().unwrap(),
            "template={name} bytes diverged from indicators.npz"
        );
    }
}

#[test]
fn oracle_layout_band_crop_bar_events_and_grouping_match_python() {
    let fx = load_fixture();

    for case in fx["band_cases"].as_array().unwrap() {
        let fw = case["frame"][0].as_u64().unwrap() as usize;
        let fh = case["frame"][1].as_u64().unwrap() as usize;
        let lay = IndicatorLayout {
            scale: case["layout"]["scale"].as_f64().unwrap(),
            x: case["layout"]["x"].as_f64().unwrap(),
            y: case["layout"]["y"].as_f64().unwrap(),
            support: 5,
            confidence: 0.88,
            source: "anchor".into(),
        };
        let b = lay.text_band();
        assert!((b.x0 - case["band"]["x0"].as_f64().unwrap()).abs() < 1e-9);
        assert!((b.y0 - case["band"]["y0"].as_f64().unwrap()).abs() < 1e-9);
        assert!((b.x1 - case["band"]["x1"].as_f64().unwrap()).abs() < 1e-9);
        assert!((b.y1 - case["band"]["y1"].as_f64().unwrap()).abs() < 1e-9);

        let crop = band_crop_rect(&lay, fw, fh).unwrap();
        let exp_crop = case["crop"].as_array().unwrap();
        assert_eq!(
            crop,
            (
                exp_crop[0].as_u64().unwrap() as usize,
                exp_crop[1].as_u64().unwrap() as usize,
                exp_crop[2].as_u64().unwrap() as usize,
                exp_crop[3].as_u64().unwrap() as usize,
            )
        );

        let payload = layout_to_payload(&lay, fw, fh).unwrap();
        assert_eq!(payload, case["payload"]);
        let restored = layout_from_payload(&payload, fw, fh).unwrap();
        assert!((restored.x - lay.x).abs() < 1e-9);
        assert!((restored.y - lay.y).abs() < 1e-9);
        assert_eq!(restored.scale, lay.scale);
    }

    for case in fx["bar_cases"].as_array().unwrap() {
        let r = case["region"].as_array().unwrap();
        let lay = layout_from_bar_region(
            r[0].as_f64().unwrap(),
            r[1].as_f64().unwrap(),
            r[2].as_f64().unwrap(),
            r[3].as_f64().unwrap(),
        )
        .unwrap();
        let exp = &case["expected"];
        assert!((lay.scale - exp["scale"].as_f64().unwrap()).abs() < 1e-9);
        assert!((lay.x - exp["x"].as_f64().unwrap()).abs() < 1e-9);
        assert!((lay.y - exp["y"].as_f64().unwrap()).abs() < 1e-9);
        assert_eq!(lay.source, exp["source"].as_str().unwrap());
    }

    let p0 = event_to_payload(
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
    let p1 = event_to_payload(
        &IndicatorEvent {
            kind: "assist".into(),
            start: 1.2345,
            end: 2.3456,
            score: 0.12345,
            samples: 3,
        },
        None,
    )
    .unwrap();
    assert_eq!(p0, fx["event_payloads"][0]);
    assert_eq!(p1, fx["event_payloads"][1]);

    let dets = vec![
        (0.0, None, 0.2),
        (0.1, Some("assist".into()), 0.9),
        (0.2, Some("assist".into()), 0.95),
        (0.3, Some("assist".into()), 0.8),
        (0.4, None, 0.3),
        (0.6, Some("ko".into()), 0.7),
        (1.0, Some("ko".into()), 0.72),
        (1.1, Some("ko".into()), 0.81),
        (1.2, Some("assist".into()), 0.88),
        (1.3, Some("assist".into()), 0.91),
    ];
    let grouped = group_detections(dets, 0.25, 2);
    let exp_grouped = fx["grouped_events"].as_array().unwrap();
    assert_eq!(grouped.len(), exp_grouped.len());
    for (g, e) in grouped.iter().zip(exp_grouped.iter()) {
        assert_eq!(g.kind, e["kind"].as_str().unwrap());
        assert_eq!(g.samples, e["samples"].as_u64().unwrap() as usize);
        assert!((g.start - e["start"].as_f64().unwrap()).abs() < 1e-9);
        assert!((g.end - e["end"].as_f64().unwrap()).abs() < 1e-9);
        assert!((g.score - e["score"].as_f64().unwrap()).abs() < 1e-9);
    }
}

#[test]
fn oracle_image_ops_match_opencv() {
    let fx = load_fixture();
    let ops = &fx["image_ops"];
    let tpls = bundled_templates();
    let anchor = &tpls.anchor;

    // 1. box_blur_f32 (5x5, BORDER_REFLECT_101)
    let mut blur_in = Vec::with_capacity(8 * 12);
    for y in 0..8 {
        for x in 0..12 {
            blur_in.push(f32::from(anchor.data[y * anchor.width + x]));
        }
    }
    let blur_actual = box_blur_f32(&blur_in, 8, 12, 5);
    let blur_exp = ops["blur_5x5"].as_array().unwrap();
    assert_eq!(blur_actual.len(), blur_exp.len());
    for (a, e) in blur_actual.iter().zip(blur_exp.iter()) {
        assert!(
            (f64::from(*a) - e.as_f64().unwrap()).abs() < 1e-3,
            "blur mismatch: {a} vs {e}"
        );
    }

    // 2. resize_area_u8 / resize_area_f32
    let anchor_f32: Vec<f32> = anchor.data.iter().map(|&b| f32::from(b)).collect();
    for rc in ops["resize_cases"].as_array().unwrap() {
        let dw = rc["dst"][0].as_u64().unwrap() as usize;
        let dh = rc["dst"][1].as_u64().unwrap() as usize;
        let actual_u8 = resize_area_u8(&anchor.data, anchor.height, anchor.width, dh, dw);
        let exp_u8 = rc["u8"].as_array().unwrap();
        assert_eq!(actual_u8.len(), exp_u8.len());
        let max_u8_diff = actual_u8
            .iter()
            .zip(exp_u8.iter())
            .map(|(&a, e)| (i32::from(a) - e.as_i64().unwrap() as i32).abs())
            .max()
            .unwrap_or(0);
        assert!(max_u8_diff <= 1, "u8 resize max_diff={max_u8_diff}");

        let actual_f32 = resize_area_f32(&anchor_f32, anchor.height, anchor.width, dh, dw);
        let exp_f32 = rc["f32"].as_array().unwrap();
        let max_f32_diff = actual_f32
            .iter()
            .zip(exp_f32.iter())
            .map(|(&a, e)| (f64::from(a) - e.as_f64().unwrap()).abs())
            .fold(0.0f64, f64::max);
        assert!(max_f32_diff < 1e-3, "f32 resize max_diff={max_f32_diff}");
    }

    // 3. match_template_ccorr_f32 & match_template_ccoeff_normed_f32
    let img: Vec<f32> = ops["img_u8"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap() as f32)
        .collect();
    let mut tpl = Vec::with_capacity(10 * 14);
    for y in 0..10 {
        for x in 0..14 {
            tpl.push(f32::from(anchor.data[y * anchor.width + x]));
        }
    }
    let res_w = 40 - 14 + 1;
    let ccorr = match_template_ccorr_f32(&img, 32, 40, &tpl, 10, 14);
    let (ccorr_idx, &ccorr_max) = ccorr
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .unwrap();
    assert_eq!(
        vec![ccorr_idx / res_w, ccorr_idx % res_w],
        vec![
            ops["ccorr_peak"][0].as_u64().unwrap() as usize,
            ops["ccorr_peak"][1].as_u64().unwrap() as usize,
        ]
    );
    assert!((f64::from(ccorr_max) - ops["ccorr_val_at_peak"].as_f64().unwrap()).abs() < 1.0);

    let ccoeff = match_template_ccoeff_normed_f32(&img, 32, 40, &tpl, 10, 14);
    let (cc_idx, &cc_max) = ccoeff
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .unwrap();
    assert_eq!(
        vec![cc_idx / res_w, cc_idx % res_w],
        vec![
            ops["ccoeff_peak"][0].as_u64().unwrap() as usize,
            ops["ccoeff_peak"][1].as_u64().unwrap() as usize,
        ]
    );
    assert!((f64::from(cc_max) - ops["ccoeff_max"].as_f64().unwrap()).abs() < 1e-4);
}
