// The logger libjnivm already knows how to use.
//
// Adapted from Cordial's native/jnivm_logger/log.h (GPL-3.0-or-later). The
// `third_party/libjnivm/src/jnivm/internal/log.h` interface includes this
// header when a target named `logger` exists, so nothing in `third_party/` is
// patched.
//
// Cordial routes libjnivm's `Constructed Unresolved symbol` notice into its
// Rust unimplemented-symbol report. Tonic keeps the same seam but exposes a
// settable C sink (`tonic_jni_set_unresolved_sink`) so standalone native CTest
// binaries link without the Rust runtime and can assert the callback fires.

#pragma once

#ifdef __cplusplus
extern "C" {
#endif

typedef void (*TonicUnresolvedSink)(unsigned int kind, const char* detail);
void tonic_jni_set_unresolved_sink(TonicUnresolvedSink sink);

#ifdef __cplusplus
}

namespace Log {
// Same shape as `printf`, because that is what the macro expands to and every
// call site in libjnivm was written against it.
void debug(const char* tag, const char* format, ...)
    __attribute__((format(printf, 2, 3)));
}  // namespace Log
#endif
