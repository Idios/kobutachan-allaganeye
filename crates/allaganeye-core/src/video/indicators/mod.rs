//! KO / ASSIST indicator layout, bundled templates, event payload serialization,
//! detection grouping, and vision matching (port of `allaganeye/video/indicators.py`).

pub mod layout;
pub mod matcher;

use crate::video::frames::GrayFrame;

pub use layout::{
    band_crop_rect, event_to_payload, group_detections, kind_to_signal_id, layout_from_bar_region,
    layout_from_payload, layout_to_payload, validate_layout_for_frame, IndicatorEvent,
    IndicatorHit, IndicatorLayout, Rect, TextMatch, ANCHOR_X, ANCHOR_Y, BAND_BOTTOM_RATIO,
    BAND_LEFT_RATIO, BAND_RIGHT_RATIO, BAND_TOP_RATIO, DEFAULT_MAX_GAP, DEFAULT_MIN_SAMPLES,
    MIN_BAND_PX, REF_BAR, REGION_ASPECT_TOLERANCE, REGION_MIN_HEIGHT_PX, REGION_MIN_WIDTH_PX,
};
pub use matcher::{
    bundled_prepared_templates, calibrate_layout, classify_text, detect_indicator,
    detect_indicator_patch, detect_indicator_patch_prepared, glyph_core, glyph_mask, high_pass,
    match_text, match_text_prepared, peak_candidates, prefilter_threshold, prefilter_threshold_for,
    resize_min8, resolve_layout, scan_indicators, PreparedTextTemplates, TextMatches, BRIGHT_CORE,
    CONSENSUS_DS, CONSENSUS_DX, CONSENSUS_DY, DEFAULT_SCALES, DEFAULT_SCALE_FACTORS, GATED_OUT,
    HIGH_PASS_KERNEL, MIN_BRIGHT_FRACTION, MIN_CONFIDENCE, MIN_SCORE_ASSIST, MIN_SCORE_KO,
    MIN_SUPPORT, PEAKS_PER_FRAME, PEAK_NMS_PX, SCAN_SCALE_FACTORS,
};

const BUNDLED_TEMPLATES_BIN: &[u8] = include_bytes!("../../../assets/indicators.bin");
const ANCHOR_DIM: (usize, usize) = (42, 20);
const KO_DIM: (usize, usize) = (81, 18);
const ASSIST_DIM: (usize, usize) = (154, 15);

/// Bundled 1080p reference grayscale templates (`anchor`, `ko`, `assist`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndicatorTemplates {
    pub anchor: GrayFrame,
    pub ko: GrayFrame,
    pub assist: GrayFrame,
}

/// Load the bundled raw grayscale indicator templates (byte-identical to `indicators.npz`).
pub fn bundled_templates() -> IndicatorTemplates {
    let a_len = ANCHOR_DIM.0 * ANCHOR_DIM.1;
    let k_len = KO_DIM.0 * KO_DIM.1;
    let s_len = ASSIST_DIM.0 * ASSIST_DIM.1;
    debug_assert_eq!(BUNDLED_TEMPLATES_BIN.len(), a_len + k_len + s_len);
    IndicatorTemplates {
        anchor: GrayFrame {
            width: ANCHOR_DIM.0,
            height: ANCHOR_DIM.1,
            data: BUNDLED_TEMPLATES_BIN[..a_len].to_vec(),
        },
        ko: GrayFrame {
            width: KO_DIM.0,
            height: KO_DIM.1,
            data: BUNDLED_TEMPLATES_BIN[a_len..a_len + k_len].to_vec(),
        },
        assist: GrayFrame {
            width: ASSIST_DIM.0,
            height: ASSIST_DIM.1,
            data: BUNDLED_TEMPLATES_BIN[a_len + k_len..].to_vec(),
        },
    }
}
