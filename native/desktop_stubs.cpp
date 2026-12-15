// Headless replacements for Cordial's desktop-only JNI class registration.
//
// Tonic strips accessibility/AT-SPI, clipboard, and PipeWire audio classes.
// The Java registration call sites stay intact so adapted `android_classes.cpp`
// can be copied with only its dependencies stubbed here. `org.fmod.FMOD`
// answers `supportsAAudio()` true when Tonic's silent-null AAudio sink is
// linked, which is the same one-way gate FMOD queries before dlopening
// libaaudio.so.

#include <jnivm.h>

extern "C" int tonic_audio_available(void);

namespace cordial {

namespace {

class FmodAudio : public jnivm::Object {
public:
    static jboolean checkInit(jnivm::ENV*, jnivm::Class*) { return JNI_TRUE; }

    static jboolean supportsLowLatency(jnivm::ENV*, jnivm::Class*) {
        return JNI_FALSE;
    }

    static jboolean supportsAAudio(jnivm::ENV*, jnivm::Class*) {
        return tonic_audio_available() ? JNI_TRUE : JNI_FALSE;
    }

    static void Register(jnivm::ENV* env) {
        env->GetClass<FmodAudio>("org/fmod/FMOD");
        auto c = env->GetClass("org/fmod/FMOD");
        c->Hook(env, "checkInit", &FmodAudio::checkInit);
        c->Hook(env, "supportsLowLatency", &FmodAudio::supportsLowLatency);
        c->Hook(env, "supportsAAudio", &FmodAudio::supportsAAudio);
    }
};

}  // namespace

void register_accessibility_classes(jnivm::ENV*) {}

void register_clipboard_classes(jnivm::ENV*) {}

void register_audio_classes(jnivm::ENV* env) {
    FmodAudio::Register(env);
}

}  // namespace cordial
