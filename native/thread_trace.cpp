// `pthread_create`, with aarch64 Bionic attr/TLS adaptation and optional trace.
//
// Adapted from Cordial's native/thread_trace.cpp (GPL-3.0-or-later). Tonic
// keeps the same low-overhead wrapper because on aarch64 two things differ:
//
//  * bionic's `pthread_attr_t` is 56 bytes while glibc's is 64, so the caller's
//    attr must be resolved through `cordial_pthread_attr_real` before reaching
//    the host's `pthread_create`.
//  * guest threads must initialize Tonic's per-thread ELF TLS blocks before
//    entering guest code (including initial-exec / TPREL variables).
//
// On x86_64 the wrapper is exactly what it was in Cordial: one extra call and
// one `if`, with tracing off by default behind `CORDIAL_TRACE_THREADS=1`.

#include <algorithm>
#include <cerrno>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <pthread.h>
#include <sys/syscall.h>
#include <unistd.h>

#if defined(__aarch64__)
#include <atomic>
#include <dlfcn.h>
#include <mutex>

#ifndef RTLD_NEXT
#define RTLD_NEXT ((void*)-1l)
#endif

// Defined in crates/tonic-runtime/src/bionic/pthread.rs, aarch64 only.
extern "C" const void* cordial_pthread_attr_real(const void* attr)
    __attribute__((weak));
// Defined by the ported bionic linker's host-TLS runtime, aarch64 only.
extern "C" void tonic_tls_init_thread(void) __attribute__((weak));
#endif

namespace {

bool g_trace = false;

using PthreadCreateFn = int (*)(pthread_t*, const pthread_attr_t*,
                                void* (*)(void*), void*);

int call_host_pthread_create(pthread_t* thread, const pthread_attr_t* attr,
                             void* (*start_routine)(void*), void* arg) {
#if defined(__aarch64__)
    // Tonic's final link wraps pthread_create so every host thread it creates
    // initializes bionic's TLS slot 5. Resolve the real libc entry directly
    // instead of going back through that wrapper.
    static PthreadCreateFn fn = [] {
        void* sym = ::dlsym(RTLD_NEXT, "pthread_create");
        return reinterpret_cast<PthreadCreateFn>(sym);
    }();
    if (fn == nullptr) {
        return ENOSYS;
    }
    return fn(thread, attr, start_routine, arg);
#else
    return ::pthread_create(thread, attr, start_routine, arg);
#endif
}

#if defined(__aarch64__)

// Mirrors glibc's global stack canary into bionic's TLS_SLOT_STACK_GUARD
// (TP+40) and initializes all loaded guest TLS blocks for this thread.
extern "C" void cordial_tls_init_thread() {
    if (tonic_tls_init_thread != nullptr) {
        tonic_tls_init_thread();
    }
}

struct GuestTlsStartCtx {
    void* (*start_routine)(void*);
    void* arg;
};

void* guest_tls_start_trampoline(void* raw) {
    GuestTlsStartCtx* ctx = static_cast<GuestTlsStartCtx*>(raw);
    void* (*fn)(void*) = ctx->start_routine;
    void* arg = ctx->arg;
    delete ctx;
    cordial_tls_init_thread();
    return fn(arg);
}

// Guest threads often request bionic-sized small stacks (FMOD's mixer thread
// asks for tens of KiB). On aarch64 Tonic's 256 KiB thread_local guest-TLS
// reserve is static TLS in this executable, so glibc rejects such a requested
// stack with EINVAL before the thread starts. Retry once with a host-default
// (at least 2 MiB) stack while keeping the guest's detach state; without this
// FMOD's System::init fails with FMOD_ERR_INTERNAL on aarch64 only.
int create_guest_thread(pthread_t* thread, const pthread_attr_t* attr,
                        void* (*start_routine)(void*), void* arg) {
    int rc = call_host_pthread_create(thread, attr, start_routine, arg);
    if (rc != EINVAL) {
        return rc;
    }
    pthread_attr_t fallback;
    if (pthread_attr_init(&fallback) != 0) {
        return rc;
    }
    bool ok = true;
    int detach = PTHREAD_CREATE_JOINABLE;
    if (attr != nullptr) {
        if (pthread_attr_getdetachstate(attr, &detach) != 0) {
            detach = PTHREAD_CREATE_JOINABLE;
        }
        ok = pthread_attr_setdetachstate(&fallback, detach) == 0;
    }
    size_t requested = 0;
    if (ok && attr != nullptr && pthread_attr_getstacksize(attr, &requested) != 0) {
        requested = 0;
    }
    size_t host_default = 0;
    if (ok && pthread_attr_getstacksize(&fallback, &host_default) != 0) {
        host_default = 0;
    }
    constexpr size_t kFallbackMinStack = 2U * 1024U * 1024U;
    const size_t stack =
        std::max(kFallbackMinStack, std::max(requested, host_default));
    if (ok) {
        ok = pthread_attr_setstacksize(&fallback, stack) == 0;
    }
    if (ok && attr != nullptr) {
        size_t guard = 0;
        if (pthread_attr_getguardsize(attr, &guard) == 0 &&
            guard <= stack / 4) {
            (void)pthread_attr_setguardsize(&fallback, guard);
        }
    }
    if (ok) {
        rc = call_host_pthread_create(thread, &fallback, start_routine, arg);
    }
    pthread_attr_destroy(&fallback);
    return rc;
}

#endif


uintptr_t libroblox_base() {
    static const uintptr_t base = [] {
        FILE* f = std::fopen("/proc/self/maps", "r");
        if (!f) {
            return (uintptr_t)0;
        }
        char line[512];
        uintptr_t found = 0;
        while (std::fgets(line, sizeof line, f)) {
            if (std::strstr(line, "libroblox.so")) {
                unsigned long long start = 0;
                if (std::sscanf(line, "%llx-", &start) == 1) {
                    found = (uintptr_t)start;
                    break;
                }
            }
        }
        std::fclose(f);
        return found;
    }();
    return base;
}

void format_addr(char* buf, size_t n, uintptr_t addr) {
    uintptr_t base = libroblox_base();
    if (base != 0 && addr >= base) {
        std::snprintf(buf, n, "libroblox.so+%#lx", (unsigned long)(addr - base));
    } else {
        std::snprintf(buf, n, "%#lx (outside libroblox.so)", (unsigned long)addr);
    }
}

struct ThreadTraceCtx {
    void* (*start_routine)(void*);
    void* arg;
    uintptr_t caller;
    uintptr_t start_routine_addr;
};

void* trampoline(void* raw) {
    ThreadTraceCtx* ctx = static_cast<ThreadTraceCtx*>(raw);
    long tid = (long)::syscall(SYS_gettid);

    if (g_trace) {
        char caller_s[64];
        char start_s[64];
        format_addr(caller_s, sizeof caller_s, ctx->caller);
        format_addr(start_s, sizeof start_s, ctx->start_routine_addr);
        std::fprintf(stderr, "[threads] tid=%ld spawned by caller=%s start_routine=%s\n",
                     tid, caller_s, start_s);
    }

    void* (*fn)(void*) = ctx->start_routine;
    void* arg = ctx->arg;
    delete ctx;
#if defined(__aarch64__)
    // The linker-provided initializer copies the TLS templates and stack
    // canary slot for this thread before any guest code runs.
    cordial_tls_init_thread();
#endif
    return fn(arg);
}

}  // namespace

extern "C" int cordial_pthread_create(pthread_t* thread, const pthread_attr_t* attr,
                                       void* (*start_routine)(void*), void* arg) {
#if defined(__aarch64__)
    if (cordial_pthread_attr_real != nullptr) {
        attr = reinterpret_cast<const pthread_attr_t*>(cordial_pthread_attr_real(attr));
    }
#endif
    if (!g_trace) {
#if defined(__aarch64__)
        // Always go through the trampoline on aarch64 so the new thread's
        // guest TLS blocks and stack canary slot are initialized before the
        // guest start routine.
#else
        return call_host_pthread_create(thread, attr, start_routine, arg);
#endif
    }
    void* caller = __builtin_return_address(0);
    ThreadTraceCtx* ctx = new ThreadTraceCtx{
        start_routine, arg, (uintptr_t)caller, (uintptr_t)start_routine};
#if defined(__aarch64__)
    int rc = create_guest_thread(thread, attr, trampoline, ctx);
#else
    int rc = call_host_pthread_create(thread, attr, trampoline, ctx);
#endif
    if (rc != 0) {
        delete ctx;
    }
    return rc;
}

#if defined(__aarch64__)
// Linked with -Wl,--wrap=pthread_create on aarch64 (see
// crates/tonic-runtime/build.rs), so Rust std::thread, C++ std::thread and
// other host-created threads all start with bionic's TLS slot 5 and guest TLS
// blocks initialized before running their routine.
extern "C" int __wrap_pthread_create(pthread_t* thread, const pthread_attr_t* attr,
                                     void* (*start_routine)(void*), void* arg) {
    GuestTlsStartCtx* ctx = new GuestTlsStartCtx{start_routine, arg};
    int rc = call_host_pthread_create(thread, attr, guest_tls_start_trampoline, ctx);
    if (rc != 0) {
        delete ctx;
    }
    return rc;
}

// Test helper: exercises the host libstdc++ std::call_once TLS variables and
// returns bionic's stack-canary slot afterwards, so the integration test can
// prove host C++ TLS no longer aliases TP+40.
extern "C" uintptr_t cordial_host_once_probe() {
    static std::once_flag once;
    static std::atomic<uint64_t> calls{0};
    std::call_once(once, [] { calls.fetch_add(1, std::memory_order_relaxed); });
    uintptr_t tp = 0;
    __asm__ volatile("mrs %0, tpidr_el0" : "=r"(tp));
    return *reinterpret_cast<volatile uintptr_t*>(tp + 5 * sizeof(uintptr_t));
}
#endif

extern "C" void cordial_set_thread_trace(int on) {
    g_trace = on != 0;
}

extern "C" struct CordialThreadSymbol {
    const char* name;
    void* addr;
};

extern "C" const CordialThreadSymbol* cordial_thread_symbols(size_t* count) {
    static const CordialThreadSymbol table[] = {
        {"pthread_create", (void*)&cordial_pthread_create},
    };
    *count = sizeof(table) / sizeof(table[0]);
    return table;
}
