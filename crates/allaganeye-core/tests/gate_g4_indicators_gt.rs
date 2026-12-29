//! G4 KO/ASSIST indicators GT regression gate
//! (port of `tests/test_indicators_gt.py` and `tests/test_indicators_slow.py`, `#1106`).
//!
//! All GT fixture validation, parser red-proofs, Kuhn bipartite matching, recall/precision,
//! and span-merging tests run on every PR in the default `cargo nextest` suite.
//! The 8 real-video tests are marked `#[ignore = "real video: G4 indicators GT"]`
//! for Windows execution against `test-data/`.

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use allaganeye_core::video::frames::{iter_gray_frames, resolve_hwaccel, GrayFrame};
use allaganeye_core::video::indicators::{
    band_crop_rect, bundled_prepared_templates, detect_indicator, detect_indicator_patch_prepared,
    group_detections, layout_from_bar_region, resolve_layout, scan_indicators, IndicatorEvent,
    IndicatorLayout, DEFAULT_MAX_GAP, DEFAULT_MIN_SAMPLES, SCAN_SCALE_FACTORS,
};
use allaganeye_core::video::probe::probe_video;
use serde_json::{json, Value};

const SCAN_FPS: f64 = 10.0;
const CALIBRATION_SAMPLES: usize = 6;
const CALIBRATION_SPAN: f64 = 900.0;
const TOLERANCE_SECONDS: f64 = 0.5;
const MIN_RECALL: f64 = 0.8;
const MIN_PRECISION: f64 = 0.8;

const FRAME_WIDTH: usize = 1920;
const FRAME_HEIGHT: usize = 1080;
const REFERENCE_ORIGIN: (f64, f64) = (618.0, 614.0);
const OTHER_HUD_ORIGIN: (f64, f64) = (621.0, 289.0);
const OTHER_HUD_SCALE: f64 = 0.80;

const OBS_ENV: &str = "ALLAGANEYE_SAMPLE_VIDEO_DIR";
const VTUBER_ENV: &str = "ALLAGANEYE_SAMPLE_VIDEO_DIR_VTUBER";
const EXPECTED_GT_FILES: &[&str] = &["20260116_1.json", "20260116_5.json", "other_hud.json"];

#[derive(Debug, Clone, PartialEq)]
struct GtEvent {
    kind: String,
    start: f64,
    note: String,
}

#[derive(Debug, Clone, PartialEq)]
struct GtCase {
    label: String,
    video_env: String,
    video_rel: String,
    duration: f64,
    provenance: String,
    windows: Option<Vec<(f64, f64)>>,
    no_detect_windows: Vec<(f64, f64)>,
    events: Vec<GtEvent>,
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

fn gt_dir() -> PathBuf {
    repo_root().join("tests/fixtures/indicators_gt")
}

fn sample_video_path(env_var: &str, rel: &str) -> PathBuf {
    let base = env::var_os(env_var)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| repo_root().join("test-data"));
    let path = base.join(rel);
    assert!(
        path.is_file(),
        "sample video not found: {} (set {env_var} or restore test-data/)",
        path.display()
    );
    path
}

fn require_number(
    file_name: &str,
    label: &str,
    value: Option<&Value>,
    minimum: f64,
) -> Result<f64, String> {
    let Some(val) = value else {
        return Err(format!("{file_name}: {label} is required"));
    };
    if val.is_boolean() {
        return Err(format!("{file_name}: {label} must be a number, got {val}"));
    }
    let Some(num) = val.as_f64() else {
        return Err(format!("{file_name}: {label} must be a number, got {val}"));
    };
    if !num.is_finite() || num < minimum {
        return Err(format!(
            "{file_name}: {label} must be finite and >= {minimum}, got {val}"
        ));
    }
    Ok(num)
}

fn require_spans(
    file_name: &str,
    label: &str,
    raw: Option<&Value>,
) -> Result<Vec<(f64, f64)>, String> {
    let Some(val) = raw else {
        return Ok(Vec::new());
    };
    if val.is_null() {
        return Ok(Vec::new());
    }
    let Some(arr) = val.as_array() else {
        return Err(format!(
            "{file_name}: {label} must be a list of [start, end]"
        ));
    };
    let mut spans = Vec::with_capacity(arr.len());
    for (index, span) in arr.iter().enumerate() {
        let Some(pair) = span.as_array().filter(|p| p.len() == 2) else {
            return Err(format!(
                "{file_name}: {label}[{index}] must be [start, end]"
            ));
        };
        let start = require_number(
            file_name,
            &format!("{label}[{index}][0]"),
            Some(&pair[0]),
            0.0,
        )?;
        let end = require_number(
            file_name,
            &format!("{label}[{index}][1]"),
            Some(&pair[1]),
            0.0,
        )?;
        if end <= start {
            return Err(format!("{file_name}: {label}[{index}] end must be > start"));
        }
        spans.push((start, end));
    }
    Ok(spans)
}

fn parse_gt_case(file_name: &str, payload: &Value) -> Result<GtCase, String> {
    let Some(raw_events) = payload.get("events").and_then(Value::as_array) else {
        return Err(format!("{file_name}: events must be a non-empty list"));
    };
    if raw_events.is_empty() {
        return Err(format!("{file_name}: events must be a non-empty list"));
    }

    let mut events = Vec::with_capacity(raw_events.len());
    let mut seen: BTreeSet<(String, i64)> = BTreeSet::new();
    for (index, event) in raw_events.iter().enumerate() {
        let kind = event
            .get("kind")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("{file_name}: events[{index}].kind must be a string"))?;
        if kind != "ko" && kind != "assist" {
            return Err(format!(
                "{file_name}: events[{index}] has unsupported kind {kind:?} (expected \"assist\" or \"ko\")"
            ));
        }
        let start = require_number(
            file_name,
            &format!("events[{index}].start"),
            event.get("start"),
            0.0,
        )?;
        let key = (kind.to_string(), (start * 100.0).round() as i64);
        if !seen.insert(key.clone()) {
            return Err(format!("{file_name}: duplicate GT event {key:?}"));
        }
        let note = event
            .get("note")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        events.push(GtEvent {
            kind: kind.to_string(),
            start,
            note,
        });
    }

    let label = payload
        .get("label")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("{file_name}: label must be a non-empty string"))?
        .to_string();
    let video_env = payload
        .get("video_env")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("{file_name}: video_env must be a non-empty string"))?
        .to_string();
    let video_rel = payload
        .get("video_rel")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("{file_name}: video_rel must be a non-empty string"))?
        .to_string();
    let duration = require_number(file_name, "duration", payload.get("duration"), 0.0)?;
    if duration <= 0.0 {
        return Err(format!("{file_name}: duration must be > 0, got {duration}"));
    }
    let provenance = payload
        .get("provenance")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let parsed_windows = require_spans(file_name, "windows", payload.get("windows"))?;
    let windows = if parsed_windows.is_empty() {
        None
    } else {
        Some(parsed_windows)
    };
    let no_detect_windows = require_spans(
        file_name,
        "no_detect_windows",
        payload.get("no_detect_windows"),
    )?;

    Ok(GtCase {
        label,
        video_env,
        video_rel,
        duration,
        provenance,
        windows,
        no_detect_windows,
        events,
    })
}

fn load_gt_cases() -> Result<Vec<(String, GtCase)>, String> {
    let dir = gt_dir();
    let mut paths: Vec<PathBuf> = fs::read_dir(&dir)
        .map_err(|e| format!("failed to read {}: {e}", dir.display()))?
        .filter_map(std::result::Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|e| e.to_str()) == Some("json"))
        .collect();
    paths.sort();

    let mut cases = Vec::with_capacity(paths.len());
    for path in paths {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| format!("non-UTF-8 fixture filename: {}", path.display()))?
            .to_string();
        let text = fs::read_to_string(&path)
            .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
        let payload: Value =
            serde_json::from_str(&text).map_err(|e| format!("invalid JSON in {name}: {e}"))?;
        cases.push((name.clone(), parse_gt_case(&name, &payload)?));
    }
    if cases.is_empty() {
        return Err(format!("no GT fixtures found in {}", dir.display()));
    }
    Ok(cases)
}

fn load_named_case(file_name: &str) -> GtCase {
    let path = gt_dir().join(file_name);
    let text = fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
    let payload: Value =
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("invalid JSON in {file_name}: {e}"));
    parse_gt_case(file_name, &payload).unwrap_or_else(|e| panic!("{e}"))
}

fn merge_spans(spans: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut sorted = spans.to_vec();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
    let mut merged: Vec<(f64, f64)> = Vec::new();
    for (start, end) in sorted {
        if let Some(last) = merged.last_mut() {
            if start <= last.1 {
                if end > last.1 {
                    last.1 = end;
                }
                continue;
            }
        }
        merged.push((start, end));
    }
    merged
}

fn augment(
    gt_index: usize,
    adjacency: &[Vec<usize>],
    visited: &mut [bool],
    match_det: &mut [Option<usize>],
) -> bool {
    for &det_index in &adjacency[gt_index] {
        if visited[det_index] {
            continue;
        }
        visited[det_index] = true;
        match match_det[det_index] {
            None => {
                match_det[det_index] = Some(gt_index);
                return true;
            }
            Some(prev_gt) => {
                if augment(prev_gt, adjacency, visited, match_det) {
                    match_det[det_index] = Some(gt_index);
                    return true;
                }
            }
        }
    }
    false
}

/// Maximum-cardinality bipartite matching (Kuhn augmenting paths) within `tolerance`.
fn maximum_matching(
    gt: &[GtEvent],
    detected: &[IndicatorEvent],
    tolerance: f64,
) -> (Vec<(usize, usize)>, BTreeSet<usize>, BTreeSet<usize>) {
    let adjacency: Vec<Vec<usize>> = gt
        .iter()
        .map(|gt_event| {
            detected
                .iter()
                .enumerate()
                .filter(|(_, det)| {
                    det.kind == gt_event.kind && (det.start - gt_event.start).abs() <= tolerance
                })
                .map(|(det_index, _)| det_index)
                .collect()
        })
        .collect();

    let mut match_det: Vec<Option<usize>> = vec![None; detected.len()];
    for gt_index in 0..gt.len() {
        let mut visited = vec![false; detected.len()];
        let _ = augment(gt_index, &adjacency, &mut visited, &mut match_det);
    }

    let mut matched: Vec<(usize, usize)> = match_det
        .iter()
        .enumerate()
        .filter_map(|(d, maybe_g)| maybe_g.map(|g| (g, d)))
        .collect();
    matched.sort_unstable();
    let used_gt: BTreeSet<usize> = matched.iter().map(|&(g, _)| g).collect();
    let used_det: BTreeSet<usize> = matched.iter().map(|&(_, d)| d).collect();
    (matched, used_gt, used_det)
}

fn scores(
    kind: &str,
    gt: &[GtEvent],
    detected: &[IndicatorEvent],
) -> (f64, f64, Vec<GtEvent>, Vec<IndicatorEvent>) {
    let gt_kind: Vec<GtEvent> = gt.iter().filter(|e| e.kind == kind).cloned().collect();
    let det_kind: Vec<IndicatorEvent> = detected
        .iter()
        .filter(|e| e.kind == kind)
        .cloned()
        .collect();
    let (matched, used_gt, used_det) = maximum_matching(&gt_kind, &det_kind, TOLERANCE_SECONDS);
    let recall = if gt_kind.is_empty() {
        1.0
    } else {
        matched.len() as f64 / gt_kind.len() as f64
    };
    let precision = if det_kind.is_empty() {
        1.0
    } else {
        matched.len() as f64 / det_kind.len() as f64
    };
    let missed: Vec<GtEvent> = gt_kind
        .into_iter()
        .enumerate()
        .filter(|(i, _)| !used_gt.contains(i))
        .map(|(_, e)| e)
        .collect();
    let extra: Vec<IndicatorEvent> = det_kind
        .into_iter()
        .enumerate()
        .filter(|(i, _)| !used_det.contains(i))
        .map(|(_, e)| e)
        .collect();
    (recall, precision, missed, extra)
}

fn format_report(case: &GtCase, detected: &[IndicatorEvent]) -> String {
    let mut lines = vec![format!(
        "[{}] gt={} detected={}",
        case.label,
        case.events.len(),
        detected.len()
    )];
    for kind in ["ko", "assist"] {
        let (recall, precision, missed, extra) = scores(kind, &case.events, detected);
        let gt_count = case.events.iter().filter(|e| e.kind == kind).count();
        let det_count = detected.iter().filter(|e| e.kind == kind).count();
        lines.push(format!(
            "  {kind:6} recall={recall:.3} precision={precision:.3} gt={gt_count} detected={det_count}"
        ));
        for event in missed {
            lines.push(format!("    missed {:.2}s {}", event.start, event.note));
        }
        for event in extra {
            lines.push(format!(
                "    extra  {:.2}s score={:.2}",
                event.start, event.score
            ));
        }
    }
    lines.join("\n")
}

fn calibration_sample_timestamps(base: f64, span: f64, samples: usize) -> Vec<f64> {
    let stride = span / samples as f64;
    (0..samples)
        .map(|index| base + (index as f64 + 0.5) * stride)
        .collect()
}

fn calibrate_gt_layout(video: &Path, frame_size: (usize, usize)) -> IndicatorLayout {
    let timestamps = calibration_sample_timestamps(40.0, CALIBRATION_SPAN, CALIBRATION_SAMPLES);
    let mut owned_frames: Vec<GrayFrame> = Vec::with_capacity(timestamps.len());
    for start in timestamps {
        let mut stream =
            iter_gray_frames(video, 1.0, Some(frame_size), start, Some(0.2), None, None)
                .unwrap_or_else(|e| {
                    panic!("calibration decode failed for {}: {e}", video.display())
                });
        if let Some(item) = stream.next() {
            let (_, frame) = item.unwrap_or_else(|e| panic!("calibration frame read failed: {e}"));
            owned_frames.push(frame);
        }
    }
    assert!(
        owned_frames.len() >= 3,
        "expected >= 3 calibration frames from {}, got {}",
        video.display(),
        owned_frames.len()
    );
    let refs: Vec<Option<&GrayFrame>> = owned_frames.iter().map(Some).collect();
    resolve_layout(&refs, None)
        .unwrap_or_else(|| panic!("layout should be resolved for {}", video.display()))
}

/// Stream cropped band patches so long VOD scans use O(1) memory instead of holding full frames.
fn scan_spans_streaming(
    video: &Path,
    layout: &IndicatorLayout,
    frame_size: (usize, usize),
    spans: &[(f64, f64)],
) -> Vec<IndicatorEvent> {
    let (bx, by, bw, bh) = band_crop_rect(layout, frame_size.0, frame_size.1)
        .unwrap_or_else(|e| panic!("invalid band crop rect: {e}"));
    let crop = (bx as i32, by as i32, bw as i32, bh as i32);
    let prepared = bundled_prepared_templates();
    let mut events = Vec::new();
    for (start, end) in merge_spans(spans) {
        let stream = iter_gray_frames(
            video,
            SCAN_FPS,
            None,
            start,
            Some(end - start),
            Some(crop),
            None,
        )
        .unwrap_or_else(|e| panic!("scan decode failed for {}: {e}", video.display()));
        let mut detections: Vec<(f64, Option<String>, f64)> = Vec::new();
        for item in stream {
            let (ts, patch) = item.unwrap_or_else(|e| panic!("scan frame read failed: {e}"));
            let hit =
                detect_indicator_patch_prepared(&patch, layout, prepared, &SCAN_SCALE_FACTORS);
            match hit {
                Some(h) => detections.push((ts, Some(h.kind), h.score)),
                None => detections.push((ts, None, 0.0)),
            }
        }
        events.extend(group_detections(
            detections,
            DEFAULT_MAX_GAP,
            DEFAULT_MIN_SAMPLES,
        ));
    }
    events
}

fn scan_around_full_frame(
    video: &Path,
    layout: &IndicatorLayout,
    centre: f64,
) -> Vec<IndicatorEvent> {
    let start = (centre - 2.0).max(0.0);
    let stream = iter_gray_frames(
        video,
        SCAN_FPS,
        Some((FRAME_WIDTH, FRAME_HEIGHT)),
        start,
        Some(4.0),
        None,
        None,
    )
    .unwrap_or_else(|e| panic!("spot scan decode failed for {}: {e}", video.display()));
    let frames: Vec<(f64, GrayFrame)> = stream
        .map(|item| item.unwrap_or_else(|e| panic!("spot scan frame read failed: {e}")))
        .collect();
    scan_indicators(
        frames.iter().map(|(t, f)| (*t, f)),
        layout,
        None,
        DEFAULT_MAX_GAP,
        DEFAULT_MIN_SAMPLES,
    )
    .unwrap_or_else(|e| panic!("scan_indicators failed: {e}"))
}

fn assert_event_near(events: &[IndicatorEvent], kind: &str, centre: f64) {
    let matched = events
        .iter()
        .any(|e| e.kind == kind && (e.start - centre).abs() <= TOLERANCE_SECONDS);
    assert!(
        matched,
        "expected {kind} near {centre}s, got {:?}",
        events
            .iter()
            .map(|e| (&e.kind, (e.start * 10.0).round() / 10.0))
            .collect::<Vec<_>>()
    );
}

fn run_gt_fixture(file_name: &str) {
    let case = load_named_case(file_name);
    let video = sample_video_path(&case.video_env, &case.video_rel);
    let probe = probe_video(&video)
        .unwrap_or_else(|e| panic!("probe_video failed for {}: {e}", video.display()));
    let frame_size = (probe.width as usize, probe.height as usize);
    let layout = calibrate_gt_layout(&video, frame_size);

    let mut spans = case
        .windows
        .clone()
        .unwrap_or_else(|| vec![(0.0, case.duration)]);
    spans.extend_from_slice(&case.no_detect_windows);
    let detected = scan_spans_streaming(&video, &layout, frame_size, &spans);
    let report = format_report(&case, &detected);
    println!("{report}");

    for kind in ["ko", "assist"] {
        let (recall, precision, _, _) = scores(kind, &case.events, &detected);
        assert!(
            recall >= MIN_RECALL,
            "{kind} recall {recall:.3} < {MIN_RECALL}\n{report}"
        );
        assert!(
            precision >= MIN_PRECISION,
            "{kind} precision {precision:.3} < {MIN_PRECISION}\n{report}"
        );
    }

    let inside: Vec<(&str, f64)> = detected
        .iter()
        .filter(|event| {
            case.no_detect_windows
                .iter()
                .any(|&(s, e)| s <= event.start && event.start <= e)
        })
        .map(|event| (event.kind.as_str(), (event.start * 100.0).round() / 100.0))
        .collect();
    assert!(
        inside.is_empty(),
        "detected inside quiet windows: {inside:?}\n{report}"
    );
}

#[test]
#[ignore = "real video: G4 indicators GT"]
fn g4_indicators_gt_20260116_1() {
    run_gt_fixture("20260116_1.json");
}

#[test]
#[ignore = "real video: G4 indicators GT"]
fn g4_indicators_gt_20260116_5() {
    run_gt_fixture("20260116_5.json");
}

#[test]
#[ignore = "real video: G4 indicators GT"]
fn g4_indicators_gt_other_hud() {
    run_gt_fixture("other_hud.json");
}

#[test]
#[ignore = "real video: G4 indicators GT"]
fn g4_indicators_calibrate_reference_layout() {
    let video = sample_video_path(OBS_ENV, "obs-20260116_1.mp4");
    let layout = calibrate_gt_layout(&video, (FRAME_WIDTH, FRAME_HEIGHT));
    assert!((layout.scale - 1.0).abs() <= 0.08, "scale={}", layout.scale);
    assert!(
        (layout.x - REFERENCE_ORIGIN.0).abs() <= 12.0,
        "x={}",
        layout.x
    );
    assert!(
        (layout.y - REFERENCE_ORIGIN.1).abs() <= 12.0,
        "y={}",
        layout.y
    );
    assert!(layout.support >= 3, "support={}", layout.support);
    assert!(layout.confidence >= 0.7, "confidence={}", layout.confidence);
}

#[test]
#[ignore = "real video: G4 indicators GT"]
fn g4_indicators_calibrate_other_hud_layout() {
    let video = sample_video_path(VTUBER_ENV, "vtuber-gyawa.mp4");
    let layout = calibrate_gt_layout(&video, (FRAME_WIDTH, FRAME_HEIGHT));
    assert!(
        (layout.scale - OTHER_HUD_SCALE).abs() <= 0.08,
        "scale={}",
        layout.scale
    );
    assert!(
        (layout.x - OTHER_HUD_ORIGIN.0).abs() <= 12.0,
        "x={}",
        layout.x
    );
    assert!(
        (layout.y - OTHER_HUD_ORIGIN.1).abs() <= 12.0,
        "y={}",
        layout.y
    );
    assert!(layout.support >= 3, "support={}", layout.support);
}

#[test]
#[ignore = "real video: G4 indicators GT"]
fn g4_indicators_spot_events_quiet_and_user_region() {
    let ref1 = sample_video_path(OBS_ENV, "obs-20260116_1.mp4");
    let ref1_layout = calibrate_gt_layout(&ref1, (FRAME_WIDTH, FRAME_HEIGHT));
    assert_event_near(
        &scan_around_full_frame(&ref1, &ref1_layout, 493.2),
        "ko",
        493.2,
    );
    assert_event_near(
        &scan_around_full_frame(&ref1, &ref1_layout, 206.4),
        "assist",
        206.4,
    );
    let quiet = scan_around_full_frame(&ref1, &ref1_layout, 400.0);
    assert!(quiet.is_empty(), "expected quiet window, got {quiet:?}");

    let user_layout = layout_from_bar_region(626.0, 618.0, 153.0, 13.0).unwrap();
    assert!((user_layout.scale - 1.0).abs() < 1e-6);
    assert_eq!(user_layout.source, "user");
    assert_event_near(
        &scan_around_full_frame(&ref1, &user_layout, 493.2),
        "ko",
        493.2,
    );

    let ref5 = sample_video_path(OBS_ENV, "obs-20260116_5.mp4");
    let ref5_layout = calibrate_gt_layout(&ref5, (FRAME_WIDTH, FRAME_HEIGHT));
    assert_event_near(
        &scan_around_full_frame(&ref5, &ref5_layout, 788.4),
        "ko",
        788.4,
    );

    let other = sample_video_path(VTUBER_ENV, "vtuber-gyawa.mp4");
    let other_layout = calibrate_gt_layout(&other, (FRAME_WIDTH, FRAME_HEIGHT));
    assert_event_near(
        &scan_around_full_frame(&other, &other_layout, 762.4),
        "ko",
        762.4,
    );
    assert_event_near(
        &scan_around_full_frame(&other, &other_layout, 670.0),
        "assist",
        670.0,
    );
    let boosted = scan_around_full_frame(&other, &other_layout, 357.0);
    assert!(
        boosted.is_empty(),
        "BOOSTED! must be ignored, got {boosted:?}"
    );
}

#[test]
#[ignore = "real video: G4 indicators GT"]
fn g4_indicators_iter_gray_frames_feeds_detector() {
    let video = sample_video_path(OBS_ENV, "obs-20260116_1.mp4");
    let layout = calibrate_gt_layout(&video, (FRAME_WIDTH, FRAME_HEIGHT));
    let stream = iter_gray_frames(
        &video,
        SCAN_FPS,
        Some((FRAME_WIDTH, FRAME_HEIGHT)),
        493.0,
        Some(2.0),
        None,
        None,
    )
    .unwrap();
    let mut hits = Vec::new();
    for item in stream {
        let (ts, frame) = item.unwrap();
        if let Some(hit) = detect_indicator(&frame, &layout, None).unwrap() {
            hits.push(((ts * 10.0).round() / 10.0, hit.kind, hit.score));
        }
    }
    assert!(
        !hits.is_empty(),
        "expected at least one KO detection inside 493.0..495.0"
    );
    assert!(
        hits.iter().all(|(_, kind, _)| kind == "ko"),
        "hits={hits:?}"
    );
    let first_ts = hits
        .iter()
        .map(|(ts, _, _)| *ts)
        .fold(f64::INFINITY, f64::min);
    assert!(first_ts <= 493.7, "first KO hit too late: {first_ts}");
}

#[test]
#[ignore = "real video: G4 indicators GT"]
fn g4_indicators_hwaccel_decode_matches_cpu() {
    let Some(hwaccel) = resolve_hwaccel(Some("h264")) else {
        eprintln!("no supported GPU / h264 decoder on this machine; skipping hwaccel parity check");
        return;
    };
    let video = sample_video_path(OBS_ENV, "obs-20260116_1.mp4");
    let band = (550, 623, 252, 54);
    let read = |hw: Option<&_>| -> Vec<(f64, Vec<u8>)> {
        iter_gray_frames(&video, SCAN_FPS, None, 493.0, Some(1.0), Some(band), hw)
            .unwrap()
            .map(|item| {
                let (ts, patch) = item.unwrap();
                (ts, patch.data)
            })
            .collect()
    };
    let cpu = read(None);
    let gpu = read(Some(&hwaccel));
    assert!(!cpu.is_empty(), "expected decoded CPU frames");
    assert_eq!(cpu.len(), gpu.len());
    for ((cts, cpix), (gts, gpix)) in cpu.iter().zip(gpu.iter()) {
        assert_eq!(cts, gts);
        assert_eq!(cpix, gpix);
    }
}

// ---------------------------------------------------------------------------
// Non-ignored GT schema, parser, Kuhn matching, and span-merge unit guards
// ---------------------------------------------------------------------------

fn make_gt(kind: &str, start: f64) -> GtEvent {
    GtEvent {
        kind: kind.to_string(),
        start,
        note: String::new(),
    }
}

fn make_det(kind: &str, start: f64) -> IndicatorEvent {
    IndicatorEvent {
        kind: kind.to_string(),
        start,
        end: start + 0.5,
        score: 0.9,
        samples: 5,
    }
}

#[test]
fn indicators_gt_fixtures_exist_and_are_well_formed() {
    let cases = load_gt_cases().unwrap();
    let names: Vec<&str> = cases.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, EXPECTED_GT_FILES);

    for (name, case) in &cases {
        assert!(case.duration > 0.0, "{name}: duration must be positive");
        let ko_count = case.events.iter().filter(|e| e.kind == "ko").count();
        let assist_count = case.events.iter().filter(|e| e.kind == "assist").count();
        assert!(ko_count >= 1, "{name}: expected >= 1 ko GT event");
        assert!(assist_count >= 1, "{name}: expected >= 1 assist GT event");
        if name == "other_hud.json" {
            assert!(
                case.windows.as_ref().is_some_and(|w| !w.is_empty()),
                "other_hud.json must declare non-empty windows"
            );
            assert!(
                !case.no_detect_windows.is_empty(),
                "other_hud.json must declare non-empty no_detect_windows"
            );
            assert!(!case.provenance.is_empty());
        }
    }
}

#[test]
fn indicators_gt_parser_rejects_malformed_payloads() {
    let empty_events = json!({
        "label": "x", "video_env": OBS_ENV, "video_rel": "a.mp4", "duration": 10.0, "events": []
    });
    assert!(parse_gt_case("bad.json", &empty_events).is_err());

    let bad_kind = json!({
        "label": "x", "video_env": OBS_ENV, "video_rel": "a.mp4", "duration": 10.0,
        "events": [{ "kind": "boosted", "start": 1.0 }]
    });
    assert!(parse_gt_case("bad.json", &bad_kind).is_err());

    let bool_start = json!({
        "label": "x", "video_env": OBS_ENV, "video_rel": "a.mp4", "duration": 10.0,
        "events": [{ "kind": "ko", "start": true }]
    });
    assert!(parse_gt_case("bad.json", &bool_start).is_err());

    let neg_start = json!({
        "label": "x", "video_env": OBS_ENV, "video_rel": "a.mp4", "duration": 10.0,
        "events": [{ "kind": "ko", "start": -0.1 }]
    });
    assert!(parse_gt_case("bad.json", &neg_start).is_err());

    let duplicate = json!({
        "label": "x", "video_env": OBS_ENV, "video_rel": "a.mp4", "duration": 10.0,
        "events": [{ "kind": "assist", "start": 1.234 }, { "kind": "assist", "start": 1.231 }]
    });
    assert!(parse_gt_case("bad.json", &duplicate).is_err());

    let bad_span = json!({
        "label": "x", "video_env": OBS_ENV, "video_rel": "a.mp4", "duration": 10.0,
        "windows": [[5.0, 5.0]],
        "events": [{ "kind": "ko", "start": 1.0 }]
    });
    assert!(parse_gt_case("bad.json", &bad_span).is_err());
}

#[test]
fn indicators_gt_kuhn_matching_and_scores_units() {
    // Non-greedy adjacent case from `test_indicators_gt.py`:
    // greedy distance picks (70.7, 70.8) and strands both 71.1 and 70.3;
    // Kuhn matches (70.7, 70.3) and (71.1, 70.8) -> 2/2.
    let gt = vec![make_gt("assist", 70.7), make_gt("assist", 71.1)];
    let det = vec![make_det("assist", 70.3), make_det("assist", 70.8)];
    let (matched, used_gt, used_det) = maximum_matching(&gt, &det, TOLERANCE_SECONDS);
    assert_eq!(matched.len(), 2);
    assert_eq!(used_gt.len(), 2);
    assert_eq!(used_det.len(), 2);

    // Tolerance boundary: 0.50 matches, 0.51 does not.
    let (m_in, _, _) = maximum_matching(&[make_gt("ko", 10.0)], &[make_det("ko", 10.5)], 0.5);
    assert_eq!(m_in.len(), 1);
    let (m_out, _, _) = maximum_matching(&[make_gt("ko", 10.0)], &[make_det("ko", 10.51)], 0.5);
    assert!(m_out.is_empty());

    // Kind separation: same timestamp, different kind must not match.
    let (m_kind, _, _) = maximum_matching(&[make_gt("ko", 10.0)], &[make_det("assist", 10.0)], 0.5);
    assert!(m_kind.is_empty());

    // Empty GT / detected yield 1.0 per contract.
    let (r_empty, p_empty, missed_empty, extra_empty) = scores("ko", &[], &[]);
    assert_eq!((r_empty, p_empty), (1.0, 1.0));
    assert!(missed_empty.is_empty() && extra_empty.is_empty());

    let (recall, precision, missed, extra) = scores(
        "ko",
        &[make_gt("ko", 10.0), make_gt("ko", 20.0)],
        &[
            make_det("ko", 10.2),
            make_det("ko", 30.0),
            make_det("assist", 20.0),
        ],
    );
    assert!((recall - 0.5).abs() < 1e-12);
    assert!((precision - 0.5).abs() < 1e-12);
    assert_eq!(missed.len(), 1);
    assert_eq!(missed[0].start, 20.0);
    assert_eq!(extra.len(), 1);
    assert_eq!(extra[0].start, 30.0);
}

#[test]
fn calibration_sample_timestamps_uses_interval_midpoints() {
    assert_eq!(
        calibration_sample_timestamps(40.0, CALIBRATION_SPAN, CALIBRATION_SAMPLES),
        vec![115.0, 265.0, 415.0, 565.0, 715.0, 865.0]
    );
}

#[test]
fn indicators_gt_merge_spans_units() {
    assert_eq!(merge_spans(&[]), Vec::<(f64, f64)>::new());
    assert_eq!(
        merge_spans(&[
            (10.0, 20.0),
            (0.0, 5.0),
            (5.0, 8.0),
            (15.0, 25.0),
            (12.0, 18.0)
        ]),
        vec![(0.0, 8.0), (10.0, 25.0)]
    );
}
