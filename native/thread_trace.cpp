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

#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <pthread.h>
#include <sys/syscall.h>
#include <unistd.h>

#if defined(__aarch64__)
// Defined in crates/tonic-runtime/src/bionic/pthread.rs, aarch64 only.
extern "C" const void* cordial_pthread_attr_real(const void* attr)
    __attribute__((weak));
// Defined by the ported bionic linker's host-TLS runtime, aarch64 only.
extern "C" void tonic_tls_init_thread(void) __attribute__((weak));
#endif

namespace {

bool g_trace = false;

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
    // The linker-provided initializer copies the TLS templates into this
    // thread's reserve before any guest code (including TPREL accesses) runs.
    if (tonic_tls_init_thread != nullptr) {
        tonic_tls_init_thread();
    }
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
        // guest TLS blocks are initialized before the guest start routine.
#else
        return ::pthread_create(thread, attr, start_routine, arg);
#endif
    }
    void* caller = __builtin_return_address(0);
    ThreadTraceCtx* ctx = new ThreadTraceCtx{
        start_routine, arg, (uintptr_t)caller, (uintptr_t)start_routine};
    int rc = ::pthread_create(thread, attr, trampoline, ctx);
    if (rc != 0) {
        delete ctx;
    }
    return rc;
}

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
