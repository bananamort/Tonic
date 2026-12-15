// extern "C" surface over libjnivm, so Rust can stand up a JavaVM.
//
// Adapted from Cordial's native/jni_shim.cpp (GPL-3.0-or-later), without
// Cordial's desktop/Android class registration or JNI tracing hooks beyond the
// invocation table. As with shim.cpp: translation only, no policy.

#include <jnivm.h>

#include <cstddef>
#include <cstdio>
#include <cstdlib>
#include <exception>
#include <execinfo.h>
#include <memory>
#include <stdexcept>
#include <sys/syscall.h>
#include <unistd.h>

extern "C" void cordial_register_android_classes(void* env);
namespace cordial {
void register_game_activity_classes(jnivm::ENV* env);
void register_init_params_classes(jnivm::ENV* env);
}  // namespace cordial

namespace {

std::unique_ptr<jnivm::VM> g_vm;

// A JavaVM whose invocation table logs before delegating. libjnivm recovers
// its own VM from `JavaVM::functions->reserved0`, so the table is copied
// wholesale and only the entry points are replaced; clobbering reserved0 would
// make every callback throw before it did anything.
JNIInvokeInterface g_traced_iface;
JavaVM g_traced_vm;
const JNIInvokeInterface* g_real_iface = nullptr;
JavaVM* g_real_vm = nullptr;
bool g_trace_invoke = false;

long current_tid() {
    return static_cast<long>(::syscall(SYS_gettid));
}

void note(const char* what, JavaVM* vm) {
    if (g_trace_invoke) {
        fprintf(stderr, "[tonic-jni] %s(vm=%p)%s\n", what, static_cast<void*>(vm),
                vm == &g_traced_vm ? " [ours]" : " [NOT ours]");
    }
}

jint traced_destroy(JavaVM* vm) {
    note("DestroyJavaVM", vm);
    return g_real_iface->DestroyJavaVM(g_real_vm);
}
jint traced_attach(JavaVM* vm, JNIEnv** env, void* args) {
    note("AttachCurrentThread", vm);
    return g_real_iface->AttachCurrentThread(g_real_vm, env, args);
}
jint traced_attach_daemon(JavaVM* vm, JNIEnv** env, void* args) {
    note("AttachCurrentThreadAsDaemon", vm);
    return g_real_iface->AttachCurrentThreadAsDaemon(g_real_vm, env, args);
}
jint traced_detach(JavaVM* vm) {
    note("DetachCurrentThread", vm);
    return g_real_iface->DetachCurrentThread(g_real_vm);
}
jint traced_get_env(JavaVM* vm, void** env, jint version) {
    note("GetEnv", vm);
    return g_real_iface->GetEnv(g_real_vm, env, version);
}

// Report an uncaught C++ exception with its stack instead of dying mute.
// libjnivm reports misuse by throwing, and an exception escaping a thread Tonic
// did not start cannot be caught anywhere; the default std::terminate gives a
// core dump carrying no information about which thread, call, or why.
void dump_classes_now() {
#ifdef JNI_DEBUG
    const char* path = getenv("TONIC_JNI_DUMP");
    if (path && g_vm) {
        try {
            g_vm->GenerateClassDump(path);
            fprintf(stderr, "    Java surface -> %s\n", path);
        } catch (...) {
            fprintf(stderr, "    class dump failed\n");
        }
    }
#endif
}

[[noreturn]] void report_terminate() {
    fprintf(stderr, "\n*** uncaught C++ exception on thread %ld ***\n", current_tid());
    if (auto e = std::current_exception()) {
        try {
            std::rethrow_exception(e);
        } catch (const std::exception& ex) {
            fprintf(stderr, "    what(): %s\n", ex.what());
        } catch (...) {
            fprintf(stderr, "    non-standard exception\n");
        }
    }
    void* frames[32];
    int n = backtrace(frames, 32);
    fprintf(stderr, "    %d frames:\n", n);
    backtrace_symbols_fd(frames, n, 2);
    dump_classes_now();
    _exit(70);
}

JNIEnv* attach_current_env() {
    if (!g_real_vm) {
        return nullptr;
    }
    JNIEnv* env = nullptr;
    if (g_real_vm->AttachCurrentThread(&env, nullptr) != JNI_OK) {
        return nullptr;
    }
    return env;
}

}  // namespace

extern "C" {

/// Create the process's JavaVM and return the wrapped JavaVM* the engine expects
/// in `JNI_OnLoad`. Repeated calls return the same wrapper.
void* tonic_jni_create_vm() {
    if (g_vm) {
        return &g_traced_vm;
    }
    std::set_terminate(report_terminate);
    g_vm = std::make_unique<jnivm::VM>();
    auto env = g_vm->GetEnv();
    if (env) {
        cordial_register_android_classes(env.get());
        cordial::register_game_activity_classes(env.get());
        cordial::register_init_params_classes(env.get());
    }
    g_real_vm = g_vm->GetJavaVM();
    g_real_iface = g_real_vm->functions;

    // Copy the table wholesale — reserved0 has to survive, or libjnivm cannot
    // recover its own VM — then replace only the entry points.
    g_traced_iface = *g_real_iface;
    g_traced_iface.DestroyJavaVM = traced_destroy;
    g_traced_iface.AttachCurrentThread = traced_attach;
    g_traced_iface.AttachCurrentThreadAsDaemon = traced_attach_daemon;
    g_traced_iface.DetachCurrentThread = traced_detach;
    g_traced_iface.GetEnv = traced_get_env;
    g_traced_vm.functions = &g_traced_iface;
    g_trace_invoke = getenv("TONIC_JNI_TRACE") != nullptr;

    fprintf(stderr, "[tonic-jni] JavaVM=%p functions=%p reserved0=%p (expect %p)\n",
            static_cast<void*>(&g_traced_vm), static_cast<void*>(&g_traced_iface),
            g_traced_vm.functions ? g_traced_vm.functions->reserved0 : nullptr,
            static_cast<void*>(g_vm.get()));
    return &g_traced_vm;
}

/// The current thread's `JNIEnv*` (or null if this thread has not attached).
void* tonic_jni_env() {
    return g_vm ? g_vm->GetJNIEnv() : nullptr;
}

/// The calling thread's `JNIEnv*`, attaching the thread if it has none.
void* tonic_jni_thread_env() {
    return attach_current_env();
}

/// The calling thread's `jnivm::ENV*`, attaching the thread first when needed.
///
/// `VM::GetEnv()` is `jnienvs[pthread_self()]`, whose map operator[] returns a
/// null shared_ptr for an unknown thread. AttachCurrentThread is the entry point
/// that actually creates an env for threads the engine created itself.
void* tonic_jni_process_env() {
    JNIEnv* env = attach_current_env();
    if (env == nullptr) {
        return nullptr;
    }
    try {
        return jnivm::ENV::FromJNIEnv(env);
    } catch (...) {
        return nullptr;
    }
}

/// Write C++ stubs for every Java class and method the native code has reached
/// for so far.
int tonic_jni_dump_classes(const char* path) {
#ifdef JNI_DEBUG
    if (!g_vm || !path) {
        return -1;
    }
    try {
        g_vm->GenerateClassDump(path);
        return 0;
    } catch (...) {
        return -1;
    }
#else
    (void)path;
    return -2;
#endif
}

/// Call `JNI_OnLoad` with the process JavaVM, containing any C++ exception.
///
/// Returns the JNI version on success, or one of the negative codes below.
int tonic_jni_call_onload(void* fn, char* err, size_t err_len) {
    using OnLoad = jint (*)(JavaVM*, void*);
    if (!fn || !g_vm) {
        return -1;
    }
    try {
        return reinterpret_cast<OnLoad>(fn)(&g_traced_vm, nullptr);
    } catch (const std::exception& e) {
        if (err && err_len > 0) {
            snprintf(err, err_len, "%s", e.what());
        }
        return -2;
    } catch (...) {
        if (err && err_len > 0) {
            snprintf(err, err_len, "non-standard C++ exception");
        }
        return -3;
    }
}

}  // extern "C"

namespace cordial {
jnivm::ENV* process_env() {
    if (!g_real_vm) {
        return nullptr;
    }
    JNIEnv* env = nullptr;
    if (g_real_vm->AttachCurrentThread(&env, nullptr) != JNI_OK || !env) {
        return nullptr;
    }
    try {
        return jnivm::ENV::FromJNIEnv(env);
    } catch (...) {
        return nullptr;
    }
}
}  // namespace cordial
