//! Layer 1 Golden Fixture differential test for PR 3-5b (`highlights::{scoring, selection}`)
//! PLUS full end-to-end parity verification of shared CLI/GUI `tests/fixtures/clip_plan_parity.json`.

use std::path::PathBuf;

use allaganeye_core::export::clips::{plan_highlight_clips, HighlightRef};
use allaganeye_core::highlights::scoring::{
    group_streaks, score_events, score_streak, to_highlights, ScoringEvent, ScoringWeights,
    SignalKind, DEFAULT_WEIGHTS, DEFAULT_WINDOW_SECONDS,
};
use allaganeye_core::highlights::selection::{
    highlight_payloads, highlights_from_events, load_highlights, rank_clips, sanitize_highlights,
};
use serde_json::{json, Value};

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures")
}

#[test]
fn highlights_matches_python_oracle() {
    let raw = std::fs::read_to_string(fixtures_dir().join("oracle/highlights_3_5b.json"))
        .expect("read oracle");
    let doc: Value = serde_json::from_str(&raw).expect("parse oracle");
    assert_eq!(doc["domain"], "highlights_3_5b");

    let events = doc["events"].as_array().unwrap();
    let matches = doc["matches"].as_array().unwrap();

    assert_eq!(
        Value::Array(highlight_payloads(events, DEFAULT_WINDOW_SECONDS).unwrap()),
        doc["payloads_default"]
    );
    assert_eq!(
        Value::Array(highlight_payloads(events, 3.0).unwrap()),
        doc["payloads_tight"]
    );

    // Extreme weight overflow-free normalization
    let one_ko = &group_streaks(
        &[ScoringEvent {
            kind: SignalKind::Ko,
            start: 1.0,
            end: 2.5,
            position: None,
            signal_id: String::new(),
            match_index: None,
        }],
        DEFAULT_WINDOW_SECONDS,
    )
    .unwrap()[0];
    let two_ko = &group_streaks(
        &[
            ScoringEvent {
                kind: SignalKind::Ko,
                start: 1.0,
                end: 2.5,
                position: None,
                signal_id: String::new(),
                match_index: None,
            },
            ScoringEvent {
                kind: SignalKind::Ko,
                start: 2.0,
                end: 3.5,
                position: None,
                signal_id: String::new(),
                match_index: None,
            },
        ],
        DEFAULT_WINDOW_SECONDS,
    )
    .unwrap()[0];
    let ext_w = ScoringWeights {
        ko: 1e308,
        saturation: 1e308,
        ..DEFAULT_WEIGHTS
    };
    let abs_w = ScoringWeights {
        assist: 1e308,
        ..DEFAULT_WEIGHTS
    };
    assert_eq!(
        score_streak(one_ko, DEFAULT_WINDOW_SECONDS, &ext_w).unwrap(),
        doc["extreme_scores"]["one_ko_1e308"].as_f64().unwrap()
    );
    assert_eq!(
        score_streak(two_ko, DEFAULT_WINDOW_SECONDS, &ext_w).unwrap(),
        doc["extreme_scores"]["two_ko_1e308"].as_f64().unwrap()
    );
    assert_eq!(
        score_streak(one_ko, DEFAULT_WINDOW_SECONDS, &DEFAULT_WEIGHTS).unwrap(),
        doc["extreme_scores"]["one_ko_default"].as_f64().unwrap()
    );
    assert_eq!(
        score_streak(one_ko, DEFAULT_WINDOW_SECONDS, &abs_w).unwrap(),
        doc["extreme_scores"]["one_ko_absent_assist_1e308"]
            .as_f64()
            .unwrap()
    );

    // Sanitizer
    assert_eq!(
        Value::Array(sanitize_highlights(&doc["raw_highlights_dirty"], Some(events))),
        doc["sanitized_highlights"]
    );

    // Full pipeline: highlights_from_events -> plan_highlight_clips -> rank_clips
    let hls = highlights_from_events(events, DEFAULT_WINDOW_SECONDS).unwrap();
    let refs: Vec<HighlightRef> = hls.iter().map(|h| h.to_highlight_ref()).collect();
    let plan = plan_highlight_clips(events, matches, Some(&refs), 5.0, 5.0, None).unwrap();
    let clips_wire = |p: &allaganeye_core::export::clips::ClipPlan| -> Value {
        Value::Array(
            p.clips
                .iter()
                .map(|c| {
                    json!({
                        "index": c.index,
                        "match_index": c.match_index,
                        "start": c.start,
                        "end": c.end,
                        "event_indexes": c.event_indexes,
                        "signal_ids": c.signal_ids,
                        "score": c.score,
                        "rank": c.rank,
                    })
                })
                .collect(),
        )
    };
    assert_eq!(clips_wire(&rank_clips(&plan, &hls, None).unwrap()), doc["ranked_all"]);
    assert_eq!(
        clips_wire(&rank_clips(&plan, &hls, Some(2)).unwrap()),
        doc["ranked_top2"]
    );

    // Direct ScoringEvent ranking
    let direct_scored = score_events(
        &[
            ScoringEvent {
                kind: SignalKind::Assist,
                start: 10.0,
                end: 11.5,
                position: None,
                signal_id: String::new(),
                match_index: None,
            },
            ScoringEvent {
                kind: SignalKind::Ko,
                start: 30.0,
                end: 31.5,
                position: None,
                signal_id: String::new(),
                match_index: None,
            },
            ScoringEvent {
                kind: SignalKind::Ko,
                start: 41.0,
                end: 42.5,
                position: None,
                signal_id: String::new(),
                match_index: None,
            },
        ],
        DEFAULT_WINDOW_SECONDS,
        &DEFAULT_WEIGHTS,
    )
    .unwrap();
    let direct_wire: Vec<Value> = to_highlights(&direct_scored)
        .into_iter()
        .map(|h| h.to_payload())
        .collect();
    assert_eq!(Value::Array(direct_wire), doc["direct_highlights"]);
}

#[test]
fn shared_clip_plan_parity_fixture_matches_gui_mirror_end_to_end() {
    let raw = std::fs::read_to_string(fixtures_dir().join("clip_plan_parity.json"))
        .expect("read clip_plan_parity.json");
    let data: Value = serde_json::from_str(&raw).expect("parse clip_plan_parity.json");
    let scenarios = data["scenarios"].as_array().unwrap();
    assert!(!scenarios.is_empty());

    for scenario in scenarios {
        let sname = scenario["name"].as_str().unwrap();
        let events = scenario["events"].as_array().unwrap();
        let matches = scenario["matches"].as_array().unwrap();
        let hl_payload = json!({ "highlights": scenario["highlights"] });
        let highlights = load_highlights(&hl_payload, Some(events))
            .unwrap_or_else(|| highlights_from_events(events, DEFAULT_WINDOW_SECONDS).unwrap());
        let refs: Vec<HighlightRef> = highlights.iter().map(|h| h.to_highlight_ref()).collect();

        for case in scenario["cases"].as_array().unwrap() {
            let cname = case["name"].as_str().unwrap();
            let top = case["top"].as_u64().map(|v| v as usize);
            let plan = plan_highlight_clips(
                events,
                matches,
                Some(&refs),
                case["pre"].as_f64().unwrap(),
                case["post"].as_f64().unwrap(),
                top,
            )
            .unwrap();
            let ranked = rank_clips(&plan, &highlights, None).unwrap();
            let actual: Vec<Value> = ranked
                .clips
                .iter()
                .map(|clip| {
                    json!({
                        "match_index": clip.match_index,
                        "start": clip.start,
                        "end": clip.end,
                        "event_indexes": clip.event_indexes,
                        "signal_ids": clip.signal_ids,
                        "score": clip.score,
                        "rank": clip.rank,
                        "excluded_events": clip.excluded_events.iter().map(|(p, t)| json!({
                            "position": p,
                            "timestamp": t,
                        })).collect::<Vec<_>>(),
                    })
                })
                .collect();
            assert_eq!(Value::Array(actual), case["expected"], "{sname}/{cname}");
        }
    }
}
