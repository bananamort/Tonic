//! Safe Rust wrapper for the pure-CPU headless EGL/GLES3 adapter.

use std::ffi::{c_char, c_void, CStr, CString};
use std::ptr;

pub const GRAPHICS_MODE_MINIMAL: i32 = 0;
pub const GRAPHICS_MODE_CPU_RENDER: i32 = 1;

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

const GL_COLOR_BUFFER_BIT: u32 = 0x00004000;
const GL_RENDERER: u32 = 0x1F01;
const GL_VERSION: u32 = 0x1F02;
const GL_VENDOR: u32 = 0x1F00;
const GL_NO_ERROR: u32 = 0;

extern "C" {
    fn tonic_headless_egl_configure(mode: i32, virtual_width: i32, virtual_height: i32) -> i32;
    fn tonic_headless_egl_mode() -> i32;
    fn tonic_headless_egl_virtual_width() -> i32;
    fn tonic_headless_egl_virtual_height() -> i32;
    fn tonic_headless_egl_target_width() -> i32;
    fn tonic_headless_egl_target_height() -> i32;
    fn tonic_headless_egl_swap_requests() -> u64;
    fn tonic_headless_egl_swaps_performed() -> u64;
    fn tonic_headless_egl_swaps_skipped() -> u64;
    fn tonic_headless_egl_software_env_forced() -> i32;
    fn tonic_headless_egl_read_frame_rgba(
        out: *mut u8,
        out_len: usize,
        out_width: *mut i32,
        out_height: *mut i32,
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
pub struct HeadlessEglStats {
    pub mode: HeadlessMode,
    pub virtual_width: i32,
    pub virtual_height: i32,
    pub target_width: i32,
    pub target_height: i32,
    pub swap_requests: u64,
    pub swaps_performed: u64,
    pub swaps_skipped: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeadlessFrame {
    pub width: i32,
    pub height: i32,
    pub rgba: Vec<u8>,
}

pub fn configure(
    mode: HeadlessMode,
    virtual_width: i32,
    virtual_height: i32,
) -> Result<(), String> {
    // SAFETY: configure only receives integers and touches no caller-owned memory.
    let rc = unsafe {
        tonic_headless_egl_configure(mode.as_i32(), virtual_width, virtual_height)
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
    // and is released in dependency order (current context, then objects).
    unsafe {
        eglMakeCurrent(
            display,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
        );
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

pub struct HeadlessEgl {
    display: *mut c_void,
    surface: *mut c_void,
    context: *mut c_void,
    mode: HeadlessMode,
    virtual_width: i32,
    virtual_height: i32,
}

impl HeadlessEgl {
    pub fn start(
        mode: HeadlessMode,
        virtual_width: i32,
        virtual_height: i32,
    ) -> Result<Self, String> {
        configure(mode, virtual_width, virtual_height)?;

        // SAFETY: EGL_DEFAULT_DISPLAY is null; our shim intercepts it and maps it
        // to eglGetPlatformDisplay(EGL_PLATFORM_SURFACELESS_MESA, null, null).
        let display = unsafe { eglGetDisplay(ptr::null_mut()) };
        if display.is_null() {
            return Err(format!("eglGetDisplay failed: {}", last_error()));
        }

        let mut major = 0;
        let mut minor = 0;
        // SAFETY: `display` is non-null and the out pointers refer to stack locals.
        let initialized = unsafe { eglInitialize(display, &mut major, &mut minor) };
        if initialized == 0 {
            let err = egl_error_code();
            cleanup_display(display, ptr::null_mut(), ptr::null_mut());
            return Err(format!("eglInitialize failed (EGL error {err:#x})"));
        }

        // SAFETY: EGL_OPENGL_ES_API is a valid EGLenum and eglBindAPI has no pointer arguments.
        let bound = unsafe { eglBindAPI(EGL_OPENGL_ES_API) };
        if bound == 0 {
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
        // SAFETY: the attribute list is NUL-terminated via EGL_NONE and the out
        // pointers refer to valid stack locals with capacity for one config.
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

        // SAFETY: display/config are valid and the shim maps the window surface
        // creation to an offscreen pbuffer regardless of the native window token.
        let surface =
            unsafe { eglCreateWindowSurface(display, config, ptr::null_mut(), ptr::null()) };
        if surface.is_null() {
            let err = egl_error_code();
            cleanup_display(display, ptr::null_mut(), ptr::null_mut());
            return Err(format!("eglCreateWindowSurface failed (EGL error {err:#x})"));
        }

        let context_attribs = [EGL_CONTEXT_CLIENT_VERSION, 3, EGL_NONE];
        // SAFETY: display/config are valid, share_context is EGL_NO_CONTEXT, and
        // the attribute list is NUL-terminated.
        let context = unsafe {
            eglCreateContext(
                display,
                config,
                EGL_NO_CONTEXT,
                context_attribs.as_ptr(),
            )
        };
        if context.is_null() {
            let err = egl_error_code();
            cleanup_display(display, surface, ptr::null_mut());
            return Err(format!("eglCreateContext failed (EGL error {err:#x})"));
        }

        // SAFETY: all handles are valid and owned by this session.
        let current = unsafe { eglMakeCurrent(display, surface, surface, context) };
        if current == 0 {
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
        })
    }

    pub fn mode(&self) -> HeadlessMode {
        self.mode
    }

    pub fn virtual_dimensions(&self) -> (i32, i32) {
        (self.virtual_width, self.virtual_height)
    }

    fn gl_string(&self, name: u32) -> Result<String, String> {
        let proc = gl_proc("glGetString")?;
        // SAFETY: `proc` was resolved from host libGLESv2 as glGetString, whose
        // GLES3 signature is `const GLubyte *glGetString(GLenum name)`.
        let raw = unsafe {
            let get_string: unsafe extern "C" fn(u32) -> *const u8 =
                std::mem::transmute(proc);
            get_string(name)
        };
        if raw.is_null() {
            return Err(format!(
                "glGetString({name:#x}) returned null (GL error {:#x})",
                self.gl_error()
            ));
        }
        // SAFETY: GL returns a NUL-terminated string owned by the driver while
        // the context remains current.
        Ok(unsafe { CStr::from_ptr(raw.cast::<c_char>()) }
            .to_string_lossy()
            .into_owned())
    }

    fn gl_error(&self) -> u32 {
        let Ok(proc) = gl_proc("glGetError") else {
            return u32::MAX;
        };
        // SAFETY: `proc` was resolved as glGetError, whose GLES3 signature is
        // `GLenum glGetError(void)`, and the context is current on this thread.
        unsafe {
            let get_error: unsafe extern "C" fn() -> u32 = std::mem::transmute(proc);
            get_error()
        }
    }

    pub fn renderer(&self) -> Result<String, String> {
        self.gl_string(GL_RENDERER)
    }

    pub fn vendor(&self) -> Result<String, String> {
        self.gl_string(GL_VENDOR)
    }

    pub fn version(&self) -> Result<String, String> {
        self.gl_string(GL_VERSION)
    }

    pub fn query_surface_size(&self) -> Result<(i32, i32), String> {
        let mut width = 0;
        let mut height = 0;
        // SAFETY: display/surface are live handles and the out pointers refer to
        // valid stack locals.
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
        let clear_color_ptr = gl_proc("glClearColor")?;
        let clear_ptr = gl_proc("glClear")?;
        let finish_ptr = gl_proc("glFinish")?;
        let get_error_ptr = gl_proc("glGetError")?;
        // SAFETY: all four pointers were resolved from host libGLESv2 for the
        // exact GLES3 signatures used here, and this thread has a current context.
        unsafe {
            let clear_color: unsafe extern "C" fn(f32, f32, f32, f32) =
                std::mem::transmute(clear_color_ptr);
            let clear: unsafe extern "C" fn(u32) = std::mem::transmute(clear_ptr);
            let finish: unsafe extern "C" fn() = std::mem::transmute(finish_ptr);
            let get_error: unsafe extern "C" fn() -> u32 = std::mem::transmute(get_error_ptr);
            clear_color(
                f32::from(rgba[0]) / 255.0,
                f32::from(rgba[1]) / 255.0,
                f32::from(rgba[2]) / 255.0,
                f32::from(rgba[3]) / 255.0,
            );
            clear(GL_COLOR_BUFFER_BIT);
            finish();
            let err = get_error();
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
            // SAFETY: the shim validates the mode before touching any buffer,
            // and null/0 are explicitly rejected only after the mode check.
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
        let width = self.virtual_width;
        let height = self.virtual_height;
        let width_usize =
            usize::try_from(width).map_err(|_| "invalid virtual frame width".to_string())?;
        let height_usize =
            usize::try_from(height).map_err(|_| "invalid virtual frame height".to_string())?;
        let len = width_usize
            .checked_mul(height_usize)
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or_else(|| "invalid virtual frame dimensions".to_string())?;
        let mut rgba = vec![0u8; len];
        let mut out_width = 0;
        let mut out_height = 0;
        // SAFETY: `rgba` is valid for `rgba.len()` bytes, the out pointers point
        // to stack locals, and the current context belongs to this session.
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
