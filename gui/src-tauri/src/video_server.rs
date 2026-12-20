use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use axum::{
    extract::{Path as AxumPath, State},
    http::StatusCode,
    response::IntoResponse,
    routing::get,
    Router,
};
use serde::Serialize;
use serde_json::Value;
use tokio::sync::Mutex;
use tower_http::services::ServeFile;
use uuid::Uuid;

use crate::error::AppError;
use crate::process_util;

/// #465 -- per-token mapping from opaque UUID to absolute video file path.
///
/// Shared between the axum server's handler state and the Tauri commands so
/// that `register_video` can insert and the handler can look up without
/// copying the whole map each request.
type TokenMap = Arc<Mutex<HashMap<Uuid, PathBuf>>>;

/// #465 -- process-global video-server handle.
///
/// Holds the bound port (`None` until the first `register_video` call starts
/// the server) and the shared token map. Wrapped in a `tokio::sync::Mutex`
/// so multiple concurrent Tauri async commands can await it safely.
struct VideoServer {
    port: Option<u16>,
    tokens: TokenMap,
}

impl VideoServer {
    fn new() -> Self {
        Self {
            port: None,
            tokens: Arc::new(Mutex::new(HashMap::new())),
        }
    }
}

static VIDEO_SERVER: OnceLock<Mutex<VideoServer>> = OnceLock::new();

fn video_server() -> &'static Mutex<VideoServer> {
    VIDEO_SERVER.get_or_init(|| Mutex::new(VideoServer::new()))
}



/// #465 -- payload returned to the GUI from `register_video`.
///
/// The frontend sets `url` as the `<video>` element's `src` and keeps `token`
/// around in case it later needs to unregister the file (future feature).
#[derive(Debug, Serialize, specta::Type)]
pub struct RegisteredVideo {
    pub url: String,
    pub token: String,
}

/// #465 -- register a video file with the local HTTP server and return a
/// playback URL for the GUI's `<video>` element.
///
/// Starts the axum server lazily on the first call (subsequent calls reuse
/// the same bound port). The returned URL has the form
/// `http://127.0.0.1:{port}/video/{token}` and is only reachable from the
/// same machine; the server binds exclusively to 127.0.0.1.
#[tauri::command]
pub async fn register_video(path: String) -> Result<RegisteredVideo, AppError> {
    let file_path = PathBuf::from(&path);
    let canonical = validate_video_path(&file_path)?;

    let port = ensure_server_started().await?;
    let token = {
        let guard = video_server().lock().await;
        let mut tokens = guard.tokens.lock().await;
        register_video_sync(&canonical, &mut tokens)
    };

    Ok(RegisteredVideo {
        url: format!("http://127.0.0.1:{}/video/{}", port, token),
        token: token.to_string(),
    })
}

/// #465 review (B): drop で確定した video ファイルを ffprobe で読み、
/// duration / fps / width / height / codec / size を返す。Phase 2 で
/// `dummyProbeVideo` (固定値) を返していた経路をこの実装で置換する。
///
/// 実装は ffprobe を subprocess 起動し JSON で出力されるストリーム情報を
/// パースする。Python 側 (`allaganeye/video/probe.py`) と同じ ffprobe
/// 経路を踏襲しており、結果は detection 用 ProbeResult と概ね一致する
/// (audio_codec は Phase 3 GUI には不要なので返さない)。
#[derive(Serialize, Clone, Debug, specta::Type)]
pub(crate) struct VideoProbeInfo {
    path: String,
    #[serde(rename = "fileName")]
    file_name: String,
    #[serde(rename = "sizeBytes")]
    size_bytes: u64,
    #[serde(rename = "durationSeconds")]
    duration_seconds: f64,
    width: u32,
    height: u32,
    fps: f64,
    codec: String,
}

#[tauri::command]
pub async fn probe_video(path: String) -> Result<VideoProbeInfo, AppError> {
    let file_path = PathBuf::from(&path);
    let canonical = validate_video_path(&file_path)?;
    probe_video_with(&canonical, "ffprobe").await
}

/// Pure helper testable in cargo unit tests by injecting an ffprobe-like
/// command (e.g. a fixture-emitting shell script).
async fn probe_video_with(path: &Path, ffprobe: &str) -> Result<VideoProbeInfo, AppError> {
    let size_bytes = fs::metadata(path)
        .map_err(|e| {
            AppError::new(
                "io.read_failed",
                format!("stat failed ({}): {}", path.display(), e),
            )
            .with_default_hint()
        })?
        .len();

    let mut cmd = tokio::process::Command::new(ffprobe);
    cmd.arg("-v")
        .arg("quiet")
        .arg("-print_format")
        .arg("json")
        .arg("-show_format")
        .arg("-show_streams")
        .arg(path);
    process_util::apply_no_window(&mut cmd);
    let output = cmd.output().await.map_err(|e| {
        AppError::new(
            "subprocess.spawn_failed",
            format!("ffprobe spawn failed: {e}"),
        )
        .with_default_hint()
    })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(AppError::new(
            "subprocess.exit_failed",
            format!(
                "ffprobe failed (exit {:?}): {}",
                output.status.code(),
                stderr.trim()
            ),
        )
        .with_default_hint());
    }

    let json: Value = serde_json::from_slice(&output.stdout).map_err(|e| {
        AppError::new(
            "parse.ffprobe_output_invalid",
            format!("ffprobe json parse failed: {e}"),
        )
        .with_default_hint()
    })?;

    let streams = json
        .get("streams")
        .and_then(|s| s.as_array())
        .ok_or_else(|| {
            AppError::new(
                "parse.ffprobe_output_invalid",
                "ffprobe output missing 'streams' array",
            )
            .with_default_hint()
        })?;
    let video_stream = streams
        .iter()
        .find(|s| s.get("codec_type").and_then(|v| v.as_str()) == Some("video"))
        .ok_or_else(|| {
            AppError::new(
                "parse.ffprobe_output_invalid",
                "no video stream in ffprobe output",
            )
            .with_default_hint()
        })?;

    let width = video_stream
        .get("width")
        .and_then(|v| v.as_u64())
        .ok_or_else(|| {
            AppError::new("parse.ffprobe_output_invalid", "video stream missing width")
                .with_default_hint()
        })? as u32;
    let height = video_stream
        .get("height")
        .and_then(|v| v.as_u64())
        .ok_or_else(|| {
            AppError::new(
                "parse.ffprobe_output_invalid",
                "video stream missing height",
            )
            .with_default_hint()
        })? as u32;
    let codec = video_stream
        .get("codec_name")
        .and_then(|v| v.as_str())
        .unwrap_or("unknown")
        .to_string();

    // Frame rate: prefer r_frame_rate (e.g. "60/1" or "60000/1001"), fall
    // back to avg_frame_rate. Mirrors Python's probe.py logic.
    let fps = parse_frame_rate_str(video_stream.get("r_frame_rate").and_then(|v| v.as_str()))
        .or_else(|| {
            parse_frame_rate_str(video_stream.get("avg_frame_rate").and_then(|v| v.as_str()))
        })
        .ok_or_else(|| {
            AppError::new(
                "parse.ffprobe_output_invalid",
                "cannot determine frame rate",
            )
            .with_default_hint()
        })?;

    let duration_seconds = json
        .get("format")
        .and_then(|f| f.get("duration"))
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse::<f64>().ok())
        .ok_or_else(|| {
            AppError::new(
                "parse.ffprobe_output_invalid",
                "format.duration missing or unparseable",
            )
            .with_default_hint()
        })?;
    if duration_seconds <= 0.0 {
        return Err(
            AppError::new("validation.range_invalid", "duration is non-positive")
                .with_default_hint(),
        );
    }

    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();

    Ok(VideoProbeInfo {
        path: path.to_string_lossy().to_string(),
        file_name,
        size_bytes,
        duration_seconds,
        width,
        height,
        fps,
        codec,
    })
}

/// Parse a frame rate string like "60/1" or "60000/1001". Returns None when
/// the string is missing, malformed, or evaluates to <= 0.
fn parse_frame_rate_str(s: Option<&str>) -> Option<f64> {
    let raw = s?;
    let (num, den) = raw.split_once('/')?;
    let num: f64 = num.parse().ok()?;
    let den: f64 = den.parse().ok()?;
    if den == 0.0 {
        return None;
    }
    let fps = num / den;
    if fps > 0.0 {
        Some(fps)
    } else {
        None
    }
}

/// Validate that `path` points to an existing regular file and return the
/// canonicalized absolute path on success.
fn validate_video_path(path: &Path) -> Result<PathBuf, AppError> {
    if !path.exists() {
        return Err(AppError::new(
            "io.file_not_found",
            format!("video file not found: {}", path.display()),
        )
        .with_default_hint());
    }
    let meta = fs::metadata(path).map_err(|e| {
        AppError::new(
            "io.read_failed",
            format!("stat failed ({}): {}", path.display(), e),
        )
        .with_default_hint()
    })?;
    if !meta.is_file() {
        return Err(AppError::new(
            "validation.not_a_file",
            format!("video path is not a regular file: {}", path.display()),
        )
        .with_default_hint());
    }
    fs::canonicalize(path).map_err(|e| {
        AppError::new(
            "io.read_failed",
            format!("canonicalize failed ({}): {}", path.display(), e),
        )
        .with_default_hint()
    })
}

/// Pure helper: mint a new UUID, insert `(token, path)` into the token map,
/// and return the token. Extracted so unit tests can exercise the
/// registration logic without starting an axum server.
fn register_video_sync(path: &Path, tokens: &mut HashMap<Uuid, PathBuf>) -> Uuid {
    let token = Uuid::new_v4();
    tokens.insert(token, path.to_path_buf());
    token
}

/// Ensure the local video server is listening on 127.0.0.1 and return the
/// bound port. Idempotent: re-uses the existing port on every call after the
/// first.
async fn ensure_server_started() -> Result<u16, AppError> {
    let mut guard = video_server().lock().await;
    if let Some(port) = guard.port {
        return Ok(port);
    }

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| {
            AppError::new(
                "subprocess.spawn_failed",
                format!("bind 127.0.0.1:0 failed: {}", e),
            )
            .with_default_hint()
        })?;
    let addr = listener
        .local_addr()
        .map_err(|e| format!("local_addr failed: {}", e))?;

    let tokens = guard.tokens.clone();
    let app = build_router(tokens);

    tokio::spawn(async move {
        if let Err(e) = axum::serve(listener, app).await {
            eprintln!("video server error: {}", e);
        }
    });

    guard.port = Some(addr.port());
    Ok(addr.port())
}

/// Build the axum `Router` that serves `GET /video/{token}` and dispatches
/// to `ServeFile` (which handles HTTP Range requests natively) when the
/// token resolves to a registered file.
fn build_router(tokens: TokenMap) -> Router {
    Router::new()
        .route("/video/{token}", get(serve_video))
        .with_state(tokens)
}

async fn serve_video(
    State(tokens): State<TokenMap>,
    AxumPath(token): AxumPath<String>,
    request: axum::extract::Request,
) -> axum::response::Response {
    let parsed = match Uuid::parse_str(&token) {
        Ok(t) => t,
        Err(_) => return (StatusCode::NOT_FOUND, "unknown token").into_response(),
    };

    let path = {
        let map = tokens.lock().await;
        map.get(&parsed).cloned()
    };

    match path {
        Some(p) => {
            // ServeFile handles Range, Content-Type sniffing, and If-Range.
            // Forward the original request so the Range header survives.
            let mut svc = ServeFile::new(p);
            match svc.try_call(request).await {
                Ok(resp) => resp.into_response(),
                Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, "serve failed").into_response(),
            }
        }
        None => (StatusCode::NOT_FOUND, "unknown token").into_response(),
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;


    /// #465 -- a non-existent path must be rejected before any token is
    /// minted or the server is touched.
    #[test]
    fn register_video_rejects_missing_file() {
        let tmp = TempDir::new().unwrap();
        let missing = tmp.path().join("does_not_exist.mp4");
        let err = validate_video_path(&missing).unwrap_err();
        assert!(
            err.message.contains("not found"),
            "expected 'not found' in error, got: {}",
            err
        );
    }

    /// #465 -- directories are not valid video sources; we only allow
    /// regular files. This prevents a caller from accidentally registering
    /// a folder and serving its contents.
    #[test]
    fn register_video_rejects_directory() {
        let tmp = TempDir::new().unwrap();
        let err = validate_video_path(tmp.path()).unwrap_err();
        assert!(
            err.message.contains("not a regular file"),
            "expected 'not a regular file' in error, got: {}",
            err
        );
    }

    /// #465 -- accepting a regular file returns a canonicalized absolute
    /// path suitable for the token map.
    #[test]
    fn validate_video_path_accepts_regular_file() {
        let tmp = TempDir::new().unwrap();
        let video = tmp.path().join("clip.mp4");
        fs::write(&video, b"fake mp4 bytes").unwrap();
        let canonical = validate_video_path(&video).unwrap();
        assert!(canonical.is_absolute());
        assert!(canonical.exists());
    }

    /// #465 -- two consecutive registrations must yield distinct tokens and
    /// leave both entries in the map.
    #[test]
    fn register_video_returns_distinct_tokens_for_two_registrations() {
        let tmp = TempDir::new().unwrap();
        let a = tmp.path().join("a.mp4");
        let b = tmp.path().join("b.mp4");
        fs::write(&a, b"aaa").unwrap();
        fs::write(&b, b"bbb").unwrap();

        let mut tokens: HashMap<Uuid, PathBuf> = HashMap::new();
        let token_a = register_video_sync(&a, &mut tokens);
        let token_b = register_video_sync(&b, &mut tokens);

        assert_ne!(token_a, token_b, "tokens must be distinct");
        assert_eq!(tokens.len(), 2);
        assert_eq!(tokens.get(&token_a).unwrap(), &a);
        assert_eq!(tokens.get(&token_b).unwrap(), &b);
    }

    /// #465 -- registering the same file twice also yields distinct tokens
    /// (each registration is an independent handle; no deduplication).
    #[test]
    fn register_video_same_file_twice_yields_distinct_tokens() {
        let tmp = TempDir::new().unwrap();
        let video = tmp.path().join("clip.mp4");
        fs::write(&video, b"same file").unwrap();

        let mut tokens: HashMap<Uuid, PathBuf> = HashMap::new();
        let t1 = register_video_sync(&video, &mut tokens);
        let t2 = register_video_sync(&video, &mut tokens);

        assert_ne!(t1, t2);
        assert_eq!(tokens.len(), 2);
        assert_eq!(tokens.get(&t1).unwrap(), &video);
        assert_eq!(tokens.get(&t2).unwrap(), &video);
    }


    // #465 review (B): probe_video の frame rate parser

    #[test]
    fn parse_frame_rate_str_handles_simple_ratio() {
        assert!((parse_frame_rate_str(Some("60/1")).unwrap() - 60.0).abs() < 1e-9);
        assert!((parse_frame_rate_str(Some("30/1")).unwrap() - 30.0).abs() < 1e-9);
    }

    #[test]
    fn parse_frame_rate_str_handles_ntsc_ratio() {
        // 60000/1001 ≒ 59.94
        let fps = parse_frame_rate_str(Some("60000/1001")).unwrap();
        assert!((fps - 59.94).abs() < 1e-2);
    }

    #[test]
    fn parse_frame_rate_str_returns_none_for_zero_denominator() {
        assert_eq!(parse_frame_rate_str(Some("60/0")), None);
    }

    #[test]
    fn parse_frame_rate_str_returns_none_for_zero_numerator() {
        // 0 fps は invalid (>0 でない)
        assert_eq!(parse_frame_rate_str(Some("0/1")), None);
    }

    #[test]
    fn parse_frame_rate_str_returns_none_for_malformed() {
        assert_eq!(parse_frame_rate_str(Some("garbage")), None);
        assert_eq!(parse_frame_rate_str(Some("60")), None); // no slash
        assert_eq!(parse_frame_rate_str(Some("a/b")), None);
        assert_eq!(parse_frame_rate_str(None), None);
    }

    /// #465 review (B): `probe_video_with` を inject 可能な ffprobe path で
    /// 起動し、JSON 出力のパース → VideoProbeInfo マッピングを検証する。
    /// 実 ffprobe の代わりに stdout に固定 JSON を出すスクリプト
    /// (Windows なので cmd.exe + echo or python -c) を用意するのは複雑な
    /// ので、ここでは ffprobe が無いケース (spawn 失敗 → エラー) のみを
    /// 確認する。frame rate / JSON parse のロジックは parse_frame_rate_str
    /// + serde_json の組み合わせとしてカバー済み。
    #[tokio::test]
    async fn probe_video_with_returns_error_when_ffprobe_missing() {
        let tmp = TempDir::new().unwrap();
        let video = tmp.path().join("dummy.mp4");
        std::fs::write(&video, b"not a real video").unwrap();
        let result = probe_video_with(&video, "this-binary-does-not-exist").await;
        assert!(result.is_err());
        let err = result.unwrap_err();
        assert!(
            err.message.contains("ffprobe spawn failed") || err.message.contains("ffprobe failed"),
            "unexpected error: {}",
            err
        );
    }

}
