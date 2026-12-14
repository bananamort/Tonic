#include "../audio_null.h"
#include "../game_activity.h"

#include <cstddef>
#include <cstdint>

extern "C" int LLVMFuzzerTestOneInput(const uint8_t* data, size_t size) {
    tonic_game_activity_reset();
    void* window = tonic_game_activity_native_window();

    for (size_t i = 0; i + 2 < size; i += 3) {
        const uint8_t op = static_cast<uint8_t>(data[i] % 16);
        const uint8_t a = data[i + 1];
        const uint8_t b = data[i + 2];
        switch (op) {
            case 0:
                (void)tonic_game_activity_set_focus(a & 1);
                break;
            case 1:
                (void)tonic_game_activity_start(1 + (a % 2048), 1 + (b % 2048),
                                                1 + (a % 4));
                break;
            case 2:
                (void)tonic_game_activity_pause();
                break;
            case 3:
                (void)tonic_game_activity_resume();
                break;
            case 4:
                (void)tonic_game_activity_stop();
                break;
            case 5:
                (void)tonic_game_activity_destroy();
                break;
            case 6:
                (void)tonic_game_activity_set_surface_size(1 + (a % 2048),
                                                           1 + (b % 2048),
                                                           1 + (b % 4));
                break;
            case 7:
                (void)ANativeWindow_setBuffersGeometry(window, a, b, a % 4);
                break;
            case 8:
                ANativeWindow_acquire(window);
                break;
            case 9:
                ANativeWindow_release(window);
                break;
            case 10:
                (void)ANativeWindow_getWidth(window);
                (void)ANativeWindow_getHeight(window);
                (void)ANativeWindow_getFormat(window);
                break;
            case 11:
                (void)ANativeWindow_lock(window, nullptr, nullptr);
                (void)ANativeWindow_unlockAndPost(window);
                break;
            case 12:
                (void)tonic_game_activity_state();
                (void)tonic_game_activity_state_name();
                break;
            case 13:
                (void)tonic_game_activity_has_focus();
                break;
            case 14:
                (void)tonic_game_activity_native_window();
                break;
            default:
                (void)tonic_game_activity_width();
                (void)tonic_game_activity_height();
                break;
        }
    }

    AAudioStreamBuilder* builder = nullptr;
    if (AAudio_createStreamBuilder(&builder) == AAUDIO_OK && builder != nullptr) {
        const uint8_t d0 = size > 0 ? data[0] : 0;
        const uint8_t d1 = size > 1 ? data[1] : 0;
        AAudioStreamBuilder_setDirection(
            builder,
            (d0 & 1) ? AAUDIO_DIRECTION_INPUT : AAUDIO_DIRECTION_OUTPUT);
        AAudioStreamBuilder_setFormat(
            builder, static_cast<aaudio_format_t>((d1 % 6) - 1));
        AAudioStreamBuilder_setBufferCapacityInFrames(
            builder, static_cast<int32_t>((d0 % 128) * 16));
        AAudioStreamBuilder_setDataCallback(builder, nullptr, nullptr);
        AAudioStreamBuilder_setErrorCallback(builder, nullptr, nullptr);
        AAudioStream* stream = nullptr;
        if (AAudioStreamBuilder_openStream(builder, &stream) == AAUDIO_OK &&
            stream != nullptr) {
            uint8_t buffer[4096] = {};
            const int32_t frames = static_cast<int32_t>(d0 % 128);
            (void)AAudioStream_read(stream, buffer, frames, 0);
            (void)AAudioStream_requestStart(stream);
            (void)AAudioStream_read(stream, buffer, frames, 0);
            (void)AAudioStream_requestPause(stream);
            (void)AAudioStream_requestStop(stream);
            (void)AAudioStream_getState(stream);
            (void)AAudioStream_getSampleRate(stream);
            (void)AAudioStream_getChannelCount(stream);
            (void)AAudioStream_getFormat(stream);
            (void)AAudioStream_getFramesPerBurst(stream);
            (void)AAudioStream_getBufferCapacityInFrames(stream);
            (void)AAudioStream_getBufferSizeInFrames(stream);
            (void)AAudioStream_setBufferSizeInFrames(
                stream, static_cast<int32_t>((d1 % 128) * 8));
            (void)AAudioStream_getXRunCount(stream);
            (void)AAudioStream_close(stream);
        }
        (void)AAudioStreamBuilder_delete(builder);
    }
    return 0;
}
