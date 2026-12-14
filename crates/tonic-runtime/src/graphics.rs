//! Safe Rust wrapper around the Phase 1A headless EGL/GLES3 adapter.

use tonic_core::ipc::GraphicsMode;
use tonic_linker_sys::headless::HeadlessEgl;
pub use tonic_linker_sys::headless::{HeadlessEglStats, HeadlessFrame, HeadlessMode};

pub const DEFAULT_VIRTUAL_WIDTH: i32 = 1280;
pub const DEFAULT_VIRTUAL_HEIGHT: i32 = 720;

fn to_headless_mode(mode: GraphicsMode) -> HeadlessMode {
    match mode {
        GraphicsMode::Minimal => HeadlessMode::Minimal,
        GraphicsMode::CpuRender => HeadlessMode::CpuRender,
    }
}

pub fn configure_default(mode: GraphicsMode) -> Result<(), String> {
    tonic_linker_sys::headless::configure(
        to_headless_mode(mode),
        DEFAULT_VIRTUAL_WIDTH,
        DEFAULT_VIRTUAL_HEIGHT,
    )
}

pub fn software_env_forced() -> bool {
    tonic_linker_sys::headless::software_env_forced()
}

/// An initialized offscreen GLES3 context backed by the CPU-only EGL shim.
pub struct HeadlessGraphics {
    inner: HeadlessEgl,
    mode: GraphicsMode,
}

impl HeadlessGraphics {
    pub fn start(mode: GraphicsMode) -> Result<Self, String> {
        Self::start_with_size(mode, DEFAULT_VIRTUAL_WIDTH, DEFAULT_VIRTUAL_HEIGHT)
    }

    pub fn start_with_size(mode: GraphicsMode, width: i32, height: i32) -> Result<Self, String> {
        let inner = HeadlessEgl::start(to_headless_mode(mode), width, height)?;
        Ok(Self { inner, mode })
    }

    pub fn mode(&self) -> GraphicsMode {
        self.mode
    }

    pub fn stats(&self) -> HeadlessEglStats {
        self.inner.stats()
    }

    pub fn virtual_size(&self) -> (i32, i32) {
        self.inner.virtual_dimensions()
    }

    pub fn target_size(&self) -> (i32, i32) {
        let stats = self.inner.stats();
        (stats.target_width, stats.target_height)
    }

    pub fn query_surface_size(&self) -> Result<(i32, i32), String> {
        self.inner.query_surface_size()
    }

    pub fn renderer(&self) -> Result<String, String> {
        self.inner.renderer()
    }

    pub fn version(&self) -> Result<String, String> {
        self.inner.version()
    }

    pub fn vendor(&self) -> Result<String, String> {
        self.inner.vendor()
    }

    pub fn clear_rgba(&self, rgba: [u8; 4]) -> Result<(), String> {
        self.inner.clear_rgba(rgba)
    }

    pub fn swap_buffers(&self) -> Result<(), String> {
        self.inner.swap_buffers()
    }

    pub fn read_frame_rgba(&self) -> Result<HeadlessFrame, String> {
        self.inner.read_frame_rgba()
    }
}
