//! Clap CLI definition and dispatch (`allaganeye/cli.py`, `#865` `--no-audio` retired).

use std::env;
use std::io::Write;
use std::path::{Path, PathBuf};

use allaganeye_core::config::{SplitConfig, SUPPORTED_EXTENSIONS};
use allaganeye_core::error::{AllaganEyeError, Result};
use allaganeye_core::integrity::{check_cli, INTEGRITY_SKIP_ENV};
use allaganeye_core::pipeline::split_matches::SplitRunOptions;
use clap::{Args, CommandFactory, Parser, Subcommand};

use crate::commands::clips::{run_clips, ClipsOptions, DEFAULT_NAME_PATTERN as CLIPS_DEFAULT_PATTERN};
use crate::commands::debug_brightness::{run_debug_brightness, DebugBrightnessOptions};
use crate::commands::detect::{run_detect, DetectRunOptions};
use crate::commands::encoder_slots::run_encoder_slots;
use crate::commands::export::{run_export, ExportOptions};
use crate::commands::indicators::{run_indicators, IndicatorsOptions};
use crate::commands::minimap::{run_minimap, MinimapOptions};
use crate::commands::split::{run_split_cli, run_split_from_metadata_cli};
use crate::error_report::{report_app_error, suggest_long_option_hint, writeln_tolerant};

/// Optional test hook overriding the `integrity-manifest.json` path checked by `--version`.
pub const INTEGRITY_MANIFEST_ENV: &str = "ALLAGANEYE_INTEGRITY_MANIFEST";

/// FF14 Frontline video auto-highlight extraction tool.
#[derive(Debug, Parser)]
#[command(
    name = "allaganeye",
    about = "FF14 Frontline video auto-highlight extraction tool.",
    disable_version_flag = true,
    arg_required_else_help = true
)]
pub struct Cli {
    /// Show version and exit.
    #[arg(long = "version", short = 'V', short_alias = 'v')]
    pub version: bool,

    /// Print non-hidden shipped subcommand names as a JSON array and exit (internal guard hook).
    #[arg(long = "list-commands", hide = true)]
    pub list_commands: bool,

    /// Print non-hidden global and subcommand long options as JSON and exit (internal guard hook).
    #[arg(long = "list-options", hide = true)]
    pub list_options: bool,

    #[command(subcommand)]
    pub command: Option<Commands>,
}

#[derive(Debug, Subcommand)]
pub enum Commands {
    /// Split a long recording into per-match video files.
    Split(SplitArgs),
    /// Run detection only and write metadata.json (no split).
    Detect(DetectArgs),
    /// Probe frame brightness at regular intervals (CSV output for threshold tuning).
    #[command(name = "debug-brightness")]
    DebugBrightness(DebugBrightnessArgs),
    /// Export matches from metadata.json in parallel.
    Export(ExportArgs),
    /// Detect or crop the minimap region from matches in metadata.json.
    Minimap(MinimapArgs),
    /// Detect KO / ASSIST indicator intervals from metadata.json.
    Indicators(IndicatorsArgs),
    /// Plan or export highlight clips from L4 indicator events in metadata.json.
    Clips(ClipsArgs),
    /// Return the parallel encoder slot list as a JSON array on stdout.
    #[command(name = "encoder-slots", hide = true)]
    EncoderSlots(EncoderSlotsArgs),
}

/// Detection/splitting options shared by `split` and `detect`.
#[derive(Debug, Args)]
pub struct CommonDetectArgs {
    /// Output directory.
    #[arg(short = 'o', long = "output-dir", default_value = "./output")]
    pub output_dir: PathBuf,
    #[arg(long = "sample-interval", default_value_t = 1.0, allow_hyphen_values = true)]
    pub sample_interval: f64,
    #[arg(long = "blackout-threshold", default_value_t = 15.0, allow_hyphen_values = true)]
    pub blackout_threshold: f64,
    #[arg(long = "min-match-duration", default_value_t = 300.0, allow_hyphen_values = true)]
    pub min_match_duration: f64,
    #[arg(long = "min-blackout-duration", default_value_t = 3.0, allow_hyphen_values = true)]
    pub min_blackout_duration: f64,
    #[arg(long = "workers", allow_hyphen_values = true)]
    pub workers: Option<i32>,
    #[arg(long = "gpu")]
    pub gpu: bool,
    #[arg(long = "no-gpu")]
    pub no_gpu: bool,
    #[arg(long = "gpu-vendor")]
    pub gpu_vendor: Option<String>,
    #[arg(long = "no-cache")]
    pub no_cache: bool,
    #[arg(long = "vtuber")]
    pub vtuber: bool,
    #[arg(long = "masked")]
    pub masked: bool,
    #[arg(long = "keep-trailing")]
    pub keep_trailing: bool,
    #[arg(long = "indicators", conflicts_with = "no_indicators")]
    pub indicators: bool,
    #[arg(long = "no-indicators")]
    pub no_indicators: bool,
    #[arg(short = 'v', long = "verbose")]
    pub verbose: bool,
    #[arg(short = 'q', long = "quiet")]
    pub quiet: bool,
}

#[derive(Debug, Args)]
pub struct SplitArgs {
    /// Input video file (MP4/MKV/AVI/MOV). Mutually exclusive with --from-metadata.
    pub video_path: Option<PathBuf>,
    /// Path to metadata.json produced by `allaganeye detect`.
    #[arg(long = "from-metadata")]
    pub from_metadata: Option<PathBuf>,
    #[arg(long = "dry-run")]
    pub dry_run: bool,
    #[command(flatten)]
    pub common: CommonDetectArgs,
}

#[derive(Debug, Args)]
pub struct DetectArgs {
    /// Input video file (MP4/MKV/AVI/MOV).
    pub video_path: PathBuf,
    #[arg(long = "progress-format", default_value = "text")]
    pub progress_format: String,
    /// Internal OBS plugin option: Pass 1 live brightness samples JSON file (schema_version=1).
    #[arg(long = "live-samples", hide = true)]
    pub live_samples: Option<PathBuf>,
    #[command(flatten)]
    pub common: CommonDetectArgs,
}

#[derive(Debug, Args)]
pub struct DebugBrightnessArgs {
    /// Input video file (MP4/MKV/AVI/MOV).
    pub video_path: PathBuf,
    #[arg(long = "start", default_value_t = 0.0)]
    pub start: f64,
    #[arg(long = "end")]
    pub end: Option<f64>,
    #[arg(long = "interval", default_value_t = 1.0)]
    pub interval: f64,
    #[arg(long = "workers")]
    pub workers: Option<i32>,
    #[arg(long = "roi-mode")]
    pub roi_mode: Option<String>,
}

#[derive(Debug, Args)]
pub struct ExportArgs {
    /// Path to metadata.json. Omit with --stdin.
    pub metadata_path: Option<PathBuf>,
    /// Read metadata JSON from stdin (GUI subprocess mode).
    #[arg(long = "stdin")]
    pub stdin: bool,
    /// Output directory for split MP4 files.
    #[arg(short = 'o', long = "output-dir")]
    pub output_dir: PathBuf,
    /// Codec mode: 'copy' (no re-encode) or 'h264'.
    #[arg(long = "codec", default_value = "copy")]
    pub codec: String,
    /// Cap the number of parallel encoder slots (upper bound only).
    #[arg(long = "concurrency", allow_hyphen_values = true)]
    pub concurrency: Option<i32>,
    /// Output filename pattern. Tokens: {idx} {idx:03} {type} {start} {date}.
    #[arg(long = "name-pattern", default_value = "{idx:03}_{type}_{start}.mp4")]
    pub name_pattern: String,
    /// Suppress progress output.
    #[arg(long = "quiet")]
    pub quiet: bool,
    /// Emit JSON Lines on stdout (GUI subprocess mode).
    #[arg(long = "json")]
    pub json: bool,
    /// Comma-separated 1-based match indexes to include (matches metadata 'index'; others skipped).
    #[arg(long = "include")]
    pub include: Option<String>,
    /// Comma-separated 1-based match indexes to skip.
    #[arg(long = "exclude")]
    pub exclude: Option<String>,
}

#[derive(Debug, Args)]
pub struct MinimapArgs {
    /// Path to metadata.json produced by `allaganeye detect`.
    pub metadata_path: PathBuf,
    /// Output directory for minimap MP4 files (default: <metadata dir>/minimap).
    #[arg(short = 'o', long = "output-dir")]
    pub output_dir: Option<PathBuf>,
    /// Minimap region as pixel coordinates: X,Y,W,H (top-left origin). Omit for proposal mode.
    #[arg(long = "region", allow_hyphen_values = true)]
    pub region: Option<String>,
    /// Comma-separated 1-based match indexes to include.
    #[arg(long = "include")]
    pub include: Option<String>,
    /// Comma-separated 1-based match indexes to skip.
    #[arg(long = "exclude")]
    pub exclude: Option<String>,
    /// Output filename pattern. Tokens: {idx} {idx:03} {type} {start} {date}.
    #[arg(long = "name-pattern", default_value = "{idx:03}_{type}_{start}_minimap.mp4")]
    pub name_pattern: String,
    /// Suppress progress output.
    #[arg(long = "quiet")]
    pub quiet: bool,
    /// Emit JSON Lines on stdout (GUI subprocess mode).
    #[arg(long = "json")]
    pub json: bool,
    /// Compare-and-swap guard: abort with exit 6 if metadata.json mtime (ms) differs.
    #[arg(long = "expected-mtime", allow_hyphen_values = true)]
    pub expected_mtime: Option<i64>,
}

#[derive(Debug, Args)]
pub struct IndicatorsArgs {
    /// Path to metadata.json produced by `allaganeye detect`.
    pub metadata_path: PathBuf,
    /// Also write the detected events as a JSON document to this path.
    #[arg(short = 'o', long = "output")]
    pub output: Option<PathBuf>,
    /// Emit JSON Lines on stdout (progress + a final complete line).
    #[arg(long = "json")]
    pub json: bool,
    /// Scan interval in seconds (default 0.1, min 0.05).
    #[arg(long = "interval", default_value_t = 0.1, allow_hyphen_values = true)]
    pub interval: f64,
    /// Ignore a cached `indicator_layout` in metadata.json and resolve again.
    #[arg(long = "recalibrate")]
    pub recalibrate: bool,
    /// Write the resolved layout and events back into metadata.json (default).
    #[arg(long = "write", conflicts_with = "no_write")]
    pub write: bool,
    /// Do not write back into metadata.json.
    #[arg(long = "no-write")]
    pub no_write: bool,
    /// Optimistic-lock guard for --write: exit 6 if metadata.json mtime (ms) differs.
    #[arg(long = "expected-mtime", allow_hyphen_values = true)]
    pub expected_mtime: Option<i64>,
    /// Skip auto calibration and use this gauge-bar rectangle `X,Y,W,H` (pixels).
    #[arg(long = "region", allow_hyphen_values = true)]
    pub region: Option<String>,
    /// Decode with the GPU when available (falls back to CPU on failure).
    #[arg(long = "gpu")]
    pub gpu: bool,
}

#[derive(Debug, Args)]
pub struct ClipsArgs {
    /// Path to metadata.json that already has L4 `events`.
    pub metadata_path: PathBuf,
    /// Directory for the clip files (default: <metadata dir>/clips).
    #[arg(short = 'o', long = "output-dir")]
    pub output_dir: Option<PathBuf>,
    /// Seconds before the event (default 10.0).
    #[arg(long = "pre", default_value_t = 10.0, allow_hyphen_values = true)]
    pub pre: f64,
    /// Seconds after the event (default 10.0).
    #[arg(long = "post", default_value_t = 10.0, allow_hyphen_values = true)]
    pub post: f64,
    /// Effective merge threshold is max(gap, pre + post); ignored with --rank.
    #[arg(long = "gap", default_value_t = 0.0, allow_hyphen_values = true)]
    pub gap: f64,
    /// 'copy' (lossless, keyframe-snapped) or 'h264' (re-encode).
    #[arg(long = "codec", default_value = "copy")]
    pub codec: String,
    /// Output resolution for --codec h264: original, 1080p, 720p, 1080x1920.
    #[arg(long = "resolution", default_value = "original")]
    pub resolution: String,
    /// Output fps upper bound for --codec h264: original, 60, 30.
    #[arg(long = "fps", default_value = "original")]
    pub fps: String,
    /// Concatenate planned clips into one digest MP4 (two-stage pipeline).
    #[arg(long = "digest")]
    pub digest: bool,
    /// Digest filename inside output-dir (tokens: {date}, {codec}, {resolution}; requires --digest).
    #[arg(long = "digest-name")]
    pub digest_name: Option<String>,
    /// Digest segment ordering: chronological (default) or score (requires --digest).
    #[arg(long = "digest-order")]
    pub digest_order: Option<String>,
    /// Keep individual clip MP4s when --digest is set (requires --digest).
    #[arg(long = "keep-clips")]
    pub keep_clips: bool,
    /// Tokens: {idx}, {idx:03}, {type}, {start}, {date}.
    #[arg(long = "name-pattern", default_value = CLIPS_DEFAULT_PATTERN)]
    pub name_pattern: String,
    /// Max parallel encoders for --codec h264 (default: all slots).
    #[arg(long = "concurrency", allow_hyphen_values = true)]
    pub concurrency: Option<i32>,
    /// Cut only the clip containing this 1-based events[] position (repeatable).
    #[arg(long = "event-index", allow_hyphen_values = true)]
    pub event_index: Vec<i64>,
    /// Plan one clip per L6 highlight, ordered by highlight score descending.
    #[arg(long = "rank")]
    pub rank: bool,
    /// Keep only the top N clips by highlight score (implies --rank; N >= 1).
    #[arg(long = "top", allow_hyphen_values = true)]
    pub top: Option<i64>,
    /// Recompute L6 scores from events[] with this streak window in seconds (implies --rank).
    #[arg(long = "window", allow_hyphen_values = true)]
    pub window: Option<f64>,
    /// Refuse to plan (exit 6) when metadata.json mtime (ms) differs.
    #[arg(long = "expected-mtime", allow_hyphen_values = true)]
    pub expected_mtime: Option<i64>,
    /// Replace clips that already exist at the rendered paths.
    #[arg(long = "overwrite")]
    pub overwrite: bool,
    /// Emit JSON Lines on stdout (same wire shape as `export`).
    #[arg(long = "json")]
    pub json: bool,
    /// Suppress progress output.
    #[arg(long = "quiet")]
    pub quiet: bool,
}

#[derive(Debug, Args)]
pub struct EncoderSlotsArgs {
    #[arg(long = "vendors", default_value = "")]
    pub vendors: String,
    #[arg(long = "preference", default_value = "nvidia,amd,intel")]
    pub preference: String,
    #[arg(long = "gpu-models", default_value = "")]
    pub gpu_models: String,
}

fn validate_video_file(video_path: &Path) -> Result<()> {
    if !video_path.exists() {
        return Err(AllaganEyeError::input_file(format!(
            "File not found: {}",
            video_path.display()
        )));
    }
    let ext = video_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| format!(".{}", s.to_ascii_lowercase()))
        .unwrap_or_default();
    if !SUPPORTED_EXTENSIONS.contains(&ext.as_str()) {
        let mut supported: Vec<&str> = SUPPORTED_EXTENSIONS.to_vec();
        supported.sort_unstable();
        return Err(AllaganEyeError::input_file(format!(
            "Unsupported format: {ext}. Supported: {}",
            supported.join(", ")
        )));
    }
    Ok(())
}

fn check_common_mutex(common: &CommonDetectArgs) -> Result<Option<bool>> {
    if common.verbose && common.quiet {
        return Err(AllaganEyeError::config_validation("--quiet and --verbose are mutually exclusive"));
    }
    if common.gpu && common.no_gpu {
        return Err(AllaganEyeError::config_validation("--gpu and --no-gpu are mutually exclusive"));
    }
    if common.vtuber && common.masked {
        return Err(AllaganEyeError::config_validation("--vtuber and --masked are mutually exclusive"));
    }
    Ok(if common.gpu { Some(true) } else if common.no_gpu { Some(false) } else { None })
}

fn build_split_config(common: &CommonDetectArgs, dry_run: bool, use_gpu: Option<bool>) -> Result<SplitConfig> {
    let cfg = SplitConfig {
        output_dir: common.output_dir.clone(),
        sample_interval: common.sample_interval,
        blackout_threshold: common.blackout_threshold,
        min_match_duration: common.min_match_duration,
        min_blackout_duration: common.min_blackout_duration,
        dry_run,
        use_gpu,
        gpu_vendor: common.gpu_vendor.clone(),
        workers: common.workers,
        no_cache: common.no_cache,
        vtuber: common.vtuber,
        masked: common.masked,
        keep_trailing: common.keep_trailing,
    };
    cfg.validate()?;
    Ok(cfg)
}

/// Validate `split` CLI option mutual exclusions and construct `SplitConfig`.
pub fn validate_split_args(args: &SplitArgs) -> Result<SplitConfig> {
    let use_gpu = check_common_mutex(&args.common)?;
    if args.video_path.is_some() && args.from_metadata.is_some() {
        return Err(AllaganEyeError::config_validation("VIDEO_PATH and --from-metadata are mutually exclusive"));
    }
    if args.video_path.is_none() && args.from_metadata.is_none() {
        return Err(AllaganEyeError::config_validation("One of VIDEO_PATH or --from-metadata must be provided"));
    }
    if args.from_metadata.is_some() && args.dry_run {
        return Err(AllaganEyeError::config_validation(
            "--dry-run is not compatible with --from-metadata (use `allaganeye detect` to regenerate metadata)",
        ));
    }
    if args.from_metadata.is_some() && args.common.indicators {
        return Err(AllaganEyeError::config_validation(
            "--indicators is not compatible with --from-metadata (run `allaganeye indicators <metadata.json>` instead)",
        ));
    }
    if let Some(meta) = &args.from_metadata {
        if !meta.exists() {
            return Err(AllaganEyeError::input_file(format!("Metadata file not found: {}", meta.display())));
        }
    } else if let Some(video) = &args.video_path {
        validate_video_file(video)?;
    }
    build_split_config(&args.common, if args.from_metadata.is_some() { false } else { args.dry_run }, use_gpu)
}

/// Validate `detect` CLI options and construct `SplitConfig`.
pub fn validate_detect_args(args: &DetectArgs) -> Result<SplitConfig> {
    let use_gpu = check_common_mutex(&args.common)?;
    if !matches!(args.progress_format.as_str(), "text" | "json") {
        return Err(AllaganEyeError::config_validation(format!(
            "Invalid --progress-format: '{}'. Choices: 'text', 'json'.",
            args.progress_format
        )));
    }
    validate_video_file(&args.video_path)?;
    build_split_config(&args.common, false, use_gpu)
}

fn run_version_integrity_check() -> Result<()> {
    let skip_val = env::var(INTEGRITY_SKIP_ENV).ok();
    if skip_val.as_deref() == Some("1") {
        return Ok(());
    }
    if let Ok(manifest_str) = env::var(INTEGRITY_MANIFEST_ENV) {
        let manifest_path = PathBuf::from(manifest_str);
        let install_dir = manifest_path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf();
        return check_cli(&manifest_path, &install_dir, skip_val.as_deref());
    }
    if cfg!(not(debug_assertions)) {
        if let Ok(exe) = env::current_exe() {
            if let Some(exe_dir) = exe.parent() {
                let direct = exe_dir.join("integrity-manifest.json");
                let parent_manifest = exe_dir
                    .parent()
                    .map(|p| p.join("integrity-manifest.json"));
                let (manifest, root) = if direct.exists() {
                    (direct, exe_dir.to_path_buf())
                } else if let Some(pm) = parent_manifest.filter(|p| p.exists()) {
                    let r = pm.parent().unwrap_or(exe_dir).to_path_buf();
                    (pm, r)
                } else {
                    (direct, exe_dir.to_path_buf())
                };
                return check_cli(&manifest, &root, skip_val.as_deref());
            }
        }
    }
    Ok(())
}

fn visible_long_options(cmd: &clap::Command) -> Vec<String> {
    let mut opts = std::collections::BTreeSet::new();
    for arg in cmd.get_arguments() {
        if arg.is_hide_set() {
            continue;
        }
        if let Some(long) = arg.get_long() {
            if long != "help" {
                opts.insert(format!("--{long}"));
            }
        }
        if let Some(aliases) = arg.get_visible_aliases() {
            for alias in aliases {
                if alias != "help" {
                    opts.insert(format!("--{alias}"));
                }
            }
        }
    }
    opts.into_iter().collect()
}

/// Collect visible global and subcommand long options from the clap definition as JSON.
pub fn collect_cli_options() -> serde_json::Value {
    let root = Cli::command();
    let global = visible_long_options(&root);
    let mut commands = std::collections::BTreeMap::new();
    for sub in root.get_subcommands() {
        if sub.is_hide_set() || sub.get_name() == "help" {
            continue;
        }
        commands.insert(sub.get_name().to_string(), visible_long_options(sub));
    }
    serde_json::json!({
        "global": global,
        "commands": commands,
    })
}

/// Parse `args` (including argv[0]) and execute the requested command, returning the CLI exit code.
pub fn execute_cli<I, T>(args: I, out: &mut (impl Write + Send), err: &mut (impl Write + Send)) -> u8
where
    I: IntoIterator<Item = T>,
    T: Into<String>,
{
    let argv_all: Vec<String> = args.into_iter().map(Into::into).collect();
    let cli = match Cli::try_parse_from(&argv_all) {
        Ok(parsed) => parsed,
        Err(clap_err) => {
            let code = clap_err.exit_code() as u8;
            if matches!(
                clap_err.kind(),
                clap::error::ErrorKind::DisplayHelp
                    | clap::error::ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand
            ) {
                let _ = write!(out, "{clap_err}");
                return if clap_err.kind() == clap::error::ErrorKind::DisplayHelp {
                    0
                } else {
                    code
                };
            }
            let _ = write!(err, "{clap_err}");
            if let Some(hint) =
                suggest_long_option_hint(&Cli::command(), argv_all.get(1..).unwrap_or(&[]))
            {
                let _ = writeln!(err, "Did you mean {hint}?");
            }
            return code;
        }
    };

    if cli.list_commands {
        let mut names: Vec<String> = Cli::command()
            .get_subcommands()
            .filter(|cmd| !cmd.is_hide_set() && cmd.get_name() != "help")
            .map(|cmd| cmd.get_name().to_string())
            .collect();
        names.sort_unstable();
        if let Ok(line) = serde_json::to_string(&names) {
            let _ = writeln_tolerant(out, &line);
        }
        return 0;
    }

    if cli.list_options {
        if let Ok(line) = serde_json::to_string(&collect_cli_options()) {
            let _ = writeln_tolerant(out, &line);
        }
        return 0;
    }

    if cli.version {
        if let Err(exc) = run_version_integrity_check() {
            let _ = writeln!(err, "error: {}", exc.message());
            let detail = exc.verbose_detail();
            if !detail.is_empty() {
                let _ = writeln!(err, "{detail}");
            }
            return exc.exit_code();
        }
        let _ = writeln_tolerant(out, &allaganeye_core::version_line());
        return 0;
    }

    match cli.command {
        Some(Commands::EncoderSlots(a)) => {
            match run_encoder_slots(&a.vendors, &a.preference, &a.gpu_models, out) {
                Ok(()) => 0,
                Err(e) => {
                    report_app_error(err, &e, false, false, false);
                    e.exit_code()
                }
            }
        }
        Some(Commands::DebugBrightness(a)) => {
            if let Err(e) = validate_video_file(&a.video_path) {
                report_app_error(err, &e, false, false, false);
                return e.exit_code();
            }
            let opts = DebugBrightnessOptions {
                start: a.start,
                end: a.end,
                interval: a.interval,
                workers: a.workers.map(|w| w.max(1) as usize),
                roi_mode: a.roi_mode,
            };
            match run_debug_brightness(&a.video_path, &opts, out, err) {
                Ok(()) => 0,
                Err(e) => {
                    if e.exit_code() != 1 {
                        report_app_error(err, &e, false, false, false);
                    }
                    e.exit_code()
                }
            }
        }
        Some(Commands::Split(a)) => match validate_split_args(&a) {
            Ok(cfg) => {
                let run_res = if let Some(meta_path) = a.from_metadata.as_deref() {
                    let opts = SplitRunOptions {
                        verbose: a.common.verbose,
                        quiet: a.common.quiet,
                        indicators: false,
                        cwd_override: None,
                    };
                    run_split_from_metadata_cli(meta_path, &cfg, &opts, out, err)
                } else {
                    let video_path = a.video_path.as_deref().expect("validated video_path");
                    let opts = SplitRunOptions {
                        verbose: a.common.verbose,
                        quiet: a.common.quiet,
                        indicators: !a.common.no_indicators,
                        cwd_override: None,
                    };
                    run_split_cli(video_path, &cfg, &opts, out, err)
                };
                match run_res {
                    Ok(_) => 0,
                    Err(e) => {
                        report_app_error(err, &e, a.common.verbose, a.common.quiet, true);
                        e.exit_code()
                    }
                }
            }
            Err(e) => {
                report_app_error(err, &e, a.common.verbose, a.common.quiet, true);
                e.exit_code()
            }
        },
        Some(Commands::Detect(a)) => match validate_detect_args(&a) {
            Ok(cfg) => {
                let opts = DetectRunOptions {
                    verbose: a.common.verbose,
                    quiet: a.common.quiet,
                    progress_format: a.progress_format,
                    indicators: !a.common.no_indicators,
                    cwd_override: None,
                    live_samples: a.live_samples,
                };
                match run_detect(&a.video_path, &cfg, &opts, out, err) {
                    Ok(_) => 0,
                    Err(e) => {
                        report_app_error(err, &e, a.common.verbose, a.common.quiet, true);
                        e.exit_code()
                    }
                }
            }
            Err(e) => {
                report_app_error(err, &e, a.common.verbose, a.common.quiet, true);
                e.exit_code()
            }
        },
        Some(Commands::Export(a)) => {
            let opts = ExportOptions {
                metadata_path: a.metadata_path,
                stdin: a.stdin,
                output_dir: a.output_dir,
                codec: a.codec,
                concurrency: a.concurrency,
                name_pattern: a.name_pattern,
                quiet: a.quiet,
                json_mode: a.json,
                include: a.include,
                exclude: a.exclude,
            };
            run_export(&opts, out, err)
        }
        Some(Commands::Minimap(a)) => {
            let opts = MinimapOptions {
                metadata_path: a.metadata_path,
                output_dir: a.output_dir,
                region: a.region,
                include: a.include,
                exclude: a.exclude,
                name_pattern: a.name_pattern,
                quiet: a.quiet,
                json_mode: a.json,
                expected_mtime: a.expected_mtime,
            };
            run_minimap(&opts, out, err)
        }
        Some(Commands::Indicators(a)) => {
            let opts = IndicatorsOptions {
                metadata_path: a.metadata_path,
                output: a.output,
                json_mode: a.json,
                interval: a.interval,
                recalibrate: a.recalibrate,
                write: !a.no_write,
                expected_mtime: a.expected_mtime,
                region: a.region,
                gpu: a.gpu,
            };
            run_indicators(&opts, out, err)
        }
        Some(Commands::Clips(a)) => {
            let opts = ClipsOptions {
                metadata_path: a.metadata_path,
                output_dir: a.output_dir,
                pre: a.pre,
                post: a.post,
                gap: a.gap,
                codec: a.codec,
                resolution: a.resolution,
                fps: a.fps,
                digest: a.digest,
                digest_name: a.digest_name,
                digest_order: a.digest_order,
                keep_clips: a.keep_clips,
                name_pattern: a.name_pattern,
                concurrency: a.concurrency,
                event_indexes: a.event_index,
                rank: a.rank,
                top: a.top,
                window: a.window,
                expected_mtime: a.expected_mtime,
                overwrite: a.overwrite,
                json_mode: a.json,
                quiet: a.quiet,
            };
            run_clips(&opts, out, err)
        }
        None => 2,
    }
}

#[cfg(test)]
mod tests {
    use super::visible_long_options;
    use clap::{Arg, Command};

    #[test]
    fn visible_long_options_handles_aliases_and_skips_help_and_hidden() {
        let cmd = Command::new("sample")
            .arg(
                Arg::new("foo")
                    .long("foo")
                    .visible_alias("foo-alias")
                    .visible_alias("help"),
            )
            .arg(Arg::new("secret").long("secret").hide(true).visible_alias("s"))
            .arg(Arg::new("help-long").long("help"));
        assert_eq!(visible_long_options(&cmd), vec!["--foo", "--foo-alias"]);
    }
}
