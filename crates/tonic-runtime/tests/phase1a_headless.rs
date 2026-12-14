use std::sync::Mutex;

use tonic_core::ipc::GraphicsMode;
use tonic_runtime::audio;
use tonic_runtime::graphics::{self, HeadlessGraphics, HeadlessMode};
use tonic_runtime::window::{self, LifecycleState, VirtualWindow, FORMAT_RGBA_8888};

static SERIAL: Mutex<()> = Mutex::new(());

#[test]
fn minimal_egl_reports_virtual_viewport_and_skips_swaps() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    let graphics =
        HeadlessGraphics::start(GraphicsMode::Minimal).expect("minimal headless EGL must start");
    assert_eq!(graphics.mode(), GraphicsMode::Minimal);
    assert!(graphics::software_env_forced());

    let stats = graphics.stats();
    assert_eq!(stats.mode, HeadlessMode::Minimal);
    assert_eq!(stats.virtual_width, 1280);
    assert_eq!(stats.virtual_height, 720);
    assert_eq!(stats.target_width, 64);
    assert_eq!(stats.target_height, 64);
    assert_eq!(graphics.virtual_size(), (1280, 720));
    assert_eq!(graphics.target_size(), (64, 64));
    assert_eq!(
        graphics
            .query_surface_size()
            .expect("eglQuerySurface must report virtual size"),
        (1280, 720)
    );

    let renderer = graphics.renderer().expect("glGetString(GL_RENDERER)");
    assert!(
        renderer.to_ascii_lowercase().contains("llvmpipe"),
        "expected llvmpipe renderer, got {renderer}"
    );
    let version = graphics.version().expect("glGetString(GL_VERSION)");
    assert!(
        version.starts_with("OpenGL ES 3."),
        "expected OpenGL ES 3.x, got {version}"
    );

    graphics
        .clear_rgba([0x33, 0x66, 0x99, 0xFF])
        .expect("clear must succeed on minimal offscreen target");

    let before = graphics.stats();
    for _ in 0..6 {
        graphics.swap_buffers().expect("minimal swap must succeed");
    }
    let after = graphics.stats();
    assert_eq!(after.swap_requests - before.swap_requests, 6);
    assert_eq!(after.swaps_performed - before.swaps_performed, 0);
    assert_eq!(after.swaps_skipped - before.swaps_skipped, 6);

    let err = graphics
        .read_frame_rgba()
        .expect_err("minimal mode must reject RGBA frame readback");
    assert!(
        err.contains("cpu-render") || err.contains("read_frame_rgba"),
        "unexpected readback error: {err}"
    );
}

#[test]
fn cpu_render_egl_clears_to_exact_rgba_bytes() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    let graphics = HeadlessGraphics::start(GraphicsMode::CpuRender)
        .expect("cpu-render headless EGL must start");
    assert_eq!(graphics.mode(), GraphicsMode::CpuRender);
    assert!(graphics::software_env_forced());

    let stats = graphics.stats();
    assert_eq!(stats.mode, HeadlessMode::CpuRender);
    assert_eq!(stats.virtual_width, 1280);
    assert_eq!(stats.virtual_height, 720);
    assert_eq!(stats.target_width, 1280);
    assert_eq!(stats.target_height, 720);
    assert_eq!(graphics.virtual_size(), (1280, 720));
    assert_eq!(graphics.target_size(), (1280, 720));
    assert_eq!(
        graphics
            .query_surface_size()
            .expect("eglQuerySurface must report virtual size"),
        (1280, 720)
    );

    let renderer = graphics.renderer().expect("glGetString(GL_RENDERER)");
    assert!(
        renderer.to_ascii_lowercase().contains("llvmpipe"),
        "expected llvmpipe renderer, got {renderer}"
    );
    let version = graphics.version().expect("glGetString(GL_VERSION)");
    assert!(
        version.starts_with("OpenGL ES 3."),
        "expected OpenGL ES 3.x, got {version}"
    );

    const EXPECTED: [u8; 4] = [0x24, 0x68, 0xAC, 0xFF];
    graphics
        .clear_rgba(EXPECTED)
        .expect("clear must succeed on cpu-render target");
    let frame = graphics
        .read_frame_rgba()
        .expect("cpu-render RGBA readback must succeed");
    assert_eq!((frame.width, frame.height), (1280, 720));
    assert_eq!(frame.rgba.len(), 1280 * 720 * 4);
    assert!(
        frame
            .rgba
            .chunks_exact(4)
            .all(|pixel| pixel == EXPECTED.as_slice()),
        "not every RGBA pixel matched the cleared color"
    );

    let before = graphics.stats();
    graphics
        .swap_buffers()
        .expect("cpu-render swap must succeed");
    let after = graphics.stats();
    assert_eq!(after.swap_requests - before.swap_requests, 1);
    assert_eq!(after.swaps_performed - before.swaps_performed, 1);
    assert_eq!(after.swaps_skipped - before.swaps_skipped, 0);
}

#[test]
fn null_audio_shim_handles_aaudio_and_opensl() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    assert!(audio::available());
    assert_eq!(audio::backend_name(), "null");

    let pointers = audio::opensl_iid_pointers();
    for (index, pointer) in pointers.iter().enumerate() {
        assert_ne!(*pointer, 0, "SL_IID pointer {index} is null");
        for previous in &pointers[..index] {
            assert_ne!(pointer, previous, "SL_IID pointers must be distinct");
        }
    }

    let report = audio::run_smoke().expect("null audio smoke must succeed");
    assert_eq!(report.aaudio.sample_rate, 48000);
    assert_eq!(report.aaudio.channels, 2);
    assert_eq!(report.aaudio.format, 2);
    assert_eq!(report.aaudio.frames_per_burst, 1024);
    assert_eq!(report.aaudio.buffer_capacity, 1024);
    assert_eq!(report.aaudio.input_read_frames, 480);
    assert!(report.aaudio.input_all_zero);
    assert_eq!(report.aaudio.streams_opened, 2);
    assert_eq!(report.aaudio.streams_closed, 2);
    assert!(report.opensl.engine_realized);
    assert!(report.opensl.output_mix_created);
    assert!(report.opensl.audio_player_created);
    assert!(report.opensl.play_interface_present);
    assert_eq!(report.opensl.engines_created, 1);
}

#[test]
fn virtual_game_activity_window_lifecycle() {
    let _guard = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    window::reset_virtual_window();
    let initial = window::current_window_snapshot();
    assert_eq!(initial.width, 1280);
    assert_eq!(initial.height, 720);
    assert_eq!(initial.format, FORMAT_RGBA_8888);
    assert_eq!(initial.lifecycle, LifecycleState::Created);
    assert_eq!(initial.lifecycle.label(), "created");
    assert!(initial.has_focus);
    assert!(!initial.surface_active);

    let win = VirtualWindow::start_default().expect("virtual window must start");
    assert_eq!(win.handle(), window::native_window_handle());
    let snapshot = win.snapshot();
    assert_eq!(snapshot.width, 1280);
    assert_eq!(snapshot.height, 720);
    assert_eq!(snapshot.format, FORMAT_RGBA_8888);
    assert_eq!(snapshot.lifecycle, LifecycleState::Resumed);
    assert!(snapshot.has_focus);
    assert!(snapshot.surface_active);
    assert!(snapshot.lifecycle_events > 0);
    assert_eq!(window::state_name(), "resumed");

    win.acquire();
    win.release();
    win.set_focus(false).expect("focus false");
    assert!(!win.snapshot().has_focus);
    win.set_focus(true).expect("focus true");
    assert!(win.snapshot().has_focus);

    win.set_buffers_geometry(960, 540, FORMAT_RGBA_8888)
        .expect("set buffers geometry");
    let resized = win.snapshot();
    assert_eq!(
        (resized.width, resized.height, resized.format),
        (960, 540, 1)
    );

    win.pause().expect("pause");
    assert_eq!(win.snapshot().lifecycle, LifecycleState::Paused);
    win.resume().expect("resume");
    let resumed = win.snapshot();
    assert_eq!(resumed.lifecycle, LifecycleState::Resumed);
    assert!(resumed.has_focus);

    assert_eq!(win.lock(), -38);
    assert_eq!(win.unlock_and_post(), -38);

    win.stop().expect("stop");
    let stopped = win.snapshot();
    assert_eq!(stopped.lifecycle, LifecycleState::Stopped);
    assert!(!stopped.surface_active);

    win.destroy().expect("destroy");
    let destroyed = win.snapshot();
    assert_eq!(destroyed.lifecycle, LifecycleState::Destroyed);
    assert!(!destroyed.has_focus);
    assert!(!destroyed.surface_active);
    assert_eq!(window::state_name(), "destroyed");
}
