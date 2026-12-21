use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock, Mutex};

use allaganeye_core::video::capture_region::ScorebarLocalization;
use allaganeye_core::video::detector_alg::DetectionStats;
use allaganeye_core::video::frame_source::SyntheticFrameSource;
use allaganeye_core::video::probe_state::PresenceState;
use allaganeye_core::video::scorebar::{
    classify_blackout, classify_flank_timestamps, filter_blackouts_with_scorebar,
    merge_boundary_pairs, merge_gap_probe_points, reprobe_flank_timestamps,
    resolve_workers_with_cpu, ScorebarFilterOptions,
};
use allaganeye_core::video::scorebar_eval::{
    EMBLEM_POSITIONS, SAMPLE_WIDTH, SCOREBAR_V2_PROBE_HEIGHT, SCOREBAR_V2_PROBE_WIDTH,
};
use serde_json::Value;

const HI_BYTES: usize = SCOREBAR_V2_PROBE_WIDTH * SCOREBAR_V2_PROBE_HEIGHT * 3;

static V2_TRUE_FRAME: LazyLock<Vec<u8>> = LazyLock::new(|| {
    let mut frame = vec![40u8; HI_BYTES];
    for &(_, x1, y1, x2, y2) in &EMBLEM_POSITIONS {
        for y in y1..y2 {
            for x in x1..x2 {
                let block = ((x - x1) / 2) % 2;
                let off = (y * SCOREBAR_V2_PROBE_WIDTH + x) * 3;
                if block == 0 {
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

fn ts_key(t: f64) -> u64 {
    if t == 0.0 {
        0.0_f64.to_bits()
    } else {
        t.to_bits()
    }
}

fn load_fixture() -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/oracle/scorebar_3_2c2.json"
    );
    let raw = std::fs::read_to_string(path).expect("read scorebar_3_2c2.json");
    serde_json::from_str(&raw).expect("parse scorebar_3_2c2.json")
}

fn as_f64_vec(v: &Value) -> Vec<f64> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_f64().unwrap())
        .collect()
}

fn assert_ts_eq(actual: &[f64], expected: &[f64]) {
    assert_eq!(actual.len(), expected.len(), "ts len: {actual:?} vs {expected:?}");
    for (a, e) in actual.iter().zip(expected) {
        assert!((a - e).abs() < 1e-9, "ts mismatch: {a} vs {e}");
    }
}

fn parse_presence(s: &str) -> PresenceState {
    match s {
        "present" => PresenceState::Present,
        "absent" => PresenceState::Absent,
        _ => PresenceState::Unknown,
    }
}

#[test]
fn oracle_resolve_workers_and_classify_obs_match_python() {
    let fixture = load_fixture();
    assert_eq!(fixture["schema_version"].as_u64(), Some(1));
    assert_eq!(fixture["domain"].as_str(), Some("scorebar_3_2c2"));

    for case in fixture["resolve_workers_cases"].as_array().unwrap() {
        let workers = case["workers"].as_u64().map(|v| v as usize);
        let cpu = case["cpu_count"].as_u64().map_or(0, |v| v as usize);
        let expected = case["expected"].as_u64().unwrap() as usize;
        assert_eq!(resolve_workers_with_cpu(workers, cpu), expected);
    }

    for case in fixture["classify_obs_cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let region_arr = as_f64_vec(&case["region"]);
        let region = (region_arr[0], region_arr[1]);
        let duration = case["duration"].as_f64().unwrap();
        let batches: Vec<Vec<f64>> = case["probed_timestamp_batches"]
            .as_array()
            .unwrap()
            .iter()
            .map(as_f64_vec)
            .collect();

        let (pre_ts, post_ts) = classify_flank_timestamps(region, duration);
        assert_ts_eq(&pre_ts, &batches[0]);
        assert_ts_eq(&post_ts, &batches[1]);
        if batches.len() > 2 {
            let (pre_re, post_re) = reprobe_flank_timestamps(region, duration, &pre_ts, &post_ts);
            let mut expected_extra = Vec::new();
            if !pre_re.is_empty() {
                expected_extra.push(pre_re);
            }
            if !post_re.is_empty() {
                expected_extra.push(post_re);
            }
            assert_eq!(batches.len() - 2, expected_extra.len(), "case {name}");
            for (act, exp) in batches[2..].iter().zip(&expected_extra) {
                assert_ts_eq(act, exp);
            }
        }

        let mut hi_map: BTreeMap<u64, Option<bool>> = BTreeMap::new();
        let mut lo_map: BTreeMap<u64, Option<u8>> = BTreeMap::new();
        for (batch, rep) in batches.iter().zip(case["replies"].as_array().unwrap()) {
            let is_static = rep["static"].as_bool().unwrap();
            for (idx, (&t, score_v)) in batch
                .iter()
                .zip(rep["scores"].as_array().unwrap())
                .enumerate()
            {
                let sc = score_v.as_bool();
                hi_map.insert(ts_key(t), sc);
                let byte = sc.map(|_| if is_static { 50u8 } else { ((idx * 10) % 256) as u8 });
                lo_map.insert(ts_key(t), byte);
            }
        }
        let src = SyntheticFrameSource::new()
            .with_rgb_hires(move |t| match hi_map.get(&ts_key(t)).copied().flatten() {
                Some(true) => Ok(Some(V2_TRUE_FRAME.clone())),
                Some(false) => Ok(Some(V2_FALSE_FRAME.clone())),
                None => Ok(None),
            })
            .with_rgb_lowres(move |t, h| match lo_map.get(&ts_key(t)).copied().flatten() {
                Some(val) => Ok(Some(vec![val; SAMPLE_WIDTH * h * 3])),
                None => Ok(None),
            });
        let mut opts = ScorebarFilterOptions::new(duration, 180);
        opts.workers = Some(1);
        let label = classify_blackout(&src, region, &opts);
        assert_eq!(label, case["classification"].as_str().unwrap(), "case {name}");
    }
}

#[test]
fn oracle_classify_localize_and_filter_merge_match_python() {
    let fixture = load_fixture();

    for case in fixture["classify_localize_cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let region_arr = as_f64_vec(&case["region"]);
        let region = (region_arr[0], region_arr[1]);
        let duration = case["duration"].as_f64().unwrap();
        let batches: Vec<Vec<f64>> = case["probed_timestamp_batches"]
            .as_array()
            .unwrap()
            .iter()
            .map(as_f64_vec)
            .collect();

        let mut state_map: BTreeMap<u64, PresenceState> = BTreeMap::new();
        for (batch, rep) in batches.iter().zip(case["replies"].as_array().unwrap()) {
            for (&t, sv) in batch.iter().zip(rep.as_array().unwrap()) {
                state_map.insert(ts_key(t), parse_presence(sv.as_str().unwrap()));
            }
        }
        let loc_hook = move |raw: &[u8], _anchor: Option<&ScorebarLocalization>| {
            let key = u64::from_le_bytes(raw[..8].try_into().unwrap());
            *state_map.get(&key).unwrap_or(&PresenceState::Unknown)
        };
        let src = SyntheticFrameSource::new().with_rgb_hires(|t| {
            let mut buf = vec![0u8; 8];
            buf.copy_from_slice(&ts_key(t).to_le_bytes());
            Ok(Some(buf))
        });
        let mut opts = ScorebarFilterOptions::new(duration, 180);
        opts.workers = Some(1);
        opts.localize = true;
        opts.localizer = Some(&loc_hook);
        assert_eq!(
            classify_blackout(&src, region, &opts),
            case["classification"].as_str().unwrap(),
            "case {name}"
        );
    }

    for case in fixture["filter_and_merge_cases"].as_array().unwrap() {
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
        let duration = case["duration"].as_f64().unwrap();
        let localize = case["localize"].as_bool().unwrap();
        let anchored = case["anchored"].as_bool().unwrap();
        let anchor = ScorebarLocalization {
            x_left: 600,
            x_right: 1300,
            y_top: 0,
            y_bottom: 45,
            confidence: 1.0,
        };
        let labels: Vec<String> = case["classify_labels"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_str().unwrap().to_string())
            .collect();
        let exp_regions: Vec<(f64, f64)> = case["out_regions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                let v = as_f64_vec(r);
                (v[0], v[1])
            })
            .collect();
        let exp_cls: Vec<String> = case["out_classifications"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_str().unwrap().to_string())
            .collect();
        let merge_batches: Vec<Vec<f64>> = case["merge_probe_points"]
            .as_array()
            .unwrap()
            .iter()
            .map(as_f64_vec)
            .collect();

        if !merge_batches.is_empty() {
            let mut probe_map: BTreeMap<u64, Value> = BTreeMap::new();
            for (batch, vals) in merge_batches
                .iter()
                .zip(case["merge_probes"].as_array().unwrap())
            {
                assert_ts_eq(&merge_gap_probe_points(regions[0].1, regions[1].0), batch);
                for (&t, v) in batch.iter().zip(vals.as_array().unwrap()) {
                    probe_map.insert(ts_key(t), v.clone());
                }
            }
            let probe_map_arc = Arc::new(Mutex::new(probe_map));
            let pm1 = Arc::clone(&probe_map_arc);
            let pm2 = Arc::clone(&probe_map_arc);
            let loc_hook = move |raw: &[u8], _a: Option<&ScorebarLocalization>| {
                let key = u64::from_le_bytes(raw[..8].try_into().unwrap());
                let guard = pm1.lock().unwrap();
                match guard.get(&key).and_then(Value::as_str) {
                    Some(s) => parse_presence(s),
                    None => PresenceState::Unknown,
                }
            };
            let src = SyntheticFrameSource::new().with_rgb_hires(move |t| {
                if localize {
                    let mut buf = vec![0u8; 8];
                    buf.copy_from_slice(&ts_key(t).to_le_bytes());
                    return Ok(Some(buf));
                }
                match pm2.lock().unwrap().get(&ts_key(t)).and_then(Value::as_bool) {
                    Some(true) => Ok(Some(V2_TRUE_FRAME.clone())),
                    Some(false) => Ok(Some(V2_FALSE_FRAME.clone())),
                    None => Ok(None),
                }
            });
            let mut opts = ScorebarFilterOptions::new(duration, 180);
            opts.workers = Some(1);
            opts.localize = localize;
            if anchored {
                opts.anchor = Some(&anchor);
            }
            if localize {
                opts.localizer = Some(&loc_hook);
            }
            let (act_r, act_c) = merge_boundary_pairs(&src, regions, labels, &opts);
            assert_eq!(act_r, exp_regions, "merge case {name}");
            assert_eq!(act_c, exp_cls, "merge case {name}");
        } else {
            use std::sync::atomic::{AtomicUsize, Ordering};
            let cur_region = Arc::new(AtomicUsize::new(0));
            let cr_hi = Arc::clone(&cur_region);
            let cr_lo = Arc::clone(&cur_region);
            let cr_cb = Arc::clone(&cur_region);
            let lbls_arc = Arc::new(labels.clone());
            let lh_hi = Arc::clone(&lbls_arc);
            let lh_lo = Arc::clone(&lbls_arc);
            let label_to_score = |lbl: &str| match lbl {
                "in_match" => Some(true),
                "match_boundary" => Some(true),
                "non_fl" => Some(false),
                _ => None,
            };
            let loc_hook = move |raw: &[u8], _a: Option<&ScorebarLocalization>| match raw[0] {
                1 => PresenceState::Present,
                2 => PresenceState::Absent,
                _ => PresenceState::Unknown,
            };
            let src = SyntheticFrameSource::new()
                .with_rgb_hires(move |_t| {
                    let lbl = lh_hi[cr_hi.load(Ordering::SeqCst)].as_str();
                    if localize {
                        let tag = match lbl {
                            "in_match" | "match_boundary" => 1u8,
                            "non_fl" => 2u8,
                            _ => 0u8,
                        };
                        return Ok(Some(vec![tag; 8]));
                    }
                    match label_to_score(lbl) {
                        Some(true) => Ok(Some(V2_TRUE_FRAME.clone())),
                        Some(false) => Ok(Some(V2_FALSE_FRAME.clone())),
                        None => Ok(None),
                    }
                })
                .with_rgb_lowres(move |t, h| {
                    let lbl = lh_lo[cr_lo.load(Ordering::SeqCst)].as_str();
                    match label_to_score(lbl) {
                        Some(_) => Ok(Some(vec![((t as usize * 7) % 256) as u8; SAMPLE_WIDTH * h * 3])),
                        None => Ok(None),
                    }
                });
            let mut opts = ScorebarFilterOptions::new(duration, 180);
            opts.workers = Some(1);
            opts.localize = localize;
            if anchored {
                opts.anchor = Some(&anchor);
            }
            if localize {
                opts.localizer = Some(&loc_hook);
            }
            let mut stats = DetectionStats::default();
            let mut advance_cb = |_d: usize, _t: usize| {
                cr_cb.fetch_add(1, Ordering::SeqCst);
            };
            let (act_r, act_c) = filter_blackouts_with_scorebar(
                &src,
                &regions,
                &opts,
                Some(&mut stats),
                Some(&mut advance_cb),
            );
            assert_eq!(act_r, exp_regions, "filter case {name}");
            assert_eq!(act_c, exp_cls, "filter case {name}");
            let st = &case["stats"];
            assert_eq!(
                stats.scorebar_match_boundary,
                st["scorebar_match_boundary"].as_u64().map(|v| v as usize)
            );
            assert_eq!(
                stats.scorebar_in_match,
                st["scorebar_in_match"].as_u64().map(|v| v as usize)
            );
            assert_eq!(
                stats.scorebar_non_fl,
                st["scorebar_non_fl"].as_u64().map(|v| v as usize)
            );
            assert_eq!(
                stats.scorebar_unknown,
                st["scorebar_unknown"].as_u64().map(|v| v as usize)
            );
            assert_eq!(stats.audio_promotions, Some(0));
        }
    }
}
