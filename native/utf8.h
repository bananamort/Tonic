#pragma once

#include <cstdint>

namespace tonic_window {

/// Decode the first UTF-8 code point from `text[0..len)`.
///
/// Bytes are read through `unsigned char` on purpose: `char` is unsigned on
/// aarch64 Linux but signed on x86_64, and a plain signed-char promotion turns
/// a leading byte such as 0xC3 negative, breaking the `< 0x80` and mask tests.
inline int32_t first_utf8_codepoint(const char* text, int len) {
    if (text == nullptr || len <= 0) {
        return 0;
    }
    const auto* s = reinterpret_cast<const unsigned char*>(text);
    if (s[0] < 0x80) {
        return s[0];
    }
    if ((s[0] & 0xE0) == 0xC0 && len >= 2 && (s[1] & 0xC0) == 0x80) {
        return ((s[0] & 0x1F) << 6) | (s[1] & 0x3F);
    }
    if ((s[0] & 0xF0) == 0xE0 && len >= 3 && (s[1] & 0xC0) == 0x80 &&
        (s[2] & 0xC0) == 0x80) {
        return ((s[0] & 0x0F) << 12) | ((s[1] & 0x3F) << 6) | (s[2] & 0x3F);
    }
    if ((s[0] & 0xF8) == 0xF0 && len >= 4 && (s[1] & 0xC0) == 0x80 &&
        (s[2] & 0xC0) == 0x80 && (s[3] & 0xC0) == 0x80) {
        return ((s[0] & 0x07) << 18) | ((s[1] & 0x3F) << 12) |
               ((s[2] & 0x3F) << 6) | (s[3] & 0x3F);
    }
    return 0;
}

}  // namespace tonic_window
