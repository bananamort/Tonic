//! Safe Rust wrapper around the virtual GameActivity / ANativeWindow bridge.

pub use tonic_linker_sys::game_activity::LifecycleState;
use tonic_linker_sys::game_activity as ffi;

pub const DEFAULT_WIDTH: i32 = 1280;
pub const DEFAULT_HEIGHT: i32 = 720;
pub const FORMAT_RGBA_8888: i32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowSnapshot {
    pub width: i32,
    pub height: i32,
    pub format: i32,
    pub has_focus: bool,
    pub surface_active: bool,
    pub lifecycle: LifecycleState,
    pub lifecycle_events: u64,
}

fn snapshot_for_handle(handle: usize) -> WindowSnapshot {
    WindowSnapshot {
        width: ffi::anative_window_get_width(handle),
        height: ffi::anative_window_get_height(handle),
        format: ffi::anative_window_get_format(handle),
        has_focus: ffi::has_focus(),
        surface_active: ffi::surface_active(),
        lifecycle: ffi::state(),
        lifecycle_events: ffi::lifecycle_events(),
    }
}

/// Handle to the process-global virtual GameActivity window.
pub struct VirtualWindow {
    handle: usize,
}

impl VirtualWindow {
    pub fn start_default() -> Result<Self, String> {
        Self::start(DEFAULT_WIDTH, DEFAULT_HEIGHT, FORMAT_RGBA_8888)
    }

    pub fn start(width: i32, height: i32, format: i32) -> Result<Self, String> {
        ffi::start(width, height, format)
            .map_err(|code| format!("GameActivity start failed ({code})"))?;
        let handle = ffi::anative_window_from_surface();
        if handle == 0 {
            return Err("ANativeWindow_fromSurface returned null".to_string());
        }
        let expected = ffi::native_window();
        if handle != expected {
            return Err(format!(
                "virtual ANativeWindow handle mismatch: {handle:#x} != {expected:#x}"
            ));
        }
        Ok(Self { handle })
    }

    pub fn handle(&self) -> usize {
        self.handle
    }

    pub fn snapshot(&self) -> WindowSnapshot {
        snapshot_for_handle(self.handle)
    }

    pub fn set_focus(&self, focused: bool) -> Result<(), String> {
        ffi::set_focus(focused).map_err(|code| format!("set_focus failed ({code})"))
    }

    pub fn pause(&self) -> Result<(), String> {
        ffi::pause().map_err(|code| format!("pause failed ({code})"))
    }

    pub fn resume(&self) -> Result<(), String> {
        ffi::resume().map_err(|code| format!("resume failed ({code})"))
    }

    pub fn stop(&self) -> Result<(), String> {
        ffi::stop().map_err(|code| format!("stop failed ({code})"))
    }

    pub fn destroy(&self) -> Result<(), String> {
        ffi::destroy().map_err(|code| format!("destroy failed ({code})"))
    }

    pub fn acquire(&self) {
        ffi::anative_window_acquire(self.handle);
    }

    pub fn release(&self) {
        ffi::anative_window_release(self.handle);
    }

    pub fn set_buffers_geometry(
        &self,
        width: i32,
        height: i32,
        format: i32,
    ) -> Result<(), String> {
        let rc = ffi::anative_window_set_buffers_geometry(self.handle, width, height, format);
        if rc == 0 {
            Ok(())
        } else {
            Err(format!("ANativeWindow_setBuffersGeometry failed ({rc})"))
        }
    }

    pub fn lock(&self) -> i32 {
        ffi::anative_window_lock(self.handle)
    }

    pub fn unlock_and_post(&self) -> i32 {
        ffi::anative_window_unlock_and_post(self.handle)
    }
}

pub fn reset_virtual_window() {
    ffi::reset();
}

pub fn current_window_snapshot() -> WindowSnapshot {
    snapshot_for_handle(ffi::native_window())
}

pub fn native_window_handle() -> usize {
    ffi::native_window()
}

pub fn state_name() -> String {
    ffi::state_name()
}
