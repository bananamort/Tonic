#include "log.h"

#include <atomic>
#include <cstdarg>
#include <cstdio>
#include <cstdlib>
#include <cstring>

namespace {

constexpr unsigned int KIND_JNI = 0;
constexpr const char* MARKER = "Constructed Unresolved symbol";

using UnresolvedSink = void (*)(unsigned int, const char*);
std::atomic<UnresolvedSink> g_unresolved_sink{nullptr};

bool quiet() {
    static const bool on = std::getenv("TONIC_JNI_QUIET") != nullptr;
    return on;
}

}  // namespace

extern "C" void tonic_jni_set_unresolved_sink(UnresolvedSink sink) {
    g_unresolved_sink.store(sink, std::memory_order_release);
}

namespace Log {

void debug(const char* tag, const char* format, ...) {
    char line[1024];

    va_list args;
    va_start(args, format);
    const int written = vsnprintf(line, sizeof(line), format, args);
    va_end(args);

    if (written < 0) {
        return;
    }

    if (!quiet()) {
        printf("[%s]: %s\n", tag ? tag : "JNIVM", line);
    }

    if (strstr(line, MARKER) != nullptr) {
        if (auto sink = g_unresolved_sink.load(std::memory_order_acquire)) {
            sink(KIND_JNI, line);
        }
    }
}

}  // namespace Log
