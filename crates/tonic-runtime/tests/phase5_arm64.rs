#![allow(unsafe_code)]
#![cfg(all(target_arch = "aarch64", target_os = "linux"))]
//! Phase 5 arm64 parity tests.
//!
//! Runs only on aarch64 Linux. Compiles real aarch64 shared objects with
//! clang and loads them through Tonic's ported bionic linker: relative,
//! absolute, GOT/PLT and IRELATIVE relocations in a RELA fixture, packed RELR
//! in an lld-linked fixture (Ubuntu 24.04's GNU ld predates aarch64 DT_RELR);
//! TLSDESC, TLS_TPREL64 (initial-exec), and traditional DTPMOD/DTPREL TLS; and
//! the shared TPIDR_EL0 slot-5 stack canary.

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Mutex, OnceLock};

static SERIAL: Mutex<()> = Mutex::new(());
static SCRATCH: OnceLock<PathBuf> = OnceLock::new();

const DEP_DATA_INITIAL: i32 = 17;

#[used]
static DEP_DATA: AtomicI32 = AtomicI32::new(DEP_DATA_INITIAL);

extern "C" fn tonic_dep_fn(x: i32) -> i32 {
    x + 100
}

fn scratch_dir() -> &'static Path {
    SCRATCH
        .get_or_init(|| {
            let dir = std::env::temp_dir().join(format!("tonic-phase5-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("create phase5 scratch dir");
            dir
        })
        .as_path()
}

fn run(cmd: &mut Command) {
    let out = cmd.output().expect("spawn clang/readelf");
    assert!(
        out.status.success(),
        "command failed: {cmd:?}\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

fn write_source(dir: &Path, name: &str, source: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, source).expect("write guest source");
    path
}

fn readelf_relocs(path: &Path) -> String {
    let out = Command::new("readelf")
        .args(["-rW"])
        .arg(path)
        .output()
        .expect("spawn readelf");
    assert!(
        out.status.success(),
        "readelf failed for {}: {}",
        path.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn readelf_program_headers(path: &Path) -> String {
    let out = Command::new("readelf")
        .args(["-lW"])
        .arg(path)
        .output()
        .expect("spawn readelf");
    assert!(
        out.status.success(),
        "readelf failed for {}: {}",
        path.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn pt_tls_alignment(path: &Path) -> u64 {
    let text = readelf_program_headers(path);
    let mut tokens: Vec<&str> = Vec::new();
    let mut collecting = false;
    for line in text.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.first() == Some(&"TLS") {
            collecting = true;
        }
        if collecting {
            tokens.extend(fields);
            if tokens.len() >= 8 {
                break;
            }
        }
    }
    assert!(tokens.len() >= 8, "no PT_TLS in readelf -lW:\n{text}");
    // Type Offset VirtAddr PhysAddr FileSiz MemSiz Flg Align
    let align = tokens[7];
    u64::from_str_radix(align.trim_start_matches("0x"), 16)
        .unwrap_or_else(|_| panic!("bad PT_TLS alignment {align:?}:\n{text}"))
}

fn compile_shared(dir: &Path, source: &Path, out: &Path, extra: &[&str]) {
    let mut cmd = Command::new("clang");
    cmd.current_dir(dir)
        .arg("-shared")
        .arg("-fPIC")
        .arg("-nostdlib")
        .arg("-fno-stack-protector")
        .arg("-o")
        .arg(out)
        .arg(source)
        .args(extra);
    run(&mut cmd);
}

fn read_slot5() -> u64 {
    let tp: usize;
    // SAFETY: reading TPIDR_EL0 and the thread's TCB word at +40 is valid for
    // the lifetime of the calling thread; glibc keeps stack_guard there on
    // aarch64 and bionic uses the same slot 5 offset.
    unsafe {
        std::arch::asm!("mrs {tp}, tpidr_el0", tp = out(reg) tp, options(nostack, preserves_flags));
        std::ptr::read_volatile((tp + 5 * std::mem::size_of::<usize>()) as *const usize) as u64
    }
}

#[test]
fn aarch64_elf_relocations_tls_and_canary_round_trip() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let dir = scratch_dir();

    // Controlled virtual dependency for GLOB_DAT / JUMP_SLOT / ABS64.
    let dep_src = write_source(
        dir,
        "tonic_dep.c",
        r#"
int tonic_dep_fn(int x) { return x; }
int tonic_dep_data = 0;
"#,
    );
    let dep_so = dir.join("libtonic_dep.so");
    compile_shared(dir, &dep_src, &dep_so, &["-Wl,-soname,libtonic_dep.so"]);

    // Stub libc only for the DT_NEEDED soname; symbol lookup is answered by
    // Tonic's registered virtual libc.so table.
    let libc_stub_src = write_source(
        dir,
        "libc_stub.c",
        r#"
void* __tls_get_addr(void* p) { (void)p; return 0; }
"#,
    );
    let libc_stub = dir.join("libc.so");
    compile_shared(dir, &libc_stub_src, &libc_stub, &["-Wl,-soname,libc.so"]);

    let relocs_src = write_source(
        dir,
        "relocs.c",
        r#"
extern int tonic_dep_fn(int);
extern int tonic_dep_data;
extern unsigned long __stack_chk_guard;

__asm__(
    ".data\n"
    ".p2align 3\n"
    ".globl tonic_abs64_slot\n"
    "tonic_abs64_slot:\n"
    ".xword tonic_dep_fn\n"
);
extern long tonic_abs64_slot;

static int tonic_local_value = 41;
int* tonic_relative_ptr = &tonic_local_value;

int tonic_jump_and_glob(int x) { return tonic_dep_fn(x) + tonic_dep_data; }
long tonic_read_abs64(void) { return tonic_abs64_slot; }
int tonic_read_relative(void) { return *tonic_relative_ptr; }

static int tonic_ifunc_impl(int x) { return x * 3 + 1; }
static void* tonic_ifunc_resolver(void) { return (void*)&tonic_ifunc_impl; }
__attribute__((ifunc("tonic_ifunc_resolver"), visibility("hidden")))
int tonic_ifunc_hidden(int x);
typedef int (*tonic_ifunc_fn)(int);
static tonic_ifunc_fn tonic_ifunc_slot = tonic_ifunc_hidden;
int tonic_call_ifunc(int x) { return tonic_ifunc_slot(x); }

unsigned long tonic_read_imported_guard(void) { return __stack_chk_guard; }
unsigned long tonic_read_tls_canary(void) {
    unsigned long tp;
    __asm__ volatile("mrs %0, tpidr_el0" : "=r"(tp));
    return *(volatile unsigned long*)(tp + 40);
}
"#,
    );
    let relocs_so = dir.join("libtonic_arm64_relocs.so");
    let mut cmd = Command::new("clang");
    cmd.current_dir(dir)
        .arg("-shared")
        .arg("-fPIC")
        .arg("-nostdlib")
        .arg("-fno-stack-protector")
        .arg("-Wl,-soname,libtonic_arm64_relocs.so")
        .arg("-o")
        .arg(&relocs_so)
        .arg(&relocs_src)
        .arg("-L")
        .arg(dir)
        .arg("-Wl,--no-as-needed")
        .arg("-ltonic_dep")
        .arg(&libc_stub);
    run(&mut cmd);

    let relocs_text = readelf_relocs(&relocs_so);
    for wanted in [
        "R_AARCH64_RELATIVE",
        "R_AARCH64_ABS64",
        "R_AARCH64_GLOB_DAT",
        "R_AARCH64_JUMP_SLOT",
        "R_AARCH64_IRELATIVE",
    ] {
        assert!(
            relocs_text.contains(wanted),
            "{wanted} missing from relocs fixture:\n{relocs_text}"
        );
    }
    let relocs_bytes = std::fs::read(&relocs_so).expect("read relocs so");
    let info = tonic_linker_sys::inspect_elf(&relocs_bytes).expect("valid aarch64 ELF");
    assert_eq!(info.machine, 183, "EM_AARCH64");
    assert_eq!(info.elf_type, 3, "ET_DYN");

    // Ubuntu 24.04 ships binutils 2.42, whose aarch64 GNU ld support for
    // DT_RELR only landed in 2.43, so link the RELR fixture with lld.
    let relr_src = write_source(
        dir,
        "relr.c",
        r#"
static int tonic_relr_values[4] = {43, 47, 53, 59};
int* tonic_relr_ptrs[4] = {
    &tonic_relr_values[0],
    &tonic_relr_values[1],
    &tonic_relr_values[2],
    &tonic_relr_values[3],
};
int tonic_relr_sum(void) {
    return *tonic_relr_ptrs[0] + *tonic_relr_ptrs[1] +
           *tonic_relr_ptrs[2] + *tonic_relr_ptrs[3];
}
"#,
    );
    let relr_so = dir.join("libtonic_arm64_relr.so");
    let mut cmd = Command::new("clang");
    cmd.current_dir(dir)
        .arg("-shared")
        .arg("-fPIC")
        .arg("-nostdlib")
        .arg("-fno-stack-protector")
        .arg("-fuse-ld=lld")
        .arg("-Wl,-soname,libtonic_arm64_relr.so")
        .arg("-Wl,-z,pack-relative-relocs")
        .arg("-o")
        .arg(&relr_so)
        .arg(&relr_src);
    run(&mut cmd);
    let relr_bytes = std::fs::read(&relr_so).expect("read relr so");
    let relr_info = tonic_linker_sys::inspect_elf(&relr_bytes).expect("valid aarch64 RELR ELF");
    assert_eq!(relr_info.machine, 183, "EM_AARCH64");
    assert_eq!(relr_info.elf_type, 3, "ET_DYN");
    assert_eq!(
        relr_info.has_relr, 1,
        "DT_RELR dynamic tag expected in lld-linked fixture"
    );

    let tls_desc_src = write_source(
        dir,
        "tls_desc.c",
        r#"
__thread int tonic_tls_desc_var = 7;
int tonic_tls_desc_bump(int delta) {
    tonic_tls_desc_var += delta;
    return tonic_tls_desc_var;
}
int* tonic_tls_desc_addr(void) { return &tonic_tls_desc_var; }

__attribute__((noinline)) int tonic_tls_desc_read_slow(void) {
    return tonic_tls_desc_var;
}

// Set NZCV, enter the TLSDESC accessor through its slow path (this thread's
// per-module flag is still zero), then read NZCV back before doing anything
// that could alter flags. Also returns the loaded TLS value via value_out.
unsigned long tonic_tls_desc_flags_probe(unsigned long wanted_nzcv, int* value_out) {
    unsigned long flags;
    unsigned long value;
    __asm__ volatile(
        "msr nzcv, %2\n"
        "blr %3\n"
        "mrs %0, nzcv\n"
        "mov %1, x0\n"
        : "=&r"(flags), "=&r"(value)
        : "r"(wanted_nzcv), "r"(&tonic_tls_desc_read_slow)
        : "cc", "memory",
          "x0", "x1", "x2", "x3", "x4", "x5", "x6", "x7", "x8", "x9",
          "x10", "x11", "x12", "x13", "x14", "x15", "x16", "x17", "x18", "x30");
    *value_out = (int)value;
    return flags;
}
"#,
    );
    let tls_desc_so = dir.join("libtonic_tls_desc.so");
    compile_shared(
        dir,
        &tls_desc_src,
        &tls_desc_so,
        &[
            "-Wl,-soname,libtonic_tls_desc.so",
            "-ftls-model=global-dynamic",
        ],
    );
    let desc_text = readelf_relocs(&tls_desc_so);
    assert!(
        desc_text.contains("R_AARCH64_TLSDESC"),
        "TLSDESC relocation missing:\n{desc_text}"
    );

    let tls_ie_src = write_source(
        dir,
        "tls_ie.c",
        r#"
__thread int tonic_tls_ie_var = 11;
int tonic_tls_ie_bump(int delta) {
    tonic_tls_ie_var += delta;
    return tonic_tls_ie_var;
}
int* tonic_tls_ie_addr(void) { return &tonic_tls_ie_var; }
"#,
    );
    let tls_ie_so = dir.join("libtonic_tls_ie.so");
    compile_shared(
        dir,
        &tls_ie_src,
        &tls_ie_so,
        &["-Wl,-soname,libtonic_tls_ie.so", "-ftls-model=initial-exec"],
    );
    let ie_text = readelf_relocs(&tls_ie_so);
    assert!(
        ie_text.contains("R_AARCH64_TLS_TPREL64"),
        "TLS_TPREL64 relocation missing:\n{ie_text}"
    );

    let tls_gnu_src = write_source(
        dir,
        "tls_gnu.c",
        r#"
__thread int tonic_tls_gnu_var = 19;
int tonic_tls_gnu_bump(int delta) {
    tonic_tls_gnu_var += delta;
    return tonic_tls_gnu_var;
}
int* tonic_tls_gnu_addr(void) { return &tonic_tls_gnu_var; }
"#,
    );
    let tls_gnu_so = dir.join("libtonic_tls_gnu.so");
    // Clang on aarch64 always emits TLSDESC and rejects `-mtls-dialect`; GCC's
    // `-mtls-dialect=trad` is what produces the classic DTPMOD/DTPREL GOT pair
    // and `__tls_get_addr` call sequence.
    let mut cmd = Command::new("gcc");
    cmd.current_dir(dir)
        .arg("-shared")
        .arg("-fPIC")
        .arg("-nostdlib")
        .arg("-fno-stack-protector")
        .arg("-ftls-model=global-dynamic")
        .arg("-mtls-dialect=trad")
        .arg("-Wl,-soname,libtonic_tls_gnu.so")
        .arg("-o")
        .arg(&tls_gnu_so)
        .arg(&tls_gnu_src)
        .arg("-Wl,--no-as-needed")
        .arg(&libc_stub);
    run(&mut cmd);
    let gnu_text = readelf_relocs(&tls_gnu_so);
    for wanted in ["R_AARCH64_TLS_DTPMOD64", "R_AARCH64_TLS_DTPREL64"] {
        assert!(gnu_text.contains(wanted), "{wanted} missing:\n{gnu_text}");
    }

    // Build the Tonic symbol table, initialize the linker, and register the
    // virtual libraries exactly as the runtime does before dlopen.
    tonic_linker_sys::init_linker();
    let table = tonic_runtime::symtab::build(false, &Default::default());
    for (name, entries) in &table.libraries {
        let symbols: Vec<(String, *mut c_void)> = entries
            .iter()
            .map(|entry| (entry.symbol.to_string(), entry.address))
            .collect();
        tonic_linker_sys::register(name, &symbols)
            .unwrap_or_else(|e| panic!("register {name}: {e}"));
    }
    let dep_fn_ptr = tonic_dep_fn as *const () as *mut c_void;
    let dep_data_ptr = std::ptr::addr_of!(DEP_DATA) as *mut c_void;
    tonic_linker_sys::register(
        "libtonic_dep.so",
        &[
            ("tonic_dep_fn".to_string(), dep_fn_ptr),
            ("tonic_dep_data".to_string(), dep_data_ptr),
        ],
    )
    .expect("register libtonic_dep.so");
    tonic_linker_sys::set_library_path(&dir.display().to_string()).expect("set linker search path");

    let guard_entry = table
        .libraries
        .get("libc.so")
        .and_then(|entries| entries.iter().find(|e| e.symbol == "__stack_chk_guard"))
        .expect("__stack_chk_guard override registered");
    assert!(!guard_entry.address.is_null());

    // symtab::build -> data_overrides mirrors glibc's global stack canary
    // into bionic's TP+40 slot (slot 5) for this thread.
    let host_guard = read_slot5();
    assert_ne!(
        host_guard, 0,
        "bionic stack canary slot 5 must be populated"
    );
    assert_eq!(
        tonic_runtime::bionic::stack_chk_guard(),
        host_guard,
        "Tonic's canary value must equal TPIDR_EL0 slot 5"
    );
    let exported_guard = guard_entry.address as *const usize;
    // SAFETY: the override points at Tonic's stable AtomicUsize stack guard.
    assert_eq!(unsafe { std::ptr::read(exported_guard) } as u64, host_guard);

    extern "C" {
        fn cordial_host_once_probe() -> usize;
    }
    assert_eq!(
        // SAFETY: calls std::call_once on a no-op and reads the calling
        // thread's TP+40 word, proving host libstdc++ TLS no longer aliases
        // bionic slot 5.
        unsafe { cordial_host_once_probe() } as u64,
        host_guard,
        "std::call_once must not clobber bionic slot 5"
    );

    let thread_guard = std::thread::spawn(read_slot5).join().unwrap();
    assert_eq!(
        thread_guard, host_guard,
        "host threads created through wrapped pthread_create must get bionic slot 5"
    );

    let relocs =
        tonic_linker_sys::dlopen(&relocs_so.display().to_string(), tonic_linker_sys::RTLD_NOW)
            .expect("dlopen relocs fixture");
    let jump_and_glob = relocs.symbol("tonic_jump_and_glob").expect("jump_and_glob");
    // SAFETY: guest export has signature int(int).
    let jump_and_glob: extern "C" fn(i32) -> i32 = unsafe { std::mem::transmute(jump_and_glob) };
    assert_eq!(
        jump_and_glob(5),
        tonic_dep_fn(5) + DEP_DATA.load(Ordering::Relaxed)
    );
    assert_eq!(DEP_DATA.load(Ordering::Relaxed), DEP_DATA_INITIAL);

    let read_abs64 = relocs.symbol("tonic_read_abs64").expect("read_abs64");
    // SAFETY: guest export returns a relocated pointer-sized value.
    let read_abs64: extern "C" fn() -> i64 = unsafe { std::mem::transmute(read_abs64) };
    assert_eq!(read_abs64() as usize, dep_fn_ptr as usize);

    let read_relative = relocs.symbol("tonic_read_relative").expect("read_relative");
    // SAFETY: guest export has signature int(void).
    let read_relative: extern "C" fn() -> i32 = unsafe { std::mem::transmute(read_relative) };
    assert_eq!(read_relative(), 41);

    let call_ifunc = relocs.symbol("tonic_call_ifunc").expect("call_ifunc");
    // SAFETY: guest export has signature int(int).
    let call_ifunc: extern "C" fn(i32) -> i32 = unsafe { std::mem::transmute(call_ifunc) };
    assert_eq!(call_ifunc(5), 16);

    let relr_lib =
        tonic_linker_sys::dlopen(&relr_so.display().to_string(), tonic_linker_sys::RTLD_NOW)
            .expect("dlopen RELR fixture");
    let relr_sum = relr_lib.symbol("tonic_relr_sum").expect("relr_sum");
    // SAFETY: guest export has signature int(void).
    let relr_sum: extern "C" fn() -> i32 = unsafe { std::mem::transmute(relr_sum) };
    assert_eq!(
        relr_sum(),
        43 + 47 + 53 + 59,
        "packed RELR addresses applied"
    );

    let read_imported_guard = relocs
        .symbol("tonic_read_imported_guard")
        .expect("read_imported_guard");
    // SAFETY: guest export returns unsigned long.
    let read_imported_guard: extern "C" fn() -> u64 =
        unsafe { std::mem::transmute(read_imported_guard) };
    assert_eq!(read_imported_guard(), host_guard);

    let read_tls_canary = relocs
        .symbol("tonic_read_tls_canary")
        .expect("read_tls_canary");
    // SAFETY: guest export returns unsigned long.
    let read_tls_canary: extern "C" fn() -> u64 = unsafe { std::mem::transmute(read_tls_canary) };
    assert_eq!(read_tls_canary(), host_guard);

    // ---- TLS descriptors (global-dynamic, lazy per-thread init) ----
    // Spawn the worker before loading the module: its per-module flag is still
    // zero when it first runs the TLSDESC accessor, so that call must take the
    // resolver's slow path (which saves/restores NZCV and x18).
    let (desc_worker_tx, desc_worker_rx) =
        std::sync::mpsc::channel::<(usize, usize, usize, usize)>();
    let desc_worker = std::thread::spawn(move || {
        let (probe_addr, bump_addr, addr_addr, main_addr) =
            desc_worker_rx.recv().expect("worker job");
        // SAFETY: transmuting the resolved guest function pointers, which
        // remain live for the process lifetime.
        let probe: extern "C" fn(u64, *mut i32) -> u64 = unsafe { std::mem::transmute(probe_addr) };
        // SAFETY: as above.
        let bump: extern "C" fn(i32) -> i32 = unsafe { std::mem::transmute(bump_addr) };
        // SAFETY: as above.
        let addr: extern "C" fn() -> *mut i32 = unsafe { std::mem::transmute(addr_addr) };
        let mut value = -1;
        let flags = probe(0x9000_0000, &mut value);
        assert_eq!(flags, 0x9000_0000, "TLSDESC slow path must preserve NZCV");
        assert_eq!(value, 7, "lazy TLSDESC init copied the template per thread");
        assert_eq!(bump(0), 7);
        assert_eq!(bump(5), 12);
        assert_ne!(addr() as usize, main_addr, "each thread gets its own block");
    });

    let desc_lib = tonic_linker_sys::dlopen(
        &tls_desc_so.display().to_string(),
        tonic_linker_sys::RTLD_NOW,
    )
    .expect("dlopen tlsdesc fixture");
    let desc_bump = desc_lib.symbol("tonic_tls_desc_bump").expect("desc_bump");
    // SAFETY: guest export has signature int(int).
    let desc_bump: extern "C" fn(i32) -> i32 = unsafe { std::mem::transmute(desc_bump) };
    let desc_addr = desc_lib.symbol("tonic_tls_desc_addr").expect("desc_addr");
    // SAFETY: guest export returns int* into its TLS block.
    let desc_addr: extern "C" fn() -> *mut i32 = unsafe { std::mem::transmute(desc_addr) };
    let desc_probe = desc_lib
        .symbol("tonic_tls_desc_flags_probe")
        .expect("flags_probe");
    assert_eq!(desc_bump(1), 8);
    let main_desc_addr = desc_addr() as usize;
    assert_ne!(main_desc_addr, 0);
    let sym_tls = desc_lib
        .symbol("tonic_tls_desc_var")
        .expect("dlsym TLS symbol returns current thread address");
    assert_eq!(sym_tls as usize, main_desc_addr);

    desc_worker_tx
        .send((
            desc_probe as usize,
            desc_bump as usize,
            desc_addr as usize,
            main_desc_addr,
        ))
        .expect("send TLSDESC worker job");
    desc_worker.join().unwrap();
    assert_eq!(
        desc_bump(0),
        8,
        "main thread TLS is isolated from the worker"
    );

    // ---- initial-exec TLS_TPREL64 ----
    let ie_lib =
        tonic_linker_sys::dlopen(&tls_ie_so.display().to_string(), tonic_linker_sys::RTLD_NOW)
            .expect("dlopen TPREL fixture");
    let ie_bump = ie_lib.symbol("tonic_tls_ie_bump").expect("ie_bump");
    // SAFETY: guest export has signature int(int).
    let ie_bump: extern "C" fn(i32) -> i32 = unsafe { std::mem::transmute(ie_bump) };
    let ie_addr = ie_lib.symbol("tonic_tls_ie_addr").expect("ie_addr");
    // SAFETY: guest export returns int* into its TLS block.
    let ie_addr: extern "C" fn() -> *mut i32 = unsafe { std::mem::transmute(ie_addr) };
    assert_eq!(ie_bump(2), 13);
    let main_ie_addr = ie_addr() as usize;
    let ie_bump_usize = ie_bump as *const () as usize;
    let ie_addr_usize = ie_addr as *const () as usize;
    std::thread::spawn(move || {
        // Host-created threads initialize the guest TLS reserve explicitly for
        // direct TPREL accesses; guest pthread_create does this in its trampoline.
        tonic_linker_sys::init_guest_tls_for_current_thread();
        // SAFETY: guest function pointers stay live and signatures match.
        let bump: extern "C" fn(i32) -> i32 = unsafe { std::mem::transmute(ie_bump_usize) };
        // SAFETY: as above.
        let addr: extern "C" fn() -> *mut i32 = unsafe { std::mem::transmute(ie_addr_usize) };
        assert_eq!(bump(0), 11, "IE TLS template initialized for worker");
        assert_eq!(bump(5), 16);
        assert_ne!(addr() as usize, main_ie_addr);
    })
    .join()
    .unwrap();
    assert_eq!(ie_bump(0), 13);

    // ---- traditional global-dynamic TLS via __tls_get_addr override ----
    let gnu_lib = tonic_linker_sys::dlopen(
        &tls_gnu_so.display().to_string(),
        tonic_linker_sys::RTLD_NOW,
    )
    .expect("dlopen DTPMOD fixture");
    let gnu_bump = gnu_lib.symbol("tonic_tls_gnu_bump").expect("gnu_bump");
    // SAFETY: guest export has signature int(int).
    let gnu_bump: extern "C" fn(i32) -> i32 = unsafe { std::mem::transmute(gnu_bump) };
    let gnu_addr = gnu_lib.symbol("tonic_tls_gnu_addr").expect("gnu_addr");
    // SAFETY: guest export returns int* into its TLS block.
    let gnu_addr: extern "C" fn() -> *mut i32 = unsafe { std::mem::transmute(gnu_addr) };
    assert_eq!(gnu_bump(1), 20);
    let main_gnu_addr = gnu_addr() as usize;
    let gnu_bump_usize = gnu_bump as *const () as usize;
    let gnu_addr_usize = gnu_addr as *const () as usize;
    std::thread::spawn(move || {
        // __tls_get_addr lazily initializes the worker block without explicit hooks.
        // SAFETY: guest function pointers stay live and signatures match.
        let bump: extern "C" fn(i32) -> i32 = unsafe { std::mem::transmute(gnu_bump_usize) };
        // SAFETY: as above.
        let addr: extern "C" fn() -> *mut i32 = unsafe { std::mem::transmute(gnu_addr_usize) };
        assert_eq!(bump(0), 19);
        assert_eq!(bump(4), 23);
        assert_ne!(addr() as usize, main_gnu_addr);
    })
    .join()
    .unwrap();
    assert_eq!(gnu_bump(0), 20);

    // ---- TLS alignment > 64-byte reserve alignment is refused cleanly ----
    let big_tls_src = write_source(
        dir,
        "big_tls.c",
        r#"
__thread _Alignas(128) int tonic_big_tls_var = 3;
"#,
    );
    let big_tls_so = dir.join("libtonic_big_tls.so");
    compile_shared(
        dir,
        &big_tls_src,
        &big_tls_so,
        &["-Wl,-soname,libtonic_big_tls.so"],
    );
    let big_tls_align = pt_tls_alignment(&big_tls_so);
    assert!(
        big_tls_align >= 0x80,
        "fixture PT_TLS alignment {big_tls_align:#x} must be >= 0x80"
    );
    let big_tls_err = tonic_linker_sys::dlopen(
        &big_tls_so.display().to_string(),
        tonic_linker_sys::RTLD_NOW,
    )
    .expect_err("TLS alignment > 64 must be refused by the host TLS reserve");
    assert!(
        big_tls_err.contains("alignment") && big_tls_err.contains("64"),
        "refusal should name the 64-byte max alignment, got: {big_tls_err}"
    );
}
