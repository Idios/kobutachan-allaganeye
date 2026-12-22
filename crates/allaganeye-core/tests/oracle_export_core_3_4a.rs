use std::path::Path;

use allaganeye_core::export::encoder::{
    enumerate_h264_encoders_with_override, select_h264_encoder, EncoderSlot, H264Encoder,
};
use allaganeye_core::export::nvenc_probe::probe_nvenc_engine_count_with_override;
use allaganeye_core::export::schema::{ExportError, ExportSummary, ProgressEvent, ProposalRegion};
use serde_json::Value;

fn fixture() -> Value {
    let raw = include_str!("../../../tests/fixtures/oracle/export_core_3_4a.json");
    serde_json::from_str(raw).expect("valid oracle JSON")
}

fn str_vec(val: &Value) -> Vec<String> {
    val.as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap().to_string())
        .collect()
}

#[test]
fn oracle_export_core_3_4a_matches_python() {
    let fx = fixture();

    // 1. nvenc_probe
    for case in fx["nvenc_probe"].as_array().unwrap() {
        let models = str_vec(&case["models"]);
        let env = case["env"].as_str();
        let got = probe_nvenc_engine_count_with_override(&models, env);
        assert_eq!(got as u64, case["count"].as_u64().unwrap(), "case {case}");
    }

    // 2. H264Encoder metadata
    for enc in [
        H264Encoder::Libx264,
        H264Encoder::Nvenc,
        H264Encoder::Qsv,
        H264Encoder::Amf,
    ] {
        let meta = &fx["encoder_meta"][enc.as_ffmpeg_codec()];
        assert_eq!(enc.display_label(), meta["display_label"].as_str().unwrap());
        let exp_args: Vec<&str> = meta["quality_args"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(enc.quality_args(), exp_args.as_slice());
    }

    // 3. select_h264_encoder
    for case in fx["select_h264_encoder"].as_array().unwrap() {
        let vendors = str_vec(&case["vendors"]);
        let pref = str_vec(&case["preference"]);
        let got = select_h264_encoder(&vendors, &pref);
        assert_eq!(got.as_ffmpeg_codec(), case["selected"].as_str().unwrap());
    }

    // 4. enumerate_h264_encoders
    let pref = vec![
        "nvidia".to_string(),
        "amd".to_string(),
        "intel".to_string(),
    ];
    let enum_cases = [
        (
            "nvenc_5090",
            vec!["nvidia".into()],
            vec!["NVIDIA GeForce RTX 5090".into()],
            None,
        ),
        (
            "nvenc_override_2",
            vec!["nvidia".into()],
            vec!["NVIDIA GeForce RTX 5090".into()],
            Some("2"),
        ),
        (
            "amf",
            vec!["amd".into()],
            vec!["AMD Radeon Graphics".into()],
            None,
        ),
        (
            "qsv",
            vec!["intel".into()],
            vec!["Intel UHD Graphics".into()],
            None,
        ),
        ("cpu", vec![], vec![], None),
    ];
    for (key, vendors, models, env) in enum_cases {
        let got = enumerate_h264_encoders_with_override(&vendors, &pref, &models, env);
        let exp: Vec<EncoderSlot> =
            serde_json::from_value(fx["enumerate_h264_encoders"][key].clone()).unwrap();
        assert_eq!(got, exp, "enumerate {key}");
    }

    // 5. ProgressEvent factories
    let evs = &fx["events"];
    let check_ev = |key: &str, ev: ProgressEvent| {
        let line = ev.to_json_line();
        assert!(line.ends_with('\n'));
        let parsed: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(parsed, evs[key], "event {key}");
    };
    check_ev("progress", ProgressEvent::progress(0, 12.5, "encoding"));
    check_ev(
        "fallback",
        ProgressEvent::fallback(2, "h264_nvenc", "libx264", "NVENC init failed"),
    );
    check_ev(
        "error_with_hint",
        ProgressEvent::error(
            3,
            &ExportError::new("ffmpeg.exit_failed", "exit 1", Some("see stderr tail")),
        ),
    );
    check_ev(
        "error_no_hint",
        ProgressEvent::error(0, &ExportError::new("cancelled", "user requested", None::<&str>)),
    );
    check_ev(
        "summary",
        ProgressEvent::summary(&ExportSummary {
            success: 2,
            failure: 1,
            skipped: 0,
            cancelled: false,
        }),
    );
    check_ev(
        "proposal_some",
        ProgressEvent::proposal(
            2,
            Some(ProposalRegion {
                x: 10,
                y: 20,
                w: 300,
                h: 400,
            }),
            0.87,
            false,
        ),
    );
    check_ev(
        "proposal_none",
        ProgressEvent::proposal(3, None, 0.0, false),
    );
    check_ev(
        "result_abs",
        ProgressEvent::result_with_cwd(
            1,
            Path::new("/var/export/match_001.mp4"),
            Path::new("/"),
            12345,
            "h264_nvenc",
        ),
    );
}
