// extern "C" surface over mcpelauncher-linker's C++ API.
//
// Adapted from Cordial's native/shim.cpp (GPL-3.0-or-later), with the
// experimental constructor-deferral, realpath override and guest-architecture
// exports removed; Tonic's Phase 0/1A build does not apply patches 0003/0004
// or build the VR guest translator.
//
// The linker's own interface takes std::unordered_map<std::string, void*>, which
// Rust cannot construct. Everything here is a translation of that, and nothing
// else — no policy, no state. Policy lives in Rust.

#include <mcpelauncher/linker.h>

#include <chrono>
#include <cstddef>
#include <cstdio>
#include <cstdlib>
#include <string>
#include <unordered_map>

extern "C" {

void tonic_linker_init() {
    linker::init();
}

// names/addrs are parallel arrays of length n. Returns a library handle, or null.
void* tonic_linker_load_library(const char* name, const char* const* names,
                                void* const* addrs, size_t n) {
    std::unordered_map<std::string, void*> symbols;
    symbols.reserve(n);
    for (size_t i = 0; i < n; i++) {
        if (names[i] != nullptr) {
            symbols.emplace(names[i], addrs[i]);
        }
    }
    return linker::load_library(name, symbols);
}

int tonic_linker_unload_library(void* handle) {
    return linker::unload_library(handle);
}

void tonic_linker_update_ld_library_path(const char* path) {
    linker::update_LD_LIBRARY_PATH(path);
}

void* tonic_linker_dlopen(const char* filename, int flags) {
    // `TONIC_TRACE_DLOPEN=1` reports every request and how long it took.
    static const bool trace = getenv("TONIC_TRACE_DLOPEN") != nullptr;
    if (!trace) {
        return linker::dlopen(filename, flags);
    }
    auto start = std::chrono::steady_clock::now();
    void* h = linker::dlopen(filename, flags);
    auto us = std::chrono::duration_cast<std::chrono::microseconds>(
                  std::chrono::steady_clock::now() - start)
                  .count();
    fprintf(stderr, "[tonic] dlopen(%s) -> %s in %lldus\n",
            filename ? filename : "(null)", h ? "ok" : "NULL", (long long)us);
    return h;
}

void* tonic_linker_dlsym(void* handle, const char* symbol) {
    return linker::dlsym(handle, symbol);
}

int tonic_linker_dlclose(void* handle) {
    return linker::dlclose(handle);
}

const char* tonic_linker_dlerror() {
    return linker::dlerror();
}

size_t tonic_linker_get_library_base(void* handle) {
    return linker::get_library_base(handle);
}

void tonic_linker_get_library_code_region(void* handle, size_t* base, size_t* size) {
    size_t b = 0;
    size_t s = 0;
    linker::get_library_code_region(handle, b, s);
    if (base) {
        *base = b;
    }
    if (size) {
        *size = s;
    }
}

}  // extern "C"
