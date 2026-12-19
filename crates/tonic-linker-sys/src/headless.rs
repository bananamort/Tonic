//! Slim safe Rust wrapper for the pure-CPU headless EGL/GLES3 adapter,
//! following the typed-function-table pattern of Cordial's `android/gl.rs`
//! and Mocktail's EGL bridge.

use std::ffi::{c_char, c_void, CStr, CString};
use std::ptr;

pub const GRAPHICS_MODE_MINIMAL: i32 = 0;
pub const GRAPHICS_MODE_CPU_RENDER: i32 = 1;
pub const DRAW_SKIP_OFF: i32 = 0;
pub const DRAW_SKIP_ALL: i32 = 1;
pub const DRAW_SKIP_EVERY_N: i32 = 2;

pub const WINDOW_BACKEND_NONE: i32 = 0;
pub const WINDOW_BACKEND_X11: i32 = 1;
pub const WINDOW_BACKEND_WAYLAND: i32 = 2;

pub const WINDOW_EVENT_MOTION: i32 = 1;
pub const WINDOW_EVENT_BUTTON: i32 = 2;
pub const WINDOW_EVENT_SCROLL: i32 = 3;
pub const WINDOW_EVENT_KEY: i32 = 4;
pub const WINDOW_EVENT_TOUCH: i32 = 5;
pub const WINDOW_EVENT_RESIZE: i32 = 6;
pub const WINDOW_EVENT_CLOSE: i32 = 7;
pub const WINDOW_EVENT_REDRAW: i32 = 8;

pub const TOUCH_DOWN: i32 = 0;
pub const TOUCH_UP: i32 = 1;
pub const TOUCH_MOTION: i32 = 2;
pub const TOUCH_CANCEL: i32 = 3;

pub const MOD_SHIFT: u32 = 0x1;
pub const MOD_CTRL: u32 = 0x2;
pub const MOD_ALT: u32 = 0x4;
pub const MOD_CAPS: u32 = 0x8;
pub const MINIMAL_TARGET_SIZE: i32 = 64;
pub const MAX_DIMENSION: i32 = 16384;
pub const MIN_FPS: i32 = 1;
pub const MAX_FPS: i32 = 240;

const EGL_NO_CONTEXT: *mut c_void = ptr::null_mut();
const EGL_NONE: i32 = 0x3038;
const EGL_SURFACE_TYPE: i32 = 0x3033;
const EGL_WINDOW_BIT: i32 = 0x0004;
const EGL_RENDERABLE_TYPE: i32 = 0x3040;
const EGL_OPENGL_ES2_BIT: i32 = 0x0004;
const EGL_RED_SIZE: i32 = 0x3024;
const EGL_GREEN_SIZE: i32 = 0x3023;
const EGL_BLUE_SIZE: i32 = 0x3022;
const EGL_ALPHA_SIZE: i32 = 0x3021;
const EGL_CONTEXT_CLIENT_VERSION: i32 = 0x3098;
const EGL_WIDTH: i32 = 0x3057;
const EGL_HEIGHT: i32 = 0x3056;
const EGL_OPENGL_ES_API: u32 = 0x30A0;

const GL_COLOR_BUFFER_BIT: u32 = 0x0000_4000;
const GL_RENDERER: u32 = 0x1F01;
const GL_VERSION: u32 = 0x1F02;
const GL_VENDOR: u32 = 0x1F00;
const GL_NO_ERROR: u32 = 0;

extern "C" {
    #[allow(clippy::too_many_arguments)]
    fn tonic_headless_egl_configure(
        mode: i32,
        virtual_width: i32,
        virtual_height: i32,
        target_width: i32,
        target_height: i32,
        skip_swaps: i32,
        draw_skip_mode: i32,
        draw_skip_n: i32,
        target_fps: i32,
    ) -> i32;
    fn tonic_headless_egl_mode() -> i32;
    fn tonic_headless_egl_virtual_width() -> i32;
    fn tonic_headless_egl_virtual_height() -> i32;
    fn tonic_headless_egl_target_width() -> i32;
    fn tonic_headless_egl_target_height() -> i32;
    fn tonic_headless_egl_swap_requests() -> u64;
    fn tonic_headless_egl_swaps_performed() -> u64;
    fn tonic_headless_egl_swaps_skipped() -> u64;
    fn tonic_headless_egl_draw_calls() -> u64;
    fn tonic_headless_egl_draws_performed() -> u64;
    fn tonic_headless_egl_draws_skipped() -> u64;
    fn tonic_headless_egl_software_env_forced() -> i32;
    fn tonic_headless_egl_read_frame_rgba(
        out: *mut u8,
        out_len: usize,
        out_width: *mut i32,
        out_height: *mut i32,
    ) -> i32;
    fn tonic_headless_egl_frame_dimensions(out_width: *mut i32, out_height: *mut i32) -> i32;
    fn tonic_headless_egl_set_frame_callback(
        callback: Option<unsafe extern "C" fn(*mut c_void)>,
        user: *mut c_void,
    );
    fn tonic_headless_egl_window_backend() -> i32;
    fn tonic_headless_egl_window_width() -> i32;
    fn tonic_headless_egl_window_height() -> i32;
    fn tonic_headless_egl_window_x11_id() -> std::ffi::c_ulong;
    fn tonic_headless_egl_poll_window_event(out: *mut TonicWindowEvent) -> i32;
    fn tonic_headless_egl_apply_runtime_config(
        mode: i32,
        virtual_width: i32,
        virtual_height: i32,
        target_width: i32,
        target_height: i32,
        skip_swaps: i32,
        draw_skip_mode: i32,
        draw_skip_n: i32,
        target_fps: i32,
    ) -> i32;
    fn tonic_headless_egl_last_error() -> *const c_char;

    fn eglGetDisplay(display_id: *mut c_void) -> *mut c_void;
    fn eglInitialize(display: *mut c_void, major: *mut i32, minor: *mut i32) -> u32;
    fn eglBindAPI(api: u32) -> u32;
    fn eglChooseConfig(
        display: *mut c_void,
        attrib_list: *const i32,
        configs: *mut *mut c_void,
        config_size: i32,
        num_config: *mut i32,
    ) -> u32;
    fn eglCreateWindowSurface(
        display: *mut c_void,
        config: *mut c_void,
        win: *mut c_void,
        attrib_list: *const i32,
    ) -> *mut c_void;
    fn eglCreateContext(
        display: *mut c_void,
        config: *mut c_void,
        share_context: *mut c_void,
        attrib_list: *const i32,
    ) -> *mut c_void;
    fn eglMakeCurrent(
        display: *mut c_void,
        draw: *mut c_void,
        read: *mut c_void,
        context: *mut c_void,
    ) -> u32;
    fn eglSwapBuffers(display: *mut c_void, surface: *mut c_void) -> u32;
    fn eglSwapInterval(display: *mut c_void, interval: i32) -> u32;
    fn eglQuerySurface(
        display: *mut c_void,
        surface: *mut c_void,
        attribute: i32,
        value: *mut i32,
    ) -> u32;
    fn eglDestroySurface(display: *mut c_void, surface: *mut c_void) -> u32;
    fn eglDestroyContext(display: *mut c_void, context: *mut c_void) -> u32;
    fn eglTerminate(display: *mut c_void) -> u32;
    fn eglGetError() -> i32;
    fn eglGetProcAddress(procname: *const c_char) -> *mut c_void;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeadlessMode {
    Minimal,
    CpuRender,
}

impl HeadlessMode {
    pub fn as_i32(self) -> i32 {
        match self {
            Self::Minimal => GRAPHICS_MODE_MINIMAL,
            Self::CpuRender => GRAPHICS_MODE_CPU_RENDER,
        }
    }

    pub fn from_i32(value: i32) -> Option<Self> {
        match value {
            GRAPHICS_MODE_MINIMAL => Some(Self::Minimal),
            GRAPHICS_MODE_CPU_RENDER => Some(Self::CpuRender),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeadlessConfig {
    pub mode: HeadlessMode,
    pub virtual_width: i32,
    pub virtual_height: i32,
    pub target_width: i32,
    pub target_height: i32,
    pub skip_swaps: bool,
    pub draw_skip_mode: i32,
    pub draw_skip_n: i32,
    pub target_fps: u16,
}

impl HeadlessConfig {
    /// Phase 1 defaults for a mode: minimal is 64x64 with skipped swaps;
    /// cpu-render is the full viewport with performed swaps.
    pub fn for_mode(mode: HeadlessMode, virtual_width: i32, virtual_height: i32) -> Self {
        let minimal = mode == HeadlessMode::Minimal;
        Self {
            mode,
            virtual_width,
            virtual_height,
            target_width: if minimal {
                MINIMAL_TARGET_SIZE
            } else {
                virtual_width
            },
            target_height: if minimal {
                MINIMAL_TARGET_SIZE
            } else {
                virtual_height
            },
            skip_swaps: minimal,
            draw_skip_mode: DRAW_SKIP_OFF,
            draw_skip_n: 1,
            target_fps: 5,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeadlessEglStats {
    pub mode: HeadlessMode,
    pub virtual_width: i32,
    pub virtual_height: i32,
    pub target_width: i32,
    pub target_height: i32,
    pub swap_requests: u64,
    pub swaps_performed: u64,
    pub swaps_skipped: u64,
    pub draw_calls: u64,
    pub draws_performed: u64,
    pub draws_skipped: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeadlessFrame {
    pub width: i32,
    pub height: i32,
    pub rgba: Vec<u8>,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TonicWindowEvent {
    pub event_type: i32,
    pub action: i32,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub button: i32,
    pub touch_id: i32,
    pub evdev: i32,
    pub unicode: i32,
    pub modifiers: u32,
    pub keysym: u64,
    pub scroll_h: f32,
    pub scroll_v: f32,
}

pub fn apply_runtime_config(config: HeadlessConfig) -> Result<(), String> {
    // SAFETY: all arguments are plain integers; the native side validates them
    // and only mutates process-global adapter policy.
    let rc = unsafe {
        tonic_headless_egl_apply_runtime_config(
            config.mode.as_i32(),
            config.virtual_width,
            config.virtual_height,
            config.target_width,
            config.target_height,
            if config.skip_swaps { 1 } else { 0 },
            config.draw_skip_mode,
            config.draw_skip_n,
            i32::from(config.target_fps),
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(format!(
            "runtime graphics mode switch failed ({rc}): {}",
            last_error()
        ))
    }
}

pub fn frame_dimensions() -> Result<(i32, i32), String> {
    let mut width = 0;
    let mut height = 0;
    // SAFETY: out pointers are stack locals; the shim validates thread-local
    // current context state and writes only on success.
    let rc = unsafe { tonic_headless_egl_frame_dimensions(&mut width, &mut height) };
    if rc == 0 && width > 0 && height > 0 {
        Ok((width, height))
    } else {
        Err(format!(
            "no CPU-rendered frame is currently bound ({rc}): {}",
            last_error()
        ))
    }
}

/// Read the current CPU-rendered frame as bottom-up RGBA8 on the render thread.
pub fn read_current_frame_rgba() -> Result<HeadlessFrame, String> {
    let (width, height) = frame_dimensions()?;
    let width_usize = usize::try_from(width).map_err(|_| "invalid frame width".to_string())?;
    let height_usize = usize::try_from(height).map_err(|_| "invalid frame height".to_string())?;
    let len = width_usize
        .checked_mul(height_usize)
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or_else(|| "invalid frame dimensions".to_string())?;
    let mut rgba = vec![0u8; len];
    let mut out_width = 0;
    let mut out_height = 0;
    // SAFETY: `rgba` is live for `rgba.len()` bytes and the render thread has
    // the current EGL context bound.
    let rc = unsafe {
        tonic_headless_egl_read_frame_rgba(
            rgba.as_mut_ptr(),
            rgba.len(),
            &mut out_width,
            &mut out_height,
        )
    };
    if rc != 0 {
        return Err(format!("read_frame_rgba failed ({rc}): {}", last_error()));
    }
    if out_width != width || out_height != height {
        return Err(format!(
            "read_frame_rgba size mismatch: got {out_width}x{out_height}, expected {width}x{height}"
        ));
    }
    Ok(HeadlessFrame {
        width,
        height,
        rgba,
    })
}

pub fn set_frame_callback(callback: Option<unsafe extern "C" fn(*mut c_void)>, user: *mut c_void) {
    // SAFETY: the callback is a plain C function pointer stored process-wide;
    // `user` is passed back unchanged when the render thread invokes it.
    unsafe { tonic_headless_egl_set_frame_callback(callback, user) };
}

pub fn window_backend() -> i32 {
    // SAFETY: pure getter over process-global window state.
    unsafe { tonic_headless_egl_window_backend() }
}

pub fn window_dimensions() -> (i32, i32) {
    // SAFETY: pure getters over process-global window state.
    unsafe {
        (
            tonic_headless_egl_window_width(),
            tonic_headless_egl_window_height(),
        )
    }
}

pub fn window_x11_id() -> u64 {
    // SAFETY: pure getter over process-global window state.
    unsafe { tonic_headless_egl_window_x11_id() as u64 }
}

pub fn poll_window_event() -> Option<TonicWindowEvent> {
    let mut event = TonicWindowEvent::default();
    // SAFETY: `event` is a live repr(C) struct matching the native ABI; the
    // shim only fills it when returning 1.
    let popped = unsafe { tonic_headless_egl_poll_window_event(&mut event) };
    (popped > 0).then_some(event)
}

/// Current process-wide graphics mode policy.
pub fn current_mode() -> HeadlessMode {
    // SAFETY: pure getter over adapter state.
    let value = unsafe { tonic_headless_egl_mode() };
    HeadlessMode::from_i32(value).unwrap_or(HeadlessMode::Minimal)
}

/// Current effective render target dimensions after surface clamping.
pub fn current_target_dimensions() -> (i32, i32) {
    // SAFETY: pure getters over adapter state.
    unsafe {
        (
            tonic_headless_egl_target_width(),
            tonic_headless_egl_target_height(),
        )
    }
}

/// Current `(swap_requests, swaps_performed, swaps_skipped)` counters.
pub fn current_swap_counts() -> (u64, u64, u64) {
    // SAFETY: pure getters over adapter state.
    unsafe {
        (
            tonic_headless_egl_swap_requests(),
            tonic_headless_egl_swaps_performed(),
            tonic_headless_egl_swaps_skipped(),
        )
    }
}

pub fn configure(config: HeadlessConfig) -> Result<(), String> {
    // SAFETY: configure only receives integers and touches no caller-owned memory.
    let rc = unsafe {
        tonic_headless_egl_configure(
            config.mode.as_i32(),
            config.virtual_width,
            config.virtual_height,
            config.target_width,
            config.target_height,
            if config.skip_swaps { 1 } else { 0 },
            config.draw_skip_mode,
            config.draw_skip_n,
            i32::from(config.target_fps),
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(format!(
            "headless EGL configure failed ({rc}): {}",
            last_error()
        ))
    }
}

pub fn software_env_forced() -> bool {
    // SAFETY: the shim only reads the process environment and has no preconditions.
    unsafe { tonic_headless_egl_software_env_forced() != 0 }
}

pub fn last_error() -> String {
    // SAFETY: the C shim returns a thread-local NUL-terminated buffer.
    let raw = unsafe { tonic_headless_egl_last_error() };
    if raw.is_null() {
        return "unknown headless EGL error".to_string();
    }
    // SAFETY: `raw` is non-null and NUL-terminated by the C API contract.
    unsafe { CStr::from_ptr(raw) }
        .to_string_lossy()
        .into_owned()
}

fn egl_error_code() -> i32 {
    // SAFETY: eglGetError takes no arguments and only reads thread-local state.
    unsafe { eglGetError() }
}

fn cleanup_display(display: *mut c_void, surface: *mut c_void, context: *mut c_void) {
    if display.is_null() {
        return;
    }
    // SAFETY: each non-null handle was created by the EGL shim for this display
    // and is released in dependency order.
    unsafe {
        eglMakeCurrent(display, ptr::null_mut(), ptr::null_mut(), ptr::null_mut());
        if !context.is_null() {
            eglDestroyContext(display, context);
        }
        if !surface.is_null() {
            eglDestroySurface(display, surface);
        }
        eglTerminate(display);
    }
}

fn gl_proc(name: &str) -> Result<*mut c_void, String> {
    let c_name = CString::new(name).map_err(|_| format!("invalid GL symbol name {name}"))?;
    // SAFETY: `c_name` is a valid NUL-terminated C string; EGL only reads it.
    let proc = unsafe { eglGetProcAddress(c_name.as_ptr()) };
    if proc.is_null() {
        Err(format!("eglGetProcAddress({name}) returned null"))
    } else {
        Ok(proc)
    }
}

struct GlApi {
    clear_color: unsafe extern "C" fn(f32, f32, f32, f32),
    clear: unsafe extern "C" fn(u32),
    finish: unsafe extern "C" fn(),
    get_string: unsafe extern "C" fn(u32) -> *const c_char,
    get_error: unsafe extern "C" fn() -> u32,
}

impl GlApi {
    fn load() -> Result<Self, String> {
        let clear_color = gl_proc("glClearColor")?;
        let clear = gl_proc("glClear")?;
        let finish = gl_proc("glFinish")?;
        let get_string = gl_proc("glGetString")?;
        let get_error = gl_proc("glGetError")?;
        // SAFETY: each address was resolved from the host GLES library, whose
        // signatures are fixed by Khronos GLES3 for these names.
        let clear_color: unsafe extern "C" fn(f32, f32, f32, f32) =
            unsafe { std::mem::transmute(clear_color) };
        // SAFETY: resolved glClear from the host GLES library.
        let clear: unsafe extern "C" fn(u32) = unsafe { std::mem::transmute(clear) };
        // SAFETY: resolved glFinish from the host GLES library.
        let finish: unsafe extern "C" fn() = unsafe { std::mem::transmute(finish) };
        // SAFETY: resolved glGetString from the host GLES library.
        let get_string: unsafe extern "C" fn(u32) -> *const c_char =
            unsafe { std::mem::transmute(get_string) };
        // SAFETY: resolved glGetError from the host GLES library.
        let get_error: unsafe extern "C" fn() -> u32 = unsafe { std::mem::transmute(get_error) };
        Ok(Self {
            clear_color,
            clear,
            finish,
            get_string,
            get_error,
        })
    }

    fn string(&self, name: u32) -> Result<String, String> {
        // SAFETY: get_string is the resolved glGetString, context is current.
        let raw = unsafe { (self.get_string)(name) };
        if raw.is_null() {
            return Err(format!(
                "glGetString({name:#x}) returned null (GL error {:#x})",
                self.error()
            ));
        }
        // SAFETY: GL returns a NUL-terminated string owned by the driver while
        // the context remains current.
        Ok(unsafe { CStr::from_ptr(raw) }
            .to_string_lossy()
            .into_owned())
    }

    fn error(&self) -> u32 {
        // SAFETY: get_error is the resolved glGetError, context is current.
        unsafe { (self.get_error)() }
    }
}

pub struct HeadlessEgl {
    display: *mut c_void,
    surface: *mut c_void,
    context: *mut c_void,
    mode: HeadlessMode,
    virtual_width: i32,
    virtual_height: i32,
    target_width: i32,
    target_height: i32,
}

impl HeadlessEgl {
    pub fn start(
        mode: HeadlessMode,
        virtual_width: i32,
        virtual_height: i32,
    ) -> Result<Self, String> {
        Self::start_with_config(HeadlessConfig::for_mode(
            mode,
            virtual_width,
            virtual_height,
        ))
    }

    pub fn start_with_config(config: HeadlessConfig) -> Result<Self, String> {
        Self::start_with_config_and_window(config, 0)
    }

    /// Like [`start_with_config`], but passes a non-null native window token to
    /// `eglCreateWindowSurface` (the real engine hands over its virtual
    /// `ANativeWindow*`; tests use the same entry point to request a real
    /// X11/Wayland window).
    pub fn start_with_config_and_window(
        config: HeadlessConfig,
        native_window: usize,
    ) -> Result<Self, String> {
        let mode = config.mode;
        let virtual_width = config.virtual_width;
        let virtual_height = config.virtual_height;
        let target_width = config.target_width;
        let target_height = config.target_height;
        configure(config)?;

        // SAFETY: EGL_DEFAULT_DISPLAY is null; the shim maps it to Mesa's
        // surfaceless platform display.
        let display = unsafe { eglGetDisplay(ptr::null_mut()) };
        if display.is_null() {
            return Err(format!("eglGetDisplay failed: {}", last_error()));
        }

        let mut major = 0;
        let mut minor = 0;
        // SAFETY: `display` is non-null and out pointers are stack locals.
        if unsafe { eglInitialize(display, &mut major, &mut minor) } == 0 {
            let err = egl_error_code();
            cleanup_display(display, ptr::null_mut(), ptr::null_mut());
            return Err(format!("eglInitialize failed (EGL error {err:#x})"));
        }

        // SAFETY: EGL_OPENGL_ES_API is a valid EGLenum and no pointers are passed.
        if unsafe { eglBindAPI(EGL_OPENGL_ES_API) } == 0 {
            let err = egl_error_code();
            cleanup_display(display, ptr::null_mut(), ptr::null_mut());
            return Err(format!("eglBindAPI failed (EGL error {err:#x})"));
        }

        let config_attribs = [
            EGL_SURFACE_TYPE,
            EGL_WINDOW_BIT,
            EGL_RENDERABLE_TYPE,
            EGL_OPENGL_ES2_BIT,
            EGL_RED_SIZE,
            8,
            EGL_GREEN_SIZE,
            8,
            EGL_BLUE_SIZE,
            8,
            EGL_ALPHA_SIZE,
            8,
            EGL_NONE,
        ];
        let mut config: *mut c_void = ptr::null_mut();
        let mut num_config = 0;
        // SAFETY: the attribute list is NUL-terminated and out pointers are valid.
        let chose = unsafe {
            eglChooseConfig(
                display,
                config_attribs.as_ptr(),
                &mut config,
                1,
                &mut num_config,
            )
        };
        if chose == 0 || num_config < 1 || config.is_null() {
            let err = egl_error_code();
            cleanup_display(display, ptr::null_mut(), ptr::null_mut());
            return Err(format!(
                "eglChooseConfig found no RGBA8 GLES config (EGL error {err:#x})"
            ));
        }

        // SAFETY: display/config are valid; the shim maps a null window token
        // to an offscreen pbuffer and a non-null token to a real OS window
        // when cpu-render has a reachable display.
        let surface = unsafe {
            eglCreateWindowSurface(display, config, native_window as *mut c_void, ptr::null())
        };
        if surface.is_null() {
            let err = egl_error_code();
            cleanup_display(display, ptr::null_mut(), ptr::null_mut());
            return Err(format!(
                "eglCreateWindowSurface failed (EGL error {err:#x})"
            ));
        }

        let context_attribs = [EGL_CONTEXT_CLIENT_VERSION, 3, EGL_NONE];
        // SAFETY: valid display/config, EGL_NO_CONTEXT and NUL-terminated attrs.
        let context =
            unsafe { eglCreateContext(display, config, EGL_NO_CONTEXT, context_attribs.as_ptr()) };
        if context.is_null() {
            let err = egl_error_code();
            cleanup_display(display, surface, ptr::null_mut());
            return Err(format!("eglCreateContext failed (EGL error {err:#x})"));
        }

        // SAFETY: all handles are valid and owned by this session.
        if unsafe { eglMakeCurrent(display, surface, surface, context) } == 0 {
            let err = egl_error_code();
            cleanup_display(display, surface, context);
            return Err(format!("eglMakeCurrent failed (EGL error {err:#x})"));
        }

        // SAFETY: display is a live EGL display handle.
        let _ = unsafe { eglSwapInterval(display, 0) };

        Ok(Self {
            display,
            surface,
            context,
            mode,
            virtual_width,
            virtual_height,
            target_width,
            target_height,
        })
    }

    pub fn mode(&self) -> HeadlessMode {
        self.mode
    }

    pub fn virtual_dimensions(&self) -> (i32, i32) {
        (self.virtual_width, self.virtual_height)
    }

    pub fn renderer(&self) -> Result<String, String> {
        GlApi::load()?.string(GL_RENDERER)
    }

    pub fn vendor(&self) -> Result<String, String> {
        GlApi::load()?.string(GL_VENDOR)
    }

    pub fn version(&self) -> Result<String, String> {
        GlApi::load()?.string(GL_VERSION)
    }

    pub fn query_surface_size(&self) -> Result<(i32, i32), String> {
        let mut width = 0;
        let mut height = 0;
        // SAFETY: display/surface are live and out pointers are stack locals.
        let ok = unsafe {
            eglQuerySurface(self.display, self.surface, EGL_WIDTH, &mut width) != 0
                && eglQuerySurface(self.display, self.surface, EGL_HEIGHT, &mut height) != 0
        };
        if ok {
            Ok((width, height))
        } else {
            let err = egl_error_code();
            Err(format!("eglQuerySurface failed (EGL error {err:#x})"))
        }
    }

    pub fn clear_rgba(&self, rgba: [u8; 4]) -> Result<(), String> {
        let api = GlApi::load()?;
        // SAFETY: all pointers were resolved as GLES3 entry points and this
        // thread has a current context.
        unsafe {
            (api.clear_color)(
                f32::from(rgba[0]) / 255.0,
                f32::from(rgba[1]) / 255.0,
                f32::from(rgba[2]) / 255.0,
                f32::from(rgba[3]) / 255.0,
            );
            (api.clear)(GL_COLOR_BUFFER_BIT);
            (api.finish)();
            let err = api.error();
            if err != GL_NO_ERROR {
                return Err(format!("GL error after clear: {err:#x}"));
            }
        }
        Ok(())
    }

    pub fn swap_buffers(&self) -> Result<(), String> {
        // SAFETY: display and surface are live handles created by this wrapper.
        let ok = unsafe { eglSwapBuffers(self.display, self.surface) };
        if ok != 0 {
            Ok(())
        } else {
            let err = egl_error_code();
            Err(format!("eglSwapBuffers failed (EGL error {err:#x})"))
        }
    }

    pub fn read_frame_rgba(&self) -> Result<HeadlessFrame, String> {
        if self.mode == HeadlessMode::Minimal {
            // SAFETY: the shim checks mode before touching any buffer.
            let rc = unsafe {
                tonic_headless_egl_read_frame_rgba(
                    ptr::null_mut(),
                    0,
                    ptr::null_mut(),
                    ptr::null_mut(),
                )
            };
            return Err(format!(
                "read_frame_rgba unavailable ({rc}): {}",
                last_error()
            ));
        }
        let width_usize = usize::try_from(self.target_width)
            .map_err(|_| "invalid render target width".to_string())?;
        let height_usize = usize::try_from(self.target_height)
            .map_err(|_| "invalid render target height".to_string())?;
        let len = width_usize
            .checked_mul(height_usize)
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or_else(|| "invalid render target dimensions".to_string())?;
        let mut rgba = vec![0u8; len];
        let mut out_width = 0;
        let mut out_height = 0;
        // SAFETY: `rgba` is valid for `rgba.len()` bytes, out pointers are stack
        // locals, and the current context belongs to this session.
        let rc = unsafe {
            tonic_headless_egl_read_frame_rgba(
                rgba.as_mut_ptr(),
                rgba.len(),
                &mut out_width,
                &mut out_height,
            )
        };
        if rc != 0 {
            return Err(format!("read_frame_rgba failed ({rc}): {}", last_error()));
        }
        if out_width != self.target_width || out_height != self.target_height {
            return Err(format!(
                "read_frame_rgba size mismatch: got {out_width}x{out_height}, expected {}x{}",
                self.target_width, self.target_height
            ));
        }
        Ok(HeadlessFrame {
            width: out_width,
            height: out_height,
            rgba,
        })
    }

    pub fn stats(&self) -> HeadlessEglStats {
        // SAFETY: every getter takes no arguments and only reads adapter state.
        let values = unsafe {
            (
                tonic_headless_egl_mode(),
                tonic_headless_egl_virtual_width(),
                tonic_headless_egl_virtual_height(),
                tonic_headless_egl_target_width(),
                tonic_headless_egl_target_height(),
                tonic_headless_egl_swap_requests(),
                tonic_headless_egl_swaps_performed(),
                tonic_headless_egl_swaps_skipped(),
                tonic_headless_egl_draw_calls(),
                tonic_headless_egl_draws_performed(),
                tonic_headless_egl_draws_skipped(),
            )
        };
        HeadlessEglStats {
            mode: HeadlessMode::from_i32(values.0).unwrap_or(self.mode),
            virtual_width: values.1,
            virtual_height: values.2,
            target_width: values.3,
            target_height: values.4,
            swap_requests: values.5,
            swaps_performed: values.6,
            swaps_skipped: values.7,
            draw_calls: values.8,
            draws_performed: values.9,
            draws_skipped: values.10,
        }
    }
}

impl Drop for HeadlessEgl {
    fn drop(&mut self) {
        if self.display.is_null() {
            return;
        }
        // SAFETY: all handles were created by this session and stay live until
        // this drop; the current context is cleared before objects are freed.
        unsafe {
            eglMakeCurrent(
                self.display,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            );
            if !self.context.is_null() {
                eglDestroyContext(self.display, self.context);
            }
            if !self.surface.is_null() {
                eglDestroySurface(self.display, self.surface);
            }
            eglTerminate(self.display);
        }
    }
}
