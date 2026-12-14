#![forbid(unsafe_code)]

pub mod audio;
pub mod graphics;
pub mod window;

use tonic_core::fflags;
use tonic_core::ipc::GraphicsMode;

/// Smoke-initializes the ported AOSP Bionic linker, `libjnivm`, and the
/// Phase 1A headless graphics, audio, and virtual window adapters.
pub fn bootstrap_smoke() -> Result<(), &'static str> {
    tonic_linker_sys::init_linker();
    if !tonic_linker_sys::ensure_jni_vm_ready() {
        return Err("failed to initialize libjnivm JavaVM");
    }
    let _preset = fflags::low_detail_headless_preset(3);
    let _mode = GraphicsMode::Minimal;
    let _graphics = graphics::HeadlessGraphics::start(GraphicsMode::Minimal)
        .map_err(|_| "failed to initialize headless EGL/GLES3 context")?;
    let _window = window::VirtualWindow::start_default()
        .map_err(|_| "failed to start virtual GameActivity window")?;
    audio::run_smoke().map_err(|_| "failed to run null audio smoke test")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoke_bootstrap_succeeds_headless() {
        bootstrap_smoke().expect("headless runtime bootstrap must succeed");
    }
}
