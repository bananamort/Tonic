#include "elf_probe.h"

#include <cassert>
#include <cstdio>
#include <cstring>
#include <elf.h>
#include <jni.h>
#include <vector>

extern "C" {
void tonic_linker_init();
void* tonic_jni_create_vm();
void* tonic_jni_env();
void* tonic_jni_thread_env();
void tonic_jni_destroy_vm();
void tonic_jni_set_unresolved_sink(void (*sink)(unsigned int, const char*));
}

namespace {

std::vector<uint8_t> build_synthetic_elf(bool with_relr) {
    constexpr uint16_t kPhNum = 2;
    const size_t ehdr_sz = sizeof(Elf64_Ehdr);
    const size_t phdr_sz = sizeof(Elf64_Phdr) * kPhNum;
    const size_t dyn_off = ehdr_sz + phdr_sz;
    const size_t dyn_sz = sizeof(Elf64_Dyn) * 2;
    std::vector<uint8_t> buf(dyn_off + dyn_sz, 0);

    Elf64_Ehdr ehdr{};
    ehdr.e_ident[EI_MAG0] = ELFMAG0;
    ehdr.e_ident[EI_MAG1] = ELFMAG1;
    ehdr.e_ident[EI_MAG2] = ELFMAG2;
    ehdr.e_ident[EI_MAG3] = ELFMAG3;
    ehdr.e_ident[EI_CLASS] = ELFCLASS64;
    ehdr.e_ident[EI_DATA] = ELFDATA2LSB;
    ehdr.e_ident[EI_VERSION] = EV_CURRENT;
    ehdr.e_type = ET_DYN;
    ehdr.e_machine = EM_X86_64;
    ehdr.e_version = EV_CURRENT;
    ehdr.e_phoff = ehdr_sz;
    ehdr.e_ehsize = ehdr_sz;
    ehdr.e_phentsize = sizeof(Elf64_Phdr);
    ehdr.e_phnum = kPhNum;
    std::memcpy(buf.data(), &ehdr, ehdr_sz);

    Elf64_Phdr phdrs[kPhNum]{};
    phdrs[0].p_type = PT_LOAD;
    phdrs[0].p_flags = PF_R;
    phdrs[0].p_offset = 0;
    phdrs[0].p_filesz = buf.size();
    phdrs[0].p_memsz = buf.size();

    phdrs[1].p_type = PT_DYNAMIC;
    phdrs[1].p_flags = PF_R | PF_W;
    phdrs[1].p_offset = dyn_off;
    phdrs[1].p_filesz = dyn_sz;
    phdrs[1].p_memsz = dyn_sz;
    std::memcpy(buf.data() + ehdr_sz, phdrs, phdr_sz);

    Elf64_Dyn dyns[2]{};
    dyns[0].d_tag = with_relr ? 36 : DT_FLAGS;
    dyns[0].d_un.d_val = 0;
    dyns[1].d_tag = DT_NULL;
    std::memcpy(buf.data() + dyn_off, dyns, dyn_sz);
    return buf;
}

}  // namespace

int main() {
    tonic_linker_init();

    void* vm = tonic_jni_create_vm();
    assert(vm != nullptr);
    auto* env = static_cast<JNIEnv*>(tonic_jni_thread_env());
    assert(env != nullptr);
    assert(env->GetVersion() == JNI_VERSION_1_6);
    tonic_jni_destroy_vm();

    TonicElfInfo info{};
    const uint8_t bad[4] = {0, 1, 2, 3};
    assert(tonic_elf_probe(bad, sizeof(bad), &info) == -1);

    const auto elf_relr = build_synthetic_elf(true);
    assert(tonic_elf_probe(elf_relr.data(), elf_relr.size(), &info) == 0);
    assert(info.machine == EM_X86_64);
    assert(info.type == ET_DYN);
    assert(info.load_segments == 1);
    assert(info.has_dynamic == 1);
    assert(info.has_relr == 1);
    assert(info.has_textrel == 0);

    std::printf("tonic_native_test: ok\n");
    return 0;
}
