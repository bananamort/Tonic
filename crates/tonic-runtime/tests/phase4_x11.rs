#![allow(unsafe_code)]
//! Runtime X11 window integration test (run under Xvfb in CI):
//! window creation/present/readback, resize + close handling, genuine X11
//! input forwarding into android::input, and the honest SetMode refusal for an
//! active OS-window EGL display.

use std::ffi::{c_char, c_int, c_long, c_uint, c_ulong, c_void, CString};
use std::path::{Path, PathBuf};
use tonic_core::ipc::GraphicsMode;
use tonic_runtime::android::{display, looper};
use tonic_runtime::control::{ControlBackend, RuntimeBackend};
use tonic_runtime::graphics::{self, DrawSkip, GraphicsConfig, HeadlessGraphics};
use tonic_runtime::window::{self, VirtualWindow};

type XDisplay = *mut c_void;
type XWindow = c_ulong;
type XAtom = c_ulong;

struct Xlib {
    open_display: unsafe extern "C" fn(*const c_char) -> XDisplay,
    close_display: unsafe extern "C" fn(XDisplay) -> c_int,
    default_root_window: unsafe extern "C" fn(XDisplay) -> XWindow,
    resize_window: unsafe extern "C" fn(XDisplay, XWindow, c_uint, c_uint) -> c_int,
    sync: unsafe extern "C" fn(XDisplay, c_int) -> c_int,
    flush: unsafe extern "C" fn(XDisplay) -> c_int,
    send_event: unsafe extern "C" fn(XDisplay, XWindow, c_int, c_long, *mut c_void) -> c_int,
    intern_atom: unsafe extern "C" fn(XDisplay, *const c_char, c_int) -> XAtom,
}

extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}

fn load_xlib() -> Option<Xlib> {
    let lib_name = CString::new("libX11.so.6").unwrap();
    // SAFETY: literal soname NUL-terminated; handle is intentionally kept open
    // for the process lifetime like the native shim's own dlopen.
    let handle = unsafe { dlopen(lib_name.as_ptr(), 2) };
    if handle.is_null() {
        return None;
    }
    unsafe fn sym<T: Copy>(handle: *mut c_void, name: &str) -> Option<T> {
        let c_name = CString::new(name).unwrap();
        // SAFETY: handle is a live libX11 handle and c_name is NUL-terminated.
        let ptr = unsafe { dlsym(handle, c_name.as_ptr()) };
        if ptr.is_null() {
            return None;
        }
        // SAFETY: libX11's documented C signatures match the function pointer
        // types requested by the caller; all are standard Xlib symbols.
        Some(unsafe { std::mem::transmute_copy::<*mut c_void, T>(&ptr) })
    }
    Some(Xlib {
        // SAFETY: each symbol is a documented libX11 export with its standard
        // C signature (declared by the function pointer field above).
        open_display: unsafe { sym(handle, "XOpenDisplay") }?,
        // SAFETY: as above.
        close_display: unsafe { sym(handle, "XCloseDisplay") }?,
        // SAFETY: as above.
        default_root_window: unsafe { sym(handle, "XDefaultRootWindow") }?,
        // SAFETY: as above.
        resize_window: unsafe { sym(handle, "XResizeWindow") }?,
        // SAFETY: as above.
        sync: unsafe { sym(handle, "XSync") }?,
        // SAFETY: as above.
        flush: unsafe { sym(handle, "XFlush") }?,
        // SAFETY: as above.
        send_event: unsafe { sym(handle, "XSendEvent") }?,
        // SAFETY: as above.
        intern_atom: unsafe { sym(handle, "XInternAtom") }?,
    })
}

#[repr(C)]
struct InputEvent {
    event_type: c_int,
    serial: c_ulong,
    send_event: c_int,
    display: *mut c_void,
    window: c_ulong,
    root: c_ulong,
    subwindow: c_ulong,
    time: c_ulong,
    x: c_int,
    y: c_int,
    x_root: c_int,
    y_root: c_int,
    state: c_uint,
    detail: c_uint,
    same_screen: c_int,
}

#[repr(align(8))]
struct AlignedEvent([u8; 256]);

#[allow(clippy::too_many_arguments)]
fn send_input(
    x: &Xlib,
    dpy: XDisplay,
    window: XWindow,
    root: XWindow,
    event_type: c_int,
    detail: c_uint,
    px: c_int,
    py: c_int,
    mask: c_long,
) {
    let mut buf = AlignedEvent([0u8; 256]);
    let raw = buf.0.as_mut_ptr();
    // SAFETY: `raw` points to 256 zeroed, 8-byte-aligned bytes, larger than
    // `InputEvent`; writing the struct in place is valid.
    unsafe {
        let ev = raw as *mut InputEvent;
        std::ptr::write(
            ev,
            InputEvent {
                event_type,
                serial: 0,
                send_event: 0,
                display: dpy,
                window,
                root,
                subwindow: 0,
                time: 0,
                x: px,
                y: py,
                x_root: px,
                y_root: py,
                state: 0,
                detail,
                same_screen: 1,
            },
        );
        // SAFETY: XSendEvent expects a pointer to a 256-byte XEvent for a
        // non-ClientMessage event; `buf` lives through the call.
        assert!((x.send_event)(dpy, window, 0, mask, raw as *mut c_void) != 0);
        // SAFETY: dpy is a live Xlib connection from XOpenDisplay.
        (x.flush)(dpy);
    }
}

fn send_close(x: &Xlib, dpy: XDisplay, window: XWindow) {
    let name1 = CString::new("WM_PROTOCOLS").unwrap();
    let name2 = CString::new("WM_DELETE_WINDOW").unwrap();
    // SAFETY: dpy is live and both names are NUL-terminated C strings.
    let wm_protocols = unsafe { (x.intern_atom)(dpy, name1.as_ptr(), 0) };
    // SAFETY: as above.
    let wm_delete = unsafe { (x.intern_atom)(dpy, name2.as_ptr(), 0) };
    let mut buf = AlignedEvent([0u8; 256]);
    let raw = buf.0.as_mut_ptr();
    // SAFETY: all writes are within the 256-byte aligned XEvent buffer at the
    // documented XClientMessageEvent offsets for LP64 Xlib.
    unsafe {
        let put = |offset: usize, bytes: &[u8]| {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), raw.add(offset), bytes.len());
        };
        let event_type: c_int = 33;
        put(0, &event_type.to_ne_bytes());
        put(24, &(dpy as usize).to_ne_bytes());
        put(32, &(window as usize).to_ne_bytes());
        put(40, &(wm_protocols as usize).to_ne_bytes());
        let format: c_int = 32;
        put(48, &format.to_ne_bytes());
        put(56, &(wm_delete as usize).to_ne_bytes());
        assert!((x.send_event)(dpy, window, 0, 0, raw as *mut c_void) != 0);
        (x.flush)(dpy);
    }
}

fn scratch(tag: &str) -> PathBuf {
    let base = if Path::new("/tmp").is_dir() {
        PathBuf::from("/tmp")
    } else {
        std::env::temp_dir()
    };
    let dir = base.join(format!("tc-p4-x11-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn x11_window_presents_resizes_forwards_input_and_closes_under_xvfb() {
    let require = std::env::var_os("TONIC_X11_REQUIRE").is_some();
    let have_display = std::env::var_os("DISPLAY").is_some_and(|v| !v.is_empty());
    if !have_display {
        if require {
            panic!("TONIC_X11_REQUIRE is set but DISPLAY is empty");
        }
        eprintln!("phase4_x11: skipping (DISPLAY not set)");
        return;
    }
    let Some(x) = load_xlib() else {
        if require {
            panic!("libX11.so.6 is unavailable");
        }
        eprintln!("phase4_x11: skipping (libX11.so.6 unavailable)");
        return;
    };
    // SAFETY: null display name means $DISPLAY per Xlib's contract.
    let dpy = unsafe { (x.open_display)(std::ptr::null()) };
    if dpy.is_null() {
        if require {
            panic!("XOpenDisplay failed under DISPLAY");
        }
        eprintln!("phase4_x11: skipping (XOpenDisplay failed)");
        return;
    }
    // SAFETY: dpy is a live connection.
    let root = unsafe { (x.default_root_window)(dpy) };

    let dir = scratch("runtime");
    let config = GraphicsConfig::resolve(
        GraphicsMode::CpuRender,
        5,
        (160, 90),
        None,
        None,
        Some(false),
        Some(DrawSkip::Off),
        None,
        None,
    )
    .unwrap();
    let _virtual_window = VirtualWindow::start(160, 90, window::FORMAT_RGBA_8888).unwrap();
    let native_handle = window::native_window_handle();
    assert_ne!(native_handle, 0);
    let graphics = HeadlessGraphics::start_with_config_and_window(&config, native_handle).unwrap();
    assert_eq!(graphics::window_backend(), 1);
    let x11_id = graphics::window_x11_id();
    assert_ne!(x11_id, 0);
    assert_eq!(graphics::window_dimensions(), (160, 90));

    // Frame readback before presentation, then present.
    graphics.clear_rgba([0x10, 0x20, 0x30, 0xff]).unwrap();
    let frame = graphics.read_frame_rgba().unwrap();
    assert_eq!((frame.width, frame.height), (160, 90));
    assert!(frame
        .rgba
        .chunks_exact(4)
        .all(|p| p == [0x10, 0x20, 0x30, 0xff].as_slice()));
    graphics.swap_buffers().unwrap();

    // SetMode minimal must refuse honestly while an OS window display is live.
    let backend = RuntimeBackend::with_profile_dir(&config, dir.clone());
    let err = backend.set_mode(GraphicsMode::Minimal).unwrap_err();
    assert!(
        err.contains("OS-window") && err.contains("recreate"),
        "unexpected SetMode error: {err}"
    );
    assert_eq!(backend.mode(), GraphicsMode::CpuRender);
    assert_eq!(graphics::current_mode(), GraphicsMode::CpuRender);

    // Forwarded input events from the real X server.
    display::reset_stats();
    const KEY_PRESS_MASK: c_long = 1 << 0;
    const KEY_RELEASE_MASK: c_long = 1 << 1;
    const BUTTON_PRESS_MASK: c_long = 1 << 2;
    const BUTTON_RELEASE_MASK: c_long = 1 << 3;
    const POINTER_MOTION_MASK: c_long = 1 << 6;
    let window_id: XWindow = x11_id;
    send_input(&x, dpy, window_id, root, 6, 0, 50, 60, POINTER_MOTION_MASK);
    send_input(&x, dpy, window_id, root, 4, 1, 50, 60, BUTTON_PRESS_MASK);
    send_input(&x, dpy, window_id, root, 5, 1, 50, 60, BUTTON_RELEASE_MASK);
    send_input(&x, dpy, window_id, root, 4, 4, 50, 60, BUTTON_PRESS_MASK);
    send_input(&x, dpy, window_id, root, 2, 38, 50, 60, KEY_PRESS_MASK);
    send_input(&x, dpy, window_id, root, 3, 38, 50, 60, KEY_RELEASE_MASK);
    // SAFETY: dpy is a live connection.
    unsafe { (x.sync)(dpy, 0) };
    graphics.swap_buffers().unwrap();
    display::pump_input_events(0);
    let stats = display::stats();
    assert!(stats.motion >= 1, "{stats:?}");
    assert!(stats.buttons >= 2, "{stats:?}");
    assert!(stats.scroll >= 1, "{stats:?}");
    assert!(stats.keys >= 2, "{stats:?}");

    // Resize through Xlib; the native pump queues RESIZE and the runtime
    // forwards it to GameActivity/config and updates the render target.
    // SAFETY: dpy and window_id are live.
    assert!(unsafe { (x.resize_window)(dpy, window_id, 200, 150) } != 0);
    // SAFETY: dpy is a live connection.
    unsafe { (x.sync)(dpy, 0) };
    graphics.swap_buffers().unwrap();
    display::pump_input_events(0);
    let stats = display::stats();
    assert!(stats.resize >= 1, "{stats:?}");
    assert_eq!(graphics::window_dimensions(), (200, 150));
    assert_eq!(graphics::current_target_size(), (200, 150));
    let snapshot = window::current_window_snapshot();
    assert_eq!((snapshot.width, snapshot.height), (200, 150));
    graphics.clear_rgba([0x44, 0x55, 0x66, 0xff]).unwrap();
    let resized = graphics.read_frame_rgba().unwrap();
    assert_eq!((resized.width, resized.height), (200, 150));

    // Close request reaches looper::request_quit via the Rust forwarder.
    assert!(!looper::quit_requested());
    send_close(&x, dpy, window_id);
    // SAFETY: dpy is a live connection.
    unsafe { (x.sync)(dpy, 0) };
    graphics.swap_buffers().unwrap();
    display::pump_input_events(0);
    let stats = display::stats();
    assert!(stats.close >= 1, "{stats:?}");
    assert!(looper::quit_requested());

    drop(graphics);
    assert_eq!(graphics::window_backend(), 0);
    // SAFETY: dpy is the connection opened above and not used again.
    unsafe { (x.close_display)(dpy) };
    let _ = std::fs::remove_dir_all(&dir);
}
