#include <jnivm.h>

#include <cstddef>
#include <cstdio>
#include <cstdlib>
#include <exception>
#include <memory>
#include <unistd.h>

namespace {

std::unique_ptr<jnivm::VM> g_vm;
JavaVM* g_real_vm = nullptr;

[[noreturn]] void report_terminate() {
    fprintf(stderr, "[tonic-jni] uncaught C++ exception\n");
    if (auto e = std::current_exception()) {
        try {
            std::rethrow_exception(e);
        } catch (const std::exception& ex) {
            fprintf(stderr, "  what(): %s\n", ex.what());
        } catch (...) {
            fprintf(stderr, "  non-standard exception\n");
        }
    }
    _exit(70);
}

}  // namespace

extern "C" {

void* tonic_jni_create_vm() {
    if (g_vm) {
        return g_real_vm;
    }
    std::set_terminate(report_terminate);
    g_vm = std::make_unique<jnivm::VM>();
    g_real_vm = g_vm->GetJavaVM();
    return g_real_vm;
}

void tonic_jni_destroy_vm() {
    g_real_vm = nullptr;
    g_vm.reset();
}

void* tonic_jni_env() {
    return g_vm ? g_vm->GetJNIEnv() : nullptr;
}

void* tonic_jni_thread_env() {
    if (!g_real_vm) {
        return nullptr;
    }
    JNIEnv* env = nullptr;
    if (g_real_vm->AttachCurrentThread(&env, nullptr) != JNI_OK) {
        return nullptr;
    }
    return env;
}

int tonic_jni_dump_classes(const char* path) {
#ifdef JNI_DEBUG
    if (!g_vm || !path) {
        return -1;
    }
    g_vm->GenerateClassDump(path);
    return 0;
#else
    (void)path;
    return -2;
#endif
}

int tonic_jni_call_onload(void* fn, char* err, size_t err_len) {
    using OnLoad = jint (*)(JavaVM*, void*);
    if (!fn || !g_real_vm) {
        return -1;
    }
    try {
        return reinterpret_cast<OnLoad>(fn)(g_real_vm, nullptr);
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
