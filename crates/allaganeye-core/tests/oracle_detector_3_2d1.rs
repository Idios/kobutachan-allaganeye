use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::Path;
use std::sync::LazyLock;

use allaganeye_core::video::capture_region::CaptureRegion;
use allaganeye_core::video::detector::{
    build_cpu_chunk_args, flag_post_match_trailing, plan_cpu_chunks, plan_refine_timestamps,
    plan_trailing_probe_points, refine_blackout_regions,
};
use allaganeye_core::video::detector_alg::{DetectionStats, MatchBoundary};
use allaganeye_core::video::frame_source::SyntheticFrameSource;
use allaganeye_core::video::gpu_detector::chunk_decode_deadline_secs;
use allaganeye_core::video::scorebar_eval::{
    EMBLEM_POSITIONS, FRAME_SIZE, SCOREBAR_V2_PROBE_HEIGHT, SCOREBAR_V2_PROBE_WIDTH,
};
use serde_json::Value;

const HI_BYTES: usize = SCOREBAR_V2_PROBE_WIDTH * SCOREBAR_V2_PROBE_HEIGHT * 3;

static V2_TRUE_FRAME: LazyLock<Vec<u8>> = LazyLock::new(|| {
    let mut frame = vec![40u8; HI_BYTES];
    for &(_, x1, y1, x2, y2) in &EMBLEM_POSITIONS {
        for y in y1..y2 {
            for x in x1..x2 {
                let off = (y * SCOREBAR_V2_PROBE_WIDTH + x) * 3;
                if ((x - x1) / 2) % 2 == 0 {
                    frame[off] = 200;
                    frame[off + 1] = 30;
                    frame[off + 2] = 30;
                } else {
                    frame[off] = 0;
                    frame[off + 1] = 0;
                    frame[off + 2] = 0;
                }
            }
        }
    }
    frame
});

static V2_FALSE_FRAME: LazyLock<Vec<u8>> = LazyLock::new(|| vec![0u8; HI_BYTES]);

fn load_fixture() -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/oracle/detector_3_2d1.json"
    );
    let raw = std::fs::read_to_string(path).expect("read detector_3_2d1.json");
    serde_json::from_str(&raw).expect("parse detector_3_2d1.json")
}

fn assert_argv_matches(actual: &[OsString], expected: &[String], numeric_flags: &[&str]) {
    assert_eq!(actual.len(), expected.len(), "{actual:?} vs {expected:?}");
    for i in 0..actual.len() {
        let act = actual[i].to_str().unwrap();
        let exp = &expected[i];
        if i > 0 && numeric_flags.contains(&expected[i - 1].as_str()) {
            let a: f64 = act.parse().unwrap();
            let e: f64 = exp.parse().unwrap();
            assert!((a - e).abs() < 1e-9, "at {i}: {a} vs {e}");
        } else {
            assert_eq!(act, exp, "at {i}");
        }
    }
}

fn as_f64_vec(v: &Value) -> Vec<f64> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_f64().unwrap())
        .collect()
}

fn assert_f64_slice_eq(actual: &[f64], expected: &[f64]) {
    assert_eq!(actual.len(), expected.len(), "{actual:?} vs {expected:?}");
    for (a, e) in actual.iter().zip(expected) {
        assert!((a - e).abs() < 1e-9, "{a} vs {e}");
    }
}

fn ts_key(t: f64) -> u64 {
    if t == 0.0 {
        0.0_f64.to_bits()
    } else {
        t.to_bits()
    }
}

#[test]
fn oracle_cpu_chunk_cmds_and_plans_match_python() {
    let fixture = load_fixture();
    assert_eq!(fixture["schema_version"].as_u64(), Some(1));
    assert_eq!(fixture["domain"].as_str(), Some("detector_3_2d1"));

    for case in fixture["cpu_chunk_cmd_cases"].as_array().unwrap() {
        let start = case["chunk_start"].as_f64().unwrap();
        let end = case["chunk_end"].as_f64().unwrap();
        let interval = case["sample_interval"].as_f64().unwrap();
        let fps_num = case["fps_num"].as_u64().unwrap();
        let fps_den = case["fps_den"].as_u64().unwrap();
        let expected: Vec<String> = case["args"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_str().unwrap().to_string())
            .collect();
        let args = build_cpu_chunk_args(Path::new("test.mp4"), start, end, interval, fps_num, fps_den);
        assert_argv_matches(&args, &expected, &["-ss", "-t"]);
        assert_eq!(
            chunk_decode_deadline_secs(end - start),
            case["deadline"].as_u64().unwrap()
        );
    }

    for case in fixture["cpu_chunk_plan_cases"].as_array().unwrap() {
        let dur = case["duration"].as_f64().unwrap();
        let interval = case["sample_interval"].as_f64().unwrap();
        let cpu = case["cpu_count"].as_u64().unwrap() as usize;
        let plan = plan_cpu_chunks(dur, interval, cpu).unwrap();
        let exp_chunks = case["chunks"].as_array().unwrap();
        assert_eq!(plan.chunks.len(), exp_chunks.len());
        for (act, exp) in plan.chunks.iter().zip(exp_chunks) {
            assert!((act.chunk_start - exp["chunk_start"].as_f64().unwrap()).abs() < 1e-12);
            assert!((act.chunk_end - exp["chunk_end"].as_f64().unwrap()).abs() < 1e-12);
            assert_eq!(act.is_tail, exp["is_tail"].as_bool().unwrap());
            assert_f64_slice_eq(&act.chunk_timestamps, &as_f64_vec(&exp["chunk_timestamps"]));
        }
    }
}

#[test]
fn oracle_refine_and_trailing_flag_match_python() {
    let fixture = load_fixture();

    for case in fixture["refine_probe_cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let regions: Vec<(f64, f64)> = case["regions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                let v = as_f64_vec(r);
                (v[0], v[1])
            })
            .collect();
        let dur = case["duration"].as_f64().unwrap();
        let exp_probes = as_f64_vec(&case["probed_timestamps"]);
        assert_f64_slice_eq(&plan_refine_timestamps(&regions, dur), &exp_probes);

        let windows: Vec<(f64, f64)> = case["dark_windows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|w| {
                let v = as_f64_vec(w);
                (v[0], v[1])
            })
            .collect();
        let src = SyntheticFrameSource::new().with_gray(move |t| {
            let dark = windows.iter().any(|&(lo, hi)| t >= lo && t <= hi);
            Ok(Some(vec![if dark { 5u8 } else { 100u8 }; FRAME_SIZE]))
        });
        let refined = refine_blackout_regions(
            &src,
            &regions,
            15.0,
            dur,
            Some(1),
            &CaptureRegion::full_frame(),
            None::<&mut fn(usize, usize)>,
        );
        let exp_refined: Vec<(f64, f64)> = case["refined_regions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                let v = as_f64_vec(r);
                (v[0], v[1])
            })
            .collect();
        assert_eq!(refined, exp_refined, "refine case {name}");
    }

    for case in fixture["trailing_flag_cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let segs: Vec<MatchBoundary> = serde_json::from_value(case["segments"].clone()).unwrap();
        let exp_segs: Vec<MatchBoundary> =
            serde_json::from_value(case["out_segments"].clone()).unwrap();
        let dur = case["duration"].as_f64().unwrap();
        let min_match = case["min_match_duration"].as_f64().unwrap();
        let exp_pts = as_f64_vec(&case["probe_points"]);
        let replies: Vec<Option<bool>> = case["probe_replies"]
            .as_array()
            .unwrap()
            .iter()
            .map(Value::as_bool)
            .collect();

        if let Some(last) = segs.last() {
            if last.match_type == "unknown" && (last.end - dur).abs() < 1.0 && segs.len() >= 2 {
                let planned = plan_trailing_probe_points(last.start, last.end, min_match);
                assert_f64_slice_eq(&planned[..exp_pts.len()], &exp_pts);
                let mut map: BTreeMap<u64, Option<bool>> = BTreeMap::new();
                for (&t, &r) in exp_pts.iter().zip(&replies) {
                    map.insert(ts_key(t), r);
                }
                let src = SyntheticFrameSource::new().with_rgb_hires(move |t| {
                    match map.get(&ts_key(t)).copied().flatten() {
                        Some(true) => Ok(Some(V2_TRUE_FRAME.clone())),
                        Some(false) => Ok(Some(V2_FALSE_FRAME.clone())),
                        None => Ok(None),
                    }
                });
                let mut stats = DetectionStats::default();
                let out = flag_post_match_trailing(segs, &src, dur, min_match, Some(&mut stats));
                assert_eq!(out, exp_segs, "trailing case {name}");
                let exp_drops: BTreeMap<String, usize> =
                    serde_json::from_value(case["filter_drops"].clone()).unwrap();
                let act_drops = stats.filter_drops.unwrap_or_default();
                assert_eq!(act_drops, exp_drops, "drops case {name}");
                continue;
            }
        }
        let src = SyntheticFrameSource::new();
        let mut stats = DetectionStats::default();
        let out = flag_post_match_trailing(segs, &src, dur, min_match, Some(&mut stats));
        assert_eq!(out, exp_segs, "trailing case {name}");
        assert!(stats.filter_drops.is_none(), "drops case {name}");
    }
}
