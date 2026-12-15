#pragma once

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct TonicAudioSmokeReport {
    int32_t sample_rate;
    int32_t channels;
    int32_t format;
    int32_t frames_per_burst;
    int32_t buffer_capacity;
    int32_t input_read_frames;
    int32_t input_all_zero;
    uint64_t aaudio_streams_opened;
    uint64_t aaudio_streams_closed;
    int32_t engine_realized;
    int32_t output_mix_created;
    int32_t audio_player_created;
    int32_t play_interface_present;
    int32_t buffer_queue_supported;
    uint64_t opensl_engines_created;
} TonicAudioSmokeReport;

int tonic_audio_run_smoke(TonicAudioSmokeReport* out);

#ifdef __cplusplus
}
#endif
