// ABI edge crate calling into the statically linked C/C++ Bionic linker,
// libjnivm, and ELF probe shims.
#![allow(unsafe_code)]

pub mod audio_null;
pub mod game_activity;
pub mod headless;

use std::ffi::c_void;
use std::sync::{Mutex, Once};

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ElfInfo {
    pub machine: u16,
    pub elf_type: u16,
    pub phnum: u16,
    pub load_segments: u16,
    pub has_dynamic: u8,
    pub has_relr: u8,
    pub has_textrel: u8,
    pub reserved: u8,
}

extern "C" {
    fn tonic_linker_init();
    fn tonic_jni_create_vm() -> *mut c_void;
    fn tonic_jni_thread_env() -> *mut c_void;
    fn tonic_elf_probe(data: *const u8, len: usize, out: *mut ElfInfo) -> i32;
}

static LINKER_INIT: Once = Once::new();
static JNI_INIT: Mutex<bool> = Mutex::new(false);

/// Initializes the process-global ported AOSP Bionic linker once.
pub fn init_linker() {
    LINKER_INIT.call_once(|| {
        // SAFETY: `tonic_linker_init` initializes process-global linker tables
        // and is executed at most once under `Once`.
        unsafe { tonic_linker_init() };
    });
}

/// Ensures the process-global `libjnivm` JavaVM is created and verifies the
/// calling thread can attach to it.
pub fn ensure_jni_vm_ready() -> bool {
    let mut ready = JNI_INIT.lock().expect("JNI init lock poisoned");
    if !*ready {
        // SAFETY: Protected by `JNI_INIT` mutex; returns null only on failure.
        let vm = unsafe { tonic_jni_create_vm() };
        if vm.is_null() {
            return false;
        }
        *ready = true;
    }
    // SAFETY: `g_real_vm` is initialized above while holding `JNI_INIT` or earlier.
    let env = unsafe { tonic_jni_thread_env() };
    !env.is_null()
}

/// Validates and inspects raw ELF64 bytes without loading or executing code.
pub fn inspect_elf(bytes: &[u8]) -> Option<ElfInfo> {
    let mut info = ElfInfo::default();
    // SAFETY: `bytes.as_ptr()` is valid for `bytes.len()` bytes (or empty slice
    // safely rejected by `tonic_elf_probe`), and `info` is stack-allocated.
    let rc = unsafe { tonic_elf_probe(bytes.as_ptr(), bytes.len(), &mut info) };
    if rc == 0 {
        Some(info)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initializes_bionic_linker_and_jnivm() {
        init_linker();
        assert!(ensure_jni_vm_ready());
    }

    #[test]
    fn rejects_invalid_elf_bytes() {
        assert_eq!(inspect_elf(b"not-an-elf"), None);
    }
}
