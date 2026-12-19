#include "egl_headless.h"
#include "elf_probe.h"
#include "log.h"
#include "utf8.h"

#include <cassert>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <elf.h>
#include <jni.h>
#include <pthread.h>
#include <stdexcept>
#include <thread>
#include <type_traits>
#include <vector>

static_assert(sizeof(char) == 1, "char must be one byte");
#if defined(__aarch64__)
// Measured host glibc aarch64 layouts: 48-byte mutex / 64-byte attr versus
// bionic's 40 / 56-byte objects wrapped by crates/tonic-runtime/src/bionic/pthread.rs.
static_assert(sizeof(pthread_mutex_t) == 48, "unexpected glibc aarch64 pthread_mutex_t size");
static_assert(sizeof(pthread_attr_t) == 64, "unexpected glibc aarch64 pthread_attr_t size");
// Linux/aarch64 uses unsigned char; x86_64 uses signed char. Code that
// promotes a raw byte through plain char must not assume one signedness.
static_assert(!std::is_signed_v<char>, "aarch64 Linux char must be unsigned");
static_assert(std::is_unsigned_v<char>, "aarch64 Linux char must be unsigned");
#endif

extern "C" {
void tonic_linker_init();
void* tonic_jni_create_vm();
void* tonic_jni_env();
void* tonic_jni_thread_env();
void* tonic_jni_process_env();
int tonic_jni_call_onload(void* fn, char* err, size_t err_len);
int cordial_textbox_info(void* out);
void cordial_textbox_focused(long long handle, const char* text, const void* info);
}

namespace {

struct TextBoxInfoMirror {
    float x, y, width, height, font_size;
    int multiline, x_alignment, y_alignment, text_color, font, text_input_type,
        return_key_type, manual_focus_release, text_wrapped, z14;
};

jobject construct_textbox(::JNIEnv* env, jclass box, const char* descriptor,
                          const jvalue* args, float x, float y, float width,
                          float height, float font_size, jint text_color,
                          jint return_key_type, jboolean z14) {
    jmethodID ctor = env->GetMethodID(box, "<init>", descriptor);
    assert(ctor != nullptr);
    jobject obj = env->NewObjectA(box, ctor, const_cast<jvalue*>(args));
    assert(obj != nullptr);
    assert(env->ExceptionCheck() == JNI_FALSE);
    // The constructor hook records the last spec; publish it as focused with
    // null info so the native side falls back to that last-built spec.
    cordial_textbox_focused(1, "", nullptr);
    TextBoxInfoMirror info{};
    assert(cordial_textbox_info(&info) == 1);
    assert(info.x == x);
    assert(info.y == y);
    assert(info.width == width);
    assert(info.height == height);
    assert(info.font_size == font_size);
    assert(info.text_color == text_color);
    assert(info.return_key_type == return_key_type);
    assert(info.z14 == z14);
    return obj;
}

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

jint fake_onload(JavaVM* vm, void*) {
    assert(vm != nullptr);
    assert(vm->functions != nullptr);
    assert(vm->functions->reserved0 != nullptr);
    return JNI_VERSION_1_6;
}

jint throwing_onload(JavaVM*, void*) {
    throw std::runtime_error("boom");
}

bool g_sink_seen = false;
unsigned int g_sink_kind = 99;

void unresolved_sink(unsigned int kind, const char* detail) {
    g_sink_kind = kind;
    g_sink_seen = detail != nullptr &&
                  std::strstr(detail, "Constructed Unresolved symbol") != nullptr;
}

}  // namespace

int main() {
    tonic_linker_init();

    void* vm = tonic_jni_create_vm();
    assert(vm != nullptr);
    assert(tonic_jni_create_vm() == vm);

    auto* env = static_cast<JNIEnv*>(tonic_jni_thread_env());
    assert(env != nullptr);
    assert(env->GetVersion() == JNI_VERSION_1_6);
    assert(env->functions != nullptr);
    assert(env->functions->reserved0 != nullptr);
    assert(tonic_jni_env() != nullptr);
    assert(tonic_jni_process_env() != nullptr);

    // The adapted Cordial framework layer registers org.fmod.FMOD; its
    // supportsAAudio() predicate is backed by Tonic's silent-null AAudio sink.
    jclass fmod = env->FindClass("org/fmod/FMOD");
    assert(fmod != nullptr);
    assert(env->ExceptionCheck() == JNI_FALSE);
    jmethodID check_init = env->GetStaticMethodID(fmod, "checkInit", "()Z");
    assert(check_init != nullptr);
    assert(env->CallStaticBooleanMethod(fmod, check_init) == JNI_TRUE);
    jmethodID supports_aaudio =
        env->GetStaticMethodID(fmod, "supportsAAudio", "()Z");
    assert(supports_aaudio != nullptr);
    assert(env->CallStaticBooleanMethod(fmod, supports_aaudio) == JNI_TRUE);

    // All three NativeTextBoxInfo constructor arities hook and populate the
    // spec: the current fifteen arguments, the padded nineteen newer builds
    // ask for (padding ignored), and the legacy fourteen.
    jclass textbox =
        env->FindClass("com/roblox/engine/jni/model/NativeTextBoxInfo");
    assert(textbox != nullptr);
    {
        jvalue args[19] = {};
        for (int i = 0; i < 5; ++i) args[i].f = 10.0f + static_cast<float>(i);
        args[5].z = JNI_TRUE;  // multiline
        args[6].i = 1;         // x_alignment
        args[7].i = 2;         // y_alignment
        args[8].i = 0x123456;  // text_color
        args[9].i = 3;         // font
        args[10].i = 4;        // text_input_type
        args[11].i = 5;        // return_key_type
        args[12].z = JNI_TRUE; // manual_focus_release
        args[13].z = JNI_FALSE; // text_wrapped
        args[14].z = JNI_TRUE; // z14
        jobject current = construct_textbox(
            env, textbox, "(FFFFFZIIIIIIZZZ)V", args, 10.0f, 11.0f, 12.0f,
            13.0f, 14.0f, 0x123456, 5, JNI_TRUE);
        env->DeleteLocalRef(current);
        for (int i = 0; i < 4; ++i)
            args[15 + i].f = 7.0f + static_cast<float>(i);
        jobject padded = construct_textbox(
            env, textbox, "(FFFFFZIIIIIIZZZFFFF)V", args, 10.0f, 11.0f, 12.0f,
            13.0f, 14.0f, 0x123456, 5, JNI_TRUE);
        env->DeleteLocalRef(padded);
        jobject legacy = construct_textbox(
            env, textbox, "(FFFFFZIIIIIIZZ)V", args, 10.0f, 11.0f, 12.0f,
            13.0f, 14.0f, 0x123456, 5, JNI_FALSE);
        env->DeleteLocalRef(legacy);
    }

    bool worker_ok = false;
    std::thread worker([&] {
        auto* thread_env = static_cast<JNIEnv*>(tonic_jni_thread_env());
        worker_ok = thread_env != nullptr && thread_env->GetVersion() == JNI_VERSION_1_6;
    });
    worker.join();
    assert(worker_ok);

    char err[128] = {};
    assert(tonic_jni_call_onload(reinterpret_cast<void*>(&fake_onload), err,
                                 sizeof(err)) == JNI_VERSION_1_6);
    assert(tonic_jni_call_onload(reinterpret_cast<void*>(&throwing_onload), err,
                                 sizeof(err)) == -2);
    assert(std::strstr(err, "boom") != nullptr);
    assert(tonic_jni_call_onload(nullptr, err, sizeof(err)) == -1);

    tonic_jni_set_unresolved_sink(unresolved_sink);
    Log::debug("JNIVM", "Constructed Unresolved symbol, Class=`x`, Method=`y`");
    assert(g_sink_seen && g_sink_kind == 0);
    g_sink_seen = false;
    Log::debug("JNIVM", "ordinary line");
    assert(!g_sink_seen);
    tonic_jni_set_unresolved_sink(nullptr);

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

    struct TonicNativeSymbol {
        const char* name;
        void* address;
    };
    size_t egl_symbol_count = 0;
    const auto* egl_symbols = static_cast<const TonicNativeSymbol*>(
        tonic_egl_headless_symbols(&egl_symbol_count));
    assert(egl_symbols != nullptr && egl_symbol_count > 0);
    auto has_egl_symbol = [&](const char* name) {
        for (size_t i = 0; i < egl_symbol_count; ++i) {
            if (egl_symbols[i].name != nullptr &&
                std::strcmp(egl_symbols[i].name, name) == 0 &&
                egl_symbols[i].address != nullptr) {
                return true;
            }
        }
        return false;
    };
    for (const char* name : {"eglGetDisplay",
                             "eglSwapBuffers",
                             "glDrawArrays",
                             "glDrawElements",
                             "glDrawArraysInstanced",
                             "glDrawElementsInstanced",
                             "glDrawRangeElements",
                             "glViewport",
                             "glScissor"}) {
        assert(has_egl_symbol(name));
    }
    assert(tonic_headless_egl_configure(
               TONIC_GRAPHICS_MODE_MINIMAL, 1280, 720, 64, 64,
               1, TONIC_DRAW_SKIP_OFF, 1, 5) == 0);
    assert(tonic_headless_egl_configure(
               TONIC_GRAPHICS_MODE_MINIMAL, 1280, 720, 0, 64,
               1, TONIC_DRAW_SKIP_OFF, 1, 5) < 0);

#if defined(__aarch64__)
    // Host glibc keeps its stack canary in a global (not TP+40), so slot 5 is
    // only guaranteed to hold bionic's canary once the patched Tonic linker
    // runtime mirrors it; that end-to-end check lives in phase5_arm64.rs.
    uintptr_t tp = 0;
    __asm__ volatile("mrs %0, tpidr_el0" : "=r"(tp));
    assert(tp != 0);
#endif

    // UTF-8 input decoding (used for Wayland and X11 key events) must mask
    // high-bit bytes as unsigned. On aarch64 char is already unsigned, while
    // x86_64 is signed; the unsigned cast in utf8.h keeps both identical.
    assert(tonic_window::first_utf8_codepoint("A", 1) == 0x41);
    const char e_acute[] = "\xC3\xA9";
    assert(tonic_window::first_utf8_codepoint(e_acute, 2) == 0xE9);
    assert(tonic_window::first_utf8_codepoint(e_acute, 1) == 0);
    const char euro[] = "\xE2\x82\xAC";
    assert(tonic_window::first_utf8_codepoint(euro, 3) == 0x20AC);
    const char emoji[] = "\xF0\x9F\x98\x80";
    assert(tonic_window::first_utf8_codepoint(emoji, 4) == 0x1F600);
    assert(tonic_window::first_utf8_codepoint(nullptr, 1) == 0);

    std::printf("tonic_native_test: ok\n");
    return 0;
}
