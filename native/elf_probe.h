#pragma once

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct TonicElfInfo {
    uint16_t machine;
    uint16_t type;
    uint16_t phnum;
    uint16_t load_segments;
    uint8_t has_dynamic;
    uint8_t has_relr;
    uint8_t has_textrel;
    uint8_t reserved;
} TonicElfInfo;

// Inspects raw bytes for a valid little-endian ELF64 shared object/executable
// and reports PT_LOAD / PT_DYNAMIC / DT_RELR / DT_TEXTREL metadata without
// loading or executing anything. Returns 0 on valid ELF64, -1 on malformed input.
int tonic_elf_probe(const uint8_t* data, size_t len, TonicElfInfo* out);

#ifdef __cplusplus
}
#endif
