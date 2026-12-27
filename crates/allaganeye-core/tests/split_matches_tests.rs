use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use allaganeye_core::config::SplitConfig;
use allaganeye_core::detection::progress::ProgressEmitter;
use allaganeye_core::error::{AllaganEyeError, ErrorKind, Result};
use allaganeye_core::ffmpeg_path::{find_ffmpeg, find_ffprobe};
use allaganeye_core::pipeline::split_matches::{
    estimated_sample_count, format_py_float, parse_metadata_gaps, parse_metadata_matches,
    run_detection_with_emitter, run_detection_with_hooks, run_split_from_metadata_with_hooks,
    run_split_with_hooks, sanitize_indicator_status, BeforeWriteHook, BufferedSplitOutput,
    DetectOverrideHook, DiskFreeHook, EnvHeaderHook, GpuInfoLinesHook, GpuVendorsHook, IsoNowHook,
    PreserveIndicatorsHook, ProbeHook, RunDetectionInput, SplitHooks, SplitOutput,
    SplitRunOptions, SplitVideoHook, INDICATOR_STATUS_SKIPPED,
};
use allaganeye_core::video::capture_region::{CaptureRegion, RegionTimeline};
use allaganeye_core::video::detector::{
    detect_match_boundaries_with_defaults, DetectCallbacks, DetectHooks, DetectOptions,
};
use allaganeye_core::video::detector_alg::MatchBoundary;
use allaganeye_core::video::frame_source::FrameSource;
use allaganeye_core::video::probe::ProbeResult;
use allaganeye_core::video::scorebar_eval::{
    EMBLEM_RELATIVE_POSITIONS, SAMPLE_HEIGHT, SAMPLE_WIDTH, SCOREBAR_V2_PROBE_HEIGHT,
    SCOREBAR_V2_PROBE_WIDTH,
};
use proptest::prelude::*;
use serde_json::{json, Map, Value};
use tempfile::TempDir;

#[derive(Clone)]
struct SharedWriter(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for SharedWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn probe_fixture(duration: f64, codec: &str) -> ProbeResult {
    ProbeResult {
        duration,
        width: 1920,
        height: 1080,
        fps: 60.0,
        fps_num: 60,
        fps_den: 1,
        codec: codec.into(),
        audio_codec: Some("aac".into()),
    }
}

fn sample_boundaries() -> Vec<MatchBoundary> {
    vec![
        MatchBoundary {
            start: 0.0,
            end: 500.0,
            match_type: "fl_match".into(),
            post_match: None,
        },
        MatchBoundary {
            start: 900.0,
            end: 1400.0,
            match_type: "unknown".into(),
            post_match: None,
        },
    ]
}

fn valid_capture_region_timeline() -> RegionTimeline {
    RegionTimeline {
        coarse: CaptureRegion {
            x: 0.1,
            y: 0.0,
            w: 0.76,
            h: 0.042,
            confidence: 0.9,
            source: "band".into(),
        },
        segments: Vec::new(),
        fallback_reason: None,
    }
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

fn stub_split_files(_v: &Path, bounds: &[MatchBoundary], out_dir: &Path, mut cb: Option<&mut dyn FnMut(usize, usize)>) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for i in 0..bounds.len() {
        let p = out_dir.join(format!("match_{:03}.mp4", i + 1));
        fs::write(&p, b"mp4").unwrap();
        files.push(p);
        if let Some(f) = cb.as_deref_mut() {
            f(i + 1, bounds.len());
        }
    }
    Ok(files)
}

#[test]
fn pure_helpers_and_metadata_parsers() {
    assert_eq!(format_py_float(1.0), "1.0");
    assert_eq!(format_py_float(-0.0), "0.0");
    assert_eq!(format_py_float(15.0), "15.0");
    assert_eq!(format_py_float(1.5), "1.5");
    assert_eq!(format_py_float(f64::NAN), "NaN");

    assert_eq!(estimated_sample_count(100.0, 2.0), 50);
    assert_eq!(estimated_sample_count(0.5, 2.0), 1);
    assert_eq!(estimated_sample_count(0.0, 1.0), 1);
    assert_eq!(estimated_sample_count(100.0, 0.0), 1);
    assert_eq!(estimated_sample_count(f64::NAN, 1.0), 1);
    assert_eq!(estimated_sample_count(f64::INFINITY, 1.0), 1);
    assert_eq!(estimated_sample_count(100.0, f64::INFINITY), 1);

    assert_eq!(sanitize_indicator_status(Some(&json!("detected"))), Some("detected"));
    assert_eq!(sanitize_indicator_status(Some(&json!("skipped"))), Some("skipped"));
    assert_eq!(sanitize_indicator_status(Some(&json!("failed"))), Some("failed"));
    assert_eq!(sanitize_indicator_status(Some(&json!("unknown"))), None);
    assert_eq!(sanitize_indicator_status(Some(&json!(1))), None);
    assert_eq!(sanitize_indicator_status(None), None);

    let meta_path = Path::new("meta.json");
    assert_eq!(parse_metadata_matches(&Map::new(), meta_path).unwrap_err().kind(), ErrorKind::InputFile);
    let empty_m = json!({"matches": []});
    assert!(parse_metadata_matches(empty_m.as_object().unwrap(), meta_path)
        .unwrap_err()
        .message()
        .contains("no match entries"));
    let non_obj = json!({"matches": [42]});
    assert!(parse_metadata_matches(non_obj.as_object().unwrap(), meta_path)
        .unwrap_err()
        .message()
        .contains("non-object match entry"));
    let missing_ts = json!({"matches": [{"start_time": true, "end_time": 10.0}]});
    assert!(parse_metadata_matches(missing_ts.as_object().unwrap(), meta_path)
        .unwrap_err()
        .message()
        .contains("start_time/end_time"));
    let ok_m = json!({"matches": [
        {"start_time": 0.0, "end_time": 100.0, "type": "fl_match"},
        {"start_time": 110.0, "end_time": 200.0, "post_match": true}
    ]});
    let parsed = parse_metadata_matches(ok_m.as_object().unwrap(), meta_path).unwrap();
    assert_eq!(parsed.len(), 2);
    assert_eq!(parsed[0].match_type, "fl_match");
    assert_eq!(parsed[0].post_match, None);
    assert_eq!(parsed[1].match_type, "unknown");
    assert_eq!(parsed[1].post_match, Some(true));

    let gaps_val = json!({"gaps": [
        "bad",
        {"start_time": 10.0, "end_time": 400.0},
        {"start_time": 500.0, "end_time": 900.0, "duration": 400.0}
    ]});
    let gaps = parse_metadata_gaps(gaps_val.as_object().unwrap());
    assert_eq!(gaps.len(), 1);
    assert_eq!(gaps[0].duration, 400.0);
    assert!(parse_metadata_gaps(&Map::new()).is_empty());
}

#[test]
fn run_split_happy_path_verbose_post_match_and_cache_roundtrip() {
    let dir = TempDir::new().unwrap();
    let video = dir.path().join("rec.mp4");
    fs::write(&video, vec![7u8; 10_000]).unwrap();
    let out_dir = dir.path().join("out");
    let cfg = SplitConfig {
        output_dir: out_dir.clone(),
        vtuber: true,
        masked: true,
        keep_trailing: true,
        blackout_threshold: 18.0,
        min_match_duration: 240.0,
        min_blackout_duration: 2.5,
        workers: Some(4),
        ..SplitConfig::default()
    };

    let seen_opts: Rc<RefCell<Option<DetectOptions>>> = Rc::new(RefCell::new(None));
    let seen_opts_c = Rc::clone(&seen_opts);
    let detect_calls = Rc::new(RefCell::new(0usize));
    let dc = Rc::clone(&detect_calls);
    let split_bounds: Rc<RefCell<Vec<MatchBoundary>>> = Rc::new(RefCell::new(Vec::new()));
    let sb = Rc::clone(&split_bounds);
    let disk_bounds: Rc<RefCell<usize>> = Rc::new(RefCell::new(0));
    let db = Rc::clone(&disk_bounds);

    let probe_fn: &ProbeHook<'_> = &|_| Ok(probe_fixture(7500.0, "h264"));
    let detect_fn: &DetectOverrideHook<'_> = &|opts, stats, cbs| {
        *dc.borrow_mut() += 1;
        *seen_opts_c.borrow_mut() = Some(opts.clone());
        if let Some(st) = stats {
            st.mode = Some("GPU".into());
            st.pass1_samples = Some(100);
            st.pass1_blackout_frames = Some(5);
            st.pass1_elapsed_s = Some(1.2);
        }
        if let Some(cb) = cbs.brightness.as_deref_mut() {
            cb(&[(0.0, 100.0), (100.0, 20.0), (200.0, 120.0)]);
        }
        if let Some(cb) = cbs.masked_fallback.as_deref_mut() {
            cb();
        }
        if let Some(cb) = cbs.region.as_deref_mut() {
            cb(&valid_capture_region_timeline());
        }
        if let Some(cb) = cbs.progress.as_deref_mut() {
            cb(50, 100, 2);
        }
        if let Some(cb) = cbs.chunk_dispatch.as_deref_mut() {
            cb(2);
        }
        if let Some(cb) = cbs.chunk_progress.as_deref_mut() {
            cb(1, 2, 10.0);
        }
        if let Some(cb) = cbs.refine_progress.as_deref_mut() {
            cb(1, 1);
        }
        if let Some(cb) = cbs.scorebar_progress.as_deref_mut() {
            cb(1, 1);
        }
        let mut res = sample_boundaries();
        res.push(MatchBoundary {
            start: 1500.0,
            end: 1900.0,
            match_type: "unknown".into(),
            post_match: Some(true),
        });
        Ok(res)
    };
    let split_fn: &SplitVideoHook<'_> = &|v, bounds, o, cb| {
        *sb.borrow_mut() = bounds.to_vec();
        stub_split_files(v, bounds, o, cb)
    };
    let vendors_fn: &GpuVendorsHook<'_> = &|| vec!["nvidia".into()];
    let gpu_lines_fn: &GpuInfoLinesHook<'_> = &|| vec!["RTX 4090 (24GB VRAM)".into()];
    let disk_fn: &DiskFreeHook<'_> = &|_| {
        *db.borrow_mut() += 1;
        Some(1_000_000_000)
    };
    let env_fn: &EnvHeaderHook<'_> = &|_| vec!["allaganeye 0.5.0 (mock env)".into()];
    let ts_seq = Rc::new(RefCell::new(0usize));
    let iso_fn: &IsoNowHook<'_> = &|| {
        let mut n = ts_seq.borrow_mut();
        *n += 1;
        format!("2026-12-22T00:00:0{}Z", *n)
    };

    let mut hooks = SplitHooks {
        probe: Some(probe_fn),
        split_video: Some(split_fn),
        detect_override: Some(detect_fn),
        gpu_vendors: Some(vendors_fn),
        gpu_info_lines: Some(gpu_lines_fn),
        disk_free: Some(disk_fn),
        env_header: Some(env_fn),
        iso_now: Some(iso_fn),
        cpu_count_override: Some(8),
        ..SplitHooks::default()
    };
    let opts = SplitRunOptions {
        verbose: true,
        quiet: false,
        indicators: false,
        cwd_override: Some(dir.path().to_path_buf()),
    };
    let mut out = BufferedSplitOutput::default();
    let res = run_split_with_hooks(&video, &cfg, &opts, &mut hooks, &mut out).unwrap();
    assert!(!res.cached && !res.dry_run);
    assert_eq!(res.output_files.len(), 2);
    assert_eq!(split_bounds.borrow().len(), 2);
    assert_eq!(*detect_calls.borrow(), 1);
    assert_eq!(*disk_bounds.borrow(), 1);

    let captured_opts = seen_opts.borrow().clone().unwrap();
    assert!(captured_opts.vtuber && captured_opts.masked && captured_opts.keep_trailing);
    assert!(captured_opts.use_gpu);
    assert_eq!(captured_opts.gpu_vendor.as_deref(), Some("nvidia"));
    assert_eq!(captured_opts.sample_interval, 3.0);
    assert_eq!(captured_opts.workers, Some(4));
    assert_eq!(captured_opts.codec.as_deref(), Some("h264"));

    let joined = out.stdout.join("\n");
    assert!(joined.contains("allaganeye 0.5.0 (mock env)"));
    assert!(joined.contains("Probing: rec.mp4"));
    assert!(joined.contains("Codec: h264"));
    assert!(joined.contains("Auto-selected GPU mode (codec: h264)"));
    assert!(joined.contains("GPU vendor: nvidia"));
    assert!(joined.contains("Auto-adjusted sample interval: 1.0s -> 3.0s"));
    assert!(joined.contains("audio=frozen, vtuber=on, masked=on"));
    assert!(joined.contains("  Pass 1 (GPU): 100 samples"));
    assert!(joined.contains("  Region: band(0.10,0.00,0.76,0.04)"));
    assert!(joined.contains("  Gap: 08:20 - 15:00 (6m40s)"));
    assert!(joined.contains("  Splitting: 2 matches, "));
    assert!(joined.contains("Total: "));
    assert!(out.progress_events.contains(&"scan_start:2500:true".into()));
    assert!(out.progress_events.contains(&"scan:50/100:2".into()));
    assert!(out.progress_events.contains(&"chunk_dispatch:2".into()));
    assert!(out.progress_events.contains(&"chunk:1/2:10.0".into()));
    assert!(out.progress_events.contains(&"refine:1/1".into()));
    assert!(out.progress_events.contains(&"scorebar:1/1".into()));
    assert!(out.progress_events.contains(&"split_start:2".into()));
    assert!(out.progress_events.contains(&"split:2/2".into()));

    let meta = read_json(res.metadata_path.as_ref().unwrap());
    assert_eq!(meta["schema_version"], "1");
    assert_eq!(meta["indicator_status"], INDICATOR_STATUS_SKIPPED);
    assert_eq!(meta["detection_params"]["masked_fallback_used"], true);
    assert_eq!(meta["system_info"]["gpu_vendor_used"], "nvidia");
    assert_eq!(meta["matches"].as_array().unwrap().len(), 3);
    assert_eq!(meta["matches"][0]["output_file"], "match_001.mp4");
    assert_eq!(meta["matches"][2]["post_match"], true);
    assert!(meta["matches"][2].get("output_file").is_none());
    assert!(meta.get("brightness_samples").is_some());
    assert_eq!(meta["capture_regions"]["coarse"]["source"], "band");
    assert_eq!(meta["gaps"].as_array().unwrap().len(), 1);
    assert_eq!(meta["warnings"], json!([]));

    // Second run hits v5 cache, skips detection, omits brightness_samples and Region:, clears gpu_vendor_used.
    let mut out_hit = BufferedSplitOutput::default();
    let res_hit = run_split_with_hooks(&video, &cfg, &opts, &mut hooks, &mut out_hit).unwrap();
    assert!(res_hit.cached && !res_hit.dry_run);
    assert_eq!(*detect_calls.borrow(), 1);
    let hit_stdout = out_hit.stdout.join("\n");
    assert!(hit_stdout.contains("Cache hit: detection params from .detection_cache.json"));
    assert!(hit_stdout.contains("(cached)"));
    assert!(!hit_stdout.contains("  Region:"));
    assert!(hit_stdout.contains("  Gap: 08:20 - 15:00"));
    assert!(hit_stdout.contains("  Splitting: 2 matches, "));
    assert!(hit_stdout.contains("Total: "));
    let hit_meta = read_json(res_hit.metadata_path.as_ref().unwrap());
    assert!(hit_meta.get("brightness_samples").is_none());
    assert!(hit_meta["system_info"]["gpu_vendor_used"].is_null());
    assert_eq!(hit_meta["detection_params"]["masked_fallback_used"], true);
    assert_eq!(hit_meta["capture_regions"]["coarse"]["source"], "band");

    // --no-cache skips cache read and re-runs detection while saving fresh cache.
    let no_cache_cfg = SplitConfig {
        no_cache: true,
        ..cfg.clone()
    };
    let mut out_nc = BufferedSplitOutput::default();
    let res_nc = run_split_with_hooks(&video, &no_cache_cfg, &opts, &mut hooks, &mut out_nc).unwrap();
    assert!(!res_nc.cached);
    assert_eq!(*detect_calls.borrow(), 2);

    // Dry-run cache hit suppresses split and prints dry-run message + Total.
    let dry_cfg = SplitConfig {
        dry_run: true,
        ..cfg.clone()
    };
    let mut out_dry = BufferedSplitOutput::default();
    let res_dry = run_split_with_hooks(&video, &dry_cfg, &opts, &mut hooks, &mut out_dry).unwrap();
    assert!(res_dry.cached && res_dry.dry_run && res_dry.metadata_path.is_none());
    assert!(out_dry.stdout.join("\n").contains("Dry run: skipping split"));
    assert!(out_dry.stdout.join("\n").contains("Total: "));

    // Quiet dry-run emits empty stdout.
    let quiet_opts = SplitRunOptions {
        quiet: true,
        ..opts.clone()
    };
    let mut out_qd = BufferedSplitOutput::default();
    let _ = run_split_with_hooks(&video, &dry_cfg, &quiet_opts, &mut hooks, &mut out_qd).unwrap();
    assert!(out_qd.stdout.is_empty());

    // Malformed capture_regions in cache logs a warning on hit.
    let cache_path = out_dir.join(".detection_cache.json");
    let mut cache_val = read_json(&cache_path);
    cache_val["capture_regions"] = json!({"bad": true});
    fs::write(&cache_path, serde_json::to_string(&cache_val).unwrap()).unwrap();
    let mut out_mal = BufferedSplitOutput::default();
    let res_mal = run_split_with_hooks(&video, &cfg, &quiet_opts, &mut hooks, &mut out_mal).unwrap();
    assert!(res_mal.cached);
    assert!(out_mal.warnings.iter().any(|w| w.contains("malformed capture_regions")));

    // Verbose + quiet suppresses all verbose lines (GPU auto-select, stats, Region, Gap, Splitting, Total).
    let mut out_vq = BufferedSplitOutput::default();
    let _ = run_split_with_hooks(&video, &no_cache_cfg, &quiet_opts, &mut hooks, &mut out_vq).unwrap();
    let vq_stdout = out_vq.stdout.join("\n");
    assert!(vq_stdout.starts_with("\nOutput: "), "got: {vq_stdout}");
    for hidden in ["Auto-selected", "Detecting match boundaries", "Pass 1", "Region:", "Gap:", "Splitting:", "Total:"] {
        assert!(!vq_stdout.contains(hidden), "unexpected {hidden:?} in {vq_stdout}");
    }

    // Default env header hook emits real version / CPU / Memory / Disk lines.
    hooks.env_header = None;
    let mut out_env = BufferedSplitOutput::default();
    let _ = run_split_with_hooks(&video, &no_cache_cfg, &opts, &mut hooks, &mut out_env).unwrap();
    let env_stdout = out_env.stdout.join("\n");
    for token in ["allaganeye ", "  CPU: ", "  Memory: ", "  Disk: "] {
        assert!(env_stdout.contains(token), "missing {token:?} in {env_stdout}");
    }
}

#[test]
fn run_split_errors_quiet_indicators_and_relative_output_paths() {
    let dir = TempDir::new().unwrap();
    let video = dir.path().join("v.mp4");
    fs::write(&video, vec![1u8; 10_000]).unwrap();
    let probe_fn: &ProbeHook<'_> = &|_| Ok(probe_fixture(1000.0, ""));
    let split_fn: &SplitVideoHook<'_> = &stub_split_files;
    let ok_detect: &DetectOverrideHook<'_> = &|_, _, _| Ok(sample_boundaries());
    let empty_detect: &DetectOverrideHook<'_> = &|_, stats, _| {
        if let Some(st) = stats {
            st.mode = Some("CPU".into());
            st.pass1_samples = Some(10);
        }
        Ok(Vec::new())
    };
    let vendors_fn: &GpuVendorsHook<'_> = &Vec::new;
    let gpu_lines_fn: &GpuInfoLinesHook<'_> = &Vec::new;
    let tight_disk: &DiskFreeHook<'_> = &|_| Some(12_000);
    let tiny_disk: &DiskFreeHook<'_> = &|_| Some(100);
    let iso_seq = Rc::new(RefCell::new(0usize));
    let iso_fn: &IsoNowHook<'_> = &|| {
        let mut n = iso_seq.borrow_mut();
        *n += 1;
        format!("2026-12-22T01:00:0{}Z", *n)
    };

    // Config validation error (exit 5).
    let bad_cfg = SplitConfig {
        output_dir: dir.path().join("bad"),
        sample_interval: 0.0,
        ..SplitConfig::default()
    };
    let mut hooks = SplitHooks::default();
    let mut out = BufferedSplitOutput::default();
    assert_eq!(
        run_split_with_hooks(&video, &bad_cfg, &SplitRunOptions::default(), &mut hooks, &mut out)
            .unwrap_err()
            .kind(),
        ErrorKind::ConfigValidation
    );

    // Probe error (exit 3).
    let fail_probe: &ProbeHook<'_> = &|_| Err(AllaganEyeError::video_processing("probe boom"));
    let mut p_hooks = SplitHooks {
        probe: Some(fail_probe),
        ..SplitHooks::default()
    };
    let cfg = SplitConfig {
        output_dir: dir.path().join("out"),
        no_cache: true,
        ..SplitConfig::default()
    };
    assert_eq!(
        run_split_with_hooks(&video, &cfg, &SplitRunOptions::default(), &mut p_hooks, &mut out)
            .unwrap_err()
            .kind(),
        ErrorKind::VideoProcessing
    );

    // Empty detection returns exit 4 with audio_hits=disabled and stats.* context.
    let mut e_hooks = SplitHooks {
        probe: Some(probe_fn),
        detect_override: Some(empty_detect),
        gpu_vendors: Some(vendors_fn),
        gpu_info_lines: Some(gpu_lines_fn),
        ..SplitHooks::default()
    };
    let det_err = run_split_with_hooks(
        &video,
        &cfg,
        &SplitRunOptions {
            verbose: true,
            quiet: true,
            ..SplitRunOptions::default()
        },
        &mut e_hooks,
        &mut out,
    )
    .unwrap_err();
    assert_eq!(det_err.kind(), ErrorKind::Detection);
    assert!(det_err.context().iter().any(|(k, v)| k == "audio_hits" && v == "disabled"));
    assert!(det_err.context().iter().any(|(k, v)| k == "stats.mode" && v == "CPU"));

    // Disk space insufficient -> exit 1.
    let mut disk_err_hooks = SplitHooks {
        probe: Some(probe_fn),
        detect_override: Some(ok_detect),
        split_video: Some(split_fn),
        gpu_vendors: Some(vendors_fn),
        gpu_info_lines: Some(gpu_lines_fn),
        disk_free: Some(tiny_disk),
        ..SplitHooks::default()
    };
    let disk_err = run_split_with_hooks(&video, &cfg, &SplitRunOptions::default(), &mut disk_err_hooks, &mut out)
        .unwrap_err();
    assert_eq!(disk_err.kind(), ErrorKind::General);
    assert!(disk_err.message().contains("Not enough disk space"));

    // Tight disk emits warning on stderr, plus indicators=true invokes before_write and updates completed_at.
    let bw_called = Rc::new(RefCell::new(None::<bool>));
    let bw_c = Rc::clone(&bw_called);
    let mut bw_fn = |payload: &mut Map<String, Value>,
                     cache_hit: bool,
                     _probe: &ProbeResult,
                     _output: &mut dyn SplitOutput|
     -> Result<()> {
        *bw_c.borrow_mut() = Some(cache_hit);
        payload.insert("indicator_status".into(), json!("detected"));
        Ok(())
    };
    let bw_ref: &mut BeforeWriteHook<'_> = &mut bw_fn;
    let rel_cfg = SplitConfig {
        output_dir: PathBuf::from("rel_out"),
        no_cache: true,
        ..SplitConfig::default()
    };
    let mut ok_hooks = SplitHooks {
        probe: Some(probe_fn),
        detect_override: Some(ok_detect),
        split_video: Some(split_fn),
        gpu_vendors: Some(vendors_fn),
        gpu_info_lines: Some(gpu_lines_fn),
        disk_free: Some(tight_disk),
        iso_now: Some(iso_fn),
        before_write: Some(bw_ref),
        ..SplitHooks::default()
    };
    let rel_out = dir.path().join("rel_out");
    let mut rel_cfg_real = rel_cfg;
    rel_cfg_real.output_dir = rel_out.clone();
    let mut tight_out = BufferedSplitOutput::default();
    let ind_res = run_split_with_hooks(
        &video,
        &rel_cfg_real,
        &SplitRunOptions {
            indicators: true,
            cwd_override: Some(dir.path().to_path_buf()),
            ..SplitRunOptions::default()
        },
        &mut ok_hooks,
        &mut tight_out,
    )
    .unwrap();
    assert_eq!(*bw_called.borrow(), Some(false));
    assert!(tight_out.stderr.iter().any(|l| l.contains("free space is tight")));
    let ind_meta = read_json(ind_res.metadata_path.as_ref().unwrap());
    assert_eq!(ind_meta["indicator_status"], "detected");
    assert_ne!(ind_meta["detection_started_at"], ind_meta["detection_completed_at"]);

    // mkdir failure (parent is a regular file) -> exit 1.
    let file_parent = dir.path().join("not_a_dir");
    fs::write(&file_parent, b"x").unwrap();
    let mkdir_cfg = SplitConfig {
        output_dir: file_parent.join("sub"),
        no_cache: true,
        ..SplitConfig::default()
    };
    let mut mk_hooks = SplitHooks {
        probe: Some(probe_fn),
        detect_override: Some(ok_detect),
        split_video: Some(split_fn),
        gpu_vendors: Some(vendors_fn),
        gpu_info_lines: Some(gpu_lines_fn),
        disk_free: Some(&|_| Some(1_000_000)),
        ..SplitHooks::default()
    };
    assert!(run_split_with_hooks(&video, &mkdir_cfg, &SplitRunOptions::default(), &mut mk_hooks, &mut out)
        .unwrap_err()
        .message()
        .contains("Cannot create output directory"));

    // metadata.json write failure (metadata.json is a directory) -> exit 1.
    let meta_dir_out = dir.path().join("meta_is_dir");
    fs::create_dir_all(meta_dir_out.join("metadata.json")).unwrap();
    let meta_fail_cfg = SplitConfig {
        output_dir: meta_dir_out,
        no_cache: true,
        ..SplitConfig::default()
    };
    assert!(run_split_with_hooks(&video, &meta_fail_cfg, &SplitRunOptions::default(), &mut mk_hooks, &mut out)
        .unwrap_err()
        .message()
        .contains("Cannot write metadata"));

    // Quiet run still outputs Output: / file list / Metadata: (and resolves relative output_dir via cwd_override).
    let quiet_out_dir = dir.path().join("q_out");
    let q_cfg = SplitConfig {
        output_dir: quiet_out_dir.clone(),
        no_cache: true,
        ..SplitConfig::default()
    };
    let mut q_buf = BufferedSplitOutput::default();
    let _ = run_split_with_hooks(
        &video,
        &q_cfg,
        &SplitRunOptions {
            quiet: true,
            cwd_override: Some(dir.path().to_path_buf()),
            ..SplitRunOptions::default()
        },
        &mut mk_hooks,
        &mut q_buf,
    )
    .unwrap();
    assert!(q_buf.stdout[0].starts_with("\nOutput: "));
    assert_eq!(q_buf.stdout[1], "  match_001.mp4");
    assert_eq!(q_buf.stdout[2], "  match_002.mp4");
    assert!(q_buf.stdout[3].starts_with("Metadata: "));
}

#[test]
fn run_detection_with_emitter_overrides_quiet_and_text_mode_respects_quiet() {
    let probe = probe_fixture(120.0, "h264");
    let cfg = SplitConfig::default();
    let input = RunDetectionInput {
        video_path: Path::new("v.mp4"),
        probe: &probe,
        effective_interval: 2.0,
        config: &cfg,
        quiet: true,
        use_gpu: true,
        gpu_vendor: Some("nvidia"),
        live_samples: None,
    };
    let detect_fn: &DetectOverrideHook<'_> = &|_, _, cbs| {
        if let Some(cb) = cbs.progress.as_deref_mut() {
            cb(30, 60, 1);
        }
        if let Some(cb) = cbs.chunk_dispatch.as_deref_mut() {
            cb(3);
        }
        if let Some(cb) = cbs.chunk_progress.as_deref_mut() {
            cb(1, 3, 5.5);
            cb(2, 3, 0.0);
        }
        if let Some(cb) = cbs.refine_progress.as_deref_mut() {
            cb(1, 2);
        }
        if let Some(cb) = cbs.scorebar_progress.as_deref_mut() {
            cb(2, 2);
        }
        Ok(sample_boundaries())
    };
    let buf = Arc::new(Mutex::new(Vec::<u8>::new()));
    let mut emitter = ProgressEmitter::with_writer_and_clock(true, SharedWriter(Arc::clone(&buf)), || 1.0);
    let _ = run_detection_with_emitter(&input, None, Some(detect_fn), &DetectHooks::default(), &mut emitter).unwrap();
    let text = String::from_utf8(buf.lock().unwrap().clone()).unwrap();
    let events: Vec<Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(events.len(), 7);
    assert_eq!(events[0]["phase"], "scan");
    assert_eq!(events[0]["completed"], 0);
    assert_eq!(events[0]["total"], 60);
    assert_eq!(events[1]["blackout_frames"], 1);
    assert_eq!(events[2]["phase"], "chunk_dispatch");
    assert_eq!(events[2]["chunks"], 3);
    assert_eq!(events[3]["eta_s"], 5.5);
    assert!(events[4].get("eta_s").is_none());
    assert_eq!(events[5]["phase"], "refine");
    assert_eq!(events[6]["phase"], "scorebar");

    // Text mode with quiet=true suppresses all progress callbacks.
    let mut quiet_out = BufferedSplitOutput::default();
    let _ = run_detection_with_hooks(&input, None, Some(detect_fn), &DetectHooks::default(), &mut quiet_out).unwrap();
    assert!(quiet_out.progress_events.is_empty());
}

#[test]
fn run_split_from_metadata_preserves_sanitizes_and_validates() {
    let dir = TempDir::new().unwrap();
    let video = dir.path().join("input.mp4");
    fs::write(&video, vec![1u8; 20_000]).unwrap();
    let meta_path = dir.path().join("metadata.json");
    let out_dir = dir.path().join("re_out");
    let cfg = SplitConfig {
        output_dir: out_dir.clone(),
        ..SplitConfig::default()
    };

    // Missing / invalid JSON / future schema / missing source -> exit 2.
    let mut hooks = SplitHooks::default();
    let mut out = BufferedSplitOutput::default();
    assert_eq!(
        run_split_from_metadata_with_hooks(&dir.path().join("nope.json"), &cfg, &SplitRunOptions::default(), &mut hooks, &mut out)
            .unwrap_err()
            .kind(),
        ErrorKind::InputFile
    );
    fs::write(&meta_path, "{bad").unwrap();
    assert_eq!(
        run_split_from_metadata_with_hooks(&meta_path, &cfg, &SplitRunOptions::default(), &mut hooks, &mut out)
            .unwrap_err()
            .kind(),
        ErrorKind::InputFile
    );
    fs::write(&meta_path, r#"{"schema_version":"99","source":"input.mp4","matches":[]}"#).unwrap();
    assert_eq!(
        run_split_from_metadata_with_hooks(&meta_path, &cfg, &SplitRunOptions::default(), &mut hooks, &mut out)
            .unwrap_err()
            .kind(),
        ErrorKind::InputFile
    );

    // Rich metadata (legacy absent schema_version, relative source, note dropped, timestamps/brightness/warnings/regions/status/post_match/masked_fallback preserved).
    let cr = serde_json::to_value(valid_capture_region_timeline()).unwrap();
    let rich = json!({
        "source": "input.mp4",
        "source_duration": 1800.0,
        "detected_at": "2026-04-22T00:00:00Z",
        "detection_started_at": "2026-04-22T00:00:00Z",
        "detection_completed_at": "2026-04-22T00:04:27Z",
        "note": "legacy note",
        "detection_params": {"sample_interval": 2.0, "masked_fallback_used": true},
        "brightness_samples": {"interval_s": 10.0, "values": [12.5, 44.0]},
        "warnings": [{"code": "post_match_trailing_dropped", "severity": "warn"}, {"bad": 1}],
        "capture_regions": cr,
        "indicator_status": "detected",
        "events": [{"signal_id": "ko_indicator", "timestamp_s": 12.0}],
        "matches": [
            {"index": 1, "start_time": 0.0, "end_time": 500.0, "type": "fl_match"},
            {"index": 2, "start_time": 900.0, "end_time": 1200.0, "post_match": true}
        ],
        "gaps": [{"start_time": 500.0, "end_time": 900.0, "duration": 400.0}]
    });
    fs::write(&meta_path, serde_json::to_string(&rich).unwrap()).unwrap();

    let probe_fn: &ProbeHook<'_> = &|_| Ok(probe_fixture(1800.0, "h264"));
    let split_bounds: Rc<RefCell<Vec<MatchBoundary>>> = Rc::new(RefCell::new(Vec::new()));
    let sb = Rc::clone(&split_bounds);
    let split_fn: &SplitVideoHook<'_> = &|v, bounds, o, cb| {
        *sb.borrow_mut() = bounds.to_vec();
        stub_split_files(v, bounds, o, cb)
    };
    let vendors_fn: &GpuVendorsHook<'_> = &|| vec!["nvidia".into()];
    let gpu_lines_fn: &GpuInfoLinesHook<'_> = &Vec::new;
    let disk_fn: &DiskFreeHook<'_> = &|_| Some(1_000_000_000);
    let preserve_fn: &PreserveIndicatorsHook<'_> = &|src, dst, sink| {
        if let Some(ev) = src.get("events") {
            dst.insert("events".into(), ev.clone());
        }
        sink.warning_log("hook note");
    };
    let mut rich_hooks = SplitHooks {
        probe: Some(probe_fn),
        split_video: Some(split_fn),
        gpu_vendors: Some(vendors_fn),
        gpu_info_lines: Some(gpu_lines_fn),
        disk_free: Some(disk_fn),
        preserve_indicators: Some(preserve_fn),
        ..SplitHooks::default()
    };
    let mut rich_out = BufferedSplitOutput::default();
    let res = run_split_from_metadata_with_hooks(
        &meta_path,
        &cfg,
        &SplitRunOptions {
            verbose: true,
            ..SplitRunOptions::default()
        },
        &mut rich_hooks,
        &mut rich_out,
    )
    .unwrap();
    assert_eq!(split_bounds.borrow().len(), 1);
    assert!(rich_out.stdout.join("\n").contains("Splitting 2 match(es) from metadata.json"));
    assert!(rich_out.stdout.join("\n").contains("  Source: "));
    assert!(rich_out.warnings.contains(&"hook note".to_string()));
    for unexpected in ["brightness_samples", "capture_regions", "indicator_status"] {
        assert!(!rich_out.warnings.iter().any(|w| w.contains(unexpected)), "unexpected warning for {unexpected}: {:?}", rich_out.warnings);
    }

    // verbose + quiet suppresses Source:, Splitting:, and Total: in run_split_from_metadata_with_hooks.
    let mut rich_vq_out = BufferedSplitOutput::default();
    let _ = run_split_from_metadata_with_hooks(
        &meta_path,
        &cfg,
        &SplitRunOptions {
            verbose: true,
            quiet: true,
            ..SplitRunOptions::default()
        },
        &mut rich_hooks,
        &mut rich_vq_out,
    )
    .unwrap();
    let rich_vq_stdout = rich_vq_out.stdout.join("\n");
    assert!(rich_vq_stdout.starts_with("\nOutput: "), "got: {rich_vq_stdout}");
    assert!(!rich_vq_stdout.contains("  Source: "));
    assert!(!rich_vq_stdout.contains("Splitting:"));
    assert!(!rich_vq_stdout.contains("Total:"));
    let written = read_json(res.metadata_path.as_ref().unwrap());
    assert!(written.get("note").is_none());
    assert_eq!(written["detection_started_at"], "2026-04-22T00:00:00Z");
    assert_eq!(written["detection_completed_at"], "2026-04-22T00:04:27Z");
    assert_eq!(written["detection_params"]["sample_interval"], 2.0);
    assert_eq!(written["detection_params"]["masked_fallback_used"], true);
    assert_eq!(written["brightness_samples"]["values"], json!([12.5, 44.0]));
    assert_eq!(written["warnings"].as_array().unwrap().len(), 1);
    assert_eq!(written["capture_regions"]["coarse"]["source"], "band");
    assert_eq!(written["indicator_status"], "detected");
    assert_eq!(written["events"].as_array().unwrap().len(), 1);
    assert_eq!(written["matches"][1]["post_match"], true);
    assert!(written["matches"][1].get("output_file").is_none());

    // Malformed brightness_samples / capture_regions / indicator_status are dropped with warnings; absent timestamps fall back.
    let bad_fields = json!({
        "source": "input.mp4",
        "detected_at": "2026-04-22T00:00:00Z",
        "brightness_samples": {"interval_s": -1.0, "values": []},
        "capture_regions": {"bad": true},
        "indicator_status": "bogus",
        "matches": [{"start_time": 0.0, "end_time": 100.0}]
    });
    fs::write(&meta_path, serde_json::to_string(&bad_fields).unwrap()).unwrap();
    let mut bad_out = BufferedSplitOutput::default();
    let res_bad = run_split_from_metadata_with_hooks(&meta_path, &cfg, &SplitRunOptions::default(), &mut rich_hooks, &mut bad_out).unwrap();
    let bad_written = read_json(res_bad.metadata_path.as_ref().unwrap());
    assert!(bad_written.get("brightness_samples").is_none());
    assert!(bad_written.get("capture_regions").is_none());
    assert!(bad_written.get("indicator_status").is_none());
    assert_eq!(bad_written["detection_started_at"], "2026-04-22T00:00:00Z");
    assert!(bad_written["detection_completed_at"].as_str().unwrap().ends_with('Z'));
    assert!(bad_out.warnings.iter().any(|w| w.contains("brightness_samples")));
    assert!(bad_out.warnings.iter().any(|w| w.contains("capture_regions")));
    assert!(bad_out.warnings.iter().any(|w| w.contains("indicator_status")));
}

#[test]
fn synthetic_mp4_run_split_cache_hit_and_from_metadata_e2e() {
    let (Ok(ffmpeg), Ok(_ffprobe)) = (find_ffmpeg(), find_ffprobe()) else {
        return;
    };
    let dir = TempDir::new().unwrap();
    let mp4 = dir.path().join("synthetic.mp4");
    let status = std::process::Command::new(&ffmpeg)
        .args([
            "-y", "-loglevel", "error",
            "-f", "lavfi", "-i", "color=white:s=320x180:r=30:d=4",
            "-f", "lavfi", "-i", "color=black:s=320x180:r=30:d=3",
            "-f", "lavfi", "-i", "color=white:s=320x180:r=30:d=5",
            "-filter_complex", "[0:v][1:v][2:v]concat=n=3:v=1:a=0",
            "-c:v", "mpeg4", "-pix_fmt", "yuv420p",
        ])
        .arg(&mp4)
        .status()
        .expect("run ffmpeg");
    assert!(status.success(), "synthetic mp4 encode failed");

    let out1 = dir.path().join("out1");
    let cfg1 = SplitConfig {
        output_dir: out1.clone(),
        min_match_duration: 2.0,
        min_blackout_duration: 2.0,
        use_gpu: Some(false),
        ..SplitConfig::default()
    };
    let vendors_fn: &GpuVendorsHook<'_> = &Vec::new;
    let gpu_lines_fn: &GpuInfoLinesHook<'_> = &Vec::new;
    let disk_fn: &DiskFreeHook<'_> = &|_| Some(1_000_000_000);
    let mut hooks = SplitHooks {
        gpu_vendors: Some(vendors_fn),
        gpu_info_lines: Some(gpu_lines_fn),
        disk_free: Some(disk_fn),
        ..SplitHooks::default()
    };
    let mut sink1 = BufferedSplitOutput::default();
    let r1 = run_split_with_hooks(&mp4, &cfg1, &SplitRunOptions::default(), &mut hooks, &mut sink1).unwrap();
    // Synthetic 320x180 frames lack an FF14 scorebar, so scorebar filtering falls back to 1 whole-video segment.
    assert!(!r1.cached && r1.output_files.len() == 1, "r1={r1:?}");
    assert_eq!(r1.boundaries[0].match_type, "unknown");
    assert!(out1.join(".detection_cache.json").is_file());
    assert!(out1.join("metadata.json").is_file());
    assert!(allaganeye_core::video::probe::probe_video(&r1.output_files[0]).unwrap().duration > 10.0);

    let mut sink2 = BufferedSplitOutput::default();
    let r2 = run_split_with_hooks(&mp4, &cfg1, &SplitRunOptions::default(), &mut hooks, &mut sink2).unwrap();
    assert!(r2.cached && r2.output_files.len() == 1);

    let out2 = dir.path().join("out2");
    let cfg2 = SplitConfig {
        output_dir: out2.clone(),
        ..cfg1
    };
    let mut sink3 = BufferedSplitOutput::default();
    let r3 = run_split_from_metadata_with_hooks(&out1.join("metadata.json"), &cfg2, &SplitRunOptions::default(), &mut hooks, &mut sink3).unwrap();
    assert_eq!(r3.output_files.len(), 1);
    assert!(out2.join("metadata.json").is_file());
}

struct MaskedSynthSource;

impl FrameSource for MaskedSynthSource {
    fn probe_gray_320x180(&self, timestamp_s: f64) -> Result<Option<Vec<u8>>> {
        let mut frame = vec![200u8; SAMPLE_HEIGHT * SAMPLE_WIDTH];
        let dark = (498.0..=505.0).contains(&timestamp_s) || ((timestamp_s as i64).rem_euclid(200) < 20);
        let inner = if dark { 0u8 } else { 180u8 };
        for y in 10..150 {
            let row = y * SAMPLE_WIDTH;
            for x in 20..220 {
                frame[row + x] = inner;
            }
        }
        Ok(Some(frame))
    }

    fn probe_rgb_lowres(&self, _timestamp_s: f64, _height: usize) -> Result<Option<Vec<u8>>> {
        Ok(None)
    }

    fn probe_rgb_hires(&self, _timestamp_s: f64) -> Result<Option<Vec<u8>>> {
        Ok(None)
    }
}

fn synth_scorebar_frame(y_top: usize, x_left: usize, x_right: usize, bg_shift: u8) -> Vec<u8> {
    let (w, h) = (SCOREBAR_V2_PROBE_WIDTH, SCOREBAR_V2_PROBE_HEIGHT);
    let mut frame = vec![40u8.saturating_add(bg_shift); h * w * 3];
    for y in y_top..y_top + 45 {
        for x in x_left..=x_right {
            let idx = (y * w + x) * 3;
            frame[idx..idx + 3].copy_from_slice(&[50, 50, 200]);
        }
    }
    let bar_w = (x_right - x_left) as f64;
    for &(_name, cx_rel, hw_rel, ey1, ey2) in &EMBLEM_RELATIVE_POSITIONS {
        let cx = (x_left as f64 + cx_rel * bar_w) as usize;
        let hw = ((hw_rel * bar_w) as usize).max(2);
        for y in (y_top + ey1)..(y_top + ey2) {
            for (col, x) in (cx - hw..cx + hw).enumerate() {
                let rgb = if (col / 2) % 2 == 0 { [200, 30, 30] } else { [0, 0, 0] };
                let idx = (y * w + x) * 3;
                frame[idx..idx + 3].copy_from_slice(&rgb);
            }
        }
    }
    frame
}

struct VtuberSynthSource {
    bar_a: Vec<u8>,
    bar_b: Vec<u8>,
    lobby: Vec<u8>,
}

impl VtuberSynthSource {
    fn new(y_top: usize) -> Self {
        Self {
            bar_a: synth_scorebar_frame(y_top, 580, 1340, 0),
            bar_b: synth_scorebar_frame(y_top, 580, 1340, 14),
            lobby: vec![40u8; SCOREBAR_V2_PROBE_HEIGHT * SCOREBAR_V2_PROBE_WIDTH * 3],
        }
    }
}

impl FrameSource for VtuberSynthSource {
    fn probe_gray_320x180(&self, _timestamp_s: f64) -> Result<Option<Vec<u8>>> {
        Ok(Some(vec![100u8; SAMPLE_HEIGHT * SAMPLE_WIDTH]))
    }

    fn probe_rgb_lowres(&self, _timestamp_s: f64, _height: usize) -> Result<Option<Vec<u8>>> {
        Ok(None)
    }

    fn probe_rgb_hires(&self, timestamp_s: f64) -> Result<Option<Vec<u8>>> {
        let in_match = (100.0..=500.0).contains(&timestamp_s) || (600.0..=1050.0).contains(&timestamp_s);
        if !in_match {
            return Ok(Some(self.lobby.clone()));
        }
        if timestamp_s.fract() >= 0.25 {
            Ok(Some(self.bar_b.clone()))
        } else {
            Ok(Some(self.bar_a.clone()))
        }
    }
}

#[test]
fn run_detection_with_hooks_wires_default_masked_and_vtuber_production_hooks() {
    // 1. Masked recording with all 4 PR 3-3 hooks left None must run default masked_fallback.
    let masked_src = MaskedSynthSource;
    let probe_masked = probe_fixture(1000.0, "h264");
    let seen_regions: Arc<Mutex<Vec<CaptureRegion>>> = Arc::new(Mutex::new(Vec::new()));
    let seen_c = Arc::clone(&seen_regions);
    let masked_cpu = move |opts: &allaganeye_core::video::detector::CpuScanOptions,
                           _: Option<&mut dyn FnMut(usize, usize, usize)>| {
        seen_c.lock().unwrap().push(opts.region.clone());
        if opts.region.is_full_frame() {
            Ok(vec![(0.0, 120.0), (500.0, 120.0), (990.0, 120.0)])
        } else {
            Ok(vec![(0.0, 120.0), (500.0, 5.0), (990.0, 120.0)])
        }
    };
    let masked_cfg = SplitConfig {
        masked: true,
        min_match_duration: 300.0,
        sample_interval: 10.0,
        ..SplitConfig::default()
    };
    let masked_input = RunDetectionInput {
        video_path: Path::new("masked.mp4"),
        probe: &probe_masked,
        effective_interval: 10.0,
        config: &masked_cfg,
        quiet: true,
        use_gpu: false,
        gpu_vendor: None,
        live_samples: None,
    };
    let masked_hooks = DetectHooks {
        frame_source: Some(&masked_src),
        cpu_scanner: Some(&masked_cpu),
        ..DetectHooks::default()
    };
    let mut masked_out = BufferedSplitOutput::default();
    let masked_det =
        run_detection_with_hooks(&masked_input, None, None, &masked_hooks, &mut masked_out)
            .unwrap();
    assert!(masked_det.masked_fallback_used, "default masked_fallback must execute");
    let m_source = masked_det
        .capture_regions
        .as_ref()
        .and_then(|v| v["coarse"]["source"].as_str())
        .unwrap_or("");
    assert_ne!(m_source, "fallback");
    assert_ne!(m_source, "");
    assert_eq!(masked_det.boundaries.len(), 2, "expected 2 split matches: {masked_det:?}");
    assert!(seen_regions.lock().unwrap().iter().any(|r| !r.is_full_frame()));

    // 1b. run_detection_with_emitter (JSON progress path) must also wire default masked_fallback.
    let em_buf = Arc::new(Mutex::new(Vec::<u8>::new()));
    let mut emitter =
        ProgressEmitter::with_writer_and_clock(true, SharedWriter(Arc::clone(&em_buf)), || 1.0);
    let em_det =
        run_detection_with_emitter(&masked_input, None, None, &masked_hooks, &mut emitter).unwrap();
    assert!(em_det.masked_fallback_used);
    assert_eq!(em_det.boundaries.len(), 2);
    let em_source = em_det
        .capture_regions
        .as_ref()
        .and_then(|v| v["coarse"]["source"].as_str())
        .unwrap_or("");
    assert_ne!(em_source, "fallback");
    assert_ne!(em_source, "");
    let em_text = String::from_utf8(em_buf.lock().unwrap().clone()).unwrap();
    assert!(em_text.contains("\"phase\":\"scan\""), "expected scan event: {em_text}");

    // Explicit override takes precedence over default masked_fallback.
    let override_called = Rc::new(RefCell::new(false));
    let ov_c = Rc::clone(&override_called);
    let custom_masked = |_: &DetectOptions, _: &[(f64, f64)], _: Option<&mut allaganeye_core::video::detector_alg::DetectionStats>| {
        *ov_c.borrow_mut() = true;
        Some((
            vec![MatchBoundary {
                start: 10.0,
                end: 400.0,
                match_type: "fl_match".into(),
                post_match: None,
            }],
            CaptureRegion {
                x: 0.2,
                y: 0.2,
                w: 0.5,
                h: 0.5,
                confidence: 0.99,
                source: "override".into(),
            },
        ))
    };
    let ov_hooks = DetectHooks {
        frame_source: Some(&masked_src),
        cpu_scanner: Some(&masked_cpu),
        masked_fallback: Some(&custom_masked),
        ..DetectHooks::default()
    };
    let ov_det =
        run_detection_with_hooks(&masked_input, None, None, &ov_hooks, &mut BufferedSplitOutput::default())
            .unwrap();
    assert!(*override_called.borrow());
    assert_eq!(ov_det.capture_regions.unwrap()["coarse"]["source"], "override");

    // 2a. VTuber recording with all 4 PR 3-3 hooks left None must run default vtuber_timeline.
    let vt_src = VtuberSynthSource::new(100);
    let probe_vt = probe_fixture(1200.0, "h264");
    let vt_cfg = SplitConfig {
        vtuber: true,
        min_match_duration: 200.0,
        sample_interval: 10.0,
        ..SplitConfig::default()
    };
    let vt_input = RunDetectionInput {
        video_path: Path::new("vtuber.mp4"),
        probe: &probe_vt,
        effective_interval: 10.0,
        config: &vt_cfg,
        quiet: true,
        use_gpu: false,
        gpu_vendor: None,
        live_samples: None,
    };
    let panic_cpu = |_: &allaganeye_core::video::detector::CpuScanOptions,
                     _: Option<&mut dyn FnMut(usize, usize, usize)>|
     -> Result<Vec<(f64, f64)>> {
        panic!("VTuber timeline path should succeed without invoking Pass 1 CPU scanner");
    };
    let vt_hooks = DetectHooks {
        frame_source: Some(&vt_src),
        cpu_scanner: Some(&panic_cpu),
        ..DetectHooks::default()
    };
    let vt_det =
        run_detection_with_hooks(&vt_input, None, None, &vt_hooks, &mut BufferedSplitOutput::default())
            .unwrap();
    assert_eq!(
        vt_det.capture_regions.as_ref().and_then(|v| v["coarse"]["source"].as_str()),
        Some("band")
    );
    assert_eq!(vt_det.boundaries.len(), 2, "expected 2 vtuber timeline matches: {vt_det:?}");

    // 2b. VTuber fallback when timeline returns None must invoke default Stage 0 resolver.
    let none_tl = |_: &DetectOptions,
                   _: Option<&mut dyn FnMut(usize, usize, usize)>,
                   _: Option<&mut allaganeye_core::video::detector_alg::DetectionStats>| None;
    let vt_seen_reg: Arc<Mutex<Option<CaptureRegion>>> = Arc::new(Mutex::new(None));
    let vt_sr_c = Arc::clone(&vt_seen_reg);
    let vt_cpu = move |opts: &allaganeye_core::video::detector::CpuScanOptions,
                       _: Option<&mut dyn FnMut(usize, usize, usize)>| {
        *vt_sr_c.lock().unwrap() = Some(opts.region.clone());
        Ok(vec![(0.0, 120.0), (550.0, 5.0), (1190.0, 120.0)])
    };
    let vt_fb_hooks = DetectHooks {
        frame_source: Some(&vt_src),
        cpu_scanner: Some(&vt_cpu),
        vtuber_timeline: Some(&none_tl),
        ..DetectHooks::default()
    };
    let vt_fb_det =
        run_detection_with_hooks(&vt_input, None, None, &vt_fb_hooks, &mut BufferedSplitOutput::default())
            .unwrap();
    let stage0_reg = vt_seen_reg.lock().unwrap().clone().expect("Pass 1 called with Stage 0 region");
    assert_eq!(stage0_reg.source, "band");
    assert!(!stage0_reg.is_full_frame());
    assert_eq!(
        vt_fb_det.capture_regions.as_ref().and_then(|v| v["coarse"]["source"].as_str()),
        Some("band")
    );

    // 2c. Direct detect_match_boundaries_with_defaults forwards gpu_scanner & scorebar_localizer
    //     into default masked_fallback and propagates duration_hint=None error cleanly.
    struct MaskedWithBarSource {
        bar: Vec<u8>,
    }
    impl FrameSource for MaskedWithBarSource {
        fn probe_gray_320x180(&self, timestamp_s: f64) -> Result<Option<Vec<u8>>> {
            MaskedSynthSource.probe_gray_320x180(timestamp_s)
        }
        fn probe_rgb_lowres(&self, _timestamp_s: f64, _height: usize) -> Result<Option<Vec<u8>>> {
            Ok(None)
        }
        fn probe_rgb_hires(&self, _timestamp_s: f64) -> Result<Option<Vec<u8>>> {
            Ok(Some(self.bar.clone()))
        }
    }
    let bar_src = MaskedWithBarSource {
        bar: synth_scorebar_frame(100, 580, 1340, 0),
    };
    let gpu_masked_hits = Arc::new(Mutex::new(0usize));
    let gmh_c = Arc::clone(&gpu_masked_hits);
    let gpu_spy = move |opts: &allaganeye_core::video::gpu_detector::GpuScanOptions,
                        _: &mut allaganeye_core::video::gpu_detector::GpuScanCallbacks<'_>| {
        if opts.region.is_full_frame() {
            Ok(vec![(0.0, 120.0), (500.0, 120.0), (990.0, 120.0)])
        } else {
            *gmh_c.lock().unwrap() += 1;
            Ok(vec![(0.0, 120.0), (500.0, 5.0), (990.0, 120.0)])
        }
    };
    let loc_hits = Arc::new(Mutex::new(0usize));
    let lh_c = Arc::clone(&loc_hits);
    let loc_spy = move |raw: &[u8], anchor: Option<&allaganeye_core::video::capture_region::ScorebarLocalization>| {
        *lh_c.lock().unwrap() += 1;
        allaganeye_core::video::masked::default_presence_localizer(raw, anchor)
    };
    let mut gpu_masked_opts = DetectOptions::new("masked_gpu.mp4");
    gpu_masked_opts.duration_hint = Some(1000.0);
    gpu_masked_opts.sample_interval = 10.0;
    gpu_masked_opts.min_match_duration = 300.0;
    gpu_masked_opts.use_gpu = true;
    gpu_masked_opts.masked = true;
    gpu_masked_opts.src_resolution = Some((1920, 1080));
    let gpu_overrides = DetectHooks {
        frame_source: Some(&bar_src),
        gpu_scanner: Some(&gpu_spy),
        scorebar_localizer: Some(&loc_spy),
        ..DetectHooks::default()
    };
    let mut mf_fired = false;
    let mut on_mf = || mf_fired = true;
    let mut gpu_cbs = DetectCallbacks {
        masked_fallback: Some(&mut on_mf),
        ..DetectCallbacks::default()
    };
    let gpu_res = detect_match_boundaries_with_defaults(
        &gpu_masked_opts,
        None,
        &mut gpu_cbs,
        &gpu_overrides,
    )
    .unwrap();
    assert!(mf_fired);
    assert!(!gpu_res.is_empty());
    assert!(*gpu_masked_hits.lock().unwrap() >= 1, "gpu_scanner must be forwarded to masked_fallback");
    assert!(*loc_hits.lock().unwrap() >= 1, "scorebar_localizer must be forwarded to masked_fallback");

    let mut no_dur_opts = DetectOptions::new("missing_dur.mp4");
    no_dur_opts.duration_hint = None;
    let err = detect_match_boundaries_with_defaults(
        &no_dur_opts,
        None,
        &mut DetectCallbacks::default(),
        &DetectHooks::default(),
    )
    .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::VideoProcessing);
}

proptest! {
    #[test]
    fn prop_estimated_sample_count_at_least_one(dur in -10.0f64..10000.0, interval in -5.0f64..100.0) {
        prop_assert!(estimated_sample_count(dur, interval) >= 1);
    }

    #[test]
    fn prop_format_py_float_integer_has_dot_zero(n in -1000i32..1000) {
        let s = format_py_float(n as f64);
        prop_assert!(s.ends_with(".0"), "got {s}");
    }

    #[test]
    fn prop_parse_metadata_gaps_keeps_only_valid_objects(n in 0usize..10) {
        let mut arr = Vec::new();
        for i in 0..n {
            arr.push(json!({"start_time": i as f64, "end_time": (i + 1) as f64, "duration": 1.0}));
            arr.push(json!({"start_time": i as f64}));
        }
        let val = json!({"gaps": arr});
        prop_assert_eq!(parse_metadata_gaps(val.as_object().unwrap()).len(), n);
    }
}
