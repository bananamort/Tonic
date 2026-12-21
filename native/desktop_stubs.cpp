// Headless replacements for Cordial's desktop-only JNI class registration.
//
// Tonic strips accessibility/AT-SPI, real clipboard I/O, and PipeWire audio
// classes. The Java registration call sites stay intact so adapted
// `android_classes.cpp` can be copied with only its dependencies stubbed here.
// `org.fmod.FMOD` answers `supportsAAudio()` true when Tonic's silent-null
// AAudio sink is linked, which is the same one-way gate FMOD queries before
// dlopening libaaudio.so.
//
// `android.media.AudioManager` and `android.media.AudioDeviceInfo` are kept
// because the engine's own device picker queries `getDevices(int)` even when
// audio output is a silent null sink. With no PipeWire/Pulse/ALSA devices,
// `getDevices` honestly answers with an empty array and records the placeholder
// in Tonic's central unimplemented report instead of inventing hardware.

#include <jnivm.h>

#include <atomic>
#include <cstdint>
#include <cstring>
#include <memory>
#include <string>

extern "C" int tonic_audio_available(void);

static std::atomic<uint64_t> g_fmod_supports_aaudio_calls{0};

// Weak so the native CTest executables can link this archive without the Rust
// runtime's central reporter. The runtime binary retains the definition.
extern "C" void cordial_unimplemented_record(unsigned int kind,
                                             const char* detail) __attribute__((weak));

namespace cordial {

namespace {

using jnivm::Class;
using jnivm::ENV;
using jnivm::Object;
using jnivm::String;

void record_placeholder(const char* detail) {
    using RecordFn = void (*)(unsigned int, const char*);
    RecordFn fn = &cordial_unimplemented_record;
    if (fn != nullptr) {
        fn(3u, detail);
    }
}

class FmodAudio final : public Object {
public:
    static jboolean checkInit(ENV*, Class*) { return JNI_TRUE; }

    static jboolean supportsLowLatency(ENV*, Class*) {
        return JNI_FALSE;
    }

    static jboolean supportsAAudio(ENV*, Class*) {
        g_fmod_supports_aaudio_calls.fetch_add(1, std::memory_order_relaxed);
        return tonic_audio_available() ? JNI_TRUE : JNI_FALSE;
    }

    static void Register(ENV* env) {
        env->GetClass<FmodAudio>("org/fmod/FMOD");
        auto c = env->GetClass("org/fmod/FMOD");
        c->Hook(env, "checkInit", &FmodAudio::checkInit);
        c->Hook(env, "supportsLowLatency", &FmodAudio::supportsLowLatency);
        c->Hook(env, "supportsAAudio", &FmodAudio::supportsAAudio);
    }
};

class CharSequence final : public String {
public:
    explicit CharSequence(const std::string& v) : String(v) {}
    static void Register(ENV* env) {
        env->GetClass<CharSequence>("java/lang/CharSequence");
    }
};

inline std::shared_ptr<CharSequence> chars(const std::string& v) {
    return std::make_shared<CharSequence>(v);
}

inline std::shared_ptr<String> str(const std::string& v) {
    return std::make_shared<String>(v);
}

class AudioDeviceInfo final : public Object {
public:
    jint id = 0;
    jint type = 0;
    bool source = false;
    std::string product_name;

    static std::shared_ptr<jnivm::Array<jint>> sample_rates(ENV*, Object*) {
        static const jint kRates[] = {8000, 11025, 16000, 22050, 32000, 44100, 48000};
        auto out = std::make_shared<jnivm::Array<jint>>(
            static_cast<jsize>(sizeof(kRates) / sizeof(kRates[0])));
        std::memcpy(out->getArray(), kRates, sizeof(kRates));
        return out;
    }

    static std::shared_ptr<jnivm::Array<jint>> channel_counts(ENV*, Object*) {
        static const jint kCounts[] = {1, 2};
        auto out = std::make_shared<jnivm::Array<jint>>(2);
        std::memcpy(out->getArray(), kCounts, sizeof(kCounts));
        return out;
    }

    static std::shared_ptr<jnivm::Array<jint>> encodings(ENV*, Object*) {
        auto out = std::make_shared<jnivm::Array<jint>>(1);
        out->getArray()[0] = 2;  // ENCODING_PCM_16BIT
        return out;
    }

    static jint getId(ENV*, Object* self) { return self_of(self)->id; }
    static jint getType(ENV*, Object* self) { return self_of(self)->type; }
    static jboolean isSource(ENV*, Object* self) {
        return self_of(self)->source ? JNI_TRUE : JNI_FALSE;
    }
    static std::shared_ptr<CharSequence> getProductName(ENV*, Object* self) {
        return chars(self_of(self)->product_name);
    }
    static std::shared_ptr<String> getProductNameStr(ENV*, Object* self) {
        return str(self_of(self)->product_name);
    }

    static void Register(ENV* env) {
        CharSequence::Register(env);
        env->GetClass<AudioDeviceInfo>("android/media/AudioDeviceInfo");
        auto c = env->GetClass("android/media/AudioDeviceInfo");
        c->HookInstanceFunction(env, "getId", &AudioDeviceInfo::getId);
        c->HookInstanceFunction(env, "getType", &AudioDeviceInfo::getType);
        c->HookInstanceFunction(env, "isSource", &AudioDeviceInfo::isSource);
        c->HookInstanceFunction(env, "getProductName", &AudioDeviceInfo::getProductName);
        c->HookInstanceFunction(env, "getProductName", &AudioDeviceInfo::getProductNameStr);
        c->HookInstanceFunction(env, "getSampleRates", &AudioDeviceInfo::sample_rates);
        c->HookInstanceFunction(env, "getChannelCounts", &AudioDeviceInfo::channel_counts);
        c->HookInstanceFunction(env, "getEncodings", &AudioDeviceInfo::encodings);
    }

private:
    static AudioDeviceInfo* self_of(Object* o) {
        static AudioDeviceInfo fallback;
        auto* d = dynamic_cast<AudioDeviceInfo*>(o);
        return d ? d : &fallback;
    }
};

class AudioManager final : public Object {
public:
    static std::shared_ptr<jnivm::Array<AudioDeviceInfo>> getDevices(ENV*, Object*, jint flags) {
        static std::atomic<bool> announced{false};
        if (!announced.exchange(true)) {
            (void)flags;
            record_placeholder(
                "AudioManager.getDevices(int) -> an empty AudioDeviceInfo[] "
                "(headless silent-null audio sink has no devices)");
        }
        return std::make_shared<jnivm::Array<AudioDeviceInfo>>(0);
    }

    static std::shared_ptr<AudioDeviceInfo> getCommunicationDevice(ENV*, Object*) {
        static std::atomic<bool> announced{false};
        if (!announced.exchange(true)) {
            record_placeholder(
                "AudioManager.getCommunicationDevice() -> null "
                "(headless silent-null audio sink has no communication device)");
        }
        return nullptr;
    }

    static jboolean isMicrophoneMute(ENV*, Object*) { return JNI_FALSE; }
    static jboolean isVolumeFixed(ENV*, Object*) { return JNI_FALSE; }
    static jboolean isSpeakerphoneOn(ENV*, Object*) { return JNI_TRUE; }
    static jboolean isMusicActive(ENV*, Object*) { return JNI_FALSE; }

    static void Register(ENV* env) {
        env->GetClass<AudioManager>("android/media/AudioManager");
        auto c = env->GetClass("android/media/AudioManager");
        c->HookInstanceFunction(env, "getDevices", &AudioManager::getDevices);
        c->HookInstanceFunction(env, "getCommunicationDevice",
                                &AudioManager::getCommunicationDevice);
        c->HookInstanceFunction(env, "isMicrophoneMute", &AudioManager::isMicrophoneMute);
        c->HookInstanceFunction(env, "isVolumeFixed", &AudioManager::isVolumeFixed);
        c->HookInstanceFunction(env, "isSpeakerphoneOn", &AudioManager::isSpeakerphoneOn);
        c->HookInstanceFunction(env, "isMusicActive", &AudioManager::isMusicActive);
    }
};

}  // namespace

void register_accessibility_classes(jnivm::ENV*) {}

// Tonic has no clipboard surface; the shared message-bus classes are
// registered directly from `cordial_register_android_classes`.
void register_clipboard_classes(jnivm::ENV*) {}

void register_audio_classes(jnivm::ENV* env) {
    FmodAudio::Register(env);
    AudioDeviceInfo::Register(env);
    AudioManager::Register(env);
}

}  // namespace cordial

extern "C" uint64_t tonic_fmod_supports_aaudio_calls(void) {
    return g_fmod_supports_aaudio_calls.load(std::memory_order_relaxed);
}
