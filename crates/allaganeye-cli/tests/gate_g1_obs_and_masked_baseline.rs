//! G1 OBS / masked baseline regression gates and `#330` Match 6 boundary gate
//! (ports of `tests/test_v030_baseline_regression.py`, `tests/test_masked_baseline_regression.py`,
//! `tests/test_masked_baseline_meta.py`, `tests/test_split_baseline_compare.py`,
//! `tests/split_baseline_compare.py`, `scripts/compare-baseline.py`, and `tests/test_regression_330.py`).
//!
//! Fast corpus / comparator unit tests run in the default `cargo nextest` suite.
//! Real-video tests are marked `#[ignore = ...]` for Windows execution via
//! `cargo nextest run --run-ignored ignored-only -p allaganeye-cli`.

use std::collections::BTreeSet;
use std::env;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use allaganeye_core::system_info::probe_gpu_vendors;
use allaganeye_core::video::capture_region::CaptureRegion;
use allaganeye_core::video::detector::{
    decode_chunk_cpu, probe_single_frame_brightness, CpuChunkDecodeParams,
};
use allaganeye_core::video::frame_source::FfmpegFrameSource;
use allaganeye_core::video::gpu_detector::{decode_chunk, GpuChunkDecodeParams};
use allaganeye_core::video::probe::probe_video;
use assert_cmd::cargo::cargo_bin_cmd;
use serde_json::{json, Value};

const OBS_BASELINES: &[(&str, &str)] = &[
    ("obs-20260116", "obs-20260116.mkv"),
    ("obs-20260118", "obs-20260118.mkv"),
    ("obs-20260119", "obs-20260119.mkv"),
    ("obs-20260127", "obs-20260127.mkv"),
    ("obs-20260209", "obs-20260209.mkv"),
];

const MASKED_BASELINES: &[(&str, &str, &str)] = &[
    (
        "masked-20260527",
        "masked-20260527.mkv",
        "masked-20260527.metadata.json",
    ),
    (
        "masked-20260529",
        "masked-20260529.mkv",
        "masked-20260529.metadata.json",
    ),
];

const MASKED_GT_REQUIRED_FIELDS: &[&str] = &[
    "source_file",
    "source_size_bytes",
    "source_dir_label",
    "source_env_var",
    "detect_command",
    "masked_fallback_used",
    "adjudicated_at",
    "adjudicated_by",
    "matches",
];

const GOLDEN_BRIGHTNESS_TIMESTAMPS: &[f64] = &[4.0, 30.0, 600.0, 1200.0];
const BRIGHTNESS_TOLERANCE: f64 = 2.0;

const MATCH_6_ACTUAL_END_SECONDS: f64 = 8137.0;
const MATCH_6_TOLERANCE_SECONDS: f64 = 10.0;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

fn baseline_dir() -> PathBuf {
    repo_root().join("tests/baselines/v0.3.0")
}

fn sample_dir_from_env(var: &str) -> PathBuf {
    match env::var(var) {
        Ok(v) if !v.trim().is_empty() => PathBuf::from(v),
        _ => repo_root().join("test-data"),
    }
}

fn audio_test_video() -> PathBuf {
    match env::var("ALLAGANEYE_AUDIO_TEST_VIDEO") {
        Ok(v) if !v.trim().is_empty() => PathBuf::from(v),
        _ => repo_root().join("test-data/audio-20260408.mkv"),
    }
}

// --- Pure streaming FIPS 180-4 SHA-256 (zero external crate deps) ---

struct Sha256 {
    state: [u32; 8],
    bit_len: u64,
    buf: [u8; 64],
    buf_len: usize,
}

const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

impl Sha256 {
    fn new() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
                0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
            ],
            bit_len: 0,
            buf: [0; 64],
            buf_len: 0,
        }
    }

    fn compress(state: &mut [u32; 8], block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(SHA256_K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
        state[5] = state[5].wrapping_add(f);
        state[6] = state[6].wrapping_add(g);
        state[7] = state[7].wrapping_add(h);
    }

    fn update(&mut self, mut data: &[u8]) {
        self.bit_len = self.bit_len.wrapping_add((data.len() as u64) * 8);
        if self.buf_len > 0 {
            let take = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                Self::compress(&mut self.state, &self.buf);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            let block: &[u8; 64] = data[..64].try_into().unwrap();
            Self::compress(&mut self.state, block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    fn finalize_hex(mut self) -> String {
        let len_bytes = self.bit_len.to_be_bytes();
        self.buf[self.buf_len] = 0x80;
        self.buf_len += 1;
        if self.buf_len > 56 {
            self.buf[self.buf_len..].fill(0);
            Self::compress(&mut self.state, &self.buf);
            self.buf.fill(0);
        } else {
            self.buf[self.buf_len..56].fill(0);
        }
        self.buf[56..64].copy_from_slice(&len_bytes);
        Self::compress(&mut self.state, &self.buf);
        let mut hex = String::with_capacity(64);
        for word in self.state {
            for b in word.to_be_bytes() {
                hex.push_str(&format!("{b:02x}"));
            }
        }
        hex
    }
}

fn sha256_bytes(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    h.finalize_hex()
}

fn sha256_file(path: &Path) -> String {
    let mut f = File::open(path).unwrap();
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        let n = f.read(&mut buf).unwrap();
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    h.finalize_hex()
}

fn diff_split_against_baseline(out_dir: &Path, expected_splits: &[Value]) -> Vec<String> {
    let mut problems = Vec::new();
    let mut expected_names = BTreeSet::new();
    for sp in expected_splits {
        let name = sp["output_file"].as_str().expect("output_file str");
        let exp_size = sp["size_bytes"].as_u64().expect("size_bytes u64");
        let exp_sha = sp["sha256"].as_str().expect("sha256 str");
        expected_names.insert(name.to_string());

        let produced = out_dir.join(name);
        if !produced.exists() {
            problems.push(format!("missing output: {name}"));
            continue;
        }
        let size = fs::metadata(&produced).unwrap().len();
        if size != exp_size {
            problems.push(format!("{name} size {size} != {exp_size}"));
        }
        let sha = sha256_file(&produced);
        if sha != exp_sha {
            problems.push(format!("{name} sha256 {} != {}", &sha[..12], &exp_sha[..12]));
        }
    }
    let mut produced_names = BTreeSet::new();
    for entry in fs::read_dir(out_dir).unwrap().flatten() {
        let p = entry.path();
        if p.extension().and_then(|s| s.to_str()) == Some("mp4") {
            produced_names.insert(p.file_name().unwrap().to_string_lossy().into_owned());
        }
    }
    for extra in produced_names.difference(&expected_names) {
        problems.push(format!("unexpected output file: {extra}"));
    }
    problems
}

fn project_metadata_baseline(raw: &Value) -> Value {
    json!({
        "matches": raw.get("matches").cloned().unwrap_or_else(|| json!([])),
        "gaps": raw.get("gaps").cloned().unwrap_or_else(|| json!([])),
    })
}

fn compare_metadata_baseline(baseline: &Value, current: &Value) -> bool {
    project_metadata_baseline(baseline) == project_metadata_baseline(current)
}

fn run_detect_compare(video: &Path, baseline_meta: &Path, label: &str) {
    assert!(video.is_file(), "video not found for {label}: {}", video.display());
    let tmp = tempfile::tempdir().unwrap();
    let out_dir = tmp.path().join("out");
    cargo_bin_cmd!("allaganeye")
        .args([
            "detect",
            video.to_str().unwrap(),
            "-o",
            out_dir.to_str().unwrap(),
            "--no-cache",
            "--no-indicators",
        ])
        .assert()
        .success();
    let out_meta = out_dir.join("metadata.json");
    assert!(out_meta.is_file(), "metadata.json not produced for {label}");
    let expected: Value = serde_json::from_str(&fs::read_to_string(baseline_meta).unwrap()).unwrap();
    let actual: Value = serde_json::from_str(&fs::read_to_string(&out_meta).unwrap()).unwrap();
    assert!(
        compare_metadata_baseline(&expected, &actual),
        "baseline diff for {label}\nexpected={}\nactual={}",
        project_metadata_baseline(&expected),
        project_metadata_baseline(&actual)
    );
}

fn run_obs_split_compare(label: &str, relpath: &str) {
    let video = sample_dir_from_env("ALLAGANEYE_SAMPLE_VIDEO_DIR").join(relpath);
    assert!(video.is_file(), "video not found for {label}: {}", video.display());
    let meta_baseline = baseline_dir().join(format!("{label}.metadata.json"));
    let split_baseline = baseline_dir().join(format!("{label}.split.json"));
    assert!(meta_baseline.is_file() && split_baseline.is_file());

    let tmp = tempfile::tempdir().unwrap();
    let mut meta: Value =
        serde_json::from_str(&fs::read_to_string(&meta_baseline).unwrap()).unwrap();
    meta["source"] = Value::String(fs::canonicalize(&video).unwrap().to_string_lossy().into_owned());
    let in_meta = tmp.path().join("metadata.json");
    fs::write(&in_meta, serde_json::to_string(&meta).unwrap()).unwrap();
    let out_dir = tmp.path().join("splits");
    fs::create_dir(&out_dir).unwrap();

    cargo_bin_cmd!("allaganeye")
        .args([
            "split",
            "--from-metadata",
            in_meta.to_str().unwrap(),
            "-o",
            out_dir.to_str().unwrap(),
        ])
        .assert()
        .success();

    let expected: Value =
        serde_json::from_str(&fs::read_to_string(&split_baseline).unwrap()).unwrap();
    let splits = expected["splits"].as_array().expect("splits array");
    let problems = diff_split_against_baseline(&out_dir, splits);
    assert!(
        problems.is_empty(),
        "split bit-exact diff for {label}:\n{}",
        problems.join("\n")
    );
}

fn run_vendor_golden_brightness(vendor: &str) {
    let video = sample_dir_from_env("ALLAGANEYE_SAMPLE_VIDEO_DIR").join("obs-20260116.mkv");
    assert!(video.is_file(), "video not found: {}", video.display());
    if vendor != "cpu" {
        let avail = probe_gpu_vendors();
        assert!(
            avail.iter().any(|v| v == vendor),
            "vendor {vendor} not available on this host (available={avail:?})"
        );
    }
    let meta = probe_video(&video).unwrap();
    let source = FfmpegFrameSource::new(video.clone());
    let region = CaptureRegion::full_frame();

    for &t in GOLDEN_BRIGHTNESS_TIMESTAMPS {
        let ref_b = probe_single_frame_brightness(&source, t, &region);
        let chunk_b = if vendor == "cpu" {
            let params = CpuChunkDecodeParams {
                video_path: &video,
                chunk_start: t,
                chunk_end: t + 0.5,
                sample_interval: 1.0,
                chunk_timestamps: &[t],
                source_fps_num: Some(meta.fps_num),
                source_fps_den: Some(meta.fps_den),
                source_fps: Some(meta.fps),
                is_tail_chunk: false,
                region: region.clone(),
            };
            decode_chunk_cpu(&params).unwrap()[0].1
        } else {
            let params = GpuChunkDecodeParams {
                video_path: &video,
                chunk_start: t,
                chunk_end: t + 0.5,
                sample_interval: 1.0,
                codec: Some("av1"),
                chunk_timestamps: &[t],
                vendor: Some(vendor),
                source_fps_num: Some(meta.fps_num),
                source_fps_den: Some(meta.fps_den),
                source_fps: Some(meta.fps),
                is_tail_chunk: false,
                region: region.clone(),
            };
            let (rows, _stderr) = decode_chunk(&params).unwrap();
            rows[0].1
        };
        assert!(
            (chunk_b - ref_b).abs() <= BRIGHTNESS_TOLERANCE,
            "vendor={vendor} t={t}: chunk brightness {chunk_b:.3} vs probe {ref_b:.3} exceeds ±{BRIGHTNESS_TOLERANCE}"
        );
    }
}

fn run_regression_330(use_gpu: bool) {
    let video = audio_test_video();
    assert!(video.is_file(), "audio-20260408.mkv not found: {}", video.display());
    let tmp = tempfile::tempdir().unwrap();
    let out_dir = tmp.path().join("out");
    let mut cmd = cargo_bin_cmd!("allaganeye");
    cmd.args([
        "detect",
        video.to_str().unwrap(),
        "-o",
        out_dir.to_str().unwrap(),
        "--sample-interval",
        "2.0",
        "--blackout-threshold",
        "15.0",
        "--min-match-duration",
        "300.0",
        "--min-blackout-duration",
        "3.0",
        "--no-cache",
        "--no-indicators",
    ]);
    if use_gpu {
        cmd.arg("--gpu");
    } else {
        cmd.arg("--no-gpu");
    }
    cmd.assert().success();
    let meta: Value =
        serde_json::from_str(&fs::read_to_string(out_dir.join("metadata.json")).unwrap()).unwrap();
    let matches = meta["matches"].as_array().expect("matches array");
    let hits: Vec<&Value> = matches
        .iter()
        .filter(|m| {
            let end = m["end_time"].as_f64().unwrap();
            (end - MATCH_6_ACTUAL_END_SECONDS).abs() <= MATCH_6_TOLERANCE_SECONDS
        })
        .collect();
    assert_eq!(
        hits.len(),
        1,
        "expected exactly 1 match ending within ±{MATCH_6_TOLERANCE_SECONDS}s of {MATCH_6_ACTUAL_END_SECONDS}s, found {}: {matches:?}",
        hits.len()
    );
}

// --- Fast non-ignored tests (run on every PR) ---

#[test]
fn sha256_matches_nist_vectors() {
    assert_eq!(
        sha256_bytes(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        sha256_bytes(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        sha256_bytes(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
        "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
    );
    assert_eq!(
        sha256_bytes(b"abcdefghbcdefghicdefghijdefghijkefghijklfghijklmghijklmnhijklmnoijklmnopjklmnopqklmnopqrlmnopqrsmnopqrstnopqrstu"),
        "cf5b16a778af8380036ce59e7b0492370b249b11e8f07a51afac45037afee9d1"
    );
}

#[test]
fn split_baseline_compare_matching_reports_no_problems() {
    let tmp = tempfile::tempdir().unwrap();
    let f = tmp.path().join("match_001.mp4");
    fs::write(&f, b"hello world").unwrap();
    let expected = [json!({
        "output_file": "match_001.mp4",
        "size_bytes": 11,
        "sha256": sha256_file(&f),
    })];
    assert!(diff_split_against_baseline(tmp.path(), &expected).is_empty());
}

#[test]
fn split_baseline_compare_mismatch_fires() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("match_001.mp4"), b"hello world").unwrap();
    let expected = [
        json!({ "output_file": "match_001.mp4", "size_bytes": 999, "sha256": "aa".repeat(32) }),
        json!({ "output_file": "match_002.mp4", "size_bytes": 1, "sha256": "bb".repeat(32) }),
    ];
    let problems = diff_split_against_baseline(tmp.path(), &expected);
    assert!(problems.iter().any(|p| p.contains("size")));
    assert!(problems.iter().any(|p| p.contains("sha256")));
    assert!(problems.iter().any(|p| p.contains("missing")));
}

#[test]
fn split_baseline_compare_unexpected_output_file_fires() {
    let tmp = tempfile::tempdir().unwrap();
    let f = tmp.path().join("match_001.mp4");
    fs::write(&f, b"hello world").unwrap();
    fs::write(tmp.path().join("match_002.mp4"), b"surprise extra segment").unwrap();
    let expected = [json!({
        "output_file": "match_001.mp4",
        "size_bytes": 11,
        "sha256": sha256_file(&f),
    })];
    let problems = diff_split_against_baseline(tmp.path(), &expected);
    assert!(problems.iter().any(|p| p.contains("unexpected output file")));
    assert!(problems.iter().any(|p| p.contains("match_002.mp4")));
}

#[test]
fn metadata_baseline_compare_projects_matches_and_gaps_only() {
    let a = json!({
        "source": "a.mkv",
        "detected_at": "2026-01-01T00:00:00Z",
        "matches": [{ "index": 1, "start_time": 0.0, "end_time": 10.0 }],
        "gaps": []
    });
    let b = json!({
        "source": "b.mkv",
        "detected_at": "2026-12-26T00:00:00Z",
        "matches": [{ "index": 1, "start_time": 0.0, "end_time": 10.0 }],
        "gaps": []
    });
    assert!(compare_metadata_baseline(&a, &b));
    let c = json!({
        "matches": [{ "index": 1, "start_time": 1.0, "end_time": 10.0 }],
        "gaps": []
    });
    assert!(!compare_metadata_baseline(&a, &c));
}

#[test]
fn obs_baseline_corpus_files_present_and_parseable() {
    for &(label, _) in OBS_BASELINES {
        let meta_path = baseline_dir().join(format!("{label}.metadata.json"));
        let split_path = baseline_dir().join(format!("{label}.split.json"));
        let meta: Value =
            serde_json::from_str(&fs::read_to_string(&meta_path).unwrap()).unwrap();
        let split: Value =
            serde_json::from_str(&fs::read_to_string(&split_path).unwrap()).unwrap();
        assert!(meta["matches"].is_array());
        assert!(split["splits"].as_array().is_some_and(|a| !a.is_empty()));
    }
}

#[test]
fn masked_baseline_set_is_complete() {
    let expected: BTreeSet<String> = MASKED_BASELINES
        .iter()
        .map(|(s, _, _)| (*s).to_string())
        .collect();
    let baseline_stems: BTreeSet<String> = fs::read_dir(baseline_dir())
        .unwrap()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name.strip_prefix("masked-")
                .and_then(|_| name.strip_suffix(".metadata.json"))
                .map(str::to_string)
        })
        .collect();
    assert_eq!(baseline_stems, expected);

    let gt_dir = baseline_dir().join("masked-gt");
    let gt_stems: BTreeSet<String> = fs::read_dir(&gt_dir)
        .unwrap()
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if p.extension().and_then(|s| s.to_str()) != Some("json") {
                return None;
            }
            let stem = p.file_stem()?.to_string_lossy().into_owned();
            stem.starts_with("masked-").then_some(stem)
        })
        .collect();
    assert_eq!(gt_stems, expected);
}

#[test]
fn masked_gt_documents_are_valid() {
    let gt_dir = baseline_dir().join("masked-gt");
    for &(stem, _, _) in MASKED_BASELINES {
        let gt: Value =
            serde_json::from_str(&fs::read_to_string(gt_dir.join(format!("{stem}.json"))).unwrap())
                .unwrap();
        for &field in MASKED_GT_REQUIRED_FIELDS {
            let v = gt.get(field).unwrap_or_else(|| panic!("{stem}: missing {field}"));
            let non_empty = match v {
                Value::Null => false,
                Value::Bool(b) => *b,
                Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0),
                Value::String(s) => !s.is_empty(),
                Value::Array(a) => !a.is_empty(),
                Value::Object(o) => !o.is_empty(),
            };
            assert!(non_empty, "{stem}: field {field} is empty/falsy");
        }
        assert!(gt["source_size_bytes"].as_i64().unwrap() > 0);
        let matches = gt["matches"].as_array().filter(|a| !a.is_empty()).unwrap();
        let mut prev_end: Option<f64> = None;
        for (pos, m) in matches.iter().enumerate() {
            assert_eq!(m["index"].as_u64(), Some((pos + 1) as u64));
            let start = m["start_time"].as_f64().unwrap();
            let end = m["end_time"].as_f64().unwrap();
            assert!(start < end, "{stem}: match {pos} inverted");
            if let Some(pe) = prev_end {
                assert!(start > pe, "{stem}: match {pos} overlaps previous");
            }
            prev_end = Some(end);
        }
    }
}

#[test]
fn masked_baseline_matches_gt_counts() {
    let gt_dir = baseline_dir().join("masked-gt");
    for &(stem, _, meta_name) in MASKED_BASELINES {
        let meta: Value =
            serde_json::from_str(&fs::read_to_string(baseline_dir().join(meta_name)).unwrap())
                .unwrap();
        let gt: Value =
            serde_json::from_str(&fs::read_to_string(gt_dir.join(format!("{stem}.json"))).unwrap())
                .unwrap();
        assert_eq!(
            meta["matches"].as_array().unwrap().len(),
            gt["matches"].as_array().unwrap().len(),
            "{stem}: baseline match count != GT match count"
        );
    }
}

// --- Real-video tests (Windows execution via `--run-ignored ignored-only`) ---

#[test]
#[ignore = "real video: G1 OBS/masked baseline"]
fn g1_obs_detect_20260116() {
    run_detect_compare(
        &sample_dir_from_env("ALLAGANEYE_SAMPLE_VIDEO_DIR").join("obs-20260116.mkv"),
        &baseline_dir().join("obs-20260116.metadata.json"),
        "obs-20260116",
    );
}

#[test]
#[ignore = "real video: G1 OBS/masked baseline"]
fn g1_obs_detect_20260118() {
    run_detect_compare(
        &sample_dir_from_env("ALLAGANEYE_SAMPLE_VIDEO_DIR").join("obs-20260118.mkv"),
        &baseline_dir().join("obs-20260118.metadata.json"),
        "obs-20260118",
    );
}

#[test]
#[ignore = "real video: G1 OBS/masked baseline"]
fn g1_obs_detect_20260119() {
    run_detect_compare(
        &sample_dir_from_env("ALLAGANEYE_SAMPLE_VIDEO_DIR").join("obs-20260119.mkv"),
        &baseline_dir().join("obs-20260119.metadata.json"),
        "obs-20260119",
    );
}

#[test]
#[ignore = "real video: G1 OBS/masked baseline"]
fn g1_obs_detect_20260127() {
    run_detect_compare(
        &sample_dir_from_env("ALLAGANEYE_SAMPLE_VIDEO_DIR").join("obs-20260127.mkv"),
        &baseline_dir().join("obs-20260127.metadata.json"),
        "obs-20260127",
    );
}

#[test]
#[ignore = "real video: G1 OBS/masked baseline"]
fn g1_obs_detect_20260209() {
    run_detect_compare(
        &sample_dir_from_env("ALLAGANEYE_SAMPLE_VIDEO_DIR").join("obs-20260209.mkv"),
        &baseline_dir().join("obs-20260209.metadata.json"),
        "obs-20260209",
    );
}

#[test]
#[ignore = "real video: G1 OBS/masked baseline"]
fn g1_obs_split_20260116() {
    run_obs_split_compare("obs-20260116", "obs-20260116.mkv");
}

#[test]
#[ignore = "real video: G1 OBS/masked baseline"]
fn g1_obs_split_20260118() {
    run_obs_split_compare("obs-20260118", "obs-20260118.mkv");
}

#[test]
#[ignore = "real video: G1 OBS/masked baseline"]
fn g1_obs_split_20260119() {
    run_obs_split_compare("obs-20260119", "obs-20260119.mkv");
}

#[test]
#[ignore = "real video: G1 OBS/masked baseline"]
fn g1_obs_split_20260127() {
    run_obs_split_compare("obs-20260127", "obs-20260127.mkv");
}

#[test]
#[ignore = "real video: G1 OBS/masked baseline"]
fn g1_obs_split_20260209() {
    run_obs_split_compare("obs-20260209", "obs-20260209.mkv");
}

#[test]
#[ignore = "real video: G1 OBS/masked baseline"]
fn g1_vendor_golden_brightness_cpu() {
    run_vendor_golden_brightness("cpu");
}

#[test]
#[ignore = "real video: G1 OBS/masked baseline"]
fn g1_vendor_golden_brightness_nvidia() {
    run_vendor_golden_brightness("nvidia");
}

#[test]
#[ignore = "real video: G1 OBS/masked baseline"]
fn g1_vendor_golden_brightness_amd() {
    run_vendor_golden_brightness("amd");
}

#[test]
#[ignore = "real video: G1 OBS/masked baseline"]
fn g1_masked_detect_20260527() {
    run_detect_compare(
        &sample_dir_from_env("ALLAGANEYE_SAMPLE_VIDEO_DIR_VTUBER").join("masked-20260527.mkv"),
        &baseline_dir().join("masked-20260527.metadata.json"),
        "masked-20260527",
    );
}

#[test]
#[ignore = "real video: G1 OBS/masked baseline"]
fn g1_masked_detect_20260529() {
    run_detect_compare(
        &sample_dir_from_env("ALLAGANEYE_SAMPLE_VIDEO_DIR_VTUBER").join("masked-20260529.mkv"),
        &baseline_dir().join("masked-20260529.metadata.json"),
        "masked-20260529",
    );
}

#[test]
#[ignore = "real video: #330 Match 6 boundary regression"]
fn g1_regression_330_match6_cpu() {
    run_regression_330(false);
}

#[test]
#[ignore = "real video: #330 Match 6 boundary regression"]
fn g1_regression_330_match6_gpu() {
    run_regression_330(true);
}
