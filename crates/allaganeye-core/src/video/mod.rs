//! Video metadata probing, frame sources, image ops, region contracts,
//! scorebar evaluation, detector algorithms, and FFmpeg splitting
//! (port of `allaganeye/video/*`).

pub mod areamap;
pub mod capture_region;
pub mod detector;
pub mod detector_alg;
pub mod frame_source;
pub mod frames;
pub mod gpu_detector;
pub mod image_ops;
pub mod indicator_scan;
pub mod indicators;
pub mod live_samples;
pub mod masked;
pub mod presence;
pub mod probe;
pub mod probe_state;
pub mod scorebar;
pub mod scorebar_eval;
pub mod splitter;
pub mod vtuber_timeline;
