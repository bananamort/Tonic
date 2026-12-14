//! Safe Rust wrapper for the virtual GameActivity / ANativeWindow bridge.

use std::ffi::{c_char, c_void, CStr};
use std::ptr;

extern "C" {
    fn tonic_game_activity_reset();
    fn tonic_game_activity_start(width: i32, height: i32, format: i32) -> i32;
    fn tonic_game_activity_set_focus(focused: i32) -> i32;
    fn tonic_game_activity_pause() -> i32;
    fn tonic_game_activity_resume() -> i32;
    fn tonic_game_activity_stop() -> i32;
    fn tonic_game_activity_destroy() -> i32;
    fn tonic_game_activity_set_surface_size(width: i32, height: i32, format: i32) -> i32;
    fn tonic_game_activity_state() -> i32;
    fn tonic_game_activity_state_name() -> *const c_char;
    fn tonic_game_activity_has_focus() -> i32;
    fn tonic_game_activity_width() -> i32;
    fn tonic_game_activity_height() -> i32;
    fn tonic_game_activity_format() -> i32;
    fn tonic_game_activity_surface_active() -> i32;
    fn tonic_game_activity_lifecycle_events() -> u64;
    fn tonic_game_activity_native_window() -> *mut c_void;

    fn ANativeWindow_fromSurface(env: *mut c_void, surface: *mut c_void) -> *mut c_void;
    fn ANativeWindow_acquire(window: *mut c_void);
    fn ANativeWindow_release(window: *mut c_void);
    fn ANativeWindow_getWidth(window: *mut c_void) -> i32;
    fn ANativeWindow_getHeight(window: *mut c_void) -> i32;
    fn ANativeWindow_getFormat(window: *mut c_void) -> i32;
    fn ANativeWindow_setBuffersGeometry(
        window: *mut c_void,
        width: i32,
        height: i32,
        format: i32,
    ) -> i32;
    fn ANativeWindow_lock(
        window: *mut c_void,
        out_buffer: *mut c_void,
        in_out_dirty_bounds: *mut c_void,
    ) -> i32;
    fn ANativeWindow_unlockAndPost(window: *mut c_void) -> i32;
}

pub const FORMAT_RGBA_8888: i32 = 1;
pub const DEFAULT_WIDTH: i32 = 1280;
pub const DEFAULT_HEIGHT: i32 = 720;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LifecycleState {
    None,
    Created,
    Started,
    Resumed,
    Paused,
    Stopped,
    Destroyed,
    Unknown(i32),
}

impl LifecycleState {
    pub fn from_i32(value: i32) -> Self {
        match value {
            0 => Self::None,
            1 => Self::Created,
            2 => Self::Started,
            3 => Self::Resumed,
            4 => Self::Paused,
            5 => Self::Stopped,
            6 => Self::Destroyed,
            other => Self::Unknown(other),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Created => "created",
            Self::Started => "started",
            Self::Resumed => "resumed",
            Self::Paused => "paused",
            Self::Stopped => "stopped",
            Self::Destroyed => "destroyed",
            Self::Unknown(_) => "unknown",
        }
    }
}

pub fn reset() {
    // SAFETY: reset writes process-global virtual window state and has no pointer arguments.
    unsafe { tonic_game_activity_reset() };
}

pub fn start(width: i32, height: i32, format: i32) -> Result<(), i32> {
    // SAFETY: start receives plain integers and has no pointer arguments.
    let rc = unsafe { tonic_game_activity_start(width, height, format) };
    if rc == 0 {
        Ok(())
    } else {
        Err(rc)
    }
}

pub fn set_focus(focused: bool) -> Result<(), i32> {
    let flag = if focused { 1 } else { 0 };
    // SAFETY: set_focus receives a plain integer flag and has no pointer arguments.
    let rc = unsafe { tonic_game_activity_set_focus(flag) };
    if rc == 0 {
        Ok(())
    } else {
        Err(rc)
    }
}

pub fn pause() -> Result<(), i32> {
    // SAFETY: lifecycle transition has no pointer arguments.
    let rc = unsafe { tonic_game_activity_pause() };
    if rc == 0 {
        Ok(())
    } else {
        Err(rc)
    }
}

pub fn resume() -> Result<(), i32> {
    // SAFETY: lifecycle transition has no pointer arguments.
    let rc = unsafe { tonic_game_activity_resume() };
    if rc == 0 {
        Ok(())
    } else {
        Err(rc)
    }
}

pub fn stop() -> Result<(), i32> {
    // SAFETY: lifecycle transition has no pointer arguments.
    let rc = unsafe { tonic_game_activity_stop() };
    if rc == 0 {
        Ok(())
    } else {
        Err(rc)
    }
}

pub fn destroy() -> Result<(), i32> {
    // SAFETY: lifecycle transition has no pointer arguments.
    let rc = unsafe { tonic_game_activity_destroy() };
    if rc == 0 {
        Ok(())
    } else {
        Err(rc)
    }
}

pub fn set_surface_size(width: i32, height: i32, format: i32) -> Result<(), i32> {
    // SAFETY: set_surface_size receives plain integers and has no pointer arguments.
    let rc = unsafe { tonic_game_activity_set_surface_size(width, height, format) };
    if rc == 0 {
        Ok(())
    } else {
        Err(rc)
    }
}

pub fn state() -> LifecycleState {
    // SAFETY: state getter has no arguments and reads atomic state.
    LifecycleState::from_i32(unsafe { tonic_game_activity_state() })
}

pub fn state_name() -> String {
    // SAFETY: the C shim returns a pointer to a static string literal.
    let raw = unsafe { tonic_game_activity_state_name() };
    if raw.is_null() {
        return "unknown".to_string();
    }
    // SAFETY: non-null pointer is NUL-terminated by the C API contract.
    unsafe { CStr::from_ptr(raw) }.to_string_lossy().into_owned()
}

pub fn has_focus() -> bool {
    // SAFETY: focus getter has no arguments and reads atomic state.
    unsafe { tonic_game_activity_has_focus() != 0 }
}

pub fn width() -> i32 {
    // SAFETY: width getter has no arguments and reads atomic state.
    unsafe { tonic_game_activity_width() }
}

pub fn height() -> i32 {
    // SAFETY: height getter has no arguments and reads atomic state.
    unsafe { tonic_game_activity_height() }
}

pub fn format() -> i32 {
    // SAFETY: format getter has no arguments and reads atomic state.
    unsafe { tonic_game_activity_format() }
}

pub fn surface_active() -> bool {
    // SAFETY: surface-active getter has no arguments and reads atomic state.
    unsafe { tonic_game_activity_surface_active() != 0 }
}

pub fn lifecycle_events() -> u64 {
    // SAFETY: event counter getter has no arguments and reads atomic state.
    unsafe { tonic_game_activity_lifecycle_events() }
}

pub fn native_window() -> usize {
    // SAFETY: the virtual window handle is process-global and never freed.
    unsafe { tonic_game_activity_native_window() as usize }
}

pub fn anative_window_from_surface() -> usize {
    // SAFETY: null env/surface are ignored by the shim, which returns the
    // process-global virtual ANativeWindow pointer.
    unsafe {
        ANativeWindow_fromSurface(ptr::null_mut(), ptr::null_mut()) as usize
    }
}

pub fn anative_window_acquire(handle: usize) {
    // SAFETY: `handle` is expected to be a virtual ANativeWindow token; the
    // shim only maintains an atomic reference count and never dereferences it.
    unsafe { ANativeWindow_acquire(handle as *mut c_void) };
}

pub fn anative_window_release(handle: usize) {
    // SAFETY: `handle` is expected to be a virtual ANativeWindow token; the
    // shim only updates an atomic reference count and never dereferences it.
    unsafe { ANativeWindow_release(handle as *mut c_void) };
}

pub fn anative_window_get_width(handle: usize) -> i32 {
    // SAFETY: `handle` is expected to be a virtual ANativeWindow token; the
    // shim validates null and reads atomic state without dereferencing memory.
    unsafe { ANativeWindow_getWidth(handle as *mut c_void) }
}

pub fn anative_window_get_height(handle: usize) -> i32 {
    // SAFETY: `handle` is expected to be a virtual ANativeWindow token; the
    // shim validates null and reads atomic state without dereferencing memory.
    unsafe { ANativeWindow_getHeight(handle as *mut c_void) }
}

pub fn anative_window_get_format(handle: usize) -> i32 {
    // SAFETY: `handle` is expected to be a virtual ANativeWindow token; the
    // shim validates null and reads atomic state without dereferencing memory.
    unsafe { ANativeWindow_getFormat(handle as *mut c_void) }
}

pub fn anative_window_set_buffers_geometry(
    handle: usize,
    width: i32,
    height: i32,
    format: i32,
) -> i32 {
    // SAFETY: `handle` is expected to be a virtual ANativeWindow token; the
    // shim validates null and updates atomic state without dereferencing memory.
    unsafe {
        ANativeWindow_setBuffersGeometry(handle as *mut c_void, width, height, format)
    }
}

pub fn anative_window_lock(handle: usize) -> i32 {
    // SAFETY: `handle` is expected to be a virtual ANativeWindow token; the
    // shim validates null and returns -ENOSYS without dereferencing memory.
    unsafe { ANativeWindow_lock(handle as *mut c_void, ptr::null_mut(), ptr::null_mut()) }
}

pub fn anative_window_unlock_and_post(handle: usize) -> i32 {
    // SAFETY: `handle` is expected to be a virtual ANativeWindow token; the
    // shim validates null and returns -ENOSYS without dereferencing memory.
    unsafe { ANativeWindow_unlockAndPost(handle as *mut c_void) }
}
