//! C-ABI entrypoints for the thin C++20 Qt6 OBS 33 shim.

use std::ffi::{CStr, CString};
use std::os::raw::c_char;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::ptr;
use std::slice;

use crate::session::SessionManager;

pub struct AePocHandle {
    manager: SessionManager,
}

fn cstr_to_str<'a>(ptr: *const c_char) -> Option<&'a str> {
    if ptr.is_null() {
        return None;
    }
    unsafe { CStr::from_ptr(ptr) }.to_str().ok()
}

fn into_c_string(s: String) -> *mut c_char {
    let safe = s.replace('\0', "");
    match CString::new(safe) {
        Ok(cs) => cs.into_raw(),
        Err(_) => ptr::null_mut(),
    }
}

#[no_mangle]
pub extern "C" fn ae_poc_create(
    plugin_dir_utf8: *const c_char,
    config_path_utf8: *const c_char,
) -> *mut AePocHandle {
    let res = catch_unwind(|| {
        let plugin_dir = cstr_to_str(plugin_dir_utf8).unwrap_or(".");
        let config_path = cstr_to_str(config_path_utf8).map(Path::new);
        let handle = Box::new(AePocHandle {
            manager: SessionManager::new(Path::new(plugin_dir), config_path),
        });
        Box::into_raw(handle)
    });
    res.unwrap_or(ptr::null_mut())
}

/// # Safety
/// `handle` must be null or a pointer returned by [`ae_poc_create`] that has not been destroyed.
#[no_mangle]
pub unsafe extern "C" fn ae_poc_destroy(handle: *mut AePocHandle) {
    if handle.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| unsafe {
        drop(Box::from_raw(handle));
    }));
}

/// # Safety
/// `handle` must be null or valid; `json_utf8` must be null or a valid NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn ae_poc_set_config_json(
    handle: *mut AePocHandle,
    json_utf8: *const c_char,
) -> bool {
    let res = catch_unwind(AssertUnwindSafe(|| {
        let Some(h) = (unsafe { handle.as_ref() }) else {
            return false;
        };
        let Some(json) = cstr_to_str(json_utf8) else {
            return false;
        };
        h.manager.set_config_json(json)
    }));
    res.unwrap_or(false)
}

/// # Safety
/// `handle` must be null or a valid pointer returned by [`ae_poc_create`].
#[no_mangle]
pub unsafe extern "C" fn ae_poc_get_config_json(handle: *mut AePocHandle) -> *mut c_char {
    let res = catch_unwind(AssertUnwindSafe(|| {
        let Some(h) = (unsafe { handle.as_ref() }) else {
            return ptr::null_mut();
        };
        into_c_string(h.manager.get_config_json())
    }));
    res.unwrap_or(ptr::null_mut())
}

/// # Safety
/// `handle` must be null or a valid pointer returned by [`ae_poc_create`].
#[no_mangle]
pub unsafe extern "C" fn ae_poc_get_state_json(handle: *mut AePocHandle) -> *mut c_char {
    let res = catch_unwind(AssertUnwindSafe(|| {
        let Some(h) = (unsafe { handle.as_ref() }) else {
            return ptr::null_mut();
        };
        into_c_string(h.manager.get_state_json())
    }));
    res.unwrap_or(ptr::null_mut())
}

/// # Safety
/// `handle` must be null or a valid pointer returned by [`ae_poc_create`].
#[no_mangle]
pub unsafe extern "C" fn ae_poc_get_metrics_json(handle: *mut AePocHandle) -> *mut c_char {
    let res = catch_unwind(AssertUnwindSafe(|| {
        let Some(h) = (unsafe { handle.as_ref() }) else {
            return ptr::null_mut();
        };
        into_c_string(h.manager.get_metrics_json())
    }));
    res.unwrap_or(ptr::null_mut())
}

/// # Safety
/// `handle` must be null or valid; `recording_path_utf8` must be null or NUL-terminated.
#[no_mangle]
pub unsafe extern "C" fn ae_poc_on_recording_start(
    handle: *mut AePocHandle,
    recording_path_utf8: *const c_char,
) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let Some(h) = (unsafe { handle.as_ref() }) else {
            return;
        };
        let path = cstr_to_str(recording_path_utf8).unwrap_or("");
        h.manager.on_recording_start(path);
    }));
}

/// # Safety
/// `handle` must be null or valid; `recording_path_utf8` must be null or NUL-terminated.
#[no_mangle]
pub unsafe extern "C" fn ae_poc_on_recording_stop(
    handle: *mut AePocHandle,
    recording_path_utf8: *const c_char,
    frames_dropped: u64,
    total_frames: u64,
) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let Some(h) = (unsafe { handle.as_ref() }) else {
            return;
        };
        let path = cstr_to_str(recording_path_utf8).unwrap_or("");
        h.manager
            .on_recording_stop(path, frames_dropped, total_frames);
    }));
}

/// # Safety
/// `handle` must be null or valid; `plane_data` must cover `(height - 1) * linesize + width` bytes.
#[no_mangle]
pub unsafe extern "C" fn ae_poc_push_frame_y800(
    handle: *mut AePocHandle,
    plane_data: *const u8,
    width: u32,
    height: u32,
    linesize: u32,
    timestamp_ns: u64,
    callback_us: u64,
) -> bool {
    let res = catch_unwind(AssertUnwindSafe(|| {
        let Some(h) = (unsafe { handle.as_ref() }) else {
            return false;
        };
        if plane_data.is_null() || width == 0 || height == 0 || linesize < width {
            return false;
        }
        let w = width as usize;
        let ht = height as usize;
        let ls = linesize as usize;
        let Some(required) = ht
            .checked_sub(1)
            .and_then(|r| r.checked_mul(ls))
            .and_then(|o| o.checked_add(w))
        else {
            return false;
        };
        let data = unsafe { slice::from_raw_parts(plane_data, required) };
        h.manager
            .push_frame_y800(data, w, ht, ls, timestamp_ns, callback_us)
    }));
    res.unwrap_or(false)
}

/// # Safety
/// `handle` must be null or valid; `video_path_utf8` must be null or NUL-terminated.
#[no_mangle]
pub unsafe extern "C" fn ae_poc_process_file(
    handle: *mut AePocHandle,
    video_path_utf8: *const c_char,
) -> bool {
    let res = catch_unwind(AssertUnwindSafe(|| {
        let Some(h) = (unsafe { handle.as_ref() }) else {
            return false;
        };
        let Some(path) = cstr_to_str(video_path_utf8) else {
            return false;
        };
        h.manager.process_file(path)
    }));
    res.unwrap_or(false)
}

/// # Safety
/// `handle` must be null or a valid pointer returned by [`ae_poc_create`].
#[no_mangle]
pub unsafe extern "C" fn ae_poc_cancel_all(handle: *mut AePocHandle) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let Some(h) = (unsafe { handle.as_ref() }) else {
            return;
        };
        h.manager.cancel_all();
    }));
}

/// # Safety
/// `handle` must be null or a valid pointer returned by [`ae_poc_create`].
#[no_mangle]
pub unsafe extern "C" fn ae_poc_take_pending_chapters_json(
    handle: *mut AePocHandle,
) -> *mut c_char {
    let res = catch_unwind(AssertUnwindSafe(|| {
        let Some(h) = (unsafe { handle.as_ref() }) else {
            return ptr::null_mut();
        };
        into_c_string(h.manager.take_pending_chapters_json())
    }));
    res.unwrap_or(ptr::null_mut())
}

/// # Safety
/// `s` must be null or a pointer returned by one of the `ae_poc_*` string functions.
#[no_mangle]
pub unsafe extern "C" fn ae_poc_free_string(s: *mut c_char) {
    if s.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| unsafe {
        drop(CString::from_raw(s));
    }));
}
