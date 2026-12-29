//! C-ABI entrypoints (`include/allaganeye_obs.h`) for the C++20 Qt6 OBS 33 shim.

use std::ffi::{CStr, CString};
use std::os::raw::c_char;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::{ptr, slice};

use serde_json::json;

use crate::session::SessionManager;

/// Upper bound for a single incoming Y800 frame slice (64 MiB) to reject bogus dimensions from C callers.
const MAX_Y800_FRAME_BYTES: usize = 64 * 1024 * 1024;
/// Upper bound for a single incoming RGBA scorebar top-strip slice (16 MiB).
const MAX_SCOREBAR_FRAME_BYTES: usize = 16 * 1024 * 1024;

pub struct AeObsHandle {
    manager: SessionManager,
}

fn cstr_to_str<'a>(ptr: *const c_char) -> Option<&'a str> {
    (!ptr.is_null())
        .then(|| unsafe { CStr::from_ptr(ptr) }.to_str().ok())
        .flatten()
}

fn into_c_string(s: String) -> *mut c_char {
    CString::new(s.replace('\0', ""))
        .map(CString::into_raw)
        .unwrap_or(ptr::null_mut())
}

fn err_json(msg: &str) -> *mut c_char {
    into_c_string(json!({ "ok": false, "error": msg }).to_string())
}

/// # Safety
/// `plugin_dir_utf8` and `config_path_utf8` must be null or valid NUL-terminated UTF-8 strings.
#[no_mangle]
pub unsafe extern "C" fn ae_obs_create(
    plugin_dir_utf8: *const c_char,
    config_path_utf8: *const c_char,
) -> *mut AeObsHandle {
    catch_unwind(AssertUnwindSafe(|| {
        let plugin_dir = cstr_to_str(plugin_dir_utf8).unwrap_or(".");
        let config_path = cstr_to_str(config_path_utf8).map(Path::new);
        Box::into_raw(Box::new(AeObsHandle {
            manager: SessionManager::new(Path::new(plugin_dir), config_path),
        }))
    }))
    .unwrap_or(ptr::null_mut())
}

/// # Safety
/// `handle` must be null or a live pointer returned by [`ae_obs_create`].
#[no_mangle]
pub unsafe extern "C" fn ae_obs_destroy(handle: *mut AeObsHandle) {
    if !handle.is_null() {
        let _ = catch_unwind(AssertUnwindSafe(|| drop(unsafe { Box::from_raw(handle) })));
    }
}

/// # Safety
/// `handle` must be null or valid; `json_utf8` must be null or NUL-terminated UTF-8.
#[no_mangle]
pub unsafe extern "C" fn ae_obs_set_config_json(
    handle: *mut AeObsHandle,
    json_utf8: *const c_char,
) -> *mut c_char {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(h) = (unsafe { handle.as_ref() }) else {
            return err_json("invalid handle");
        };
        let Some(json) = cstr_to_str(json_utf8) else {
            return err_json("invalid json string");
        };
        match h.manager.set_config_json(json) {
            Ok(cfg) => into_c_string(json!({ "ok": true, "config": cfg }).to_string()),
            Err(e) => err_json(&e),
        }
    }))
    .unwrap_or_else(|_| err_json("panic in ae_obs_set_config_json"))
}

/// # Safety
/// `handle` must be null or a live pointer returned by [`ae_obs_create`].
#[no_mangle]
pub unsafe extern "C" fn ae_obs_get_config_json(handle: *mut AeObsHandle) -> *mut c_char {
    catch_unwind(AssertUnwindSafe(|| {
        unsafe { handle.as_ref() }.map_or(ptr::null_mut(), |h| {
            into_c_string(h.manager.get_config_json())
        })
    }))
    .unwrap_or(ptr::null_mut())
}

/// # Safety
/// `handle` must be null or a live pointer returned by [`ae_obs_create`].
#[no_mangle]
pub unsafe extern "C" fn ae_obs_get_state_json(handle: *mut AeObsHandle) -> *mut c_char {
    catch_unwind(AssertUnwindSafe(|| {
        unsafe { handle.as_ref() }.map_or(ptr::null_mut(), |h| {
            into_c_string(h.manager.get_state_json())
        })
    }))
    .unwrap_or(ptr::null_mut())
}

/// # Safety
/// `handle` must be null or a live pointer returned by [`ae_obs_create`].
#[no_mangle]
pub unsafe extern "C" fn ae_obs_get_metrics_json(handle: *mut AeObsHandle) -> *mut c_char {
    catch_unwind(AssertUnwindSafe(|| {
        unsafe { handle.as_ref() }.map_or(ptr::null_mut(), |h| {
            into_c_string(h.manager.get_metrics_json())
        })
    }))
    .unwrap_or(ptr::null_mut())
}

/// # Safety
/// `handle` must be null or valid; `recording_path_utf8` must be null or NUL-terminated UTF-8.
#[no_mangle]
pub unsafe extern "C" fn ae_obs_on_recording_start(
    handle: *mut AeObsHandle,
    recording_path_utf8: *const c_char,
) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if let Some(h) = unsafe { handle.as_ref() } {
            h.manager
                .on_recording_start(cstr_to_str(recording_path_utf8).unwrap_or(""));
        }
    }));
}

/// # Safety
/// `handle` must be null or valid; `recording_path_utf8` must be null or NUL-terminated UTF-8.
#[no_mangle]
pub unsafe extern "C" fn ae_obs_on_recording_stop(
    handle: *mut AeObsHandle,
    recording_path_utf8: *const c_char,
    frames_dropped: u64,
    total_frames: u64,
) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if let Some(h) = unsafe { handle.as_ref() } {
            h.manager.on_recording_stop(
                cstr_to_str(recording_path_utf8).unwrap_or(""),
                frames_dropped,
                total_frames,
            );
        }
    }));
}

/// # Safety
/// `handle` must be null or valid; `plane_data` must cover `(height - 1) * linesize + width` bytes.
#[no_mangle]
pub unsafe extern "C" fn ae_obs_push_frame_y800(
    handle: *mut AeObsHandle,
    plane_data: *const u8,
    width: u32,
    height: u32,
    linesize: u32,
    timestamp_ns: u64,
) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(h) = (unsafe { handle.as_ref() }) else {
            return false;
        };
        if plane_data.is_null() || width == 0 || height == 0 || linesize < width {
            return false;
        }
        let (w, ht, ls) = (width as usize, height as usize, linesize as usize);
        let Some(req) = ht
            .checked_sub(1)
            .and_then(|r| r.checked_mul(ls))
            .and_then(|o| o.checked_add(w))
            .filter(|&n| n <= MAX_Y800_FRAME_BYTES)
        else {
            return false;
        };
        h.manager.push_frame_y800(
            unsafe { slice::from_raw_parts(plane_data, req) },
            w,
            ht,
            ls,
            timestamp_ns,
        )
    }))
    .unwrap_or(false)
}

/// # Safety
/// `handle` must be null or valid; `plane_data` must cover `(height - 1) * linesize + width * 4` bytes.
#[no_mangle]
pub unsafe extern "C" fn ae_obs_push_scorebar_rgba(
    handle: *mut AeObsHandle,
    plane_data: *const u8,
    width: u32,
    height: u32,
    linesize: u32,
    timestamp_ns: u64,
) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(h) = (unsafe { handle.as_ref() }) else {
            return false;
        };
        if plane_data.is_null()
            || width as usize != allaganeye_core::video::scorebar_eval::SCOREBAR_V2_PROBE_WIDTH
            || height as usize != allaganeye_core::video::scorebar_eval::SCOREBAR_V2_TOP_STRIP_HEIGHT
        {
            return false;
        }
        let (w, ht, ls) = (width as usize, height as usize, linesize as usize);
        let Some(row_bytes) = w.checked_mul(4) else {
            return false;
        };
        if ls < row_bytes {
            return false;
        }
        let Some(req) = ht
            .checked_sub(1)
            .and_then(|r| r.checked_mul(ls))
            .and_then(|o| o.checked_add(row_bytes))
            .filter(|&n| n <= MAX_SCOREBAR_FRAME_BYTES)
        else {
            return false;
        };
        h.manager.push_scorebar_rgba(
            unsafe { slice::from_raw_parts(plane_data, req) },
            w,
            ht,
            ls,
            timestamp_ns,
        )
    }))
    .unwrap_or(false)
}

/// # Safety
/// `handle` must be null or a live pointer returned by [`ae_obs_create`].
#[no_mangle]
pub unsafe extern "C" fn ae_obs_record_callback_us(handle: *mut AeObsHandle, elapsed_us: u64) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if let Some(h) = unsafe { handle.as_ref() } {
            h.manager.record_callback_us(elapsed_us);
        }
    }));
}

/// # Safety
/// `handle` must be null or valid; `video_path_utf8` must be null or NUL-terminated UTF-8.
#[no_mangle]
pub unsafe extern "C" fn ae_obs_process_file_json(
    handle: *mut AeObsHandle,
    video_path_utf8: *const c_char,
) -> *mut c_char {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(h) = (unsafe { handle.as_ref() }) else {
            return err_json("invalid handle");
        };
        let Some(path) = cstr_to_str(video_path_utf8) else {
            return err_json("invalid video path string");
        };
        match h.manager.process_file(path) {
            Ok(job_id) => into_c_string(json!({ "ok": true, "job_id": job_id }).to_string()),
            Err(e) => err_json(&e),
        }
    }))
    .unwrap_or_else(|_| err_json("panic in ae_obs_process_file_json"))
}

/// # Safety
/// `handle` must be null or a live pointer returned by [`ae_obs_create`].
#[no_mangle]
pub unsafe extern "C" fn ae_obs_cancel_all(handle: *mut AeObsHandle) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if let Some(h) = unsafe { handle.as_ref() } {
            h.manager.cancel_all();
        }
    }));
}

/// # Safety
/// `handle` must be null or a live pointer returned by [`ae_obs_create`].
#[no_mangle]
pub unsafe extern "C" fn ae_obs_take_pending_chapters_json(
    handle: *mut AeObsHandle,
) -> *mut c_char {
    catch_unwind(AssertUnwindSafe(|| {
        unsafe { handle.as_ref() }.map_or(ptr::null_mut(), |h| {
            into_c_string(h.manager.take_pending_chapters_json())
        })
    }))
    .unwrap_or(ptr::null_mut())
}

/// # Safety
/// `s` must be null or a pointer returned by an `ae_obs_*` string function.
#[no_mangle]
pub unsafe extern "C" fn ae_obs_free_string(s: *mut c_char) {
    if !s.is_null() {
        let _ = catch_unwind(AssertUnwindSafe(|| drop(unsafe { CString::from_raw(s) })));
    }
}
