use tauri::Emitter;
use tauri_specta::{collect_commands, Builder, Casing};

mod cli_runner;
mod environment;
mod error;
mod integrity;
mod logging;
mod metadata;
mod process_tracker;
mod process_util;
mod recent;
mod thumbnails;
mod video_server;

pub use thumbnails::{extract_brightness_window_impl, BrightnessWindow};

// #614: dev-only `dev_force_panic` is gated by `#[cfg(debug_assertions)]`.
// `collect_commands!` does not accept `#[cfg]` attributes on its arguments,
// so we define debug (30 commands) and release (29 commands) builders separately.
#[cfg(debug_assertions)]
fn specta_builder() -> Builder<tauri::Wry> {
    Builder::<tauri::Wry>::new()
        .dangerously_cast_bigints_to_number()
        .function_casing(Casing::SnakeCase)
        .commands(collect_commands![
            cli_runner::export::enumerate_h264_encoders,
            cli_runner::export::start_export,
            cli_runner::minimap::start_minimap,
            cli_runner::minimap::detect_minimap_regions,
            cli_runner::indicators::start_indicators,
            cli_runner::clips::start_clips,
            metadata::load_metadata,
            metadata::get_metadata_mtime,
            metadata::apply_changes,
            metadata::save_draft,
            metadata::load_draft,
            metadata::clear_draft,
            metadata::restore_from_original,
            metadata::check_backup_exists,
            video_server::register_video,
            video_server::probe_video,
            thumbnails::generate_match_thumbnails,
            thumbnails::extract_brightness_window,
            process_tracker::is_process_running,
            process_tracker::kill_tracked_processes,
            process_tracker::force_exit_app,
            process_tracker::open_folder_in_explorer,
            cli_runner::detect::start_detect,
            recent::read_recent,
            recent::add_recent,
            recent::clear_recent,
            environment::get_log_dir,
            environment::read_error_log_tail,
            environment::probe_environment_info,
            environment::dev_force_panic,
        ])
}

#[cfg(not(debug_assertions))]
fn specta_builder() -> Builder<tauri::Wry> {
    Builder::<tauri::Wry>::new()
        .dangerously_cast_bigints_to_number()
        .function_casing(Casing::SnakeCase)
        .commands(collect_commands![
            cli_runner::export::enumerate_h264_encoders,
            cli_runner::export::start_export,
            cli_runner::minimap::start_minimap,
            cli_runner::minimap::detect_minimap_regions,
            cli_runner::indicators::start_indicators,
            cli_runner::clips::start_clips,
            metadata::load_metadata,
            metadata::get_metadata_mtime,
            metadata::apply_changes,
            metadata::save_draft,
            metadata::load_draft,
            metadata::clear_draft,
            metadata::restore_from_original,
            metadata::check_backup_exists,
            video_server::register_video,
            video_server::probe_video,
            thumbnails::generate_match_thumbnails,
            thumbnails::extract_brightness_window,
            process_tracker::is_process_running,
            process_tracker::kill_tracked_processes,
            process_tracker::force_exit_app,
            process_tracker::open_folder_in_explorer,
            cli_runner::detect::start_detect,
            recent::read_recent,
            recent::add_recent,
            recent::clear_recent,
            environment::get_log_dir,
            environment::read_error_log_tail,
            environment::probe_environment_info,
        ])
}

pub fn run() {
    // #614 -- Rotate stale panic logs (>7 days) and detect unclean shutdown
    // from the previous session, BEFORE the Tauri builder runs so the
    // restart-detected event is queued before any frontend listener attaches.
    match logging::rotate_old_logs(7) {
        Ok(removed) => eprintln!("[startup] rotated {} stale log(s)", removed),
        Err(e) => eprintln!("[startup] warning: failed to rotate old logs: {}", e),
    }
    let restart_panic_msg = logging::detect_panic_from_previous_session();
    eprintln!(
        "[startup] previous-session panic detected: {}",
        restart_panic_msg.is_some()
    );

    // #668 -- Integrity check (release builds only). The check itself runs
    // synchronously here so the result is captured for the setup hook to
    // emit after the webview is ready. Debug builds always get None so
    // `npm run tauri dev` works without a built payload.
    //
    // PR #702 review #3: use a runtime `cfg!()` guard rather than a
    // compile-time `#[cfg(...)]` so clippy on debug builds still considers
    // every integrity item "used" (the call site is a real expression in
    // both branches). Compiler optimises the dead branch out in debug.
    let integrity_failure: Option<integrity::IntegrityErrorPayload> = if cfg!(not(debug_assertions))
    {
        integrity::check_install_dir()
    } else {
        None
    };
    eprintln!(
        "[startup] integrity-check failure: {}",
        integrity_failure.is_some()
    );

    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_fs::init())
        .setup(move |app| {
            // #614 -- Install panic hook now that we have an AppHandle for
            // best-effort emit. File log is the source of truth (panic emit
            // may not arrive if WebView2 has died).
            error::install_panic_hook(Some(app.handle().clone()));

            // #614 -- If the previous session crashed within the last 60s,
            // emit a warning event after webview is ready (small delay).
            if let Some(panic_line) = restart_panic_msg.clone() {
                let app_handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
                    let _ = app_handle.emit("panic-from-previous-session", panic_line);
                });
            }

            // #668 -- emit integrity-error after the webview has had a
            // chance to attach its listener (same 150ms idiom as the
            // panic-from-previous-session emit above).
            if let Some(payload) = integrity_failure.clone() {
                let app_handle = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
                    let _ = app_handle.emit("integrity-error", payload);
                });
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            // #523 -- intercept every CloseRequested. The frontend inspects
            // tracked processes on receipt: if none are running it calls
            // `force_exit_app` immediately; otherwise it surfaces the
            // ConfirmExitModal and drives kill + exit on confirm.
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.emit("close-requested", ());
            }
        });

    let specta = specta_builder();
    let builder = builder.invoke_handler(specta.invoke_handler());

    builder
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(all(test, debug_assertions))]
mod specta_bindings_tests {
    use super::*;
    use std::path::PathBuf;

    fn render_ts_bindings() -> String {
        let tmp = tempfile::NamedTempFile::new().expect("create temp file for tauri bindings");
        let tmp_path = tmp.path().to_path_buf();
        specta_builder()
            .export(specta_typescript::Typescript::default(), &tmp_path)
            .expect("export tauri-specta typescript bindings");
        let raw = std::fs::read_to_string(&tmp_path).expect("read generated tauri bindings");
        raw.replace("\r\n", "\n")
    }

    #[test]
    fn tauri_bindings_ts_is_up_to_date() {
        let generated = render_ts_bindings();
        let target = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../src/types/tauri-bindings.generated.ts");

        if std::env::var_os("UPDATE_TAURI_BINDINGS").as_deref() == Some("1".as_ref()) {
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).expect("create gui/src/types directory");
            }
            std::fs::write(&target, &generated)
                .expect("write gui/src/types/tauri-bindings.generated.ts");
            return;
        }

        let existing = std::fs::read_to_string(&target)
            .expect("read gui/src/types/tauri-bindings.generated.ts (run with UPDATE_TAURI_BINDINGS=1 to generate)")
            .replace("\r\n", "\n");
        assert!(
            existing == generated,
            "gui/src/types/tauri-bindings.generated.ts is out of date. Run:\n  UPDATE_TAURI_BINDINGS=1 cargo test --lib --no-default-features --manifest-path gui/src-tauri/Cargo.toml tauri_bindings_ts_is_up_to_date"
        );
    }
}
