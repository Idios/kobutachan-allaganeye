//! Hidden `allaganeye encoder-slots` CLI command (#761).
//!
//! Port of `allaganeye/commands/encoder_slots.py`.

use std::io::Write;

use allaganeye_core::error::Result;
use allaganeye_core::export::encoder::{enumerate_h264_encoders, H264Encoder};
use serde_json::json;

use crate::error_report::writeln_tolerant;

fn split_csv(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

fn encoder_kind_label(kind: H264Encoder) -> &'static str {
    match kind {
        H264Encoder::Nvenc => "Nvenc",
        H264Encoder::Qsv => "Qsv",
        H264Encoder::Amf => "Amf",
        H264Encoder::Libx264 => "Libx264",
    }
}

/// Compute the parallel H.264 encoder slot list and write a JSON array to `out`.
pub fn run_encoder_slots(
    vendors: &str,
    preference: &str,
    gpu_models: &str,
    out: &mut impl Write,
) -> Result<()> {
    let v = split_csv(vendors);
    let p = split_csv(preference);
    let m = split_csv(gpu_models);
    let slots = enumerate_h264_encoders(&v, &p, &m);
    let payload: Vec<_> = slots
        .into_iter()
        .map(|s| {
            json!({
                "slot_index": s.slot_index,
                "encoder_kind": encoder_kind_label(s.encoder_kind),
                "display_label": s.display_label,
            })
        })
        .collect();
    let rendered = serde_json::to_string(&payload).unwrap_or_else(|_| "[]".to_string());
    let _ = writeln_tolerant(out, &rendered);
    Ok(())
}
