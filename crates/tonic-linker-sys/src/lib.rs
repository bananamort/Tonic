//! ABI edge crate calling into the statically linked C/C++ Bionic linker,
//! libjnivm, and Tonic native shims.
//!
//! Adapted from Cordial's `crates/cordial-linker-sys` (GPL-3.0-or-later).
#![allow(unsafe_code)]

pub mod audio;
pub mod game_activity;
pub mod headless;

use std::ffi::{c_char, c_int, c_void, CStr, CString};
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
    fn tonic_linker_load_library(
        name: *const c_char,
        names: *const *const c_char,
        addrs: *const *mut c_void,
        n: usize,
    ) -> *mut c_void;
    fn tonic_linker_unload_library(handle: *mut c_void) -> c_int;
    fn tonic_linker_update_ld_library_path(path: *const c_char);
    fn tonic_linker_dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn tonic_linker_dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn tonic_linker_dlclose(handle: *mut c_void) -> c_int;
    fn tonic_linker_dlerror() -> *const c_char;
    fn tonic_linker_get_library_base(handle: *mut c_void) -> usize;
    fn tonic_linker_get_library_code_region(
        handle: *mut c_void,
        base: *mut usize,
        size: *mut usize,
    );

    fn tonic_jni_create_vm() -> *mut c_void;
    fn tonic_jni_thread_env() -> *mut c_void;
    fn tonic_jni_process_env() -> *mut c_void;
    fn tonic_jni_call_onload(f: *mut c_void, err: *mut c_char, err_len: usize) -> c_int;
    fn tonic_jni_dump_classes(path: *const c_char) -> c_int;
    fn tonic_elf_probe(data: *const u8, len: usize, out: *mut ElfInfo) -> i32;
}

/// `RTLD_NOW` — resolve every relocation at load time.
pub const RTLD_NOW: c_int = 2;
/// `RTLD_LAZY` — resolve on first use.
pub const RTLD_LAZY: c_int = 1;

/// A library registered with, or loaded by, the ported Bionic linker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Library(*mut c_void);

// SAFETY: the linker keeps its own global state under its own lock; a handle is
// just an index into it.
unsafe impl Send for Library {}

impl Library {
    pub fn as_ptr(self) -> *mut c_void {
        self.0
    }

    /// Base address the object was mapped at.
    pub fn base(self) -> usize {
        // SAFETY: `self.0` is a handle returned by the linker.
        unsafe { tonic_linker_get_library_base(self.0) }
    }

    /// Address and length of the executable segment.
    pub fn code_region(self) -> (usize, usize) {
        let (mut base, mut size) = (0usize, 0usize);
        // SAFETY: `self.0` is a live linker handle and both out-pointers are valid.
        unsafe { tonic_linker_get_library_code_region(self.0, &mut base, &mut size) };
        (base, size)
    }

    /// Resolve a symbol in this library with the Bionic linker's `dlsym`.
    pub fn symbol(self, name: &str) -> Option<*mut c_void> {
        let c = CString::new(name).ok()?;
        // SAFETY: `self.0` is a live handle and `c` is NUL-terminated.
        let p = unsafe { tonic_linker_dlsym(self.0, c.as_ptr()) };
        (!p.is_null()).then_some(p)
    }

    pub fn unload(self) -> bool {
        // SAFETY: `self.0` is a live handle owned by the caller.
        unsafe { tonic_linker_unload_library(self.0) == 0 }
    }
}

/// Initialise the linker's solist and register its built-in `libdl.so`.
pub fn init_linker() {
    static LINKER_INIT: Once = Once::new();
    LINKER_INIT.call_once(|| {
        // SAFETY: `tonic_linker_init` initializes process-global linker tables
        // and is executed at most once under `Once`.
        unsafe { tonic_linker_init() };
    });
}

/// Alias matching Cordial's `linker::init` helper name.
pub fn init() {
    init_linker();
}

/// Initialize Tonic's guest ELF TLS blocks for the calling host thread.
///
/// Guest threads created through Tonic's bionic `pthread_create` override get
/// this automatically; this hook is for host-created threads that are about to
/// execute guest `R_AARCH64_TLS_TPREL64` (initial-exec) accesses directly.
#[cfg(all(target_arch = "aarch64", target_os = "linux"))]
pub fn init_guest_tls_for_current_thread() {
    extern "C" {
        fn tonic_tls_init_thread();
    }
    // SAFETY: copies the loaded modules' TLS templates into the calling
    // thread's reserve and touches no pointers owned by Rust.
    unsafe { tonic_tls_init_thread() };
}

/// Size in bytes of Tonic's fixed aarch64 guest-TLS reserve.
///
/// On aarch64 Linux this is exported by the patched linker so bionic
/// `pthread_attr_setstacksize` and audit preflight share one source of truth.
/// On x86_64 the linker does not compile the aarch64 TLS runtime, so this
/// reports the same 256 KiB reserve constant for cross-architecture audits.
#[cfg(all(target_arch = "aarch64", target_os = "linux"))]
pub fn guest_tls_reserve_size() -> usize {
    extern "C" {
        fn tonic_tls_reserve_size() -> usize;
    }
    // SAFETY: returns the linker's compile-time reserve size and touches no
    // caller memory.
    unsafe { tonic_tls_reserve_size() }
}

/// Size of the fixed guest-TLS reserve when the host linker does not ship the
/// aarch64 runtime (used by `audit-apk` to inspect aarch64 engines on x86_64).
#[cfg(not(all(target_arch = "aarch64", target_os = "linux")))]
pub const fn guest_tls_reserve_size() -> usize {
    256 * 1024
}

/// Register a virtual library: an soname that exists only as the symbol table
/// given here.
pub fn register(name: &str, symbols: &[(String, *mut c_void)]) -> Result<Library, String> {
    // bionic's soinfo::set_soname stores the pointer rather than copying it, so
    // the soname must outlive the call and every later lookup.
    let cname: &'static CString = Box::leak(Box::new(
        CString::new(name).map_err(|_| format!("invalid library soname {name:?}"))?,
    ));
    let cnames = symbols
        .iter()
        .map(|(s, _)| CString::new(s.as_str()))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| "invalid symbol name".to_string())?;
    let name_ptrs: Vec<*const c_char> = cnames.iter().map(|c| c.as_ptr()).collect();
    let addrs: Vec<*mut c_void> = symbols.iter().map(|(_, a)| *a).collect();
    // SAFETY: all arrays are live for the duration of the call and their lengths match.
    let handle = unsafe {
        tonic_linker_load_library(
            cname.as_ptr(),
            if name_ptrs.is_empty() {
                std::ptr::null()
            } else {
                name_ptrs.as_ptr()
            },
            if addrs.is_empty() {
                std::ptr::null()
            } else {
                addrs.as_ptr()
            },
            symbols.len(),
        )
    };
    if handle.is_null() {
        Err(last_error())
    } else {
        Ok(Library(handle))
    }
}

/// Directory the linker searches for real ELF objects.
pub fn set_library_path(path: &str) -> Result<(), String> {
    let c = CString::new(path).map_err(|_| format!("invalid library path {path:?}"))?;
    // SAFETY: `c` is NUL-terminated and only read by the linker.
    unsafe { tonic_linker_update_ld_library_path(c.as_ptr()) };
    Ok(())
}

/// Load a real ELF shared object through the Bionic linker.
pub fn dlopen(path: &str, flags: c_int) -> Result<Library, String> {
    let c = CString::new(path).map_err(|_| format!("invalid dlopen path {path:?}"))?;
    // SAFETY: `c` is NUL-terminated; `flags` is a normal RTLD_* constant.
    let handle = unsafe { tonic_linker_dlopen(c.as_ptr(), flags) };
    if handle.is_null() {
        Err(last_error())
    } else {
        Ok(Library(handle))
    }
}

pub fn dlclose(lib: Library) -> bool {
    // SAFETY: `lib.0` is a live handle.
    unsafe { tonic_linker_dlclose(lib.0) == 0 }
}

pub fn last_error() -> String {
    // SAFETY: the linker returns a NUL-terminated message or null.
    let raw = unsafe { tonic_linker_dlerror() };
    if raw.is_null() {
        return "unknown linker error".to_string();
    }
    // SAFETY: non-null pointer is NUL-terminated per the C contract.
    unsafe { CStr::from_ptr(raw) }
        .to_string_lossy()
        .into_owned()
}

static JNI_INIT: Mutex<bool> = Mutex::new(false);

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

/// The calling thread's `jnivm::ENV*`, attaching it first when needed.
pub fn jni_process_env() -> *mut c_void {
    // SAFETY: returns a process-global env pointer or null.
    unsafe { tonic_jni_process_env() }
}

/// Call an exported `JNI_OnLoad` with the process JavaVM, containing C++
/// exceptions on the far side.
///
/// # Safety
/// `f` must be a live pointer to a `JNI_OnLoad(JavaVM*, void*)` function that
/// can be called with this process's JavaVM.
pub unsafe fn jni_call_onload(f: *mut c_void) -> Result<i32, String> {
    let mut err = vec![0u8; 512];
    // SAFETY: `f` is the caller's resolved export; `err` is a live writable buffer.
    let rc = unsafe { tonic_jni_call_onload(f, err.as_mut_ptr() as *mut c_char, err.len()) };
    match rc {
        -1 => Err("no JavaVM or JNI_OnLoad not found".into()),
        -2 | -3 => {
            let end = err.iter().position(|&b| b == 0).unwrap_or(err.len());
            Err(String::from_utf8_lossy(&err[..end]).into_owned())
        }
        v => Ok(v),
    }
}

/// Write C++ stubs for every Java class and method reached so far.
pub fn dump_classes(path: &str) -> Result<(), String> {
    let c = CString::new(path).map_err(|e| e.to_string())?;
    // SAFETY: `c` is a valid NUL-terminated path.
    match unsafe { tonic_jni_dump_classes(c.as_ptr()) } {
        0 => Ok(()),
        -1 => Err("no JavaVM has been created".into()),
        -2 => Err("libjnivm was built without JNI_DEBUG".into()),
        n => Err(format!("class dump failed ({n})")),
    }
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

    #[test]
    fn registers_and_resolves_a_virtual_library() {
        init_linker();
        let addr = inspect_elf as *const () as *mut c_void;
        let symbols = vec![("tonic_test_symbol".to_string(), addr)];
        let lib = register("libtonic_test.so", &symbols).expect("virtual library registers");
        assert_eq!(lib.symbol("tonic_test_symbol"), Some(addr));
        assert_eq!(lib.symbol("missing_symbol"), None);
    }
}
