use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;

use allaganeye_core::export::encoder::{
    enumerate_h264_encoders, enumerate_h264_encoders_with_override, select_h264_encoder,
    H264Encoder,
};
use allaganeye_core::export::nvenc_probe::{
    probe_nvenc_engine_count, probe_nvenc_engine_count_with_override, DEFAULT_NVENC_COUNT,
};
use allaganeye_core::export::schema::{
    ExportError, ExportResult, ExportSummary, ProgressEvent, ProposalRegion,
};
use allaganeye_core::export::wire::WireWriter;
use proptest::prelude::*;
use serde_json::Value;

struct FlushTrackingSink {
    buf: Vec<u8>,
    flushes: Arc<AtomicUsize>,
}

impl FlushTrackingSink {
    fn new(flushes: Arc<AtomicUsize>) -> Self {
        Self {
            buf: Vec::new(),
            flushes,
        }
    }
}

impl Write for FlushTrackingSink {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.buf.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.flushes.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

#[test]
fn nvenc_probe_all_skus_env_overrides_and_multi_gpu_min() {
    assert_eq!(
        probe_nvenc_engine_count_with_override(&["NVIDIA GeForce RTX 5090 (32GB VRAM)".into()], None),
        3
    );
    assert_eq!(
        probe_nvenc_engine_count_with_override(&["nvidia geforce rtx 5090".into()], None),
        3
    );
    assert_eq!(
        probe_nvenc_engine_count_with_override(&["NVIDIA GeForce RTX 4060".into()], None),
        1
    );
    assert_eq!(
        probe_nvenc_engine_count_with_override(&["AMD Radeon RX 7900 XT".into()], None),
        DEFAULT_NVENC_COUNT
    );
    // Multi-GPU same SKU vs mixed SKU conservative min.
    assert_eq!(
        probe_nvenc_engine_count_with_override(
            &["NVIDIA GeForce RTX 5090".into(), "NVIDIA GeForce RTX 5090".into()],
            None
        ),
        3
    );
    assert_eq!(
        probe_nvenc_engine_count_with_override(
            &["NVIDIA GeForce RTX 5090".into(), "NVIDIA GeForce RTX 4060".into()],
            None
        ),
        1
    );
    // Env overrides: whitespace-trimmed positive int wins; 0, negative, float, empty, alpha fall through.
    for (raw, expected) in [
        (" 5 ", 5),
        ("1", 1),
        ("0", 3),
        ("-2", 3),
        ("+3", 3),
        ("2.5", 3),
        ("", 3),
        ("   ", 3),
        ("auto", 3),
    ] {
        assert_eq!(
            probe_nvenc_engine_count_with_override(&["NVIDIA GeForce RTX 5090".into()], Some(raw)),
            expected,
            "override={raw:?}"
        );
    }
}

#[test]
fn encoder_selection_and_enumeration_edge_cases() {
    let pref: Vec<String> = vec!["nvidia".into(), "amd".into(), "intel".into()];
    assert_eq!(select_h264_encoder(&["nvidia".into(), "amd".into()], &pref), H264Encoder::Nvenc);
    assert_eq!(select_h264_encoder(&["amd".into()], &pref), H264Encoder::Amf);
    assert_eq!(select_h264_encoder(&["intel".into()], &pref), H264Encoder::Qsv);
    assert_eq!(select_h264_encoder(&[], &pref), H264Encoder::Libx264);
    assert_eq!(select_h264_encoder(&["nvidia".into()], &[]), H264Encoder::Libx264);
    assert_eq!(
        select_h264_encoder(&["mali".into()], &["mali".into(), "nvidia".into()]),
        H264Encoder::Libx264
    );

    let slots = enumerate_h264_encoders_with_override(
        &["nvidia".into()],
        &pref,
        &["NVIDIA GeForce RTX 5090".into()],
        None,
    );
    assert_eq!(slots.len(), 3);
    assert_eq!(
        slots.iter().map(|s| s.slot_index).collect::<Vec<_>>(),
        vec![0, 1, 2]
    );
    assert_eq!(
        slots.iter().map(|s| s.display_label.as_str()).collect::<Vec<_>>(),
        vec!["NVENC #1", "NVENC #2", "NVENC #3"]
    );

    // Direct production entry wrappers (when ALLAGANEYE_EXPORT_CONCURRENCY is unset).
    if std::env::var_os("ALLAGANEYE_EXPORT_CONCURRENCY").is_none() {
        assert_eq!(
            probe_nvenc_engine_count(&["NVIDIA GeForce RTX 5090".into()]),
            3
        );
        let prod_slots = enumerate_h264_encoders(
            &["nvidia".into()],
            &pref,
            &["NVIDIA GeForce RTX 5090".into()],
        );
        assert_eq!(prod_slots.len(), 3);
    }
}

#[test]
fn schema_relative_result_path_utf8_and_error_display() {
    let cwd = Path::new("/work/project");
    let ev = ProgressEvent::result_with_cwd(
        2,
        Path::new("out/試合_002.mp4"),
        cwd,
        42,
        "h264_nvenc",
    );
    let line = ev.to_json_line();
    // ensure_ascii=False parity: Japanese filename stays literal UTF-8 (not \uXXXX escaped).
    assert!(line.contains("試合_002.mp4"), "{line}");
    let parsed: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(
        parsed["output_path"].as_str().unwrap(),
        "/work/project/out/試合_002.mp4"
    );
    assert_eq!(ev.payload(), &parsed);

    let err = ExportError::new("ffmpeg.exit_failed", "failed", Some("check logs"));
    assert_eq!(err.to_string(), "failed");
    let res = ExportResult {
        match_index: 1,
        output_path: PathBuf::from("/tmp/a.mp4"),
        duration_ms: 100,
        encoder_used: "libx264".into(),
        fallback_from: Some("h264_nvenc".into()),
    };
    assert_eq!(res.fallback_from.as_deref(), Some("h264_nvenc"));

    let prop_ev = ProgressEvent::proposal(
        0,
        Some(ProposalRegion {
            x: 1,
            y: 2,
            w: 3,
            h: 4,
        }),
        0.5,
        true,
    );
    assert_eq!(prop_ev.payload()["scattered"], Value::Bool(true));
    assert!(!ExportSummary::default().cancelled);
}

#[test]
fn wire_writer_atomic_concurrent_emits_and_flush_per_emit() {
    let flushes = Arc::new(AtomicUsize::new(0));
    let writer = Arc::new(WireWriter::new(FlushTrackingSink::new(Arc::clone(&flushes))));

    thread::scope(|scope| {
        for idx in 0..4usize {
            let w = Arc::clone(&writer);
            scope.spawn(move || {
                for p in 0..100usize {
                    w.emit(&ProgressEvent::progress(idx, p as f64, "encoding"))
                        .expect("emit succeeds");
                }
            });
        }
    });

    assert_eq!(flushes.load(Ordering::SeqCst), 400);
    let inner = Arc::try_unwrap(writer).ok().expect("unique").into_inner();
    let text = String::from_utf8(inner.buf).expect("valid utf8");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 400);
    for line in lines {
        let parsed: Value = serde_json::from_str(line).expect("valid json line");
        assert_eq!(parsed["type"], "progress");
    }
}

proptest! {
    #[test]
    fn prop_nvenc_engine_count_always_positive(
        models in prop::collection::vec("[A-Za-z0-9 ]{0,32}", 0..6),
        env_raw in prop::option::of("[a-z0-9 +-]{0,8}"),
    ) {
        let n = probe_nvenc_engine_count_with_override(&models, env_raw.as_deref());
        prop_assert!(n >= 1);
    }

    #[test]
    fn prop_enumerate_always_non_empty_with_contiguous_indices(
        vendors in prop::collection::vec(prop_oneof![Just("nvidia".to_string()), Just("amd".to_string()), Just("intel".to_string()), Just("other".to_string())], 0..4),
        pref in prop::collection::vec(prop_oneof![Just("nvidia".to_string()), Just("amd".to_string()), Just("intel".to_string()), Just("other".to_string())], 0..4),
    ) {
        let slots = enumerate_h264_encoders_with_override(&vendors, &pref, &[], None);
        prop_assert!(!slots.is_empty());
        for (i, s) in slots.iter().enumerate() {
            prop_assert_eq!(s.slot_index, i);
        }
    }
}
