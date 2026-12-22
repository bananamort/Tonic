//! Builds the `{soname -> {symbol -> address}}` tables handed to the linker.
//!
//! Adapted from Cordial's `crates/cordial-runtime/src/symtab.rs`
//! (GPL-3.0-or-later), with Tonic's Phase 1B routing:
//!
//! * `libEGL.so` resolves to Tonic's surfaceless `native/egl_headless.cpp`
//!   exports (never the host's `libEGL.so.1`).
//! * `libGLESv2.so` resolves to the host Mesa `libGLESv2.so.2` (llvmpipe when
//!   `LIBGL_ALWAYS_SOFTWARE=1`).
//! * `libaaudio.so` and `libOpenSLES.so` resolve to Tonic's silent-null
//!   `native/aaudio.cpp` and `native/opensles.cpp`.
//! * `ANativeWindow_*` (and the rest of the Android API overrides) resolve to
//!   Tonic's `native/game_activity.cpp` and `android::overrides()`.
//! * `libvulkan.so` / `libvulkan.so.1` are deliberately withheld so the engine
//!   falls through to GLES3 on llvmpipe.
//!
//! Symbol resolution asks the object's ELF rather than trusting only the
//! checked-in TSV, so an ordinary libc/libm import added by a new engine build
//! still resolves from the host and a genuine gap is reported by name.

use std::collections::BTreeMap;
use std::ffi::{c_char, c_int, c_void, CString};

use crate::elf::Binding;
use crate::stubs::SYMBOLS;

/// Symbol prefix -> the Android library that provides it.
const ANDROID_PREFIXES: &[(&str, &str)] = &[
    ("AMedia", "libmediandk.so"),
    ("AMEDIA", "libmediandk.so"),
    ("AImage", "libmediandk.so"),
    ("AIMAGE", "libmediandk.so"),
    ("AndroidBitmap", "libjnigraphics.so"),
    ("__android_log", "liblog.so"),
    ("android_set_abort_message", "liblog.so"),
    ("android_get_device_api_level", "liblog.so"),
    ("ANative", "libandroid.so"),
    ("AAsset", "libandroid.so"),
    ("AInput", "libandroid.so"),
    ("AKey", "libandroid.so"),
    ("AMotion", "libandroid.so"),
    ("ALooper", "libandroid.so"),
    ("ASensor", "libandroid.so"),
    ("AChoreographer", "libandroid.so"),
    ("AConfiguration", "libandroid.so"),
    ("ATrace", "libandroid.so"),
    ("AHardwareBuffer", "libandroid.so"),
    ("ASharedMemory", "libandroid.so"),
    ("APerformanceHint", "libandroid.so"),
    ("AObb", "libandroid.so"),
    ("AStorageManager", "libandroid.so"),
    ("ASurface", "libandroid.so"),
    ("AFont", "libandroid.so"),
    ("ASystemFont", "libandroid.so"),
    ("AAudio", AAUDIO_LIBRARY_NAME),
    ("SL_IID_", OPENSLES_LIBRARY_NAME),
    ("slCreateEngine", OPENSLES_LIBRARY_NAME),
];

/// The soname FMOD's Android output looks for once
/// `org.fmod.FMOD.supportsAAudio()` has said yes.
pub const AAUDIO_LIBRARY_NAME: &str = "libaaudio.so";
/// The soname for Tonic's silent-null OpenSL ES sink.
pub const OPENSLES_LIBRARY_NAME: &str = "libOpenSLES.so";

/// ABI-compatible libc entry points that may be forwarded straight to the
/// host even when blanket `--host-libc` is off. Math symbols (`sin`, `pow`,
/// `fmod`, ...) intentionally stay out of this list: they resolve from host
/// `libm.so.6` via `host_libs`, and the self-check below requires every entry
/// here to be an actual `libc.so.6` export on both supported arches.
///
/// The full bionic-to-glibc surface is larger than this list, and blanket
/// `--host-libc` stays refused because types that really diverge (`struct
/// sigaction`, `sigset_t`, `sem_t`, `pthread_mutex_t`/`pthread_attr_t` on
/// aarch64, `struct termios`) would silently overrun. These are the LP64 calls
/// whose scalar/pointer/string arguments or shared layouts agree between
/// bionic (`third_party/mcpelauncher-linker/bionic/libc/include`) and Ubuntu
/// 24.04 glibc 2.39 on both x86_64 and aarch64. Entries are unmasked: none is
/// also in Tonic's override tables, the linker-provided `dl*` set, the
/// path-redirect, signal, semaphore, netdb or allocator shims, or legacy
/// stdio/FORTIFY wrappers. Keeping the list free of entries that only ordering
/// currently hides means removing or disabling an override can never silently
/// promote an ABI-divergent call to the host. On other architectures the list
/// is empty until the same per-type check is done.
///
/// Audited exclusions and aarch64 deltas (`cfg` below marks entries kept
/// x86_64-only):
/// * `tcgetattr`/`tcsetattr`: excluded on both `x86_64` and `aarch64`. Bionic's
///   `struct termios` is 36 bytes on both (NCCS 19, no `c_ispeed`/`c_ospeed`);
///   glibc 2.39's is 60 bytes on both (NCCS 32 plus the speed fields), so host
///   forwarding would write or read 24 bytes past the guest's buffer.
/// * `__fwrite_chk`: not exported by glibc 2.39 on either arch; it stays in
///   the TSV list and falls to a generated stub if ever imported.
/// * `pthread_atfork`, `pthread_attr_*`, `pthread_getattr_np`, and the five
///   `pthread_mutex_*` entry points: overridden on aarch64 in
///   `bionic/pthread.rs` for bionic's 40-byte mutex / 56-byte attr layouts.
///   `pthread_atfork` is also excluded on x86_64: glibc 2.39 exports only a
///   non-default `GLIBC_2.2.5` version, so `dlsym` does not resolve it and it
///   falls to the TSV stub instead.
///
/// Checked matching on aarch64: `struct stat` (128 B), `epoll_event` (16 B),
/// `dirent` (280 B, `d_name` at 19), `sysinfo` (112 B), `utsname` (390 B),
/// `passwd` (48 B), `msghdr` (56 B), `mmsghdr` (64 B), `sched_param` (4 B),
/// `tm` (56 B), `lconv` (96 B), `utimbuf`/`timeval` (16 B), `option` (32 B),
/// `flock` (32 B), `ldiv_t`/`in6_addr` (16 B), `mbstate_t` (8 B), `va_list`
/// (32 B), and `pthread_rwlock_t` (56 B; bionic aligns 4 vs glibc 8, but
/// `pthread_rwlock_init` uses only normal `q`/`x` zero stores within 56 B and
/// all rwlock atomics/exclusives are 32-bit), plus 8-byte
/// `pthread_mutexattr_t`/`pthread_condattr_t` (guest storage is at least as
/// large and aligned as glibc's). Variadic calls (`printf` family, `ioctl`,
/// `fcntl`, `prctl`, `syscall`, `syslog`) use the same AAPCS64/LP64 register
/// and `va_list` conventions; bionic's `ioctl` int request zero-extends to
/// glibc's unsigned long and `fcntl` shares the 32-byte `struct flock`.
///
/// `setjmp`/`longjmp` are mapped to glibc's `_setjmp`/`_longjmp` instead:
/// glibc's full `jmp_buf` is 312 bytes on aarch64 (200 on x86_64) against
/// bionic's 256 (88), while `_setjmp` writes only the 22-register set plus the
/// 4-byte mask flag (180 bytes on aarch64; 68 on x86_64), within bionic's
/// buffer; `_longjmp` reads only that prefix unless a mask was saved (never by
/// `_setjmp`). The host pair does not restore the signal mask bionic's
/// `setjmp` saves, so that difference is recorded here rather than hidden
/// behind the alias.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
const SAFE_HOST_LIBC: &[&str] = &[
    "_Exit",
    "__ctype_get_mb_cur_max",
    "__cxa_atexit",
    "__cxa_finalize",
    "__memcpy_chk",
    "__memmove_chk",
    "__memset_chk",
    "__open_2",
    "__read_chk",
    "__register_atfork",
    "__strcat_chk",
    "__strcpy_chk",
    "__strncpy_chk",
    "__vsnprintf_chk",
    "__vsprintf_chk",
    "_exit",
    "accept",
    "accept4",
    "arc4random_buf",
    "atof",
    "atoi",
    "atol",
    "atoll",
    "bind",
    "bsearch",
    "btowc",
    "clearerr",
    "clock",
    "clock_gettime",
    "close",
    "closedir",
    "closelog",
    "connect",
    "daylight",
    "difftime",
    "environ",
    "epoll_create",
    "epoll_create1",
    "epoll_ctl",
    "epoll_wait",
    "eventfd",
    "exit",
    "fchmod",
    "fchown",
    "fcntl",
    "fdopen",
    "feof",
    "ferror",
    "fgets",
    "fileno",
    "finitef",
    "fputc",
    "fputwc",
    "freelocale",
    "frexp",
    "frexpf",
    "fscanf",
    "fseeko",
    "fstat",
    "fsync",
    "ftello",
    "ftruncate",
    "gai_strerror",
    "getauxval",
    "getc",
    "getentropy",
    "getenv",
    "geteuid",
    "getgid",
    "gethostname",
    "getnameinfo",
    "getopt_long",
    "getpagesize",
    "getpeername",
    "getpid",
    "getppid",
    "getpriority",
    "getpwuid_r",
    "getsockname",
    "getsockopt",
    "gettid",
    "gettimeofday",
    "getuid",
    "getwc",
    "gmtime",
    "gmtime_r",
    "if_indextoname",
    "if_nametoindex",
    "in6addr_any",
    "in6addr_loopback",
    "inet_ntop",
    "inet_pton",
    "ioctl",
    "isspace",
    "iswalpha_l",
    "iswblank_l",
    "iswcntrl_l",
    "iswdigit_l",
    "iswlower_l",
    "iswprint_l",
    "iswpunct_l",
    "iswspace_l",
    "iswupper_l",
    "iswxdigit_l",
    "ldexp",
    "ldexpf",
    "ldiv",
    "listen",
    "localeconv",
    "localtime",
    "localtime_r",
    "lseek",
    "madvise",
    "mbrlen",
    "mbrtowc",
    "mbsnrtowcs",
    "mbsrtowcs",
    "mbtowc",
    "memchr",
    "memcmp",
    "memcpy",
    "memmove",
    "memrchr",
    "memset",
    "mkdir",
    "mktime",
    "mlock",
    "mmap",
    "modf",
    "modff",
    "mprotect",
    "mremap",
    "msync",
    "munmap",
    "nanosleep",
    "newlocale",
    "openlog",
    "optarg",
    "optind",
    "pipe",
    "poll",
    "posix_fallocate",
    "prctl",
    "pread",
    "pread64",
    "printf",
    // aarch64 overrides these in bionic/pthread.rs (bionic mutex/attr sizes).
    #[cfg(target_arch = "x86_64")]
    "pthread_attr_destroy",
    #[cfg(target_arch = "x86_64")]
    "pthread_attr_getstack",
    #[cfg(target_arch = "x86_64")]
    "pthread_attr_init",
    #[cfg(target_arch = "x86_64")]
    "pthread_attr_setdetachstate",
    #[cfg(target_arch = "x86_64")]
    "pthread_attr_setschedparam",
    #[cfg(target_arch = "x86_64")]
    "pthread_attr_setstacksize",
    "pthread_condattr_destroy",
    "pthread_condattr_init",
    "pthread_condattr_setclock",
    "pthread_detach",
    "pthread_equal",
    "pthread_exit",
    #[cfg(target_arch = "x86_64")]
    "pthread_getattr_np",
    "pthread_getschedparam",
    "pthread_join",
    "pthread_kill",
    #[cfg(target_arch = "x86_64")]
    "pthread_mutex_destroy",
    #[cfg(target_arch = "x86_64")]
    "pthread_mutex_init",
    #[cfg(target_arch = "x86_64")]
    "pthread_mutex_lock",
    #[cfg(target_arch = "x86_64")]
    "pthread_mutex_trylock",
    #[cfg(target_arch = "x86_64")]
    "pthread_mutex_unlock",
    "pthread_mutexattr_destroy",
    "pthread_mutexattr_init",
    "pthread_mutexattr_settype",
    "pthread_rwlock_destroy",
    "pthread_rwlock_init",
    "pthread_rwlock_rdlock",
    "pthread_rwlock_unlock",
    "pthread_rwlock_wrlock",
    "pthread_self",
    "pthread_setname_np",
    "pthread_setschedparam",
    "puts",
    "pwrite",
    "qsort",
    "raise",
    "rand",
    "random",
    "read",
    "readdir",
    "recvfrom",
    "recvmmsg",
    "recvmsg",
    "remove",
    "rename",
    "rmdir",
    "sched_get_priority_max",
    "sched_get_priority_min",
    "sched_getcpu",
    "sched_getparam",
    "sched_getscheduler",
    "sched_setscheduler",
    "sched_yield",
    "select",
    "sendmmsg",
    "sendmsg",
    "sendto",
    "setpriority",
    "setsockopt",
    "shutdown",
    "snprintf",
    "socket",
    "socketpair",
    "srand",
    "sscanf",
    "stderr",
    "stdin",
    "stdout",
    "strcasecmp",
    "strcat",
    "strchr",
    "strcmp",
    "strcoll_l",
    "strcpy",
    "strcspn",
    "strerror",
    "strftime",
    "strftime_l",
    "strlen",
    "strncasecmp",
    "strncat",
    "strncmp",
    "strncpy",
    "strnlen",
    "strpbrk",
    "strrchr",
    "strspn",
    "strstr",
    "strtod",
    "strtof",
    "strtol",
    "strtold_l",
    "strtoll",
    "strtoll_l",
    "strtoul",
    "strtoull",
    "strtoull_l",
    "strxfrm_l",
    "syscall",
    "sysinfo",
    "syslog",
    "time",
    "timerfd_create",
    "timerfd_settime",
    "timezone",
    "tolower",
    "towlower_l",
    "towupper_l",
    "tzname",
    "tzset",
    "uname",
    "ungetc",
    "ungetwc",
    "unlink",
    "uselocale",
    "usleep",
    "utime",
    "utimes",
    "vprintf",
    "vsnprintf",
    "vsscanf",
    "waitpid",
    "wcrtomb",
    "wcscoll_l",
    "wcslen",
    "wcsnrtombs",
    "wcsxfrm_l",
    "wctob",
    "wmemchr",
    "wmemcmp",
    "write",
    "writev",
];

#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
const SAFE_HOST_LIBC: &[&str] = &[];

fn is_safe_host_libc(symbol: &str) -> bool {
    matches!(symbol, "setjmp" | "longjmp") || SAFE_HOST_LIBC.binary_search(&symbol).is_ok()
}

/// The host libc symbol to use when a bionic name differs. `setjmp`/`longjmp`
/// must avoid glibc's full `jmp_buf` (312 bytes aarch64, 200 x86_64) and use
/// `_setjmp`/`_longjmp` instead; see [`SAFE_HOST_LIBC`].
fn host_libc_symbol(symbol: &str) -> &str {
    match symbol {
        "setjmp" => "_setjmp",
        "longjmp" => "_longjmp",
        _ => symbol,
    }
}

/// libdl's surface, which the bionic linker answers itself. These must never
/// be taken from the host: glibc exports all of them and handing the guest our
/// loader breaks `dlopen("libvulkan.so")` and friends.
const LINKER_PROVIDED: &[&str] = &[
    "dlopen",
    "dlsym",
    "dlclose",
    "dlerror",
    "dladdr",
    "dl_iterate_phdr",
    "dlvsym",
];

/// In the engine's `DT_NEEDED` but contributing no undefined symbols.
pub const EMPTY_LIBRARIES: &[&str] = &["libOpenMAXAL.so"];

/// Vulkan sonames deliberately withheld from the symbol table so `libroblox.so`
/// selects the GLES3/llvmpipe path instead of probing a software Vulkan ICD.
pub const WITHHELD_LIBRARIES: &[&str] = &["libvulkan.so", "libvulkan.so.1"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// Implemented by Tonic itself (framebuffer/EGL/audio/Android shims).
    Tonic,
    /// The host's own library, used directly.
    Host,
    /// Not implemented yet.
    Stub,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Source::Tonic => "tonic",
            Source::Host => "host",
            Source::Stub => "stub",
        }
    }
}

pub struct Entry {
    pub symbol: &'static str,
    pub address: *mut c_void,
    pub source: Source,
}

#[derive(Default, Clone, Copy)]
pub struct Stats {
    pub tonic: usize,
    pub host: usize,
    pub stub: usize,
}

impl Stats {
    fn record(&mut self, source: Source) {
        match source {
            Source::Tonic => self.tonic += 1,
            Source::Host => self.host += 1,
            Source::Stub => self.stub += 1,
        }
    }
}

/// An import the engine has and nothing here can answer.
pub struct Unprovidable {
    pub symbol: String,
    /// Weak imports are resolved to zero by the linker and do not stop a load.
    pub binding: Binding,
    /// What sort of thing it looked like, for the reader of the log.
    pub why: String,
}

pub struct SymbolTable {
    pub libraries: BTreeMap<&'static str, Vec<Entry>>,
    pub stats: BTreeMap<&'static str, Stats>,
    /// Host libraries that could not be opened; their symbols fell back to stubs.
    pub missing_host_libs: Vec<&'static str>,
    /// Imports found in the engine that the generated stub table has never
    /// heard of, and which the host answered anyway.
    pub beyond_stub_table: Vec<(String, &'static str)>,
    /// Imports nothing can answer. A strong one here means the load is about
    /// to fail, and this is the only place that says which symbol and why.
    pub unprovidable: Vec<Unprovidable>,
}

impl SymbolTable {
    pub fn totals(&self) -> Stats {
        self.stats.values().fold(Stats::default(), |mut acc, s| {
            acc.tonic += s.tonic;
            acc.host += s.host;
            acc.stub += s.stub;
            acc
        })
    }
}

/// How a symbol is classified before resolution is attempted.
#[derive(Debug, PartialEq, Eq)]
enum Class {
    /// Android-only; no host implementation exists.
    Android(&'static str),
    /// Khronos API; try the host or Tonic overrides, fall back to a stub.
    Khronos(&'static str),
    /// Anything else — libc, libm, libz. Whichever host library answers decides.
    Generic,
}

fn classify(symbol: &str) -> Class {
    if let Some(rest) = symbol.strip_prefix("egl") {
        if rest.starts_with(char::is_uppercase) {
            return Class::Khronos("libEGL.so");
        }
    }
    if let Some(rest) = symbol.strip_prefix("gl") {
        if rest.starts_with(char::is_uppercase) {
            return Class::Khronos("libGLESv2.so");
        }
    }
    for (prefix, lib) in ANDROID_PREFIXES {
        if symbol.starts_with(prefix) {
            return Class::Android(lib);
        }
    }
    Class::Generic
}

fn fallback_library(class: &Class) -> &'static str {
    match class {
        Class::Android(lib) | Class::Khronos(lib) => lib,
        Class::Generic => "libc.so",
    }
}

/// The Android soname an import belongs under when nothing has claimed it.
pub fn library_for(symbol: &str) -> &'static str {
    fallback_library(&classify(symbol))
}

fn resolve(
    symbol: &str,
    class: &Class,
    overrides: &BTreeMap<&'static str, *mut c_void>,
    host_libs: &[HostLib],
    libc: Option<&HostLib>,
    host_libc: bool,
) -> Option<(&'static str, *mut c_void, Source)> {
    // Tonic's own implementations win over everything. They exist because
    // neither the host nor a stub is correct for these.
    if let Some(&addr) = overrides.get(symbol) {
        return Some((fallback_library(class), addr, Source::Tonic));
    }
    match class {
        Class::Android(_) => None,
        // EGL is always Tonic's own (no host SEGV through libEGL.so.1); any
        // missing symbol falls through to a stub or becomes unprovidable.
        Class::Khronos("libEGL.so") => None,
        // GLES2/GLES3 comes from host Mesa (llvmpipe via LIBGL_ALWAYS_SOFTWARE).
        Class::Khronos(_) => {
            lookup(host_libs, symbol).map(|(_, addr)| ("libGLESv2.so", addr, Source::Host))
        }
        Class::Generic => match lookup(host_libs, symbol) {
            Some((provides, addr)) => Some((provides, addr, Source::Host)),
            None if host_libc || is_safe_host_libc(symbol) => libc
                .and_then(|l| l.lookup(host_libc_symbol(symbol)))
                .map(|addr| ("libc.so", addr, Source::Host)),
            None => None,
        },
    }
}

/// Every Tonic override, in the order the symbol table consults them.
fn tonic_overrides() -> BTreeMap<&'static str, *mut c_void> {
    crate::bionic::function_overrides()
        .into_iter()
        .chain(crate::bionic::data_overrides())
        .chain(crate::android::overrides())
        .chain(crate::bionic::egl_overrides())
        .chain(crate::bionic::aaudio_overrides())
        .chain(crate::bionic::opensles_overrides())
        .chain(crate::bionic::game_activity_overrides())
        .collect()
}

fn record_entry(
    table: &mut SymbolTable,
    symbol: &'static str,
    library: &'static str,
    address: *mut c_void,
    source: Source,
) {
    let entries = table.libraries.entry(library).or_default();
    if entries.iter().any(|entry| entry.symbol == symbol) {
        return;
    }
    entries.push(Entry {
        symbol,
        address,
        source,
    });
    table.stats.entry(library).or_default().record(source);
}

/// Build the table.
///
/// When `imports` is non-empty (a real engine load, `audit-apk`, or preflight)
/// only symbols actually imported are resolved from the TSV stub set: a TSV
/// name no imported object references is never registered. Tonic's own
/// overrides are always registered because `dlsym` reaches them dynamically.
/// An empty `imports` keeps the historical full TSV table for smoke/baseline
/// callers.
///
/// `host_libc` resolves libc symbols from the host as well. It is ABI-unsafe
/// and exists for diagnostics, not as the default.
pub fn build(host_libc: bool, imports: &crate::elf::Imports) -> SymbolTable {
    // (host soname, Android soname it stands in for)
    let candidates: &[(&'static str, &'static str)] = &[
        ("libm.so.6", "libm.so"),
        ("libz.so.1", "libz.so"),
        ("libGLESv2.so.2", "libGLESv2.so"),
        ("libstdc++.so.6", "libc.so"),
        ("libgcc_s.so.1", "libc.so"),
    ];

    let overrides = tonic_overrides();

    let mut host_libs = Vec::new();
    let mut missing_host_libs = Vec::new();
    for (soname, provides) in candidates {
        match HostLib::open(soname, provides) {
            Some(lib) => host_libs.push(lib),
            None => missing_host_libs.push(*soname),
        }
    }
    // Open libc for the explicit safe-forward allowlist even when the
    // blanket ABI-unsafe `host_libc` switch is off; only listed symbols use it.
    let libc = HostLib::open("libc.so.6", "libc.so");

    let mut table = SymbolTable {
        libraries: BTreeMap::new(),
        stats: BTreeMap::new(),
        missing_host_libs,
        beyond_stub_table: Vec::new(),
        unprovidable: Vec::new(),
    };

    if imports.is_empty() {
        for (symbol, stub) in SYMBOLS.iter() {
            let class = classify(symbol);
            let (library, address, source) = resolve(
                symbol,
                &class,
                &overrides,
                &host_libs,
                libc.as_ref(),
                host_libc,
            )
            .unwrap_or((fallback_library(&class), *stub as *mut c_void, Source::Stub));
            record_entry(&mut table, symbol, library, address, source);
        }
    } else {
        let known: BTreeMap<&'static str, *mut c_void> = SYMBOLS
            .iter()
            .map(|(symbol, stub)| (*symbol, *stub as *mut c_void))
            .collect();
        for (symbol, binding) in imports {
            let name = symbol.as_str();
            if LINKER_PROVIDED.contains(&name) {
                continue;
            }
            let class = classify(name);
            match (
                resolve(
                    name,
                    &class,
                    &overrides,
                    &host_libs,
                    libc.as_ref(),
                    host_libc,
                ),
                known.get(name).copied(),
            ) {
                (Some((library, address, source)), stub) => {
                    let static_name = known
                        .get_key_value(name)
                        .map(|(&key, _)| key)
                        .or_else(|| overrides.get_key_value(name).map(|(&key, _)| key))
                        .unwrap_or_else(|| -> &'static str {
                            Box::leak(symbol.clone().into_boxed_str())
                        });
                    record_entry(&mut table, static_name, library, address, source);
                    if stub.is_none() {
                        table.beyond_stub_table.push((symbol.clone(), library));
                    }
                }
                (None, Some(stub)) => {
                    let static_name = *known
                        .get_key_value(name)
                        .expect("known symbol looked up above")
                        .0;
                    let library = fallback_library(&class);
                    record_entry(&mut table, static_name, library, stub, Source::Stub);
                }
                (None, None) => table.unprovidable.push(Unprovidable {
                    symbol: symbol.clone(),
                    binding: *binding,
                    why: match class {
                        Class::Android(lib) => format!(
                            "an Android API belonging to {lib}, which needs implementing here"
                        ),
                        Class::Khronos(_) => "no GLES or EGL on this host defines it".to_string(),
                        Class::Generic => "no host library defines it".to_string(),
                    },
                }),
            }
        }
    }

    // Register every Tonic override under its natural library even if it was
    // not imported (e.g. an AAudio name reached only via dlsym after
    // supportsAAudio() answers true).
    for (&name, &address) in &overrides {
        let class = classify(name);
        record_entry(
            &mut table,
            name,
            fallback_library(&class),
            address,
            Source::Tonic,
        );
    }

    for name in EMPTY_LIBRARIES {
        table.libraries.entry(name).or_default();
        table.stats.entry(name).or_default();
    }

    // Deliberately no libvulkan registration: WITHHELD_LIBRARIES stay absent
    // so an engine that probes Vulkan via dlopen gets a clean null and selects
    // GLES3 on llvmpipe instead.
    for name in WITHHELD_LIBRARIES {
        debug_assert!(!table.libraries.contains_key(*name));
    }

    table
}

fn lookup(libs: &[HostLib], symbol: &str) -> Option<(&'static str, *mut c_void)> {
    libs.iter()
        .find_map(|lib| lib.lookup(symbol).map(|addr| (lib.provides, addr)))
}

/// A host shared object consulted for real implementations.
struct HostLib {
    provides: &'static str,
    soname_stem: &'static str,
    accepts_vdso: bool,
    handle: *mut c_void,
}

impl HostLib {
    fn open(soname: &'static str, provides: &'static str) -> Option<Self> {
        let name = CString::new(soname).ok()?;
        // SAFETY: `name` outlives the call and is NUL-terminated.
        let handle = unsafe { host_dlopen(name.as_ptr(), RTLD_NOW | RTLD_GLOBAL) };
        let soname_stem = soname
            .split_once(".so")
            .map_or(soname, |(stem, _)| &soname[..stem.len() + 3]);
        (!handle.is_null()).then_some(HostLib {
            provides,
            soname_stem,
            accepts_vdso: soname.starts_with("libc."),
            handle,
        })
    }

    fn lookup(&self, symbol: &str) -> Option<*mut c_void> {
        let name = CString::new(symbol).ok()?;
        // SAFETY: `handle` came from dlopen and is never closed; `name` is valid.
        let addr = unsafe { host_dlsym(self.handle, name.as_ptr()) };
        if addr.is_null() {
            return None;
        }
        self.defines(addr).then_some(addr)
    }

    fn defines(&self, addr: *mut c_void) -> bool {
        let mut info = DlInfo::default();
        // SAFETY: `addr` came from dlsym and `info` is a valid out-parameter.
        if unsafe { host_dladdr(addr, &mut info) } == 0 || info.dli_fname.is_null() {
            return false;
        }
        // SAFETY: dladdr filled dli_fname with a NUL-terminated path.
        let path = unsafe { std::ffi::CStr::from_ptr(info.dli_fname) };
        let path = path.to_string_lossy();
        let file = path.rsplit('/').next().unwrap_or(&path);

        if file.starts_with(self.soname_stem) {
            return true;
        }
        self.accepts_vdso && file.starts_with("linux-vdso")
    }
}

/// `Dl_info`, laid out to match glibc's.
#[repr(C)]
struct DlInfo {
    dli_fname: *const c_char,
    dli_fbase: *mut c_void,
    dli_sname: *const c_char,
    dli_saddr: *mut c_void,
}

impl Default for DlInfo {
    fn default() -> Self {
        DlInfo {
            dli_fname: std::ptr::null(),
            dli_fbase: std::ptr::null_mut(),
            dli_sname: std::ptr::null(),
            dli_saddr: std::ptr::null_mut(),
        }
    }
}

// The *host* dynamic loader, not the bionic one.
extern "C" {
    #[link_name = "dlopen"]
    fn host_dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    #[link_name = "dlsym"]
    fn host_dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    #[link_name = "dladdr"]
    fn host_dladdr(addr: *mut c_void, info: *mut DlInfo) -> c_int;
}

const RTLD_NOW: c_int = 2;
const RTLD_GLOBAL: c_int = 0x100;

#[cfg(test)]
fn find_entry<'a>(table: &'a SymbolTable, library: &str, symbol: &str) -> Option<&'a Entry> {
    table
        .libraries
        .get(library)?
        .iter()
        .find(|entry| entry.symbol == symbol)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn classifies_khronos_by_shape_not_prefix() {
        assert!(matches!(
            classify("glDrawArrays"),
            Class::Khronos("libGLESv2.so")
        ));
        assert!(matches!(
            classify("eglGetDisplay"),
            Class::Khronos("libEGL.so")
        ));
        assert!(matches!(classify("glob"), Class::Generic));
        assert!(matches!(classify("globfree"), Class::Generic));
    }

    #[test]
    fn classifies_android_apis() {
        assert!(matches!(
            classify("ANativeWindow_lock"),
            Class::Android("libandroid.so")
        ));
        assert!(matches!(
            classify("__android_log_print"),
            Class::Android("liblog.so")
        ));
        assert!(matches!(
            classify("AMediaCodec_start"),
            Class::Android("libmediandk.so")
        ));
        assert!(matches!(
            classify("AAudio_createStreamBuilder"),
            Class::Android("libaaudio.so")
        ));
        assert!(matches!(
            classify("slCreateEngine"),
            Class::Android("libOpenSLES.so")
        ));
        assert!(matches!(
            classify("SL_IID_ENGINE"),
            Class::Android("libOpenSLES.so")
        ));
    }

    #[test]
    fn plain_libc_is_generic() {
        assert!(matches!(classify("memcpy"), Class::Generic));
        assert!(matches!(classify("pthread_create"), Class::Generic));
    }

    #[test]
    fn a_host_symbol_absent_from_the_stub_table_still_resolves() {
        assert!(
            !SYMBOLS.iter().any(|(s, _)| *s == "hypotl"),
            "hypotl has been added to the stub table; this test needs a symbol that has not"
        );

        let mut imports = crate::elf::Imports::new();
        imports.insert("hypotl".to_string(), Binding::Strong);
        let table = build(false, &imports);

        assert!(
            table.unprovidable.is_empty(),
            "libm has hypotl: {:?}",
            table
                .unprovidable
                .iter()
                .map(|u| &u.symbol)
                .collect::<Vec<_>>()
        );
        let entry = table
            .libraries
            .get("libm.so")
            .expect("libm.so registered")
            .iter()
            .find(|e| e.symbol == "hypotl")
            .expect("hypotl resolved into libm.so");
        assert_eq!(entry.source, Source::Host);
        assert_eq!(
            table.beyond_stub_table,
            vec![("hypotl".to_string(), "libm.so")]
        );
    }

    #[test]
    fn a_symbol_nothing_provides_is_reported_rather_than_stubbed() {
        let name = "tonic_no_such_symbol_anywhere";
        let mut imports = crate::elf::Imports::new();
        imports.insert(name.to_string(), Binding::Strong);
        let table = build(false, &imports);

        assert!(table.beyond_stub_table.is_empty());
        let reported = table
            .unprovidable
            .iter()
            .find(|u| u.symbol == name)
            .expect("reported as unprovidable");
        assert_eq!(reported.binding, Binding::Strong);
        assert!(
            !table.libraries.values().flatten().any(|e| e.symbol == name),
            "it must not be registered at all"
        );
    }

    #[test]
    fn libdl_is_never_taken_from_the_host() {
        let mut imports = crate::elf::Imports::new();
        for name in LINKER_PROVIDED {
            imports.insert(name.to_string(), Binding::Strong);
        }
        let table = build(true, &imports);

        assert!(
            table.beyond_stub_table.is_empty(),
            "{:?}",
            table.beyond_stub_table
        );
        assert!(
            table.unprovidable.is_empty(),
            "nor reported as a gap: the linker has them"
        );
        for name in LINKER_PROVIDED {
            assert!(
                !table
                    .libraries
                    .values()
                    .flatten()
                    .any(|e| e.symbol == *name),
                "{name} was registered from the host"
            );
        }
    }

    #[test]
    fn a_weak_gap_is_recorded_as_weak() {
        let mut imports = crate::elf::Imports::new();
        imports.insert("tonic_no_such_weak_hook".to_string(), Binding::Weak);
        let table = build(false, &imports);
        assert_eq!(
            table
                .unprovidable
                .iter()
                .filter(|u| u.symbol == "tonic_no_such_weak_hook")
                .count(),
            1
        );
        let reported = table
            .unprovidable
            .iter()
            .find(|u| u.symbol == "tonic_no_such_weak_hook")
            .unwrap();
        assert_eq!(reported.binding, Binding::Weak);
    }

    #[test]
    fn thread_local_storage_resolves_without_host_libc() {
        let table = build(false, &Default::default());
        let libc = table.libraries.get("libc.so").expect("libc.so registered");
        for symbol in [
            "pthread_once",
            "pthread_key_create",
            "pthread_key_delete",
            "pthread_getspecific",
            "pthread_setspecific",
        ] {
            let entry = libc
                .iter()
                .find(|e| e.symbol == symbol)
                .unwrap_or_else(|| panic!("{symbol} is not in the table at all"));
            assert_eq!(
                entry.source,
                Source::Tonic,
                "{symbol} fell back to a {} — a stub for it returns a lie",
                entry.source.label()
            );
        }
    }

    #[test]
    fn phase1b_routes_egl_gles_audio_native_window_and_withholds_vulkan() {
        let mut imports = crate::elf::Imports::new();
        for symbol in [
            "eglGetDisplay",
            "glClear",
            "ANativeWindow_getWidth",
            "AAssetManager_open",
            "AAudio_createStreamBuilder",
            "slCreateEngine",
            "SL_IID_ENGINE",
        ] {
            imports.insert(symbol.to_string(), Binding::Strong);
        }
        let table = build(false, &imports);

        let egl = find_entry(&table, "libEGL.so", "eglGetDisplay")
            .expect("eglGetDisplay under libEGL.so");
        assert_eq!(egl.source, Source::Tonic);
        assert!(!egl.address.is_null());

        let gles =
            find_entry(&table, "libGLESv2.so", "glClear").expect("glClear under libGLESv2.so");
        assert_eq!(gles.source, Source::Host);
        assert!(!gles.address.is_null());

        // Draw-skip and downscaled default-framebuffer viewport/scissor
        // wrappers resolve to the Tonic EGL shim; the rest of GLES is host.
        for symbol in [
            "glDrawArrays",
            "glDrawElements",
            "glDrawArraysInstanced",
            "glDrawElementsInstanced",
            "glDrawRangeElements",
            "glViewport",
            "glScissor",
        ] {
            let entry = find_entry(&table, "libGLESv2.so", symbol)
                .unwrap_or_else(|| panic!("{symbol} missing from libGLESv2.so"));
            assert_eq!(entry.source, Source::Tonic, "{symbol}");
            assert!(!entry.address.is_null(), "{symbol}");
        }

        for (library, symbol) in [
            ("libandroid.so", "ANativeWindow_getWidth"),
            ("libandroid.so", "AAssetManager_open"),
            ("libaaudio.so", "AAudio_createStreamBuilder"),
            ("libOpenSLES.so", "slCreateEngine"),
            ("libOpenSLES.so", "SL_IID_ENGINE"),
        ] {
            let entry =
                find_entry(&table, library, symbol).unwrap_or_else(|| panic!("{symbol} missing"));
            assert_eq!(entry.source, Source::Tonic, "{symbol}");
            assert!(!entry.address.is_null(), "{symbol}");
        }

        assert!(
            !table.libraries.contains_key("libEGL.so.1"),
            "host EGL must not be registered"
        );
        for withheld in WITHHELD_LIBRARIES {
            assert!(
                !table.libraries.contains_key(*withheld),
                "{withheld} must be withheld so GLES3 is selected"
            );
            assert!(
                !table
                    .libraries
                    .values()
                    .flatten()
                    .any(|e| e.symbol == "vkGetInstanceProcAddr"),
                "Vulkan entry point leaked into the table"
            );
        }
        assert!(
            table
                .unprovidable
                .iter()
                .all(|u| !imports.contains_key(&u.symbol)),
            "all routed imports in this test are provided: {:?}",
            table
                .unprovidable
                .iter()
                .map(|u| &u.symbol)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn media_ndk_symbols_resolve_to_tonic_overrides() {
        let table = build(false, &Default::default());
        for (library, symbol) in [
            ("libmediandk.so", "AImageReader_delete"),
            ("libmediandk.so", "AMediaCodec_createCodecByName"),
            ("libandroid.so", "AHardwareBuffer_acquire"),
            ("libandroid.so", "AHardwareBuffer_release"),
            ("libmediandk.so", "AImageReader_newWithUsage"),
            ("libmediandk.so", "AImageReader_getWindow"),
            ("libmediandk.so", "AImageReader_acquireNextImage"),
            ("libmediandk.so", "AImage_delete"),
            ("libmediandk.so", "AImage_getHardwareBuffer"),
            ("libmediandk.so", "AImage_getTimestamp"),
        ] {
            let entry = find_entry(&table, library, symbol)
                .unwrap_or_else(|| panic!("{symbol} missing from {library}"));
            assert_eq!(entry.source, Source::Tonic, "{symbol}");
            assert!(!entry.address.is_null(), "{symbol}");
        }
    }

    #[test]
    fn roblox_2_749_libc_and_weak_linker_set_symbols_resolve_to_tonic() {
        let mut imports = crate::elf::Imports::new();
        for name in ["__pread_chk", "fgetc", "system"] {
            imports.insert(name.to_string(), Binding::Strong);
        }
        for name in [
            "__start_ls_rbx_dyninit1",
            "__stop_ls_rbx_dyninit1",
            "__start_ls_rbx_dyninit4",
            "__stop_ls_rbx_dyninit4",
        ] {
            imports.insert(name.to_string(), Binding::Weak);
        }
        let table = build(false, &imports);
        assert!(
            table.unprovidable.is_empty(),
            "{:?}",
            table
                .unprovidable
                .iter()
                .map(|u| &u.symbol)
                .collect::<Vec<_>>()
        );
        for name in [
            "__pread_chk",
            "fgetc",
            "system",
            "__start_ls_rbx_dyninit1",
            "__stop_ls_rbx_dyninit1",
            "__start_ls_rbx_dyninit4",
            "__stop_ls_rbx_dyninit4",
        ] {
            let entry = find_entry(&table, "libc.so", name)
                .unwrap_or_else(|| panic!("{name} missing from libc.so"));
            assert_eq!(entry.source, Source::Tonic, "{name}");
            assert!(!entry.address.is_null(), "{name}");
        }
        for (start, stop) in [
            ("__start_ls_rbx_dyninit1", "__stop_ls_rbx_dyninit1"),
            ("__start_ls_rbx_dyninit4", "__stop_ls_rbx_dyninit4"),
        ] {
            let start = find_entry(&table, "libc.so", start).unwrap().address;
            let stop = find_entry(&table, "libc.so", stop).unwrap().address;
            assert_eq!(start, stop, "empty linker set must have equal bounds");
        }
    }

    #[test]
    #[cfg(target_arch = "aarch64")]
    fn aarch64_pthread_imports_resolve_without_stubs() {
        assert!(SAFE_HOST_LIBC.windows(2).all(|w| w[0] < w[1]), "sorted");
        let table = build(false, &Default::default());
        for (symbol, _) in SYMBOLS
            .iter()
            .filter(|(symbol, _)| symbol.starts_with("pthread_"))
        {
            let entry = find_entry(&table, "libc.so", symbol)
                .unwrap_or_else(|| panic!("{symbol} missing from libc.so"));
            assert_ne!(
                entry.source,
                Source::Stub,
                "{symbol} resolved to a generated stub on aarch64"
            );
            assert!(!entry.address.is_null(), "{symbol} has a null address");
        }
        for symbol in [
            "pthread_create",
            "pthread_mutex_lock",
            "pthread_attr_init",
            "pthread_getattr_np",
            "pthread_once",
            "pthread_atfork",
        ] {
            let entry = find_entry(&table, "libc.so", symbol).expect("pthread symbol");
            assert_eq!(entry.source, Source::Tonic, "{symbol}");
        }
        for symbol in [
            "pthread_rwlock_init",
            "pthread_mutexattr_settype",
            "pthread_join",
        ] {
            let entry = find_entry(&table, "libc.so", symbol).expect("pthread symbol");
            assert_eq!(entry.source, Source::Host, "{symbol}");
        }
    }

    #[test]
    fn safe_host_libc_is_disjoint_from_masked_overrides() {
        assert!(SAFE_HOST_LIBC.windows(2).all(|w| w[0] < w[1]), "sorted");
        let names: BTreeSet<&str> = SAFE_HOST_LIBC.iter().copied().collect();
        assert_eq!(names.len(), SAFE_HOST_LIBC.len(), "duplicate entries");
        let check = |label: &str, entries: Vec<(&'static str, *mut c_void)>| {
            for (name, _) in entries {
                assert!(
                    !names.contains(name),
                    "{name} in SAFE_HOST_LIBC is also in {label}"
                );
            }
        };
        let linker: Vec<(&'static str, *mut c_void)> = LINKER_PROVIDED
            .iter()
            .map(|name| (*name, std::ptr::null_mut()))
            .collect();
        check("LINKER_PROVIDED", linker);
        check("signal::overrides", crate::bionic::signal::overrides());
        check("alloc_overrides", crate::bionic::alloc_overrides());
        check(
            "system_path_overrides",
            crate::bionic::system_path_overrides(),
        );
        check("pthread::overrides", crate::bionic::pthread::overrides());
        check("netdb_overrides", crate::bionic::netdb_overrides());
        check("data_overrides", crate::bionic::data_overrides());
        let sem_overrides: Vec<_> = SAFE_HOST_LIBC
            .iter()
            .filter(|name| name.starts_with("sem_"))
            .collect();
        assert!(
            sem_overrides.is_empty(),
            "sem_* overrides must not be in SAFE_HOST_LIBC: {sem_overrides:?}"
        );
        if std::env::var_os("CORDIAL_TRACE").is_none() {
            check(
                "bionic::function_overrides",
                crate::bionic::function_overrides(),
            );
        }
        for name in ["fork", "execv", "execve", "ptrace"] {
            assert!(
                !names.contains(name),
                "{name} belongs to the generated stubs, not SAFE_HOST_LIBC"
            );
        }
        for name in ["tcgetattr", "tcsetattr"] {
            assert!(
                !names.contains(name),
                "{name} has an ABI-divergent struct termios and must be excluded"
            );
        }
        assert!(
            !names.contains("__fwrite_chk"),
            "__fwrite_chk is not exported by glibc 2.39 on either arch and must be excluded"
        );
    }

    #[test]
    fn safe_libc_symbols_forward_without_blanket_host_libc() {
        assert!(SAFE_HOST_LIBC.windows(2).all(|w| w[0] < w[1]), "sorted");
        let table = build(false, &Default::default());
        for name in [
            "__cxa_atexit",
            "getauxval",
            "mbtowc",
            "memcpy",
            "memset",
            "mmap",
            "mprotect",
            "newlocale",
            "uselocale",
        ] {
            assert!(
                is_safe_host_libc(name),
                "{name} should be in the safe host-libc allowlist"
            );
            let entry = find_entry(&table, "libc.so", name)
                .unwrap_or_else(|| panic!("{name} missing from libc.so"));
            assert_eq!(entry.source, Source::Host, "{name}");
            assert!(!entry.address.is_null(), "{name}");
        }
        for name in ["pthread_mutex_lock", "pthread_mutex_unlock"] {
            let entry = find_entry(&table, "libc.so", name)
                .unwrap_or_else(|| panic!("{name} missing from libc.so"));
            assert!(!entry.address.is_null(), "{name}");
            #[cfg(target_arch = "x86_64")]
            {
                assert!(is_safe_host_libc(name));
                assert_eq!(entry.source, Source::Host, "{name}");
            }
            #[cfg(target_arch = "aarch64")]
            {
                assert!(!is_safe_host_libc(name));
                assert_eq!(entry.source, Source::Tonic, "{name}");
            }
        }
        for name in ["setjmp", "longjmp"] {
            let entry = find_entry(&table, "libc.so", name)
                .unwrap_or_else(|| panic!("{name} missing from libc.so"));
            assert_eq!(entry.source, Source::Host, "{name}");
            assert!(!entry.address.is_null(), "{name}");
        }
        assert_eq!(host_libc_symbol("setjmp"), "_setjmp");
        assert_eq!(host_libc_symbol("longjmp"), "_longjmp");
        assert!(table.unprovidable.is_empty());
    }

    #[test]
    fn all_egl_aaudio_and_opensl_exports_are_present_even_without_imports() {
        let table = build(false, &Default::default());
        let egl = table.libraries.get("libEGL.so").expect("libEGL.so");
        for name in [
            "eglGetDisplay",
            "eglInitialize",
            "eglChooseConfig",
            "eglCreateContext",
            "eglCreateWindowSurface",
            "eglMakeCurrent",
            "eglSwapBuffers",
            "eglGetProcAddress",
        ] {
            let entry = egl
                .iter()
                .find(|e| e.symbol == name)
                .unwrap_or_else(|| panic!("{name} missing from libEGL.so"));
            assert_eq!(entry.source, Source::Tonic);
        }
        let aaudio = table.libraries.get("libaaudio.so").expect("libaaudio.so");
        assert_eq!(
            aaudio
                .iter()
                .filter(|e| e.symbol.starts_with("AAudio"))
                .count(),
            26
        );
        let opensl = table
            .libraries
            .get("libOpenSLES.so")
            .expect("libOpenSLES.so");
        for name in [
            "slCreateEngine",
            "SL_IID_ENGINE",
            "SL_IID_BUFFERQUEUE",
            "SL_IID_ANDROIDSIMPLEBUFFERQUEUE",
        ] {
            assert!(
                opensl.iter().any(|e| e.symbol == name),
                "{name} missing from libOpenSLES.so"
            );
        }
        let android = table.libraries.get("libandroid.so").expect("libandroid.so");
        for name in [
            "ANativeWindow_fromSurface",
            "ANativeWindow_getWidth",
            "ANativeWindow_setBuffersGeometry",
        ] {
            assert!(
                android.iter().any(|e| e.symbol == name),
                "{name} missing from libandroid.so"
            );
        }
    }

    #[test]
    fn non_empty_imports_drive_registration_and_skip_unimported_tsv_stubs() {
        let overrides = tonic_overrides();
        let override_names: BTreeSet<&str> = overrides.keys().copied().collect();
        let (probe, _) = SYMBOLS
            .iter()
            .find(|(name, _)| !override_names.contains(name))
            .expect("the TSV has at least one non-override symbol");
        let mut imports = crate::elf::Imports::new();
        imports.insert("strlen".to_string(), Binding::Strong);
        imports.insert("hypotl".to_string(), Binding::Strong);
        let table = build(false, &imports);

        for entries in table.libraries.values() {
            for entry in entries {
                assert!(
                    override_names.contains(entry.symbol) || imports.contains_key(entry.symbol),
                    "unimported symbol {} was registered",
                    entry.symbol
                );
            }
        }
        assert!(
            !table
                .libraries
                .values()
                .flatten()
                .any(|entry| entry.symbol == *probe),
            "unimported TSV symbol {probe} was registered"
        );
        assert!(find_entry(&table, "libc.so", "strlen").is_some());
        assert_eq!(
            table.beyond_stub_table,
            vec![("hypotl".to_string(), "libm.so")]
        );
        assert!(table.unprovidable.is_empty());
    }

    #[test]
    fn safe_host_libc_self_check_has_zero_override_overlap_and_resolves_in_libc() {
        assert!(SAFE_HOST_LIBC.windows(2).all(|w| w[0] < w[1]), "sorted");
        let names: BTreeSet<&str> = SAFE_HOST_LIBC.iter().copied().collect();
        assert_eq!(names.len(), SAFE_HOST_LIBC.len(), "duplicate entries");

        for (name, _) in tonic_overrides() {
            assert!(
                !names.contains(name),
                "{name} is both in SAFE_HOST_LIBC and a Tonic override"
            );
        }
        for &name in LINKER_PROVIDED {
            assert!(
                !names.contains(name),
                "{name} is linker-provided and must not be in SAFE_HOST_LIBC"
            );
        }

        let libc = HostLib::open("libc.so.6", "libc.so").expect("host libc.so.6 opens");
        assert!(!names.contains("pthread_atfork"));
        for &name in SAFE_HOST_LIBC {
            let mapped = host_libc_symbol(name);
            assert!(
                libc.lookup(mapped).is_some(),
                "{name} (mapped to {mapped}) does not resolve in host libc.so.6"
            );
        }
    }
}
