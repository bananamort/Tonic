#include "../elf_probe.h"

#include <cstddef>
#include <cstdint>

extern "C" int LLVMFuzzerTestOneInput(const uint8_t* data, size_t size) {
    TonicElfInfo info{};
    (void)tonic_elf_probe(data, size, &info);
    return 0;
}
