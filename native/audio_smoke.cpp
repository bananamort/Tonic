// Minimal native smoke exercise for the silent-null AAudio/OpenSL bridge.
// Rust exposes only this report through safe bindings; the ABI object model
// lives in aaudio.cpp and opensles.cpp.

#include "audio_smoke.h"
#include "aaudio.h"
#include "opensles.h"

#include <cstddef>
#include <cstdint>
#include <cstring>

namespace {

bool aaudio_checks(TonicAudioSmokeReport* out) {
    const uint64_t opened_before = tonic_aaudio_streams_opened();
    const uint64_t closed_before = tonic_aaudio_streams_closed();

    AAudioStreamBuilder* builder = nullptr;
    if (AAudio_createStreamBuilder(&builder) != AAUDIO_OK || builder == nullptr) {
        return false;
    }
    AAudioStreamBuilder_setDirection(builder, AAUDIO_DIRECTION_OUTPUT);
    AAudioStreamBuilder_setFormat(builder, AAUDIO_FORMAT_PCM_FLOAT);
    AAudioStreamBuilder_setBufferCapacityInFrames(builder, 9216);
    AAudioStream* output = nullptr;
    if (AAudioStreamBuilder_openStream(builder, &output) != AAUDIO_OK ||
        output == nullptr) {
        AAudioStreamBuilder_delete(builder);
        return false;
    }
    AAudioStreamBuilder_delete(builder);

    out->sample_rate = AAudioStream_getSampleRate(output);
    out->channels = AAudioStream_getChannelCount(output);
    out->format = AAudioStream_getFormat(output);
    out->frames_per_burst = AAudioStream_getFramesPerBurst(output);
    out->buffer_capacity = AAudioStream_getBufferCapacityInFrames(output);
    if (out->sample_rate != 48000 || out->channels != 2 ||
        out->format != AAUDIO_FORMAT_PCM_FLOAT ||
        out->frames_per_burst != 1024 || out->buffer_capacity != 9216 ||
        AAudioStream_getBufferSizeInFrames(output) != 9216 ||
        AAudioStream_getState(output) != AAUDIO_STREAM_STATE_OPEN) {
        AAudioStream_close(output);
        return false;
    }
    if (AAudioStream_setBufferSizeInFrames(output, 2048) != 2048 ||
        AAudioStream_getBufferSizeInFrames(output) != 2048 ||
        AAudioStream_setBufferSizeInFrames(output, 0) != 1 ||
        AAudioStream_getBufferSizeInFrames(output) != 1 ||
        AAudioStream_setBufferSizeInFrames(output, 100000) != 9216 ||
        AAudioStream_getBufferSizeInFrames(output) != 9216) {
        AAudioStream_close(output);
        return false;
    }
    aaudio_stream_state_t next_state = AAUDIO_STREAM_STATE_UNINITIALIZED;
    if (AAudioStream_waitForStateChange(output, AAUDIO_STREAM_STATE_OPEN,
                                        &next_state, 0) != AAUDIO_ERROR_TIMEOUT ||
        next_state != AAUDIO_STREAM_STATE_OPEN) {
        AAudioStream_close(output);
        return false;
    }
    next_state = AAUDIO_STREAM_STATE_UNINITIALIZED;
    if (AAudioStream_waitForStateChange(
            output, AAUDIO_STREAM_STATE_UNINITIALIZED, &next_state, 0) !=
            AAUDIO_OK ||
        next_state != AAUDIO_STREAM_STATE_OPEN) {
        AAudioStream_close(output);
        return false;
    }
    if (AAudioStream_requestStart(output) != AAUDIO_OK ||
        AAudioStream_getState(output) != AAUDIO_STREAM_STATE_STARTED ||
        AAudioStream_requestPause(output) != AAUDIO_OK ||
        AAudioStream_getState(output) != AAUDIO_STREAM_STATE_PAUSED ||
        AAudioStream_requestStop(output) != AAUDIO_OK ||
        AAudioStream_getState(output) != AAUDIO_STREAM_STATE_STOPPED ||
        AAudioStream_close(output) != AAUDIO_OK) {
        return false;
    }

    AAudioStreamBuilder* default_builder = nullptr;
    if (AAudio_createStreamBuilder(&default_builder) != AAUDIO_OK ||
        default_builder == nullptr) {
        return false;
    }
    AAudioStreamBuilder_setDirection(default_builder, AAUDIO_DIRECTION_OUTPUT);
    AAudioStreamBuilder_setFormat(default_builder, AAUDIO_FORMAT_PCM_FLOAT);
    AAudioStream* default_output = nullptr;
    if (AAudioStreamBuilder_openStream(default_builder, &default_output) !=
            AAUDIO_OK ||
        default_output == nullptr) {
        AAudioStreamBuilder_delete(default_builder);
        return false;
    }
    AAudioStreamBuilder_delete(default_builder);
    if (AAudioStream_getFramesPerBurst(default_output) != 1024 ||
        AAudioStream_getBufferCapacityInFrames(default_output) != 1024 ||
        AAudioStream_getBufferSizeInFrames(default_output) != 1024 ||
        AAudioStream_close(default_output) != AAUDIO_OK) {
        return false;
    }

    AAudioStreamBuilder* input_builder = nullptr;
    if (AAudio_createStreamBuilder(&input_builder) != AAUDIO_OK ||
        input_builder == nullptr) {
        return false;
    }
    AAudioStreamBuilder_setDirection(input_builder, AAUDIO_DIRECTION_INPUT);
    AAudioStreamBuilder_setFormat(input_builder, AAUDIO_FORMAT_PCM_I16);
    AAudioStream* input = nullptr;
    if (AAudioStreamBuilder_openStream(input_builder, &input) != AAUDIO_OK ||
        input == nullptr) {
        AAudioStreamBuilder_delete(input_builder);
        return false;
    }
    AAudioStreamBuilder_delete(input_builder);

    uint8_t probe[2] = {};
    if (AAudioStream_read(input, probe, 1, 0) != AAUDIO_ERROR_INVALID_STATE ||
        AAudioStream_requestStart(input) != AAUDIO_OK) {
        AAudioStream_close(input);
        return false;
    }
    uint8_t zeros[480 * 2];
    std::memset(zeros, 0xAA, sizeof(zeros));
    const aaudio_result_t read_frames =
        AAudioStream_read(input, zeros, 480, 1000000000);
    if (read_frames != 480) {
        AAudioStream_close(input);
        return false;
    }
    out->input_read_frames = read_frames;
    bool all_zero = true;
    for (uint8_t byte : zeros) {
        if (byte != 0) {
            all_zero = false;
            break;
        }
    }
    out->input_all_zero = all_zero ? 1 : 0;
    if (!all_zero || AAudioStream_requestStop(input) != AAUDIO_OK ||
        AAudioStream_close(input) != AAUDIO_OK) {
        return false;
    }

    out->aaudio_streams_opened =
        tonic_aaudio_streams_opened() - opened_before;
    out->aaudio_streams_closed =
        tonic_aaudio_streams_closed() - closed_before;
    return out->aaudio_streams_opened == 3 &&
           out->aaudio_streams_closed == 3;
}

bool opensl_checks(TonicAudioSmokeReport* out) {
    const uint64_t engines_before = tonic_opensl_engines_created();
    SLObjectItf engine = nullptr;
    if (slCreateEngine(&engine, 0, nullptr, 0, nullptr, nullptr) !=
            SL_RESULT_SUCCESS ||
        engine == nullptr) {
        return false;
    }
    SLuint32 state = 0;
    SLEngineItf engine_iface = nullptr;
    if ((*engine)->Realize(engine, SL_BOOLEAN_FALSE) != SL_RESULT_SUCCESS ||
        (*engine)->GetState(engine, &state) != SL_RESULT_SUCCESS ||
        state != SL_OBJECT_STATE_REALIZED ||
        (*engine)->GetInterface(engine, SL_IID_ENGINE, &engine_iface) !=
            SL_RESULT_SUCCESS ||
        engine_iface == nullptr) {
        (*engine)->Destroy(engine);
        return false;
    }
    out->engine_realized = 1;

    SLObjectItf mix = nullptr;
    if ((*engine_iface)->CreateOutputMix(engine_iface, &mix, 0, nullptr,
                                         nullptr) != SL_RESULT_SUCCESS ||
        mix == nullptr) {
        (*engine)->Destroy(engine);
        return false;
    }
    if ((*mix)->Realize(mix, SL_BOOLEAN_FALSE) != SL_RESULT_SUCCESS ||
        (*mix)->GetState(mix, &state) != SL_RESULT_SUCCESS ||
        state != SL_OBJECT_STATE_REALIZED) {
        (*mix)->Destroy(mix);
        (*engine)->Destroy(engine);
        return false;
    }
    out->output_mix_created = 1;

    SLDataLocator_AndroidSimpleBufferQueue src_locator = {
        SL_DATALOCATOR_ANDROIDSIMPLEBUFFERQUEUE, 4};
    SLDataFormat_PCM format = {SL_DATAFORMAT_PCM, 2, 48000 * 1000, 16, 16, 3,
                               SL_BYTEORDER_LITTLEENDIAN};
    SLDataLocator_OutputMix sink_locator = {
        SL_DATALOCATOR_OUTPUTMIX,
        const_cast<void*>(static_cast<const void*>(mix))};
    SLDataSource source = {&src_locator, &format};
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
        SL_BOOLEAN_TRUE,
        SL_BOOLEAN_TRUE,
        SL_BOOLEAN_TRUE,
    };
    SLObjectItf player = nullptr;
    if ((*engine_iface)
            ->CreateAudioPlayer(engine_iface, &player, &source, &sink, 5,
                                requested_ids, required) != SL_RESULT_SUCCESS ||
        player == nullptr) {
        (*mix)->Destroy(mix);
        (*engine)->Destroy(engine);
        return false;
    }
    if ((*player)->Realize(player, SL_BOOLEAN_FALSE) != SL_RESULT_SUCCESS ||
        (*player)->GetState(player, &state) != SL_RESULT_SUCCESS ||
        state != SL_OBJECT_STATE_REALIZED) {
        (*player)->Destroy(player);
        (*mix)->Destroy(mix);
        (*engine)->Destroy(engine);
        return false;
    }
    out->audio_player_created = 1;

    SLPlayItf play = nullptr;
    SLAndroidSimpleBufferQueueItf queue = nullptr;
    SLBufferQueueItf generic_queue = nullptr;
    bool ok =
        (*player)->GetInterface(player, SL_IID_PLAY, &play) ==
            SL_RESULT_SUCCESS &&
        play != nullptr &&
        (*player)->GetInterface(player, SL_IID_ANDROIDSIMPLEBUFFERQUEUE,
                                &queue) == SL_RESULT_SUCCESS &&
        queue != nullptr &&
        (*player)->GetInterface(player, SL_IID_BUFFERQUEUE, &generic_queue) ==
            SL_RESULT_SUCCESS &&
        generic_queue != nullptr;
    if (ok) {
        out->play_interface_present = 1;
        out->buffer_queue_supported = 1;
    }
    (*player)->Destroy(player);
    (*mix)->Destroy(mix);
    (*engine)->Destroy(engine);
    out->opensl_engines_created =
        tonic_opensl_engines_created() - engines_before;
    return ok && out->opensl_engines_created == 1;
}

}  // namespace

extern "C" int tonic_audio_run_smoke(TonicAudioSmokeReport* out) {
    if (out == nullptr) return -1;
    std::memset(out, 0, sizeof(*out));
    if (!tonic_audio_available()) return -2;
    if (!aaudio_checks(out)) return -3;
    if (!opensl_checks(out)) return -4;
    return 0;
}
