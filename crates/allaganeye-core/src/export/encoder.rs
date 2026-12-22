//! H.264 encoder selection and slot enumeration (port of `allaganeye/export/encoder.py`, `#761`).

use serde::{Deserialize, Serialize};

use crate::export::nvenc_probe::{
    probe_nvenc_engine_count_with_override, EXPORT_CONCURRENCY_ENV,
};

/// H.264 encoder identifiers; serialized string matches the literal FFmpeg `-c:v` argument.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum H264Encoder {
    #[serde(rename = "libx264")]
    Libx264,
    #[serde(rename = "h264_nvenc")]
    Nvenc,
    #[serde(rename = "h264_qsv")]
    Qsv,
    #[serde(rename = "h264_amf")]
    Amf,
}

impl H264Encoder {
    /// Literal `-c:v` codec name passed to FFmpeg.
    pub const fn as_ffmpeg_codec(&self) -> &'static str {
        match self {
            Self::Libx264 => "libx264",
            Self::Nvenc => "h264_nvenc",
            Self::Qsv => "h264_qsv",
            Self::Amf => "h264_amf",
        }
    }

    /// Human-readable encoder label shown in CLI/GUI summaries.
    pub const fn display_label(&self) -> &'static str {
        match self {
            Self::Libx264 => "libx264 (CPU)",
            Self::Nvenc => "NVENC",
            Self::Qsv => "QSV",
            Self::Amf => "AMF",
        }
    }

    /// Vendor-specific quality / preset arguments targeting visual parity with libx264 CRF 18.
    pub const fn quality_args(&self) -> &'static [&'static str] {
        match self {
            Self::Libx264 => &["-crf", "18", "-preset", "medium"],
            Self::Nvenc => &["-rc", "vbr", "-cq", "19", "-preset", "p5"],
            Self::Qsv => &["-global_quality", "20", "-look_ahead", "1", "-preset", "medium"],
            Self::Amf => &[
                "-quality", "quality", "-rc", "cqp", "-qp_i", "19", "-qp_p", "21",
            ],
        }
    }
}

/// One parallel worker's encoder assignment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EncoderSlot {
    pub slot_index: usize,
    pub encoder_kind: H264Encoder,
    pub display_label: String,
}

/// First vendor in `preference` that appears in `vendors` maps to its encoder; otherwise `Libx264`.
pub fn select_h264_encoder(vendors: &[String], preference: &[String]) -> H264Encoder {
    for pref in preference {
        if vendors.iter().any(|v| v == pref) {
            match pref.as_str() {
                "nvidia" => return H264Encoder::Nvenc,
                "intel" => return H264Encoder::Qsv,
                "amd" => return H264Encoder::Amf,
                _ => continue,
            }
        }
    }
    H264Encoder::Libx264
}

/// Enumerate parallel-executable encoder slots with an explicit NVENC env override string.
pub fn enumerate_h264_encoders_with_override(
    vendors: &[String],
    preference: &[String],
    gpu_models: &[String],
    env_override: Option<&str>,
) -> Vec<EncoderSlot> {
    let primary = select_h264_encoder(vendors, preference);
    if primary == H264Encoder::Nvenc {
        let n = probe_nvenc_engine_count_with_override(gpu_models, env_override);
        return (0..n)
            .map(|i| EncoderSlot {
                slot_index: i,
                encoder_kind: H264Encoder::Nvenc,
                display_label: format!("NVENC #{}", i + 1),
            })
            .collect();
    }
    vec![EncoderSlot {
        slot_index: 0,
        encoder_kind: primary,
        display_label: primary.display_label().to_string(),
    }]
}

/// Enumerate parallel-executable encoder slots, reading `ALLAGANEYE_EXPORT_CONCURRENCY` from env.
pub fn enumerate_h264_encoders(
    vendors: &[String],
    preference: &[String],
    gpu_models: &[String],
) -> Vec<EncoderSlot> {
    let env_val = std::env::var(EXPORT_CONCURRENCY_ENV).ok();
    enumerate_h264_encoders_with_override(vendors, preference, gpu_models, env_val.as_deref())
}
