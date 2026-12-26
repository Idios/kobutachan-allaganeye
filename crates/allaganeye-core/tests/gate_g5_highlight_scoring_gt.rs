//! L6 streak scoring GT gate (port of `tests/test_highlight_scoring_gt.py`, `#1049`).
//!
//! Reads JSON indicator GT fixtures (`tests/fixtures/indicators_gt/*.json`) and the
//! adjudicated scoring GT (`tests/fixtures/highlights_gt/scoring_gt.json`) with no video I/O,
//! so every test in this file runs on every PR in the default `cargo nextest` suite.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use allaganeye_core::highlights::scoring::{
    group_streaks, score_events, ScoringEvent, SignalKind, DEFAULT_WEIGHTS, DEFAULT_WINDOW_SECONDS,
};
use serde_json::{json, Value};

const WINDOWS: [f64; 3] = [10.0, 15.0, 20.0];
const TIERS: [i64; 3] = [1, 2, 3];
const STRONG_TIER: f64 = 3.0;
const BASELINE_RHO: f64 = 0.231;
const RHO_TOLERANCE: f64 = 0.02;
const TOP_N: usize = 10;

type EventKey = (SignalKind, i64);

#[derive(Debug, Clone)]
struct GtGroup {
    tier: Option<i64>,
    events: Vec<EventKey>,
}

#[derive(Debug, Clone)]
struct GtCase {
    label: String,
    #[allow(dead_code)]
    source: String,
    groups: Vec<GtGroup>,
}

#[derive(Debug, Clone)]
struct ScoringGt {
    reference_window: f64,
    #[allow(dead_code)]
    provenance: String,
    cases: Vec<GtCase>,
}

impl ScoringGt {
    fn group_count(&self) -> usize {
        self.cases.iter().map(|c| c.groups.len()).sum()
    }

    fn pending_groups(&self) -> usize {
        self.cases
            .iter()
            .flat_map(|c| c.groups.iter())
            .filter(|g| g.tier.is_none())
            .count()
    }

    fn adjudicated(&self) -> bool {
        self.pending_groups() == 0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Aggregate {
    Max,
    Mean,
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

fn indicator_gt_dir() -> PathBuf {
    repo_root().join("tests/fixtures/indicators_gt")
}

fn gt_file() -> PathBuf {
    repo_root().join("tests/fixtures/highlights_gt/scoring_gt.json")
}

fn round6_micros(x: f64) -> i64 {
    (x * 1_000_000.0).round() as i64
}

fn round6_f64(x: f64) -> f64 {
    (x * 1_000_000.0).round() / 1_000_000.0
}

fn event_key(ev: &ScoringEvent) -> EventKey {
    (ev.kind, round6_micros(ev.start))
}

fn parse_kind(raw: &Value, ctx: &str) -> SignalKind {
    match raw.as_str() {
        Some("ko") => SignalKind::Ko,
        Some("assist") => SignalKind::Assist,
        other => panic!("{ctx}: unsupported kind {other:?}"),
    }
}

fn parse_non_neg_finite(raw: &Value, ctx: &str) -> f64 {
    assert!(!raw.is_boolean(), "{ctx}: must be a number, got bool");
    let v = raw
        .as_f64()
        .unwrap_or_else(|| panic!("{ctx}: must be a number, got {raw:?}"));
    assert!(
        v.is_finite() && v >= 0.0,
        "{ctx}: must be finite and >= 0, got {v}"
    );
    v
}

fn load_case_events(path: &Path) -> (String, Vec<ScoringEvent>) {
    let text = fs::read_to_string(path).unwrap();
    let payload: Value = serde_json::from_str(&text).unwrap();
    let name = path.file_name().unwrap().to_string_lossy();
    let raw_events = payload["events"]
        .as_array()
        .filter(|a| !a.is_empty())
        .unwrap_or_else(|| panic!("{name}: events must be a non-empty list"));
    let mut events = Vec::with_capacity(raw_events.len());
    let mut seen = BTreeSet::new();
    for (i, raw) in raw_events.iter().enumerate() {
        let kind = parse_kind(&raw["kind"], &format!("{name}: events[{i}]"));
        let start = parse_non_neg_finite(&raw["start"], &format!("{name}: events[{i}].start"));
        let key = (kind, round6_micros(start));
        assert!(seen.insert(key), "{name}: duplicate event {key:?}");
        events.push(ScoringEvent {
            kind,
            start,
            end: start,
            position: None,
            signal_id: String::new(),
            match_index: None,
        });
    }
    let label = payload["label"]
        .as_str()
        .unwrap_or_else(|| panic!("{name}: label must be a string"))
        .to_string();
    (label, events)
}

fn case_events() -> BTreeMap<String, Vec<ScoringEvent>> {
    let mut files: Vec<PathBuf> = fs::read_dir(indicator_gt_dir())
        .unwrap()
        .filter_map(|e| e.ok().map(|x| x.path()))
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("json"))
        .collect();
    files.sort();
    assert!(!files.is_empty(), "no indicator GT fixtures found");
    let mut cases = BTreeMap::new();
    for path in files {
        let (label, events) = load_case_events(&path);
        cases.insert(label, events);
    }
    cases
}

fn worksheet(window: f64) -> String {
    let mut lines = vec![
        format!("参照窓 {window} 秒のストリーク一覧（tier 列を 1=弱 / 2=中 / 3=強 で埋める）"),
        String::new(),
        "| case | start (s) | size | ko | assist | span (s) | tier |".to_string(),
        "| --- | --- | --- | --- | --- | --- | --- |".to_string(),
    ];
    for (label, events) in case_events() {
        let mut groups = group_streaks(&events, window).unwrap();
        groups.sort_by(|a, b| a.start().total_cmp(&b.start()));
        for streak in groups {
            lines.push(format!(
                "| {} | {:.2} | {} | {} | {} | {:.2} |  |",
                label,
                streak.start(),
                streak.size(),
                streak.ko_count(),
                streak.assist_count(),
                streak.span_seconds(),
            ));
        }
    }
    lines.join("\n")
}

fn load_gt(path: &Path) -> ScoringGt {
    let text = fs::read_to_string(path).unwrap();
    let payload: Value = serde_json::from_str(&text).unwrap();

    let ref_val = &payload["reference_window_seconds"];
    assert!(!ref_val.is_boolean(), "reference_window_seconds must be a number");
    let reference = ref_val
        .as_f64()
        .expect("reference_window_seconds must be a number");
    assert!(
        reference.is_finite() && reference > 0.0,
        "reference_window_seconds must be finite and > 0"
    );
    assert_eq!(
        reference, WINDOWS[0],
        "reference_window_seconds must be {} (got {reference})",
        WINDOWS[0]
    );

    let raw_cases = payload["cases"]
        .as_array()
        .filter(|a| !a.is_empty())
        .expect("cases must be a non-empty list");

    let mut cases = Vec::with_capacity(raw_cases.len());
    let mut seen_labels = BTreeSet::new();
    for (ci, raw_case) in raw_cases.iter().enumerate() {
        let label = raw_case["label"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| panic!("cases[{ci}].label must be a non-empty string"))
            .to_string();
        assert!(seen_labels.insert(label.clone()), "duplicate case label {label:?}");
        let source = raw_case["source"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| panic!("cases[{ci}].source must be a non-empty string"))
            .to_string();
        let raw_groups = raw_case["groups"]
            .as_array()
            .filter(|a| !a.is_empty())
            .unwrap_or_else(|| panic!("{label}: groups must be a non-empty list"));
        let mut groups = Vec::with_capacity(raw_groups.len());
        for (gi, raw_group) in raw_groups.iter().enumerate() {
            let tier = if raw_group["tier"].is_null() {
                None
            } else {
                assert!(
                    !raw_group["tier"].is_boolean(),
                    "{label}: groups[{gi}].tier must be int or null"
                );
                let t = raw_group["tier"]
                    .as_i64()
                    .unwrap_or_else(|| panic!("{label}: groups[{gi}].tier must be int"));
                assert!(
                    TIERS.contains(&t),
                    "{label}: groups[{gi}].tier must be in {TIERS:?}"
                );
                Some(t)
            };
            let raw_events = raw_group["events"]
                .as_array()
                .filter(|a| !a.is_empty())
                .unwrap_or_else(|| panic!("{label}: groups[{gi}].events must be non-empty"));
            let mut events = Vec::with_capacity(raw_events.len());
            let mut uniq = BTreeSet::new();
            for (ei, raw_ev) in raw_events.iter().enumerate() {
                let kind = parse_kind(&raw_ev["kind"], &format!("{label}: groups[{gi}].events[{ei}]"));
                assert!(!raw_ev["start"].is_boolean());
                let start = raw_ev["start"]
                    .as_f64()
                    .unwrap_or_else(|| panic!("{label}: groups[{gi}].events[{ei}].start must be number"));
                let key = (kind, round6_micros(start));
                assert!(uniq.insert(key), "{label}: groups[{gi}] has duplicate events");
                events.push(key);
            }
            groups.push(GtGroup { tier, events });
        }
        cases.push(GtCase {
            label,
            source,
            groups,
        });
    }

    let known = case_events();
    for case in &cases {
        let actual_events = known
            .get(&case.label)
            .unwrap_or_else(|| panic!("case {:?} has no indicator GT fixture", case.label));
        let listed: BTreeSet<EventKey> = case
            .groups
            .iter()
            .flat_map(|g| g.events.iter().copied())
            .collect();
        let actual: BTreeSet<EventKey> = actual_events.iter().map(event_key).collect();
        assert_eq!(
            listed, actual,
            "{}: group events do not match the indicator GT",
            case.label
        );
    }

    ScoringGt {
        reference_window: reference,
        provenance: payload["provenance"].as_str().unwrap_or("").to_string(),
        cases,
    }
}

fn ranks(values: &[f64]) -> Vec<f64> {
    let mut order: Vec<usize> = (0..values.len()).collect();
    order.sort_by(|&a, &b| values[a].total_cmp(&values[b]));
    let mut out = vec![0.0; values.len()];
    let mut pos = 0;
    while pos < order.len() {
        let mut end = pos;
        while end + 1 < order.len() && values[order[end + 1]] == values[order[pos]] {
            end += 1;
        }
        let avg = ((pos + end) as f64) / 2.0 + 1.0;
        for &idx in &order[pos..=end] {
            out[idx] = avg;
        }
        pos = end + 1;
    }
    out
}

fn pearson(xs: &[f64], ys: &[f64]) -> f64 {
    assert!(xs.len() == ys.len() && xs.len() >= 2);
    let n = xs.len() as f64;
    let mean_x = xs.iter().sum::<f64>() / n;
    let mean_y = ys.iter().sum::<f64>() / n;
    let cov: f64 = xs
        .iter()
        .zip(ys.iter())
        .map(|(&x, &y)| (x - mean_x) * (y - mean_y))
        .sum();
    let var_x: f64 = xs.iter().map(|&x| (x - mean_x).powi(2)).sum();
    let var_y: f64 = ys.iter().map(|&y| (y - mean_y).powi(2)).sum();
    if var_x <= 0.0 || var_y <= 0.0 {
        return 0.0;
    }
    cov / (var_x * var_y).sqrt()
}

fn spearman(xs: &[f64], ys: &[f64]) -> f64 {
    pearson(&ranks(xs), &ranks(ys))
}

fn ceiling_rho(scores: &[f64], tiers: &[f64]) -> f64 {
    let tier_ranks = ranks(tiers);
    let mut grouped: BTreeMap<u64, Vec<usize>> = BTreeMap::new();
    for (idx, &score) in scores.iter().enumerate() {
        grouped.entry(score.to_bits()).or_default().push(idx);
    }
    let mut groups: Vec<Vec<usize>> = grouped.into_values().collect();
    groups.sort_by(|a, b| {
        let ma = a.iter().map(|&i| tier_ranks[i]).sum::<f64>() / (a.len() as f64);
        let mb = b.iter().map(|&i| tier_ranks[i]).sum::<f64>() / (b.len() as f64);
        ma.total_cmp(&mb)
    });
    let mut x_ranks = vec![0.0; scores.len()];
    let mut pos = 0;
    for members in groups {
        let end = pos + members.len();
        let avg = ((pos + end + 1) as f64) / 2.0;
        for idx in members {
            x_ranks[idx] = avg;
        }
        pos = end;
    }
    pearson(&x_ranks, &tier_ranks)
}

fn precision_at(scores: &[f64], tiers: &[f64], n: usize) -> f64 {
    let mut order: Vec<usize> = (0..scores.len()).collect();
    order.sort_by(|&a, &b| (-scores[a]).total_cmp(&(-scores[b])));
    order.truncate(n);
    if order.is_empty() {
        return 0.0;
    }
    let strong = order.iter().filter(|&&i| tiers[i] == STRONG_TIER).count();
    (strong as f64) / (order.len() as f64)
}

fn strong_share(tiers: &[f64]) -> f64 {
    let strong = tiers.iter().filter(|&&t| t == STRONG_TIER).count();
    (strong as f64) / (tiers.len() as f64)
}

fn model_scores_by_streak(events: &[ScoringEvent], window: f64) -> BTreeMap<EventKey, f64> {
    score_events(events, window, &DEFAULT_WEIGHTS)
        .unwrap()
        .into_iter()
        .map(|item| (event_key(&item.streak.events[0]), item.score))
        .collect()
}

fn streak_of(events: &[ScoringEvent], window: f64, key: EventKey) -> EventKey {
    for streak in group_streaks(events, window).unwrap() {
        if streak.events.iter().any(|ev| event_key(ev) == key) {
            return event_key(&streak.events[0]);
        }
    }
    panic!("event {key:?} not found in any streak");
}

fn reference_tiers_by_window(
    gt: &ScoringGt,
    window: f64,
    aggregate: Aggregate,
) -> (Vec<f64>, Vec<f64>) {
    let known = case_events();
    let mut scores = Vec::new();
    let mut tiers = Vec::new();
    for case in &gt.cases {
        let events = &known[&case.label];
        let score_by_streak = model_scores_by_streak(events, window);
        let mut collected: BTreeMap<EventKey, Vec<i64>> = BTreeMap::new();
        for group in &case.groups {
            let tier = group
                .tier
                .unwrap_or_else(|| panic!("{}: unadjudicated group reached scoring path", case.label));
            let anchor = streak_of(events, window, group.events[0]);
            for &ev in &group.events {
                assert_eq!(
                    streak_of(events, window, ev),
                    anchor,
                    "{}: reference group split at window {window}",
                    case.label
                );
            }
            collected.entry(anchor).or_default().push(tier);
        }
        for (anchor, group_tiers) in collected {
            let tier = match aggregate {
                Aggregate::Max => *group_tiers.iter().max().unwrap() as f64,
                Aggregate::Mean => {
                    group_tiers.iter().map(|&t| t as f64).sum::<f64>() / (group_tiers.len() as f64)
                }
            };
            scores.push(score_by_streak[&anchor]);
            tiers.push(tier);
        }
    }
    (scores, tiers)
}

fn rhos(gt: &ScoringGt) -> BTreeMap<u64, f64> {
    WINDOWS
        .iter()
        .map(|&w| {
            let (scores, tiers) = reference_tiers_by_window(gt, w, Aggregate::Max);
            (w.to_bits(), spearman(&scores, &tiers))
        })
        .collect()
}

fn rho_table(gt: &ScoringGt) -> String {
    let mut lines = vec![
        "| window (s) | n | rho (max) | 上限 (max) | rho (mean) | precision@10 | 母集団 |".to_string(),
        "| --- | --- | --- | --- | --- | --- | --- |".to_string(),
    ];
    for w in WINDOWS {
        let (scores, tiers) = reference_tiers_by_window(gt, w, Aggregate::Max);
        let (mean_scores, mean_tiers) = reference_tiers_by_window(gt, w, Aggregate::Mean);
        lines.push(format!(
            "| {w} | {} | {:+.3} | {:.3} | {:+.3} | {:.2} | {:.2} |",
            scores.len(),
            spearman(&scores, &tiers),
            ceiling_rho(&scores, &tiers),
            spearman(&mean_scores, &mean_tiers),
            precision_at(&scores, &tiers, TOP_N),
            strong_share(&tiers),
        ));
    }
    lines.join("\n")
}

fn write_synthetic_gt(dir: &Path, reverse: bool) -> PathBuf {
    let low = 0.4;
    let high = 0.55;
    let tier_of = |score: f64| -> i64 {
        let t = if score >= high {
            3
        } else if score >= low {
            2
        } else {
            1
        };
        if reverse { 4 - t } else { t }
    };
    let mut cases = Vec::new();
    for (label, events) in case_events() {
        let mut scored = score_events(&events, DEFAULT_WINDOW_SECONDS, &DEFAULT_WEIGHTS).unwrap();
        scored.sort_by(|a, b| a.streak.start().total_cmp(&b.streak.start()));
        let groups: Vec<Value> = scored
            .into_iter()
            .map(|item| {
                let evs: Vec<Value> = item
                    .streak
                    .events
                    .iter()
                    .map(|e| json!({ "kind": e.kind.as_str(), "start": round6_f64(e.start) }))
                    .collect();
                json!({ "tier": tier_of(item.score), "events": evs })
            })
            .collect();
        cases.push(json!({ "label": label, "source": "synthetic", "groups": groups }));
    }
    let payload = json!({
        "reference_window_seconds": DEFAULT_WINDOW_SECONDS,
        "provenance": "synthetic (test only)",
        "cases": cases,
    });
    let path = dir.join("scoring_gt.json");
    fs::write(&path, serde_json::to_string(&payload).unwrap()).unwrap();
    path
}

#[test]
fn worksheet_covers_every_reference_streak() {
    let ws = worksheet(DEFAULT_WINDOW_SECONDS);
    let rows = ws
        .lines()
        .filter(|line| line.starts_with("| ") && !line.contains("---"))
        .count();
    let expected: usize = case_events()
        .values()
        .map(|evs| group_streaks(evs, DEFAULT_WINDOW_SECONDS).unwrap().len())
        .sum();
    assert!(expected > 0);
    assert_eq!(rows - 1, expected);
}

#[test]
fn spearman_handles_ties_and_extremes() {
    assert!((spearman(&[1.0, 2.0, 3.0], &[1.0, 2.0, 3.0]) - 1.0).abs() < 1e-12);
    assert!((spearman(&[1.0, 2.0, 3.0], &[3.0, 2.0, 1.0]) - (-1.0)).abs() < 1e-12);
    assert!(
        (spearman(&[1.0, 2.0, 2.0, 3.0], &[1.0, 2.0, 3.0, 4.0]) - 0.948_683_298_050_513_8).abs()
            < 1e-12
    );
    assert!(spearman(&[0.372; 5], &[1.0, 2.0, 3.0, 1.0, 2.0]).is_finite());
    assert_eq!(spearman(&[0.5; 4], &[1.0, 2.0, 3.0, 1.0]), 0.0);
}

#[test]
fn gt_file_is_well_formed() {
    let gt = load_gt(&gt_file());
    let known = case_events();
    assert_eq!(gt.reference_window, WINDOWS[0]);
    assert!(gt.group_count() > 0);
    assert!(gt.cases.iter().all(|c| known.contains_key(&c.label)));
}

#[test]
fn reference_groups_match_group_streaks() {
    let gt = load_gt(&gt_file());
    let known = case_events();
    for case in &gt.cases {
        let mut expected: Vec<Vec<EventKey>> = group_streaks(&known[&case.label], gt.reference_window)
            .unwrap()
            .into_iter()
            .map(|s| {
                let mut keys: Vec<EventKey> = s.events.iter().map(event_key).collect();
                keys.sort();
                keys
            })
            .collect();
        expected.sort();
        let mut actual: Vec<Vec<EventKey>> = case
            .groups
            .iter()
            .map(|g| {
                let mut keys = g.events.clone();
                keys.sort();
                keys
            })
            .collect();
        actual.sort();
        assert_eq!(
            actual, expected,
            "{}: GT groups drifted from group_streaks() at {}s",
            case.label, gt.reference_window
        );
    }
}

#[test]
fn default_window_is_not_worse_than_the_recorded_baseline() {
    let gt = load_gt(&gt_file());
    assert!(gt.adjudicated(), "scoring_gt.json has {} pending groups", gt.pending_groups());
    let table = rho_table(&gt);
    let reference = gt.reference_window;
    assert_eq!(reference, DEFAULT_WINDOW_SECONDS);
    let (scores, tiers) = reference_tiers_by_window(&gt, reference, Aggregate::Max);
    let rho = spearman(&scores, &tiers);
    assert!(rho > 0.0, "Spearman {rho:+.3} is not positive at {reference}s\n{table}");
    assert!(
        rho >= BASELINE_RHO - RHO_TOLERANCE,
        "Spearman {rho:+.3} < baseline {BASELINE_RHO:+.3} - {RHO_TOLERANCE}\n{table}"
    );
    assert!(ceiling_rho(&scores, &tiers) >= rho - 1e-9);
}

#[test]
fn mean_aggregate_tracks_merged_groups() {
    let gt = load_gt(&gt_file());
    assert!(gt.adjudicated());
    let mut diverged = false;
    for w in WINDOWS {
        let (scores, tiers) = reference_tiers_by_window(&gt, w, Aggregate::Mean);
        assert_eq!(scores.len(), tiers.len());
        assert!(scores.iter().all(|s| s.is_finite()));
        let (_, max_tiers) = reference_tiers_by_window(&gt, w, Aggregate::Max);
        assert!(tiers.iter().zip(max_tiers.iter()).all(|(&m, &p)| m <= p));
        diverged |= tiers != max_tiers;
    }
    assert!(diverged, "reference groups never merged across wider windows");
}

#[test]
fn synthetic_gt_runs_the_full_gate_path() {
    let dir = tempfile::tempdir().unwrap();
    let gt = load_gt(&write_synthetic_gt(dir.path(), false));
    let known = case_events();
    assert!(gt.adjudicated());
    assert_eq!(gt.pending_groups(), 0);
    let expected_groups: usize = known
        .values()
        .map(|evs| group_streaks(evs, DEFAULT_WINDOW_SECONDS).unwrap().len())
        .sum();
    assert_eq!(gt.group_count(), expected_groups);
    let (scores, tiers) = reference_tiers_by_window(&gt, DEFAULT_WINDOW_SECONDS, Aggregate::Max);
    assert_eq!(scores.len(), gt.group_count());
    assert!(spearman(&scores, &tiers) > 0.9);
    assert!(rhos(&gt).values().all(|&r| r > 0.3));
}

#[test]
fn synthetic_reversed_gt_fails_the_threshold() {
    let dir = tempfile::tempdir().unwrap();
    let gt = load_gt(&write_synthetic_gt(dir.path(), true));
    let r = rhos(&gt);
    let default_rho = r[&DEFAULT_WINDOW_SECONDS.to_bits()];
    assert!(default_rho < 0.0);
    assert!(default_rho < BASELINE_RHO - RHO_TOLERANCE);
}

#[test]
fn synthetic_mean_aggregate_diverges_from_max() {
    let dir = tempfile::tempdir().unwrap();
    let gt = load_gt(&write_synthetic_gt(dir.path(), false));
    let mut diverged = false;
    for w in WINDOWS {
        let (_, mean_tiers) = reference_tiers_by_window(&gt, w, Aggregate::Mean);
        let (_, max_tiers) = reference_tiers_by_window(&gt, w, Aggregate::Max);
        assert!(mean_tiers.iter().zip(max_tiers.iter()).all(|(&m, &p)| m <= p));
        diverged |= mean_tiers != max_tiers;
    }
    assert!(diverged);
}
