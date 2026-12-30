//! G2 areamap seed-locality regression gate and `#997`/`#992` manifest/coverage guards
//! (port of `tests/test_areamap_slow.py` and `tests/test_areamap.py` lines 198-461).
//!
//! All manifest, coverage, role, helper, and bidirectional drift tests run on every PR
//! in the default `cargo nextest` suite. The 19 real-video tests are marked
//! `#[ignore = "real video: G2 areamap"]` for Windows execution against `test-data/`.

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use allaganeye_core::video::areamap::{
    resolve_match_regions, ResolveMatchRegionsOptions, AREAMAP_WORK_H, AREAMAP_WORK_W,
};
use allaganeye_core::video::frame_source::FfmpegFrameSource;
use serde_json::{json, Value};

type CaseKey = (String, i64);

const OBS_ENV: &str = "ALLAGANEYE_SAMPLE_VIDEO_DIR";
const VTUBER_ENV: &str = "ALLAGANEYE_SAMPLE_VIDEO_DIR_VTUBER";
const OBS_PLACEHOLDER: &str = "${ALLAGANEYE_SAMPLE_VIDEO_DIR}";
const VTUBER_PLACEHOLDER: &str = "${ALLAGANEYE_SAMPLE_VIDEO_DIR_VTUBER}";

/// GT video IDs knowingly absent from the local sample set mapped to their decision reason (`#992`).
const KNOWN_MISSING_GT_IDS: &[(&str, &str)] = &[];

/// Pinned GT manifest shape (`id -> sorted case timestamps`, `#992`).
const EXPECTED_GT_CASES: &[(&str, &[f64])] = &[
    ("obs-20260116-1", &[300.0, 700.0]),
    ("obs-20260118-2", &[600.0]),
    ("masked-a29-m001", &[200.0, 400.0]),
    ("obs-20260209-mkv", &[1106.0, 2354.0]),
    ("masked-20260527", &[120.0, 800.0]),
    ("vtuber-gyawa", &[150.0, 600.0]),
    ("vtuber-kyuma", &[400.0]),
    ("vtuber-meteor", &[700.0]),
    ("vtuber-shikke", &[600.0]),
    ("vtuber-shinryu", &[700.0]),
    ("vtuber-shirurori", &[350.0, 900.0]),
];

/// Pinned GT cases intentionally excluded from per-case assertions with a recorded reason (`#997`).
const EXCLUDED_GT_CASES: &[(&str, f64, &str)] = &[
    (
        "obs-20260209-mkv",
        1106.0,
        "city map window (non-FL content, bbox=null): there is no bbox to assert seed locality against, and proposal-mode never samples out-of-match frames, so neither a positive nor a negative assertion applies",
    ),
    (
        "obs-20260209-mkv",
        2354.0,
        "city map window in Empyreum lobby (non-FL content, t=2324..2358, bbox=null): relabeled visible=true on 2026-12-30; proposal-mode never samples out-of-match frames",
    ),
];

/// Single declaration site (`#997` F3): expands each positive case into both its slice entry
/// and an ignored real-video seed-locality test.
macro_rules! declare_seed_locality_tests {
    ($list:ident => { $($fn_name:ident => ($video_id:expr, $t:expr)),+ $(,)? }) => {
        const $list: &[(&str, f64)] = &[$(($video_id, $t)),+];

        $(
            #[test]
            #[ignore = "real video: G2 areamap"]
            fn $fn_name() {
                run_seed_locality_case($video_id, $t);
            }
        )+
    };
}

/// Single declaration site (`#997` F3): expands each negative case into both its slice entry
/// and an ignored real-video no-detection test.
macro_rules! declare_negative_tests {
    ($list:ident => { $($fn_name:ident => ($video_id:expr, $t:expr)),+ $(,)? }) => {
        const $list: &[(&str, f64)] = &[$(($video_id, $t)),+];

        $(
            #[test]
            #[ignore = "real video: G2 areamap"]
            fn $fn_name() {
                run_negative_case($video_id, $t);
            }
        )+
    };
}

declare_seed_locality_tests!(OBS_POSITIVE_GT_CASES => {
    g2_areamap_seed_locality_obs_20260116_1_t300 => ("obs-20260116-1", 300.0),
    g2_areamap_seed_locality_obs_20260116_1_t700 => ("obs-20260116-1", 700.0),
    g2_areamap_seed_locality_obs_20260118_2_t600 => ("obs-20260118-2", 600.0),
});

declare_seed_locality_tests!(MASKED_POSITIVE_GT_CASES => {
    g2_areamap_seed_locality_masked_a29_m001_t200 => ("masked-a29-m001", 200.0),
    g2_areamap_seed_locality_masked_a29_m001_t400 => ("masked-a29-m001", 400.0),
    g2_areamap_seed_locality_masked_20260527_t800 => ("masked-20260527", 800.0),
});

declare_seed_locality_tests!(VTUBER_POSITIVE_GT_CASES => {
    g2_areamap_seed_locality_vtuber_gyawa_t600 => ("vtuber-gyawa", 600.0),
    g2_areamap_seed_locality_vtuber_kyuma_t400 => ("vtuber-kyuma", 400.0),
    g2_areamap_seed_locality_vtuber_meteor_t700 => ("vtuber-meteor", 700.0),
    g2_areamap_seed_locality_vtuber_shikke_t600 => ("vtuber-shikke", 600.0),
    g2_areamap_seed_locality_vtuber_shinryu_t700 => ("vtuber-shinryu", 700.0),
    g2_areamap_seed_locality_vtuber_shirurori_t900 => ("vtuber-shirurori", 900.0),
});

declare_negative_tests!(NEGATIVE_GT_CASES => {
    g2_areamap_no_detection_when_invisible_masked_20260527_t120 => ("masked-20260527", 120.0),
    g2_areamap_no_detection_when_invisible_vtuber_gyawa_t150 => ("vtuber-gyawa", 150.0),
    g2_areamap_no_detection_when_invisible_vtuber_shirurori_t350 => ("vtuber-shirurori", 350.0),
});

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

fn gt_manifest_path() -> PathBuf {
    repo_root().join("tests/baselines/v0.3.0/areamap-gt.json")
}

fn sample_dir(env_var: &str) -> PathBuf {
    env::var_os(env_var)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| repo_root().join("test-data"))
}

fn load_gt() -> Value {
    let text = fs::read_to_string(gt_manifest_path())
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", gt_manifest_path().display()));
    serde_json::from_str(&text)
        .unwrap_or_else(|e| panic!("invalid JSON in {}: {e}", gt_manifest_path().display()))
}

fn gt_entry<'a>(gt: &'a Value, video_id: &str) -> &'a Value {
    gt["videos"]
        .as_array()
        .expect("gt.videos must be an array")
        .iter()
        .find(|v| v["id"].as_str() == Some(video_id))
        .unwrap_or_else(|| panic!("GT entry not found for id={video_id}"))
}

fn case_key(video_id: &str, t: f64) -> CaseKey {
    (video_id.to_string(), (t * 1000.0).round() as i64)
}

fn known_missing_map() -> BTreeMap<String, String> {
    KNOWN_MISSING_GT_IDS
        .iter()
        .map(|&(id, reason)| (id.to_string(), reason.to_string()))
        .collect()
}

fn all_positive_cases() -> Vec<(&'static str, f64)> {
    OBS_POSITIVE_GT_CASES
        .iter()
        .chain(MASKED_POSITIVE_GT_CASES.iter())
        .chain(VTUBER_POSITIVE_GT_CASES.iter())
        .copied()
        .collect()
}

fn asserted_gt_cases() -> BTreeSet<CaseKey> {
    OBS_POSITIVE_GT_CASES
        .iter()
        .chain(MASKED_POSITIVE_GT_CASES.iter())
        .chain(VTUBER_POSITIVE_GT_CASES.iter())
        .chain(NEGATIVE_GT_CASES.iter())
        .map(|&(vid, t)| case_key(vid, t))
        .collect()
}

fn expand_video_path(video_str: &str) -> Result<PathBuf, String> {
    let has_vtuber = video_str.contains(VTUBER_PLACEHOLDER);
    let has_obs = video_str.contains(OBS_PLACEHOLDER);
    if !has_vtuber && !has_obs {
        return Err(format!(
            "GT video path uses an unknown sample root placeholder: {video_str:?}"
        ));
    }
    let expanded = video_str
        .replace(
            VTUBER_PLACEHOLDER,
            &sample_dir(VTUBER_ENV).to_string_lossy(),
        )
        .replace(OBS_PLACEHOLDER, &sample_dir(OBS_ENV).to_string_lossy());
    Ok(PathBuf::from(expanded))
}

fn gt_root_available(video_entry: &Value) -> Result<bool, String> {
    let id = video_entry["id"].as_str().unwrap_or("<missing id>");
    let video_str = video_entry["video"]
        .as_str()
        .ok_or_else(|| format!("GT entry {id:?} missing string 'video' field"))?;
    if video_str.contains(VTUBER_PLACEHOLDER) {
        return Ok(sample_dir(VTUBER_ENV).is_dir());
    }
    if video_str.contains(OBS_PLACEHOLDER) {
        return Ok(sample_dir(OBS_ENV).is_dir());
    }
    Err(format!(
        "GT entry {id:?} uses an unknown sample root: {video_str:?}"
    ))
}

fn center_in_bbox(det: (f64, f64, f64, f64), gt_bbox: (f64, f64, f64, f64)) -> bool {
    let cx = det.0 + det.2 / 2.0;
    let cy = det.1 + det.3 / 2.0;
    let (gx, gy, gw, gh) = gt_bbox;
    gx <= cx && cx <= gx + gw && gy <= cy && cy <= gy + gh
}

fn scaled_requirement(required: usize, total: usize, available: usize) -> usize {
    assert!(total > 0, "total GT case count must be positive");
    (required * available).div_ceil(total)
}

fn gt_video_unusable_reason(path: &Path) -> Option<String> {
    let meta = match fs::metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == ErrorKind::NotFound => return Some("not found".to_string()),
        Err(e) => return Some(format!("stat failed: {e}")),
    };
    if !meta.is_file() {
        return Some("not a regular file".to_string());
    }
    if meta.len() == 0 {
        return Some("zero-byte file".to_string());
    }
    None
}

fn parse_bbox4(val: &Value) -> Option<(f64, f64, f64, f64)> {
    let arr = val.as_array()?;
    if arr.len() != 4 {
        return None;
    }
    let mut nums = [0.0f64; 4];
    for (slot, item) in nums.iter_mut().zip(arr.iter()) {
        if item.is_boolean() {
            return None;
        }
        let n = item.as_f64()?;
        if !n.is_finite() {
            return None;
        }
        *slot = n;
    }
    Some((nums[0], nums[1], nums[2], nums[3]))
}

fn manifest_shape_problems(
    gt: &Value,
    expected: &[(&str, &[f64])],
    known_missing: &BTreeMap<String, String>,
) -> Vec<String> {
    let mut problems = Vec::new();
    let Some(videos) = gt.get("videos").and_then(Value::as_array) else {
        problems.push("GT manifest missing 'videos' array".to_string());
        return problems;
    };

    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for v in videos {
        let Some(id) = v.get("id").and_then(Value::as_str) else {
            problems.push(format!("GT video entry missing string 'id': {v}"));
            continue;
        };
        *counts.entry(id.to_string()).or_insert(0) += 1;
        if let Some(video_str) = v.get("video").and_then(Value::as_str) {
            if let Err(err) = expand_video_path(video_str) {
                problems.push(format!("GT entry {id:?}: {err}"));
            }
        } else {
            problems.push(format!("GT entry {id:?} missing string 'video' field"));
        }
    }

    let duplicates: Vec<String> = counts
        .iter()
        .filter(|&(_, &c)| c > 1)
        .map(|(id, _)| id.clone())
        .collect();
    if !duplicates.is_empty() {
        problems.push(format!("GT manifest has duplicate ids: {duplicates:?}"));
    }

    let actual_ids: BTreeSet<String> = counts.keys().cloned().collect();
    let expected_ids: BTreeSet<String> = expected.iter().map(|&(id, _)| id.to_string()).collect();
    if actual_ids != expected_ids {
        let added: Vec<&String> = actual_ids.difference(&expected_ids).collect();
        let removed: Vec<&String> = expected_ids.difference(&actual_ids).collect();
        problems.push(format!(
            "GT manifest id set drifted from EXPECTED_GT_CASES: added={added:?}, removed={removed:?}"
        ));
    }

    let unknown_pins: Vec<&String> = known_missing
        .keys()
        .filter(|id| !actual_ids.contains(*id))
        .collect();
    if !unknown_pins.is_empty() {
        problems.push(format!(
            "KNOWN_MISSING_GT_IDS pins ids not in GT manifest: {unknown_pins:?}"
        ));
    }

    problems
}

fn gt_coverage_problems(
    gt: &Value,
    expected: &[(&str, &[f64])],
    asserted: &BTreeSet<CaseKey>,
    excluded: &[(&str, f64, &str)],
) -> Vec<String> {
    let mut manifest_count: BTreeMap<CaseKey, usize> = BTreeMap::new();
    if let Some(videos) = gt.get("videos").and_then(Value::as_array) {
        for v in videos {
            let vid = v["id"].as_str().unwrap_or_default();
            if let Some(cases) = v.get("cases").and_then(Value::as_array) {
                for c in cases {
                    let t = c["t"].as_f64().expect("case.t must be numeric");
                    *manifest_count.entry(case_key(vid, t)).or_insert(0) += 1;
                }
            }
        }
    }

    let mut pinned_count: BTreeMap<CaseKey, usize> = BTreeMap::new();
    for &(vid, ts) in expected {
        for &t in ts {
            *pinned_count.entry(case_key(vid, t)).or_insert(0) += 1;
        }
    }

    let pinned: BTreeSet<CaseKey> = pinned_count.keys().cloned().collect();
    let excluded_keys: BTreeSet<CaseKey> = excluded
        .iter()
        .map(|&(vid, t, _)| case_key(vid, t))
        .collect();

    let mut problems = Vec::new();
    if manifest_count != pinned_count {
        let mut in_manifest_only = Vec::new();
        let mut in_pinned_only = Vec::new();
        let all_keys: BTreeSet<&CaseKey> =
            manifest_count.keys().chain(pinned_count.keys()).collect();
        for key in all_keys {
            let m = manifest_count.get(key).copied().unwrap_or(0);
            let p = pinned_count.get(key).copied().unwrap_or(0);
            for _ in p..m {
                in_manifest_only.push(key.clone());
            }
            for _ in m..p {
                in_pinned_only.push(key.clone());
            }
        }
        problems.push(format!(
            "GT manifest cases drifted from EXPECTED_GT_CASES: in manifest but not pinned {in_manifest_only:?}, pinned but not in manifest {in_pinned_only:?}."
        ));
    }

    let uncovered: Vec<&CaseKey> = pinned
        .iter()
        .filter(|k| !asserted.contains(*k) && !excluded_keys.contains(*k))
        .collect();
    if !uncovered.is_empty() {
        problems.push(format!(
            "pinned GT cases neither asserted nor excluded: {uncovered:?}."
        ));
    }

    let both: Vec<&CaseKey> = asserted.intersection(&excluded_keys).collect();
    if !both.is_empty() {
        problems.push(format!("GT cases both asserted and excluded: {both:?}."));
    }

    let unpinned: Vec<&CaseKey> = asserted
        .union(&excluded_keys)
        .filter(|k| !pinned.contains(*k))
        .collect();
    if !unpinned.is_empty() {
        problems.push(format!(
            "asserted / excluded GT cases that are not pinned: {unpinned:?}."
        ));
    }

    let empty_reasons: Vec<CaseKey> = excluded
        .iter()
        .filter(|&&(_, _, reason)| reason.trim().is_empty())
        .map(|&(vid, t, _)| case_key(vid, t))
        .collect();
    if !empty_reasons.is_empty() {
        problems.push(format!(
            "EXCLUDED_GT_CASES entries with an empty reason: {empty_reasons:?}."
        ));
    }

    problems
}

fn gt_role_problems(gt: &Value, positive: &[(&str, f64)], negative: &[(&str, f64)]) -> Vec<String> {
    let mut labels: BTreeMap<CaseKey, &Value> = BTreeMap::new();
    if let Some(videos) = gt.get("videos").and_then(Value::as_array) {
        for v in videos {
            let vid = v["id"].as_str().unwrap_or_default();
            if let Some(cases) = v.get("cases").and_then(Value::as_array) {
                for c in cases {
                    let t = c["t"].as_f64().expect("case.t must be numeric");
                    labels.insert(case_key(vid, t), c);
                }
            }
        }
    }

    let mut problems = Vec::new();
    for &(vid, t) in positive {
        let key = case_key(vid, t);
        let label = labels.get(&key).copied();
        let ok = label.is_some_and(|l| {
            l.get("visible").and_then(Value::as_bool) == Some(true)
                && l.get("bbox").and_then(parse_bbox4).is_some()
        });
        if !ok {
            problems.push(format!(
                "positive GT case ({vid:?}, {t}) is not visible=true with a 4-number bbox: {label:?}"
            ));
        }
    }
    for &(vid, t) in negative {
        let key = case_key(vid, t);
        let label = labels.get(&key).copied();
        let ok = label.is_some_and(|l| l.get("visible").and_then(Value::as_bool) == Some(false));
        if !ok {
            problems.push(format!(
                "negative GT case ({vid:?}, {t}) is not visible=false: {label:?}"
            ));
        }
    }
    problems
}

fn availability_drift_problems(
    auditable_ids: &BTreeSet<String>,
    unusable: &BTreeMap<String, String>,
    known_missing: &BTreeMap<String, String>,
) -> Vec<String> {
    let missing: BTreeSet<String> = unusable.keys().cloned().collect();
    let expected_missing: BTreeSet<String> = known_missing
        .keys()
        .filter(|id| auditable_ids.contains(*id))
        .cloned()
        .collect();
    if missing == expected_missing {
        return Vec::new();
    }
    let newly_missing: Vec<&String> = missing.difference(&expected_missing).collect();
    let restored: BTreeMap<&String, &String> = expected_missing
        .difference(&missing)
        .map(|id| (id, &known_missing[id]))
        .collect();
    vec![format!(
        "areamap GT video availability drifted from KNOWN_MISSING_GT_IDS: newly_missing={newly_missing:?}, restored_but_pinned={restored:?}, audited={auditable_ids:?}, unusable={unusable:?}"
    )]
}

fn require_gt_video_for_ignored(video_entry: &Value) -> Option<PathBuf> {
    let id = video_entry["id"].as_str().expect("entry.id");
    let video_str = video_entry["video"].as_str().expect("entry.video");
    let video_path = expand_video_path(video_str).unwrap_or_else(|e| panic!("{e}"));
    let known = known_missing_map();
    if let Some(reason) = gt_video_unusable_reason(&video_path) {
        if let Some(pin_reason) = known.get(id) {
            eprintln!("skipping known-missing GT video id={id} ({pin_reason}): {reason}");
            return None;
        }
        panic!(
            "GT video unusable ({reason}, id={id}): {}. Set {OBS_ENV} / {VTUBER_ENV} or restore the sample file (docs/testing-guide.md).",
            video_path.display()
        );
    }
    Some(video_path)
}

fn find_gt_case(video_entry: &Value, t: f64) -> &Value {
    let target = (t * 1000.0).round() as i64;
    video_entry["cases"]
        .as_array()
        .expect("entry.cases must be array")
        .iter()
        .find(|c| {
            let ct = c["t"].as_f64().expect("case.t must be numeric");
            (ct * 1000.0).round() as i64 == target
        })
        .unwrap_or_else(|| panic!("case t={t} not found in entry {}", video_entry["id"]))
}

fn run_seed_locality_case(video_id: &str, t: f64) {
    let gt = load_gt();
    let entry = gt_entry(&gt, video_id);
    let gt_case = find_gt_case(entry, t);
    assert_eq!(gt_case["visible"].as_bool(), Some(true));
    let gt_bbox = parse_bbox4(&gt_case["bbox"])
        .unwrap_or_else(|| panic!("{video_id} t={t}: missing valid 4-number bbox"));
    let Some(video_path) = require_gt_video_for_ignored(entry) else {
        return;
    };

    let matches = [(0, (t - 90.0).max(0.0), t + 90.0)];
    let (results, _warns) = resolve_match_regions(
        &video_path,
        &matches,
        &ResolveMatchRegionsOptions::default(),
    );
    let Some(first) = results.first() else {
        // Best-effort contract: aggregate rate gates enforce proposal recall.
        return;
    };
    let det_box = (
        first.region.x,
        first.region.y,
        first.region.w,
        first.region.h,
    );
    assert!(
        center_in_bbox(det_box, gt_bbox),
        "{video_id} t={t}: detected center ({:.3}, {:.3}) outside GT bbox {gt_bbox:?}; det={det_box:?}",
        det_box.0 + det_box.2 / 2.0,
        det_box.1 + det_box.3 / 2.0
    );
}

fn run_negative_case(video_id: &str, t: f64) {
    let gt = load_gt();
    let entry = gt_entry(&gt, video_id);
    let gt_case = find_gt_case(entry, t);
    assert_eq!(gt_case["visible"].as_bool(), Some(false));
    let Some(video_path) = require_gt_video_for_ignored(entry) else {
        return;
    };

    let matches = [(0, (t - 90.0).max(0.0), t + 90.0)];
    let (results, _warns) = resolve_match_regions(
        &video_path,
        &matches,
        &ResolveMatchRegionsOptions::default(),
    );
    assert!(
        !results.iter().any(|r| r.match_index == 0),
        "{video_id} t={t}: visible=false but match_index=0 was detected: {results:?}"
    );
}

fn run_positive_proposal_rate(group_label: &str, cases: &[(&str, f64)], base_required: usize) {
    let gt = load_gt();
    let known = known_missing_map();
    let mut available: Vec<(PathBuf, f64)> = Vec::new();
    let mut missing_ids: BTreeSet<String> = BTreeSet::new();

    for &(video_id, t) in cases {
        let entry = gt_entry(&gt, video_id);
        let video_path = expand_video_path(entry["video"].as_str().expect("entry.video"))
            .unwrap_or_else(|e| panic!("{e}"));
        if let Some(reason) = gt_video_unusable_reason(&video_path) {
            if known.contains_key(video_id) {
                missing_ids.insert(video_id.to_string());
                continue;
            }
            panic!(
                "{group_label} GT video unusable ({reason}, id={video_id}): {}. Set {OBS_ENV} / {VTUBER_ENV} or restore the sample file (docs/testing-guide.md).",
                video_path.display()
            );
        }
        available.push((video_path, t));
    }

    assert!(
        !available.is_empty(),
        "all {group_label} positive GT videos missing: {missing_ids:?}"
    );
    let required = scaled_requirement(base_required, cases.len(), available.len());
    let mut proposal_count = 0usize;
    for (video_path, t) in &available {
        let matches = [(0, (t - 90.0).max(0.0), t + 90.0)];
        let (results, _) =
            resolve_match_regions(video_path, &matches, &ResolveMatchRegionsOptions::default());
        if !results.is_empty() {
            proposal_count += 1;
        }
    }
    assert!(
        proposal_count >= required,
        "Only {proposal_count}/{} available {group_label} positive cases returned a proposal (need >= {required}; base contract >= {base_required} of {}; missing={missing_ids:?}).",
        available.len(),
        cases.len()
    );
}

#[test]
#[ignore = "real video: G2 areamap"]
fn g2_areamap_positive_proposal_rate_obs() {
    run_positive_proposal_rate("OBS", OBS_POSITIVE_GT_CASES, 3);
}

#[test]
#[ignore = "real video: G2 areamap"]
fn g2_areamap_positive_proposal_rate_masked() {
    run_positive_proposal_rate("masked", MASKED_POSITIVE_GT_CASES, 3);
}

#[test]
#[ignore = "real video: G2 areamap"]
fn g2_areamap_positive_proposal_rate_vtuber() {
    run_positive_proposal_rate("VTuber", VTUBER_POSITIVE_GT_CASES, 6);
}

#[test]
#[ignore = "real video: G2 areamap"]
fn g2_areamap_gt_video_availability() {
    let gt = load_gt();
    let known = known_missing_map();
    let shape = manifest_shape_problems(&gt, EXPECTED_GT_CASES, &known);
    assert!(shape.is_empty(), "manifest shape drift: {shape:#?}");

    let mut auditable = Vec::new();
    for v in gt["videos"].as_array().expect("gt.videos") {
        if gt_root_available(v).unwrap_or_else(|e| panic!("{e}")) {
            auditable.push(v);
        }
    }
    assert!(
        !auditable.is_empty(),
        "no sample root available ({OBS_ENV}={}, {VTUBER_ENV}={})",
        sample_dir(OBS_ENV).display(),
        sample_dir(VTUBER_ENV).display()
    );

    let auditable_ids: BTreeSet<String> = auditable
        .iter()
        .map(|v| v["id"].as_str().expect("id").to_string())
        .collect();
    let mut unusable: BTreeMap<String, String> = BTreeMap::new();
    for v in &auditable {
        let id = v["id"].as_str().expect("id");
        let path = expand_video_path(v["video"].as_str().expect("video")).unwrap();
        if let Some(reason) = gt_video_unusable_reason(&path) {
            unusable.insert(id.to_string(), format!("{reason}: {}", path.display()));
        }
    }
    let drift = availability_drift_problems(&auditable_ids, &unusable, &known);
    assert!(drift.is_empty(), "{drift:#?}");

    let mut undecodable: BTreeMap<String, Vec<f64>> = BTreeMap::new();
    for v in &auditable {
        let id = v["id"].as_str().expect("id");
        if unusable.contains_key(id) || known.contains_key(id) {
            continue;
        }
        let path = expand_video_path(v["video"].as_str().expect("video")).unwrap();
        let source = FfmpegFrameSource::new(&path);
        let pinned_ts = EXPECTED_GT_CASES
            .iter()
            .find(|&&(eid, _)| eid == id)
            .map(|&(_, ts)| ts)
            .unwrap_or(&[]);
        let mut failed = Vec::new();
        for &t in pinned_ts {
            match source.probe_rgb_scaled(t, AREAMAP_WORK_W, AREAMAP_WORK_H) {
                Ok(Some(_)) => {}
                Ok(None) | Err(_) => failed.push(t),
            }
        }
        if !failed.is_empty() {
            undecodable.insert(id.to_string(), failed);
        }
    }
    assert!(
        undecodable.is_empty(),
        "GT video present but no frame decodes at pinned case timestamps: {undecodable:?}"
    );
}

// ---------------------------------------------------------------------------
// Non-ignored manifest, coverage, role, and helper guards (#997 / #992)
// ---------------------------------------------------------------------------

fn toy_gt() -> Value {
    json!({
        "videos": [
            { "id": "a", "video": "${ALLAGANEYE_SAMPLE_VIDEO_DIR}/a.mp4", "cases": [{ "t": 1.0 }, { "t": 2.0 }] },
            { "id": "b", "video": "${ALLAGANEYE_SAMPLE_VIDEO_DIR}/b.mp4", "cases": [{ "t": 3.0 }] },
        ]
    })
}

fn key_set(items: &[(&str, f64)]) -> BTreeSet<CaseKey> {
    items.iter().map(|&(id, t)| case_key(id, t)).collect()
}

fn role_gt(
    positive: &[(&str, f64)],
    negative: &[(&str, f64)],
    positive_visible: bool,
    positive_bbox: Value,
    negative_visible: bool,
    drop: &[(&str, f64)],
) -> Value {
    let videos: Vec<Value> = EXPECTED_GT_CASES
        .iter()
        .map(|&(vid, _)| {
            let mut cases = Vec::new();
            for &(pv, pt) in positive {
                if pv == vid && !drop.contains(&(pv, pt)) {
                    cases.push(
                        json!({ "t": pt, "visible": positive_visible, "bbox": positive_bbox }),
                    );
                }
            }
            for &(nv, nt) in negative {
                if nv == vid && !drop.contains(&(nv, nt)) {
                    cases
                        .push(json!({ "t": nt, "visible": negative_visible, "bbox": Value::Null }));
                }
            }
            json!({ "id": vid, "cases": cases })
        })
        .collect();
    json!({ "videos": videos })
}

#[test]
fn areamap_gt_manifest_shape_coverage_and_roles_are_complete() {
    let gt = load_gt();
    let known = known_missing_map();
    let asserted = asserted_gt_cases();
    let positives = all_positive_cases();

    assert_eq!(
        manifest_shape_problems(&gt, EXPECTED_GT_CASES, &known),
        Vec::<String>::new()
    );
    assert_eq!(
        gt_coverage_problems(&gt, EXPECTED_GT_CASES, &asserted, EXCLUDED_GT_CASES),
        Vec::<String>::new()
    );
    assert_eq!(
        gt_role_problems(&gt, &positives, NEGATIVE_GT_CASES),
        Vec::<String>::new()
    );
    assert!(
        asserted.contains(&case_key("masked-20260527", 120.0))
            && asserted.contains(&case_key("vtuber-gyawa", 150.0))
            && asserted.contains(&case_key("vtuber-shirurori", 350.0)),
        "negative GT cases must be asserted"
    );
    assert!(
        EXCLUDED_GT_CASES
            .iter()
            .any(|&(id, t, _)| id == "obs-20260209-mkv" && (t - 1106.0).abs() < 1e-9),
        "city map window t=1106 must stay explicitly excluded"
    );
    assert!(
        EXCLUDED_GT_CASES
            .iter()
            .any(|&(id, t, _)| id == "obs-20260209-mkv" && (t - 2354.0).abs() < 1e-9),
        "city map window t=2354 must stay explicitly excluded"
    );
    assert!(expand_video_path("/abs/unknown/video.mp4").is_err());
}

#[test]
fn areamap_gt_coverage_problems_red_proofs() {
    let toy_expected: &[(&str, &[f64])] = &[("a", &[1.0, 2.0]), ("b", &[3.0])];

    assert!(gt_coverage_problems(
        &toy_gt(),
        toy_expected,
        &key_set(&[("a", 1.0), ("a", 2.0)]),
        &[("b", 3.0, "no bbox to assert on")],
    )
    .is_empty());

    let mut uncovered_gt = toy_gt();
    uncovered_gt["videos"][1]["cases"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "t": 4.0 }));
    let uncovered = gt_coverage_problems(
        &uncovered_gt,
        &[("a", &[1.0, 2.0]), ("b", &[3.0, 4.0])],
        &key_set(&[("a", 1.0), ("a", 2.0), ("b", 3.0)]),
        &[],
    );
    assert_eq!(uncovered.len(), 1);
    assert!(uncovered[0].contains("neither asserted nor excluded"));
    assert!(uncovered[0].contains("4000"));

    let mut drifted_gt = toy_gt();
    drifted_gt["videos"][0]["cases"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "t": 9.0 }));
    let drifted = gt_coverage_problems(
        &drifted_gt,
        toy_expected,
        &key_set(&[("a", 1.0), ("a", 2.0), ("b", 3.0)]),
        &[],
    );
    assert!(drifted
        .iter()
        .any(|p| p.contains("manifest") && p.contains("9000")));

    let mut dup_gt = toy_gt();
    dup_gt["videos"][1]["cases"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "t": 3.0 }));
    let dup = gt_coverage_problems(
        &dup_gt,
        toy_expected,
        &key_set(&[("a", 1.0), ("a", 2.0), ("b", 3.0)]),
        &[],
    );
    assert!(dup
        .iter()
        .any(|p| p.contains("manifest") && p.contains("3000")));

    let both = gt_coverage_problems(
        &toy_gt(),
        toy_expected,
        &key_set(&[("a", 1.0), ("a", 2.0), ("b", 3.0)]),
        &[("b", 3.0, "stale exclusion")],
    );
    assert!(both
        .iter()
        .any(|p| p.contains("both asserted and excluded")));

    let unpinned = gt_coverage_problems(
        &toy_gt(),
        toy_expected,
        &key_set(&[("a", 1.0), ("a", 2.0), ("b", 3.0), ("c", 7.0)]),
        &[("a", 5.0, "typo timestamp")],
    );
    assert!(unpinned
        .iter()
        .any(|p| p.contains("not pinned") && p.contains("5000") && p.contains("7000")));

    for reason in ["", "   "] {
        let empty = gt_coverage_problems(
            &toy_gt(),
            toy_expected,
            &key_set(&[("a", 1.0), ("a", 2.0)]),
            &[("b", 3.0, reason)],
        );
        assert!(empty
            .iter()
            .any(|p| p.contains("empty reason") && p.contains("3000")));
    }
}

#[test]
fn areamap_gt_role_problems_red_proofs() {
    let positives = all_positive_cases();
    let negatives = NEGATIVE_GT_CASES;

    assert!(gt_role_problems(
        &role_gt(
            &positives,
            negatives,
            true,
            json!([0.0, 0.0, 0.1, 0.1]),
            false,
            &[]
        ),
        &positives,
        negatives,
    )
    .is_empty());

    let no_bbox = gt_role_problems(
        &role_gt(&positives, negatives, true, Value::Null, false, &[]),
        &positives,
        negatives,
    );
    assert_eq!(no_bbox.len(), positives.len());

    let pos_not_visible = gt_role_problems(
        &role_gt(
            &positives,
            negatives,
            false,
            json!([0.0, 0.0, 0.1, 0.1]),
            false,
            &[],
        ),
        &positives,
        negatives,
    );
    assert_eq!(pos_not_visible.len(), positives.len());
    assert!(pos_not_visible
        .iter()
        .all(|p| p.starts_with("positive GT case")));

    let neg_visible = gt_role_problems(
        &role_gt(
            &positives,
            negatives,
            true,
            json!([0.0, 0.0, 0.1, 0.1]),
            true,
            &[],
        ),
        &positives,
        negatives,
    );
    assert_eq!(neg_visible.len(), negatives.len());
    assert!(neg_visible
        .iter()
        .all(|p| p.starts_with("negative GT case")));

    let dropped = [positives[0], negatives[0]];
    let missing = gt_role_problems(
        &role_gt(
            &positives,
            negatives,
            true,
            json!([0.0, 0.0, 0.1, 0.1]),
            false,
            &dropped,
        ),
        &positives,
        negatives,
    );
    assert_eq!(missing.len(), 2);
    assert!(missing.iter().all(|p| p.ends_with(": None")));
}

#[test]
fn areamap_gt_helpers_center_in_bbox_scaled_requirement_and_unusable_reason() {
    let gt_box = (0.1, 0.2, 0.3, 0.4);
    assert!(center_in_bbox((0.2, 0.3, 0.1, 0.1), gt_box));
    assert!(center_in_bbox((0.05, 0.15, 0.1, 0.1), gt_box));
    assert!(!center_in_bbox((0.5, 0.3, 0.1, 0.1), gt_box));

    assert_eq!(scaled_requirement(2, 3, 3), 2);
    assert_eq!(scaled_requirement(2, 3, 2), 2);
    assert_eq!(scaled_requirement(2, 3, 1), 1);
    assert_eq!(scaled_requirement(1, 2, 2), 1);
    assert_eq!(scaled_requirement(1, 2, 1), 1);

    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("absent.mp4");
    assert_eq!(
        gt_video_unusable_reason(&missing).as_deref(),
        Some("not found")
    );
    assert_eq!(
        gt_video_unusable_reason(dir.path()).as_deref(),
        Some("not a regular file")
    );
    let empty = dir.path().join("empty.mp4");
    fs::write(&empty, b"").unwrap();
    assert_eq!(
        gt_video_unusable_reason(&empty).as_deref(),
        Some("zero-byte file")
    );
    let nonempty = dir.path().join("nonempty.mp4");
    fs::write(&nonempty, b"x").unwrap();
    assert_eq!(gt_video_unusable_reason(&nonempty), None);
}

#[test]
fn areamap_gt_availability_drift_is_bidirectional() {
    let auditable: BTreeSet<String> = ["a", "b"].into_iter().map(str::to_string).collect();
    let empty_known: BTreeMap<String, String> = BTreeMap::new();
    let empty_unusable: BTreeMap<String, String> = BTreeMap::new();

    assert!(availability_drift_problems(&auditable, &empty_unusable, &empty_known).is_empty());

    let newly_missing: BTreeMap<String, String> = [("a".to_string(), "not found".to_string())]
        .into_iter()
        .collect();
    let drift_new = availability_drift_problems(&auditable, &newly_missing, &empty_known);
    assert_eq!(drift_new.len(), 1);
    assert!(drift_new[0].contains("newly_missing"));

    let stale_known: BTreeMap<String, String> = [("b".to_string(), "removed earlier".to_string())]
        .into_iter()
        .collect();
    let drift_stale = availability_drift_problems(&auditable, &empty_unusable, &stale_known);
    assert_eq!(drift_stale.len(), 1);
    assert!(drift_stale[0].contains("restored_but_pinned"));
}
