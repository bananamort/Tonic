#pragma once

namespace Log {
void debug(const char* tag, const char* format, ...)
    __attribute__((format(printf, 2, 3)));
}  // namespace Log
