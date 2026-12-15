//! Tonic's runtime layer: symbol routing, headless Android/EGL/audio shims,
//! JNI/GameActivity bring-up, APK verification/extraction, and ELF import
//! parsing.
//!
//! Adapted from Cordial's `crates/cordial-runtime` (GPL-3.0-or-later) with
//! desktop-only GTK4/Wayland/X11/PipeWire/PulseAudio/ALSA/OSS/Deno plugins,
//! `org.freedesktop.secrets`, and VR/`dynarmic` removed.

// This crate is the ABI boundary for the ported bionic linker and native
// shims: the raw pointers cross here and nowhere else in the workspace.
#![allow(unsafe_code)]
// Copied Rust FFI wrappers interleave `extern "C"` declarations and raw
// pointer arguments; keep the pointer-contract lint from flagging the
// reference-derived wrappers while docs and tests remain warnings-as-errors.
#![allow(clippy::not_unsafe_ptr_arg_deref)]
// Reference-derived FFI wrappers carry SAFETY comments in prose; keep the
// workspace's lint from failing the copied bodies on comment placement.
#![allow(clippy::undocumented_unsafe_blocks)]

pub mod android;
pub mod apk;
pub mod apk_signature;
pub mod audio;
pub mod bionic;
pub mod elf;
mod ffi_util;
pub mod graphics;
pub mod sha256;
pub mod stubs;
pub mod symtab;
pub mod unimplemented;
pub mod version;
pub mod window;

use tonic_core::fflags;
use tonic_core::ipc::GraphicsMode;

/// Smoke-initializes the ported AOSP Bionic linker, `libjnivm`, Phase 1A
/// headless graphics/audio/window adapters, and Phase 1B symbol routing.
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
    bootstrap_phase1b_smoke()?;
    Ok(())
}

/// Verifies Phase 1B symbol routing and Android framework wiring invariants
/// without touching an APK or network.
pub fn bootstrap_phase1b_smoke() -> Result<(), &'static str> {
    let table = symtab::build(false, &Default::default());
    for needed in [
        "libEGL.so",
        "libaaudio.so",
        "libOpenSLES.so",
        "libandroid.so",
    ] {
        if !table.libraries.contains_key(needed) {
            return Err("phase1b symbol table missing required virtual library");
        }
    }
    for withheld in symtab::WITHHELD_LIBRARIES {
        if table.libraries.contains_key(*withheld) {
            return Err("phase1b symbol table unexpectedly registered libvulkan");
        }
    }
    if !android::asset::overrides()
        .iter()
        .any(|(name, _)| *name == "AAssetManager_open")
    {
        return Err("phase1b asset manager overrides missing");
    }
    if !android::looper::overrides()
        .iter()
        .any(|(name, _)| *name == "ALooper_pollOnce")
    {
        return Err("phase1b looper overrides missing");
    }
    let _ = android::input::keysym_to_android('w' as std::ffi::c_ulong);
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
