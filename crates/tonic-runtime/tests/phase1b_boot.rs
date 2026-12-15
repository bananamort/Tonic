#![allow(unsafe_code)]

//! Phase 1B end-to-end boot test.
//!
//! Everything is synthetic and built inside the Linux CI container: a tiny
//! ELF64 `.so` compiled with `clang -shared`, packaged with one asset in a
//! zip/APK, extracted through `apk`, inspected with `elf` + `symtab`, loaded
//! and relocated by the ported Bionic linker, handed to `JNI_OnLoad`, and then
//! called to prove it can reach `ANativeWindow_getWidth`, `AAssetManager_open`,
//! `eglGetDisplay`, and `AAudio_createStreamBuilder` in the GPU-less
//! container.

use std::ffi::c_void;
use std::fs::File;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};

use tonic_runtime::apk::{self, Limits};

static SERIAL: Mutex<()> = Mutex::new(());
static SCRATCH: OnceLock<PathBuf> = OnceLock::new();

fn scratch_dir() -> &'static Path {
    SCRATCH
        .get_or_init(|| {
            let dir = std::env::temp_dir().join(format!("tonic-phase1b-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("create scratch dir");
            dir
        })
        .as_path()
}

fn run(cmd: &mut Command) {
    let out = cmd.output().expect("spawn clang");
    assert!(
        out.status.success(),
        "command failed: {:?}\nstdout:\n{}\nstderr:\n{}",
        cmd,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

fn compile_fake_library(dir: &Path, soname: &str, symbols: &str) {
    let src = dir.join(format!("{soname}.c"));
    let stub = format!("/* fake link stub for {soname} */\n{symbols}\n");
    std::fs::write(&src, stub).expect("write stub source");
    let out = dir.join(soname);
    let mut cmd = Command::new("clang");
    cmd.arg("-shared")
        .arg("-fPIC")
        .arg("-nostdlib")
        .arg(format!("-Wl,-soname,{soname}"))
        .arg("-o")
        .arg(&out)
        .arg(&src);
    run(&mut cmd);
}

fn synthetic_apk(dir: &Path) -> PathBuf {
    let lib_dir = dir.join("fake-libs");
    std::fs::create_dir_all(&lib_dir).expect("fake lib dir");
    compile_fake_library(
        &lib_dir,
        "libandroid.so",
        "int ANativeWindow_getWidth(void* w){(void)w;return 0;}\n\
         void* AAssetManager_open(void* m,const char* n,int f){(void)m;(void)n;(void)f;return 0;}\n\
         int AAsset_getLength(void* a){(void)a;return 0;}\n",
    );
    compile_fake_library(
        &lib_dir,
        "libEGL.so",
        "void* eglGetDisplay(void* d){(void)d;return 0;}\n",
    );
    compile_fake_library(
        &lib_dir,
        "libaaudio.so",
        "int AAudio_createStreamBuilder(void** b){(void)b;return -1;}\n",
    );

    let probe_src = dir.join("probe.c");
    std::fs::write(
        &probe_src,
        r#"
typedef int jint;
typedef struct JavaVM JavaVM;

extern int ANativeWindow_getWidth(void* window);
extern void* AAssetManager_open(void* manager, const char* name, int mode);
extern int AAsset_getLength(void* asset);
extern void* eglGetDisplay(void* display_id);
extern int AAudio_createStreamBuilder(void** builder);

__attribute__((visibility("default")))
jint JNI_OnLoad(JavaVM* vm, void* reserved) {
    (void)vm;
    (void)reserved;
    return 0x00010006;
}

__attribute__((visibility("default")))
int tonic_probe_symbols(void* manager, void* window) {
    int width = ANativeWindow_getWidth(window);
    void* asset = AAssetManager_open(manager, "hello.txt", 0);
    int length = asset ? AAsset_getLength(asset) : -1;
    void* display = eglGetDisplay((void*)0);
    void* builder = (void*)0;
    int rc = AAudio_createStreamBuilder(&builder);
    return (width == 1280 && length == 5 && display != (void*)0 && rc == 0 &&
            builder != (void*)0)
               ? 1
               : 0;
}
"#,
    )
    .expect("write probe source");

    let probe_so = dir.join("libtonic_probe.so");
    let mut cmd = Command::new("clang");
    cmd.arg("-shared")
        .arg("-fPIC")
        .arg("-nostdlib")
        .arg("-Wl,-soname,libtonic_probe.so")
        .arg(format!("-L{}", lib_dir.display()))
        .arg("-Wl,--no-as-needed")
        .arg("-landroid")
        .arg("-lEGL")
        .arg("-laaudio")
        .arg("-o")
        .arg(&probe_so)
        .arg(&probe_src);
    run(&mut cmd);

    let apk_path = dir.join("base.apk");
    let file = File::create(&apk_path).expect("create apk");
    let mut zip = zip::ZipWriter::new(file);
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .unix_permissions(0o644);
    zip.start_file(apk::LIBRARY_IN_APK, opts)
        .expect("start lib entry");
    let mut so_bytes = Vec::new();
    File::open(&probe_so)
        .expect("open probe so")
        .read_to_end(&mut so_bytes)
        .expect("read probe so");
    zip.write_all(&so_bytes).expect("write lib entry");
    zip.start_file("assets/hello.txt", opts)
        .expect("start asset entry");
    zip.write_all(b"hello").expect("write asset entry");
    zip.finish().expect("finish apk");
    apk_path
}

#[test]
fn synthetic_elf_in_synthetic_apk_boots_through_bionic_and_headless_adapters() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let dir = scratch_dir();

    // Build the synthetic APK.
    let apk_path = synthetic_apk(dir);
    let summary = apk::inspect(&apk_path, Limits::default()).expect("apk passes guards");
    assert_eq!(summary.entries, 2);

    // Hostile path/symlink guards remain active.
    assert!(apk::validate_entry_path("../../etc/passwd").is_err());
    assert!(apk::validate_entry_path("/etc/passwd").is_err());
    assert!(apk::validate_entry_path("lib/x86_64/libroblox.so").is_ok());
    let wrong_abi = if apk::HOST_ABI == "x86_64" {
        "arm64-v8a"
    } else {
        "x86_64"
    };
    assert!(matches!(
        apk::extract_versioned(&apk_path, wrong_abi, "test", &dir.join("wrong")),
        Err(apk::Refusal::WrongAbi { .. })
    ));

    // Unsigned synthetic APK is refused by signature verification.
    assert!(matches!(
        tonic_runtime::apk_signature::verify(&apk_path),
        Err(tonic_runtime::apk_signature::Refusal::NoSigningBlock)
            | Err(tonic_runtime::apk_signature::Refusal::NotAnArchive)
    ));

    // Versioned (arch, version) cache extraction.
    let cache_root = dir.join("cache");
    let version = "0.0.1-synthetic";
    let extracted =
        apk::extract_versioned(&apk_path, apk::HOST_ABI, version, &cache_root).expect("extract");
    assert_eq!(
        extracted,
        cache_root
            .join(apk::HOST_ABI)
            .join(version)
            .join("libroblox.so")
    );
    assert_eq!(
        apk::cache::recorded_version(extracted.parent().unwrap()).as_deref(),
        Some(version)
    );
    let so_bytes = std::fs::read(&extracted).expect("read extracted so");
    assert_eq!(&so_bytes[..4], b"\x7fELF");

    // Inspect `.dynsym` through elf.rs, including the raw-reader path.
    let imports = tonic_runtime::elf::undefined_symbols(&extracted).expect("imports");
    for needed in [
        "ANativeWindow_getWidth",
        "AAssetManager_open",
        "AAsset_getLength",
        "eglGetDisplay",
        "AAudio_createStreamBuilder",
    ] {
        assert!(
            imports.contains_key(needed),
            "{needed} missing: {imports:?}"
        );
    }
    let mut cursor = Cursor::new(&so_bytes);
    assert_eq!(
        tonic_runtime::elf::read_imports(&mut cursor).expect("read_imports"),
        imports
    );
    let exports = tonic_runtime::elf::defined_symbols(&extracted).expect("exports");
    assert!(exports.contains("JNI_OnLoad"));
    assert!(exports.contains("tonic_probe_symbols"));

    // Build and verify the symbol table routing required by Phase 1B.
    let table = tonic_runtime::symtab::build(false, &imports);
    for symbol in [
        "ANativeWindow_getWidth",
        "AAssetManager_open",
        "AAsset_getLength",
        "eglGetDisplay",
        "AAudio_createStreamBuilder",
    ] {
        assert!(
            !table.unprovidable.iter().any(|u| u.symbol == symbol),
            "{symbol} must resolve, unprovidable={:?}",
            table
                .unprovidable
                .iter()
                .map(|u| &u.symbol)
                .collect::<Vec<_>>()
        );
    }
    let find = |library: &str, symbol: &str| {
        table
            .libraries
            .get(library)
            .and_then(|entries| entries.iter().find(|e| e.symbol == symbol))
            .unwrap_or_else(|| panic!("{symbol} not under {library}"))
    };
    assert_eq!(
        find("libEGL.so", "eglGetDisplay").source,
        tonic_runtime::symtab::Source::Tonic
    );
    assert_eq!(
        find("libandroid.so", "ANativeWindow_getWidth").source,
        tonic_runtime::symtab::Source::Tonic
    );
    assert_eq!(
        find("libandroid.so", "AAssetManager_open").source,
        tonic_runtime::symtab::Source::Tonic
    );
    assert_eq!(
        find("libaaudio.so", "AAudio_createStreamBuilder").source,
        tonic_runtime::symtab::Source::Tonic
    );
    assert!(!table.libraries.contains_key("libvulkan.so"));
    assert!(!table.libraries.contains_key("libvulkan.so.1"));

    // Register all virtual libraries, set the search path, load and relocate.
    tonic_linker_sys::init_linker();
    for (name, entries) in &table.libraries {
        let symbols: Vec<(String, *mut c_void)> = entries
            .iter()
            .map(|e| (e.symbol.to_string(), e.address))
            .collect();
        tonic_linker_sys::register(name, &symbols)
            .unwrap_or_else(|e| panic!("register {name}: {e}"));
    }
    tonic_linker_sys::set_library_path(&extracted.parent().unwrap().display().to_string())
        .expect("library path");
    let lib =
        tonic_linker_sys::dlopen(&extracted.display().to_string(), tonic_linker_sys::RTLD_NOW)
            .expect("dlopen synthetic .so");

    // JNI_OnLoad gets the process JavaVM (which also registered the adapted
    // Cordial Android/GameActivity classes on VM creation).
    assert!(tonic_linker_sys::ensure_jni_vm_ready());
    let onload = lib.symbol("JNI_OnLoad").expect("JNI_OnLoad symbol");
    // SAFETY: `onload` is the resolved JNI_OnLoad from the loaded synthetic ELF.
    let jni_version = unsafe { tonic_linker_sys::jni_call_onload(onload) }.expect("JNI_OnLoad");
    assert_eq!(jni_version, 0x00010006);

    // Configure the headless asset manager and virtual GameActivity window.
    tonic_runtime::android::asset::set_apk(&apk_path).expect("asset manager apk");
    assert!(tonic_runtime::android::looper::prepare_for_current_thread());
    tonic_runtime::window::reset_virtual_window();
    let win = tonic_runtime::window::VirtualWindow::start_default().expect("virtual window");
    assert_eq!(win.snapshot().width, 1280);

    // Call the synthetic export; it invokes ANativeWindow_getWidth,
    // AAssetManager_open, eglGetDisplay and AAudio_createStreamBuilder.
    let probe = lib.symbol("tonic_probe_symbols").expect("probe symbol");
    // SAFETY: resolved export matches `int(void*, void*)` from probe.c.
    let probe_fn: unsafe extern "C" fn(*mut c_void, *mut c_void) -> i32 =
        unsafe { std::mem::transmute(probe) };
    // SAFETY: null manager is ignored by Tonic's process-wide asset manager;
    // the window token is the live virtual GameActivity handle.
    let ok = unsafe { probe_fn(std::ptr::null_mut(), win.handle() as *mut c_void) };
    assert_eq!(
        ok, 1,
        "synthetic .so failed one of the headless adapter calls"
    );

    // Explicitly exercise the C asset entry point too.
    assert_eq!(
        tonic_runtime::android::asset::probe("hello.txt").expect("asset probe"),
        5
    );
}
