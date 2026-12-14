#include <mcpelauncher/linker.h>

#include <cstddef>
#include <string>
#include <unordered_map>

extern "C" {

void tonic_linker_init() {
    linker::init();
}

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
    return linker::dlopen(filename, flags);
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
