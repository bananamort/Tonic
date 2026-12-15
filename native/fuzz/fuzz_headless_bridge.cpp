#include "../aaudio.h"
#include "../game_activity.h"
#include "../opensles.h"

#include <cstddef>
#include <cstdint>
#include <cstring>
#include <limits>

namespace {

uint8_t byte_at(const uint8_t* data, size_t size, size_t index) {
    return index < size ? data[index] : 0;
}

void fuzz_window(const uint8_t* data, size_t size) {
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
}

void fuzz_aaudio(const uint8_t* data, size_t size) {
    const uint8_t d0 = byte_at(data, size, 0);
    const uint8_t d1 = byte_at(data, size, 1);
    const uint8_t d2 = byte_at(data, size, 2);
    const uint8_t d3 = byte_at(data, size, 3);

    AAudioStreamBuilder* builder = nullptr;
    if (AAudio_createStreamBuilder(&builder) != AAUDIO_OK || builder == nullptr) {
        return;
    }
    AAudioStreamBuilder_setDirection(
        builder, (d0 & 1) ? AAUDIO_DIRECTION_INPUT : AAUDIO_DIRECTION_OUTPUT);
    AAudioStreamBuilder_setFormat(builder,
                                  static_cast<aaudio_format_t>((d1 % 6) - 1));
    AAudioStreamBuilder_setBufferCapacityInFrames(
        builder, static_cast<int32_t>((d0 % 128) * 16));
    AAudioStreamBuilder_setPerformanceMode(builder, static_cast<int32_t>(d2));
    AAudioStreamBuilder_setUsage(builder, static_cast<int32_t>(d2));
    AAudioStreamBuilder_setInputPreset(builder, static_cast<int32_t>(d2));
    // Keep callbacks null: the null-callback path must never spawn a thread.
    AAudioStreamBuilder_setDataCallback(builder, nullptr, nullptr);
    AAudioStreamBuilder_setErrorCallback(builder, nullptr, nullptr);

    AAudioStream* stream = nullptr;
    if (AAudioStreamBuilder_openStream(builder, &stream) == AAUDIO_OK &&
        stream != nullptr) {
        (void)AAudioStream_getSampleRate(stream);
        (void)AAudioStream_getChannelCount(stream);
        (void)AAudioStream_getFormat(stream);
        (void)AAudioStream_getFramesPerBurst(stream);
        (void)AAudioStream_getBufferCapacityInFrames(stream);
        (void)AAudioStream_getBufferSizeInFrames(stream);
        (void)AAudioStream_setBufferSizeInFrames(
            stream, static_cast<int32_t>((d1 % 128) * 8));
        (void)AAudioStream_getXRunCount(stream);

        uint8_t buffer[4096] = {};
        (void)AAudioStream_read(stream, buffer, static_cast<int32_t>(d0), 0);
        (void)AAudioStream_requestStart(stream);
        const int32_t large =
            static_cast<int32_t>((static_cast<uint32_t>(d2) << 24) |
                                 (static_cast<uint32_t>(d3) << 16) |
                                 (static_cast<uint32_t>(d1) << 8) | d0);
        (void)AAudioStream_read(stream, buffer, large, 0);
        (void)AAudioStream_read(stream, buffer, std::numeric_limits<int32_t>::max(), 0);
        (void)AAudioStream_read(stream, buffer,
                                std::numeric_limits<int32_t>::max() - 1, 0);
        (void)AAudioStream_read(stream, buffer, -1, 0);
        (void)AAudioStream_read(stream, buffer, 0, 0);
        (void)AAudioStream_requestPause(stream);
        (void)AAudioStream_requestStart(stream);
        (void)AAudioStream_requestStop(stream);
        (void)AAudioStream_getState(stream);
        aaudio_stream_state_t next = 0;
        (void)AAudioStream_waitForStateChange(stream, 0, &next, 0);
        (void)AAudioStream_close(stream);
    }
    (void)AAudioStreamBuilder_delete(builder);
}

void fuzz_opensl(const uint8_t* data, size_t size) {
    const uint8_t d0 = byte_at(data, size, 4);
    const uint8_t d1 = byte_at(data, size, 5);
    const uint8_t d2 = byte_at(data, size, 6);
    const uint8_t d3 = byte_at(data, size, 7);

    SLObjectItf engine = nullptr;
    const SLInterfaceID engine_ids[] = {SL_IID_ENGINE};
    const SLboolean engine_required[] = {SL_BOOLEAN_TRUE};
    if (slCreateEngine(&engine, 0, nullptr, d0 & 1, engine_ids,
                       engine_required) != SL_RESULT_SUCCESS ||
        engine == nullptr) {
        return;
    }
    (void)(*engine)->Realize(engine, SL_BOOLEAN_FALSE);
    SLuint32 state = 0;
    (void)(*engine)->GetState(engine, &state);
    SLEngineItf engine_iface = nullptr;
    if ((*engine)->GetInterface(engine, SL_IID_ENGINE, &engine_iface) !=
            SL_RESULT_SUCCESS ||
        engine_iface == nullptr) {
        (*engine)->Destroy(engine);
        return;
    }

    SLObjectItf mix = nullptr;
    const SLInterfaceID mix_ids[] = {SL_IID_OUTPUTMIX};
    const SLboolean mix_required[] = {SL_BOOLEAN_TRUE};
    if ((*engine_iface)
            ->CreateOutputMix(engine_iface, &mix, d1 & 1, mix_ids,
                              mix_required) != SL_RESULT_SUCCESS ||
        mix == nullptr) {
        (*engine)->Destroy(engine);
        return;
    }
    (void)(*mix)->Realize(mix, SL_BOOLEAN_FALSE);

    const SLuint32 locator_choices[] = {
        SL_DATALOCATOR_ANDROIDSIMPLEBUFFERQUEUE,
        SL_DATALOCATOR_BUFFERQUEUE,
        0x12345678u,
    };
    SLDataLocator_AndroidSimpleBufferQueue src_locator = {
        locator_choices[d2 % 3],
        static_cast<SLuint32>(d3 % 8),
    };
    SLDataFormat_PCM format = {
        SL_DATAFORMAT_PCM,
        static_cast<SLuint32>(d1 % 8),
        (d2 & 1) ? 0u : 48000u * 1000u,
        static_cast<SLuint32>(8u * (1 + (d3 % 4))),
        static_cast<SLuint32>(8u * (1 + (d2 % 4))),
        3,
        (d1 & 1) ? SL_BYTEORDER_BIGENDIAN : SL_BYTEORDER_LITTLEENDIAN,
    };
    SLAndroidDataFormat_PCM_EX format_ex = {
        SL_ANDROID_DATAFORMAT_PCM_EX,
        static_cast<SLuint32>(d1 % 8),
        (d2 & 1) ? 0u : 48000u * 1000u,
        static_cast<SLuint32>(8u * (1 + (d3 % 4))),
        static_cast<SLuint32>(8u * (1 + (d2 % 4))),
        3,
        (d1 & 1) ? SL_BYTEORDER_BIGENDIAN : SL_BYTEORDER_LITTLEENDIAN,
        (d2 & 4) ? SL_ANDROID_PCM_REPRESENTATION_SIGNED_INT : 2u,
    };
    SLDataLocator_OutputMix sink_locator = {
        SL_DATALOCATOR_OUTPUTMIX,
        (d2 & 2) ? const_cast<void*>(static_cast<const void*>(mix)) : nullptr,
    };
    SLDataSource source = {
        &src_locator,
        (d0 % 2) ? static_cast<void*>(&format_ex) : static_cast<void*>(&format),
    };
    SLDataSink sink = {&sink_locator, nullptr};

    const SLInterfaceID requested_ids[] = {
        SL_IID_PLAY,
        SL_IID_ANDROIDSIMPLEBUFFERQUEUE,
        SL_IID_BUFFERQUEUE,
        SL_IID_VOLUME,
        SL_IID_ANDROIDCONFIGURATION,
    };
    const SLboolean required[] = {
        SL_BOOLEAN_TRUE,
        SL_BOOLEAN_TRUE,
        (d0 & 2) != 0,
        SL_BOOLEAN_FALSE,
        SL_BOOLEAN_FALSE,
    };
    SLObjectItf player = nullptr;
    if ((*engine_iface)
            ->CreateAudioPlayer(engine_iface, &player, &source, &sink, 5,
                                requested_ids, required) == SL_RESULT_SUCCESS &&
        player != nullptr) {
        (void)(*player)->Realize(player, SL_BOOLEAN_FALSE);
        (void)(*player)->GetState(player, &state);

        SLPlayItf play = nullptr;
        SLAndroidSimpleBufferQueueItf queue = nullptr;
        SLBufferQueueItf generic_queue = nullptr;
        SLVolumeItf volume = nullptr;
        (void)(*player)->GetInterface(player, SL_IID_PLAY, &play);
        (void)(*player)->GetInterface(
            player, SL_IID_ANDROIDSIMPLEBUFFERQUEUE, &queue);
        (void)(*player)->GetInterface(player, SL_IID_BUFFERQUEUE,
                                      &generic_queue);
        (void)(*player)->GetInterface(player, SL_IID_VOLUME, &volume);

        if (play != nullptr) {
            const SLuint32 states[] = {
                SL_PLAYSTATE_STOPPED,
                SL_PLAYSTATE_PAUSED,
                SL_PLAYSTATE_PLAYING,
            };
            (void)(*play)->SetPlayState(play, states[d0 % 3]);
            (void)(*play)->GetPlayState(play, &state);
            (void)(*play)->GetDuration(play, nullptr);
            (void)(*play)->GetPosition(play, nullptr);
        }
        uint8_t pcm[64] = {};
        const SLuint32 pcm_size = static_cast<SLuint32>((d1 % 64) + 1);
        if (queue != nullptr) {
            (void)(*queue)->RegisterCallback(queue, nullptr, nullptr);
            (void)(*queue)->Enqueue(queue, pcm, pcm_size);
            (void)(*queue)->Enqueue(queue, pcm, pcm_size);
            SLAndroidSimpleBufferQueueState queue_state = {};
            (void)(*queue)->GetState(queue, &queue_state);
            (void)(*queue)->Clear(queue);
        }
        if (generic_queue != nullptr) {
            (void)(*generic_queue)->Enqueue(generic_queue, pcm, pcm_size);
            SLBufferQueueState queue_state = {};
            (void)(*generic_queue)->GetState(generic_queue, &queue_state);
            (void)(*generic_queue)->Clear(generic_queue);
        }
        if (volume != nullptr) {
            const SLmillibel level = static_cast<SLmillibel>(d2) - 128;
            (void)(*volume)->SetVolumeLevel(volume, level);
            SLmillibel current = 0;
            (void)(*volume)->GetVolumeLevel(volume, &current);
            (void)(*volume)->SetMute(volume, d0 & 1);
            SLboolean muted = SL_BOOLEAN_FALSE;
            (void)(*volume)->GetMute(volume, &muted);
        }
        (void)(*player)->Destroy(player);
    }
    (void)(*mix)->Destroy(mix);
    (void)(*engine)->Destroy(engine);
}

}  // namespace

extern "C" int LLVMFuzzerTestOneInput(const uint8_t* data, size_t size) {
    fuzz_window(data, size);
    fuzz_aaudio(data, size);
    fuzz_opensl(data, size);
    return 0;
}
