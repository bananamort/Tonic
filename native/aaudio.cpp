// Silent-null AAudio bridge for Tonic.
//
// Adapted from Cordial's native/aaudio.cpp (GPL-3.0-or-later). The ABI values
// and state machine come from that file; PipeWire, capture rings, backend
// selection and host-device probing are deliberately stripped. A stream reports
// a stable 48 kHz format and fulfils callbacks with zero-filled bursts on a
// small pump thread only when a non-null data callback is started. With a null
// callback no thread is created at all.

#include "aaudio.h"

#include <algorithm>
#include <atomic>
#include <chrono>
#include <condition_variable>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <mutex>
#include <new>
#include <pthread.h>
#include <thread>
#include <vector>

struct AAudioStreamBuilder {
    aaudio_direction_t direction = AAUDIO_DIRECTION_OUTPUT;
    aaudio_format_t format = AAUDIO_FORMAT_UNSPECIFIED;
    int32_t buffer_capacity = 0;
    aaudio_performance_mode_t performance_mode = 0;
    aaudio_usage_t usage = 0;
    aaudio_input_preset_t input_preset = 0;
    AAudioStream_dataCallback data_callback = nullptr;
    void* data_user = nullptr;
    AAudioStream_errorCallback error_callback = nullptr;
    void* error_user = nullptr;
};

namespace {

constexpr uint32_t kSampleRate = 48000;
constexpr uint32_t kOutputChannels = 2;
constexpr uint32_t kInputChannels = 1;
constexpr int32_t kOutputBurstFrames = 1024;
constexpr int32_t kInputBurstFrames = kSampleRate / 100;
constexpr int32_t kInputRingFrames = kSampleRate / 2;
constexpr auto kPumpInterval = std::chrono::milliseconds(5);

std::atomic<uint64_t> g_streams_opened{0};
std::atomic<uint64_t> g_streams_closed{0};

uint32_t bytes_per_sample(aaudio_format_t format) {
    switch (format) {
        case AAUDIO_FORMAT_PCM_I16:
            return 2;
        case AAUDIO_FORMAT_PCM_I24_PACKED:
            return 3;
        case AAUDIO_FORMAT_PCM_FLOAT:
        case AAUDIO_FORMAT_PCM_I32:
            return 4;
        default:
            return 0;
    }
}

bool format_supported(aaudio_format_t format) {
    return format == AAUDIO_FORMAT_UNSPECIFIED ||
           bytes_per_sample(format) != 0;
}

}  // namespace

struct AAudioStream {
    aaudio_direction_t direction = AAUDIO_DIRECTION_OUTPUT;
    aaudio_format_t format = AAUDIO_FORMAT_PCM_FLOAT;
    int32_t channels = static_cast<int32_t>(kOutputChannels);
    int32_t sample_rate = static_cast<int32_t>(kSampleRate);
    int32_t frames_per_burst = kOutputBurstFrames;
    int32_t buffer_capacity = kOutputBurstFrames;
    int32_t buffer_size = kOutputBurstFrames;
    AAudioStream_dataCallback data_callback = nullptr;
    void* data_user = nullptr;
    AAudioStream_errorCallback error_callback = nullptr;
    void* error_user = nullptr;
    std::atomic<aaudio_stream_state_t> state{AAUDIO_STREAM_STATE_OPEN};
    std::atomic<unsigned long> callback_thread{0};
    std::atomic<int32_t> xruns{0};

    std::mutex pump_mutex;
    std::condition_variable pump_cv;
    std::mutex pump_join_mutex;
    std::thread pump_thread;
    bool pump_stop_requested = false;

    bool on_callback_thread() const {
        const unsigned long t = callback_thread.load(std::memory_order_relaxed);
        return t != 0 && t == static_cast<unsigned long>(pthread_self());
    }

    void run_pump() {
        callback_thread.store(static_cast<unsigned long>(pthread_self()),
                              std::memory_order_relaxed);
        const uint32_t bps = bytes_per_sample(format);
        const size_t frames = static_cast<size_t>(frames_per_burst);
        std::vector<uint8_t> audio(frames * static_cast<size_t>(channels) * bps, 0);

        for (;;) {
            {
                std::unique_lock<std::mutex> lock(pump_mutex);
                pump_cv.wait_for(lock, kPumpInterval, [this] {
                    return pump_stop_requested ||
                           state.load(std::memory_order_relaxed) !=
                               AAUDIO_STREAM_STATE_STARTED;
                });
                if (pump_stop_requested ||
                    state.load(std::memory_order_relaxed) !=
                        AAUDIO_STREAM_STATE_STARTED) {
                    break;
                }
            }
            auto* cb = data_callback;
            if (cb == nullptr) {
                break;
            }
            std::memset(audio.data(), 0, audio.size());
            const aaudio_data_callback_result_t result = cb(
                reinterpret_cast<AAudioStream*>(this), data_user, audio.data(),
                frames_per_burst);
            if (result != AAUDIO_CALLBACK_RESULT_CONTINUE) {
                state.store(AAUDIO_STREAM_STATE_STOPPED,
                            std::memory_order_relaxed);
                break;
            }
        }
        callback_thread.store(0, std::memory_order_relaxed);
    }

    bool start_pump() {
        if (data_callback == nullptr) {
            return true;
        }
        if (on_callback_thread()) {
            return false;
        }
        std::lock_guard<std::mutex> join_lock(pump_join_mutex);
        if (pump_thread.joinable()) {
            pump_thread.join();
        }
        {
            std::lock_guard<std::mutex> lock(pump_mutex);
            pump_stop_requested = false;
        }
        try {
            pump_thread = std::thread([this] { run_pump(); });
        } catch (...) {
            return false;
        }
        return true;
    }

    void stop_pump() {
        {
            std::lock_guard<std::mutex> lock(pump_mutex);
            pump_stop_requested = true;
        }
        pump_cv.notify_all();
        if (on_callback_thread()) {
            return;
        }
        std::lock_guard<std::mutex> join_lock(pump_join_mutex);
        if (pump_thread.joinable()) {
            pump_thread.join();
        }
    }
};

namespace {

aaudio_format_t negotiated_format(aaudio_format_t requested) {
    if (requested != AAUDIO_FORMAT_UNSPECIFIED) {
        return requested;
    }
    return AAUDIO_FORMAT_PCM_FLOAT;
}

}  // namespace

extern "C" {

aaudio_result_t AAudio_createStreamBuilder(AAudioStreamBuilder** builder) {
    if (builder == nullptr) return AAUDIO_ERROR_NULL;
    auto* b = new (std::nothrow) AAudioStreamBuilder();
    if (b == nullptr) return AAUDIO_ERROR_NO_MEMORY;
    *builder = b;
    return AAUDIO_OK;
}

aaudio_result_t AAudioStreamBuilder_delete(AAudioStreamBuilder* builder) {
    if (builder == nullptr) return AAUDIO_ERROR_NULL;
    delete builder;
    return AAUDIO_OK;
}

void AAudioStreamBuilder_setDirection(AAudioStreamBuilder* builder,
                                      aaudio_direction_t direction) {
    if (builder != nullptr) builder->direction = direction;
}

void AAudioStreamBuilder_setFormat(AAudioStreamBuilder* builder,
                                   aaudio_format_t format) {
    if (builder != nullptr) builder->format = format;
}

void AAudioStreamBuilder_setBufferCapacityInFrames(AAudioStreamBuilder* builder,
                                                   int32_t numFrames) {
    if (builder != nullptr) builder->buffer_capacity = numFrames;
}

void AAudioStreamBuilder_setPerformanceMode(AAudioStreamBuilder* builder,
                                            aaudio_performance_mode_t mode) {
    if (builder != nullptr) builder->performance_mode = mode;
}

void AAudioStreamBuilder_setUsage(AAudioStreamBuilder* builder,
                                  aaudio_usage_t usage) {
    if (builder != nullptr) builder->usage = usage;
}

void AAudioStreamBuilder_setInputPreset(AAudioStreamBuilder* builder,
                                        aaudio_input_preset_t preset) {
    if (builder != nullptr) builder->input_preset = preset;
}

void AAudioStreamBuilder_setDataCallback(AAudioStreamBuilder* builder,
                                         AAudioStream_dataCallback callback,
                                         void* userData) {
    if (builder == nullptr) return;
    builder->data_callback = callback;
    builder->data_user = userData;
}

void AAudioStreamBuilder_setErrorCallback(AAudioStreamBuilder* builder,
                                          AAudioStream_errorCallback callback,
                                          void* userData) {
    if (builder == nullptr) return;
    builder->error_callback = callback;
    builder->error_user = userData;
}

aaudio_result_t AAudioStreamBuilder_openStream(AAudioStreamBuilder* builder,
                                               AAudioStream** streamOut) {
    if (builder == nullptr || streamOut == nullptr) return AAUDIO_ERROR_NULL;
    *streamOut = nullptr;
    if (builder->direction != AAUDIO_DIRECTION_OUTPUT &&
        builder->direction != AAUDIO_DIRECTION_INPUT) {
        return AAUDIO_ERROR_ILLEGAL_ARGUMENT;
    }
    if (!format_supported(builder->format)) {
        return AAUDIO_ERROR_ILLEGAL_ARGUMENT;
    }

    const bool input = builder->direction == AAUDIO_DIRECTION_INPUT;
    if (input && builder->format != AAUDIO_FORMAT_UNSPECIFIED &&
        builder->format != AAUDIO_FORMAT_PCM_I16) {
        return AAUDIO_ERROR_ILLEGAL_ARGUMENT;
    }

    auto* s = new (std::nothrow) AAudioStream();
    if (s == nullptr) return AAUDIO_ERROR_NO_MEMORY;
    s->direction = builder->direction;
    s->format = input ? AAUDIO_FORMAT_PCM_I16
                      : negotiated_format(builder->format);
    s->channels = static_cast<int32_t>(input ? kInputChannels : kOutputChannels);
    s->sample_rate = static_cast<int32_t>(kSampleRate);
    s->frames_per_burst = input ? kInputBurstFrames : kOutputBurstFrames;
    s->buffer_capacity = builder->buffer_capacity > 0
                             ? builder->buffer_capacity
                             : (input ? kInputRingFrames : s->frames_per_burst);
    s->buffer_size = s->buffer_capacity;
    s->data_callback = builder->data_callback;
    s->data_user = builder->data_user;
    s->error_callback = builder->error_callback;
    s->error_user = builder->error_user;
    s->state.store(AAUDIO_STREAM_STATE_OPEN, std::memory_order_relaxed);
    g_streams_opened.fetch_add(1, std::memory_order_relaxed);
    *streamOut = s;
    return AAUDIO_OK;
}

aaudio_result_t AAudioStream_close(AAudioStream* stream) {
    if (stream == nullptr) return AAUDIO_ERROR_NULL;
    if (stream->on_callback_thread()) {
        return AAUDIO_ERROR_INVALID_STATE;
    }
    stream->state.store(AAUDIO_STREAM_STATE_CLOSED, std::memory_order_relaxed);
    stream->stop_pump();
    g_streams_closed.fetch_add(1, std::memory_order_relaxed);
    delete stream;
    return AAUDIO_OK;
}

aaudio_result_t AAudioStream_requestStart(AAudioStream* stream) {
    if (stream == nullptr) return AAUDIO_ERROR_NULL;
    const aaudio_stream_state_t previous =
        stream->state.load(std::memory_order_relaxed);
    if (previous == AAUDIO_STREAM_STATE_CLOSED) {
        return AAUDIO_ERROR_INVALID_STATE;
    }
    if (previous == AAUDIO_STREAM_STATE_STARTED) {
        return AAUDIO_OK;
    }
    stream->state.store(AAUDIO_STREAM_STATE_STARTED,
                        std::memory_order_relaxed);
    if (stream->data_callback != nullptr && !stream->start_pump()) {
        stream->state.store(previous, std::memory_order_relaxed);
        return AAUDIO_ERROR_INVALID_STATE;
    }
    stream->pump_cv.notify_all();
    return AAUDIO_OK;
}

aaudio_result_t AAudioStream_requestPause(AAudioStream* stream) {
    if (stream == nullptr) return AAUDIO_ERROR_NULL;
    stream->state.store(AAUDIO_STREAM_STATE_PAUSED,
                        std::memory_order_relaxed);
    stream->stop_pump();
    return AAUDIO_OK;
}

aaudio_result_t AAudioStream_requestStop(AAudioStream* stream) {
    if (stream == nullptr) return AAUDIO_ERROR_NULL;
    stream->state.store(AAUDIO_STREAM_STATE_STOPPED,
                        std::memory_order_relaxed);
    stream->stop_pump();
    return AAUDIO_OK;
}

aaudio_stream_state_t AAudioStream_getState(AAudioStream* stream) {
    if (stream == nullptr) return AAUDIO_STREAM_STATE_CLOSED;
    return stream->state.load(std::memory_order_relaxed);
}

aaudio_result_t AAudioStream_waitForStateChange(AAudioStream* stream,
                                                aaudio_stream_state_t currentState,
                                                aaudio_stream_state_t* nextState,
                                                int64_t timeoutNanoseconds) {
    if (stream == nullptr) return AAUDIO_ERROR_NULL;
    const int64_t wait_ns = timeoutNanoseconds > 0 ? timeoutNanoseconds : 0;
    const auto timeout = std::chrono::nanoseconds(wait_ns);
    const auto start = std::chrono::steady_clock::now();
    for (;;) {
        const aaudio_stream_state_t state =
            stream->state.load(std::memory_order_acquire);
        if (state != currentState) {
            if (nextState != nullptr) *nextState = state;
            return AAUDIO_OK;
        }
        if (wait_ns == 0) {
            if (nextState != nullptr) *nextState = state;
            return AAUDIO_ERROR_TIMEOUT;
        }
        const auto elapsed = std::chrono::steady_clock::now() - start;
        if (elapsed >= timeout) {
            if (nextState != nullptr) *nextState = state;
            return AAUDIO_ERROR_TIMEOUT;
        }
        const auto remaining =
            std::chrono::duration_cast<std::chrono::nanoseconds>(timeout - elapsed);
        std::this_thread::sleep_for(
            std::min(remaining, std::chrono::nanoseconds(1000000)));
    }
}

int32_t AAudioStream_getSampleRate(AAudioStream* stream) {
    return stream != nullptr ? stream->sample_rate : 0;
}

int32_t AAudioStream_getChannelCount(AAudioStream* stream) {
    return stream != nullptr ? stream->channels : 0;
}

aaudio_format_t AAudioStream_getFormat(AAudioStream* stream) {
    return stream != nullptr ? stream->format : AAUDIO_FORMAT_INVALID;
}

int32_t AAudioStream_getFramesPerBurst(AAudioStream* stream) {
    return stream != nullptr ? stream->frames_per_burst : 0;
}

int32_t AAudioStream_getBufferCapacityInFrames(AAudioStream* stream) {
    return stream != nullptr ? stream->buffer_capacity : 0;
}

int32_t AAudioStream_getBufferSizeInFrames(AAudioStream* stream) {
    return stream != nullptr ? stream->buffer_size : 0;
}

aaudio_result_t AAudioStream_setBufferSizeInFrames(AAudioStream* stream,
                                                   int32_t numFrames) {
    if (stream == nullptr) return AAUDIO_ERROR_NULL;
    if (stream->buffer_capacity <= 0) return AAUDIO_ERROR_INVALID_STATE;
    const int32_t clamped =
        std::clamp(numFrames, 1, stream->buffer_capacity);
    stream->buffer_size = clamped;
    return clamped;
}

int32_t AAudioStream_getXRunCount(AAudioStream* stream) {
    if (stream == nullptr) return 0;
    return stream->xruns.load(std::memory_order_relaxed);
}

aaudio_result_t AAudioStream_read(AAudioStream* stream, void* buffer,
                                  int32_t numFrames,
                                  int64_t timeoutNanoseconds) {
    (void)timeoutNanoseconds;
    if (stream == nullptr || buffer == nullptr) return AAUDIO_ERROR_NULL;
    if (stream->direction != AAUDIO_DIRECTION_INPUT) {
        return AAUDIO_ERROR_UNIMPLEMENTED;
    }
    if (stream->data_callback != nullptr) return AAUDIO_ERROR_INVALID_STATE;
    if (numFrames < 0) return AAUDIO_ERROR_ILLEGAL_ARGUMENT;
    if (numFrames == 0) return 0;
    if (stream->state.load(std::memory_order_relaxed) !=
        AAUDIO_STREAM_STATE_STARTED) {
        return AAUDIO_ERROR_INVALID_STATE;
    }
    const uint32_t bps = bytes_per_sample(stream->format);
    if (bps == 0) return AAUDIO_ERROR_ILLEGAL_ARGUMENT;
    // A silent sink can always supply one burst; a larger request is a legal
    // short read. This keeps huge calls from writing past a caller-sized buffer
    // while still returning silence.
    const int32_t frames = std::min(numFrames, stream->frames_per_burst);
    const size_t bytes = static_cast<size_t>(frames) *
                         static_cast<size_t>(stream->channels) *
                         static_cast<size_t>(bps);
    std::memset(buffer, 0, bytes);
    return frames;
}

int tonic_audio_available(void) { return 1; }
const char* tonic_audio_backend_name(void) { return "null"; }
uint64_t tonic_aaudio_streams_opened(void) {
    return g_streams_opened.load(std::memory_order_relaxed);
}
uint64_t tonic_aaudio_streams_closed(void) {
    return g_streams_closed.load(std::memory_order_relaxed);
}

struct TonicAudioSymbol {
    const char* name;
    void* address;
};

static const TonicAudioSymbol kTonicAaudioSymbols[] = {
    {"AAudio_createStreamBuilder", reinterpret_cast<void*>(&AAudio_createStreamBuilder)},
    {"AAudioStreamBuilder_delete", reinterpret_cast<void*>(&AAudioStreamBuilder_delete)},
    {"AAudioStreamBuilder_openStream",
     reinterpret_cast<void*>(&AAudioStreamBuilder_openStream)},
    {"AAudioStreamBuilder_setBufferCapacityInFrames",
     reinterpret_cast<void*>(&AAudioStreamBuilder_setBufferCapacityInFrames)},
    {"AAudioStreamBuilder_setDataCallback",
     reinterpret_cast<void*>(&AAudioStreamBuilder_setDataCallback)},
    {"AAudioStreamBuilder_setDirection",
     reinterpret_cast<void*>(&AAudioStreamBuilder_setDirection)},
    {"AAudioStreamBuilder_setErrorCallback",
     reinterpret_cast<void*>(&AAudioStreamBuilder_setErrorCallback)},
    {"AAudioStreamBuilder_setFormat",
     reinterpret_cast<void*>(&AAudioStreamBuilder_setFormat)},
    {"AAudioStreamBuilder_setInputPreset",
     reinterpret_cast<void*>(&AAudioStreamBuilder_setInputPreset)},
    {"AAudioStreamBuilder_setPerformanceMode",
     reinterpret_cast<void*>(&AAudioStreamBuilder_setPerformanceMode)},
    {"AAudioStreamBuilder_setUsage", reinterpret_cast<void*>(&AAudioStreamBuilder_setUsage)},
    {"AAudioStream_close", reinterpret_cast<void*>(&AAudioStream_close)},
    {"AAudioStream_getBufferCapacityInFrames",
     reinterpret_cast<void*>(&AAudioStream_getBufferCapacityInFrames)},
    {"AAudioStream_getBufferSizeInFrames",
     reinterpret_cast<void*>(&AAudioStream_getBufferSizeInFrames)},
    {"AAudioStream_getChannelCount",
     reinterpret_cast<void*>(&AAudioStream_getChannelCount)},
    {"AAudioStream_getFormat", reinterpret_cast<void*>(&AAudioStream_getFormat)},
    {"AAudioStream_getFramesPerBurst",
     reinterpret_cast<void*>(&AAudioStream_getFramesPerBurst)},
    {"AAudioStream_getSampleRate", reinterpret_cast<void*>(&AAudioStream_getSampleRate)},
    {"AAudioStream_getState", reinterpret_cast<void*>(&AAudioStream_getState)},
    {"AAudioStream_getXRunCount", reinterpret_cast<void*>(&AAudioStream_getXRunCount)},
    {"AAudioStream_read", reinterpret_cast<void*>(&AAudioStream_read)},
    {"AAudioStream_requestPause", reinterpret_cast<void*>(&AAudioStream_requestPause)},
    {"AAudioStream_requestStart", reinterpret_cast<void*>(&AAudioStream_requestStart)},
    {"AAudioStream_requestStop", reinterpret_cast<void*>(&AAudioStream_requestStop)},
    {"AAudioStream_setBufferSizeInFrames",
     reinterpret_cast<void*>(&AAudioStream_setBufferSizeInFrames)},
    {"AAudioStream_waitForStateChange",
     reinterpret_cast<void*>(&AAudioStream_waitForStateChange)},
};

const TonicAudioSymbol* tonic_aaudio_symbols(size_t* count) {
    if (count) *count = sizeof(kTonicAaudioSymbols) / sizeof(kTonicAaudioSymbols[0]);
    return kTonicAaudioSymbols;
}

}  // extern "C"
