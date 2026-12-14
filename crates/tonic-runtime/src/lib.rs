#![forbid(unsafe_code)]

use tonic_core::fflags;
use tonic_core::ipc::GraphicsMode;

/// Smoke-initializes the ported AOSP Bionic linker, `libjnivm`, and default
/// headless configuration for the worker runtime.
pub fn bootstrap_smoke() -> Result<(), &'static str> {
    tonic_linker_sys::init_linker();
    if !tonic_linker_sys::ensure_jni_vm_ready() {
        return Err("failed to initialize libjnivm JavaVM");
    }
    let _preset = fflags::low_detail_headless_preset(3);
    let _mode = GraphicsMode::Minimal;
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
