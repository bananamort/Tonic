#include "elf_probe.h"

#include <cstring>
#include <elf.h>

#ifndef DT_RELR
#define DT_RELR 36
#endif
#ifndef DT_ANDROID_RELR
#define DT_ANDROID_RELR 0x6fffe000
#endif

namespace {

template <typename T>
bool read_at(const uint8_t* data, size_t len, uint64_t offset, T* out) {
    if (offset > len || sizeof(T) > len - offset) {
        return false;
    }
    std::memcpy(out, data + offset, sizeof(T));
    return true;
}

}  // namespace

extern "C" int tonic_elf_probe(const uint8_t* data, size_t len, TonicElfInfo* out) {
    if (!data || !out || len < sizeof(Elf64_Ehdr)) {
        return -1;
    }

    Elf64_Ehdr ehdr{};
    std::memcpy(&ehdr, data, sizeof(ehdr));

    if (ehdr.e_ident[EI_MAG0] != ELFMAG0 || ehdr.e_ident[EI_MAG1] != ELFMAG1 ||
        ehdr.e_ident[EI_MAG2] != ELFMAG2 || ehdr.e_ident[EI_MAG3] != ELFMAG3) {
        return -1;
    }
    if (ehdr.e_ident[EI_CLASS] != ELFCLASS64 || ehdr.e_ident[EI_DATA] != ELFDATA2LSB) {
        return -1;
    }
    if (ehdr.e_phentsize != sizeof(Elf64_Phdr) || ehdr.e_phnum == 0 || ehdr.e_phnum > 4096) {
        return -1;
    }

    const uint64_t ph_table_bytes =
        static_cast<uint64_t>(ehdr.e_phnum) * static_cast<uint64_t>(ehdr.e_phentsize);
    if (ehdr.e_phoff > len || ph_table_bytes > len - ehdr.e_phoff) {
        return -1;
    }

    TonicElfInfo info{};
    info.machine = ehdr.e_machine;
    info.type = ehdr.e_type;
    info.phnum = ehdr.e_phnum;

    for (uint16_t i = 0; i < ehdr.e_phnum; ++i) {
        Elf64_Phdr phdr{};
        const uint64_t ph_off =
            ehdr.e_phoff + static_cast<uint64_t>(i) * static_cast<uint64_t>(ehdr.e_phentsize);
        if (!read_at(data, len, ph_off, &phdr)) {
            return -1;
        }
        if (phdr.p_filesz > phdr.p_memsz && phdr.p_type == PT_LOAD) {
            return -1;
        }
        if (phdr.p_offset > len || phdr.p_filesz > len - phdr.p_offset) {
            return -1;
        }

        if (phdr.p_type == PT_LOAD) {
            if (info.load_segments < UINT16_MAX) {
                info.load_segments++;
            }
        } else if (phdr.p_type == PT_DYNAMIC) {
            info.has_dynamic = 1;
            const uint64_t max_entries = phdr.p_filesz / sizeof(Elf64_Dyn);
            const uint64_t bounded_entries = max_entries > 8192 ? 8192 : max_entries;
            for (uint64_t j = 0; j < bounded_entries; ++j) {
                Elf64_Dyn dyn{};
                const uint64_t dyn_off = phdr.p_offset + j * sizeof(Elf64_Dyn);
                if (!read_at(data, len, dyn_off, &dyn)) {
                    return -1;
                }
                if (dyn.d_tag == DT_NULL) {
                    break;
                }
                if (dyn.d_tag == DT_RELR || dyn.d_tag == DT_ANDROID_RELR) {
                    info.has_relr = 1;
                } else if (dyn.d_tag == DT_TEXTREL) {
                    info.has_textrel = 1;
                }
            }
        }
    }

    *out = info;
    return 0;
}
