//! Layer 1 Golden Fixture differential test for PR 3-5a (`export::clips`),
//! plus direct parity against shared CLI/GUI fixtures (`clip_normal_plan_parity.json` & `clip_rounding_parity.json`).

use std::path::PathBuf;

use allaganeye_core::export::clips::{
    clip_type_label, filter_clips, plan_clips, plan_highlight_clips, ClipPlan, HighlightRef,
};
use serde_json::{json, Value};

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures")
}

fn plan_to_json(plan: &ClipPlan) -> Value {
    json!({
        "outside_events": plan.outside_events,
        "merged_events": plan.merged_events,
        "clips": plan.clips.iter().map(|c| json!({
            "index": c.index,
            "match_index": c.match_index,
            "start": c.start,
            "end": c.end,
            "signal_ids": c.signal_ids,
            "event_indexes": c.event_indexes,
            "type_label": c.type_label(),
            "excluded_events": c.excluded_events.iter().map(|(p, t)| json!([p, t])).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
    })
}

#[test]
fn export_clips_matches_python_oracle() {
    let raw = std::fs::read_to_string(fixtures_dir().join("oracle/export_clips_3_5a.json"))
        .expect("read oracle");
    let doc: Value = serde_json::from_str(&raw).expect("parse oracle");
    assert_eq!(doc["domain"], "export_clips_3_5a");

    for case in doc["clip_type_label"].as_array().unwrap() {
        let sigs: Vec<&str> = case["signal_ids"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(clip_type_label(&sigs), case["label"].as_str().unwrap());
    }

    let np = &doc["normal_plan"];
    let events = np["events"].as_array().unwrap();
    let matches = np["matches"].as_array().unwrap();
    let plan = plan_clips(
        events,
        matches,
        np["pre"].as_f64().unwrap(),
        np["post"].as_f64().unwrap(),
        np["gap"].as_f64().unwrap(),
    );
    assert_eq!(plan_to_json(&plan), np["expected"]);

    let filter_ids: Vec<usize> = np["filtered_indexes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap() as usize)
        .collect();
    let filtered = filter_clips(&plan, &filter_ids);
    assert_eq!(plan_to_json(&filtered), np["expected_filtered"]);

    let hp = &doc["highlight_plan"];
    let h_events = hp["events"].as_array().unwrap();
    let h_matches = hp["matches"].as_array().unwrap();
    let h_refs: Vec<HighlightRef> = hp["highlights"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| HighlightRef {
            event_positions: h["event_positions"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_u64().unwrap() as usize)
                .collect(),
            score: h["score"].as_f64().unwrap(),
        })
        .collect();
    let hl_all = plan_highlight_clips(
        h_events,
        h_matches,
        Some(&h_refs),
        hp["pre"].as_f64().unwrap(),
        hp["post"].as_f64().unwrap(),
        None,
    )
    .unwrap();
    assert_eq!(plan_to_json(&hl_all), hp["expected_all"]);

    let hl_top2 = plan_highlight_clips(
        h_events,
        h_matches,
        Some(&h_refs),
        hp["pre"].as_f64().unwrap(),
        hp["post"].as_f64().unwrap(),
        Some(2),
    )
    .unwrap();
    assert_eq!(plan_to_json(&hl_top2), hp["expected_top2"]);
}

#[test]
fn normal_plan_and_rounding_parity_fixtures_match_gui_mirror() {
    let normal_raw =
        std::fs::read_to_string(fixtures_dir().join("clip_normal_plan_parity.json"))
            .expect("read clip_normal_plan_parity");
    let normal_doc: Value = serde_json::from_str(&normal_raw).unwrap();
    for scenario in normal_doc["scenarios"].as_array().unwrap() {
        let sname = scenario["name"].as_str().unwrap();
        let events = scenario["events"].as_array().unwrap();
        let matches = scenario["matches"].as_array().unwrap();
        for case in scenario["cases"].as_array().unwrap() {
            let cname = case["name"].as_str().unwrap();
            let plan = plan_clips(
                events,
                matches,
                case["pre"].as_f64().unwrap(),
                case["post"].as_f64().unwrap(),
                case["gap"].as_f64().unwrap(),
            );
            let mut actual: Vec<Value> = Vec::new();
            for clip in &plan.clips {
                for &pos in &clip.event_indexes {
                    actual.push(json!({
                        "position": pos,
                        "start": clip.start,
                        "end": clip.end,
                        "bundled": clip.event_indexes.len(),
                    }));
                }
            }
            actual.sort_by_key(|v| v["position"].as_u64().unwrap());
            assert_eq!(Value::Array(actual), case["expected"], "{sname}/{cname}");
        }
    }

    // Banker's rounding parity (e.g. 100.125 -> 100.12)
    let round_raw =
        std::fs::read_to_string(fixtures_dir().join("clip_rounding_parity.json"))
            .expect("read clip_rounding_parity");
    let round_doc: Value = serde_json::from_str(&round_raw).unwrap();
    let r_events = round_doc["events"].as_array().unwrap();
    let r_matches = round_doc["matches"].as_array().unwrap();
    for case in round_doc["cases"].as_array().unwrap() {
        let cname = case["name"].as_str().unwrap();
        let top = case["top"].as_u64().map(|v| v as usize);
        let plan = plan_highlight_clips(
            r_events,
            r_matches,
            Some(&[]),
            case["pre"].as_f64().unwrap(),
            case["post"].as_f64().unwrap(),
            top,
        )
        .unwrap();
        let actual: Vec<Value> = plan
            .clips
            .iter()
            .enumerate()
            .map(|(i, c)| {
                json!({
                    "match_index": c.match_index,
                    "start": c.start,
                    "end": c.end,
                    "event_indexes": c.event_indexes,
                    "signal_ids": c.signal_ids,
                    "score": 0.0,
                    "rank": i + 1,
                })
            })
            .collect();
        assert_eq!(Value::Array(actual), case["expected"], "{cname}");
    }
}
