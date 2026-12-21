// Silent-null OpenSL ES bridge for Tonic.
//
// Adapted from Cordial's native/opensles.cpp (GPL-3.0-or-later), stripped of
// PipeWire playback/capture, routing and device enumeration. The object model,
// vtables and ABI constants are Cordial's; playback queues are consumed as
// silence and buffer-queue callbacks are pumped on a small thread only while a
// non-null callback is registered and the player is playing.

#include "opensles.h"

#include <atomic>
#include <chrono>
#include <condition_variable>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <deque>
#include <mutex>
#include <new>
#include <thread>
#include <utility>

namespace {

constexpr auto kCallbackInterval = std::chrono::milliseconds(5);

std::atomic<uint64_t> g_engines_created{0};
std::atomic<uint64_t> g_opensl_calls{0};

SLInterfaceID_ g_engine{};
SLInterfaceID_ g_play{};
SLInterfaceID_ g_record{};
SLInterfaceID_ g_volume{};
SLInterfaceID_ g_buffer_queue{};
SLInterfaceID_ g_android_simple_buffer_queue{};
SLInterfaceID_ g_android_configuration{};
SLInterfaceID_ g_output_mix{};

template <typename Concrete, typename Itf>
Concrete* strip_const(Itf self) {
    return reinterpret_cast<Concrete*>(
        const_cast<void*>(static_cast<const void*>(self)));
}

}  // namespace

extern "C" {
SLInterfaceID SL_IID_ENGINE = &g_engine;
SLInterfaceID SL_IID_PLAY = &g_play;
SLInterfaceID SL_IID_RECORD = &g_record;
SLInterfaceID SL_IID_VOLUME = &g_volume;
SLInterfaceID SL_IID_BUFFERQUEUE = &g_buffer_queue;
SLInterfaceID SL_IID_ANDROIDSIMPLEBUFFERQUEUE =
    &g_android_simple_buffer_queue;
SLInterfaceID SL_IID_ANDROIDCONFIGURATION = &g_android_configuration;
SLInterfaceID SL_IID_OUTPUTMIX = &g_output_mix;
}  // extern "C"

namespace {

SLresult object_RegisterCallback(SLObjectItf, void*, void*) {
    return SL_RESULT_SUCCESS;
}
void object_AbortAsyncOperation(SLObjectItf) {}
SLresult object_SetPriority(SLObjectItf, SLint32, SLboolean) {
    return SL_RESULT_SUCCESS;
}
SLresult object_GetPriority(SLObjectItf, SLint32* pPriority,
                            SLboolean* pPreemptable) {
    if (pPriority != nullptr) *pPriority = 0;
    if (pPreemptable != nullptr) *pPreemptable = SL_BOOLEAN_TRUE;
    return SL_RESULT_SUCCESS;
}
SLresult object_SetLossOfControlInterfaces(SLObjectItf, SLint16, SLInterfaceID*,
                                            SLboolean) {
    return SL_RESULT_SUCCESS;
}
SLresult object_Resume(SLObjectItf, SLboolean) { return SL_RESULT_SUCCESS; }

struct EngineObject {
    const SLObjectItf_* objectVtable = nullptr;
    const SLEngineItf_* engineVtable = nullptr;
    std::atomic<SLuint32> state{SL_OBJECT_STATE_UNREALIZED};
};

SLresult engine_Realize(SLObjectItf self, SLboolean) {
    strip_const<EngineObject>(self)->state.store(SL_OBJECT_STATE_REALIZED);
    return SL_RESULT_SUCCESS;
}
SLresult engine_GetState(SLObjectItf self, SLuint32* pState) {
    if (pState == nullptr) return SL_RESULT_PARAMETER_INVALID;
    *pState = strip_const<EngineObject>(self)->state.load();
    return SL_RESULT_SUCCESS;
}
SLresult engine_GetInterface(SLObjectItf self, SLInterfaceID iid,
                             void* pInterface) {
    if (pInterface == nullptr) return SL_RESULT_PARAMETER_INVALID;
    auto* e = strip_const<EngineObject>(self);
    if (iid == SL_IID_ENGINE) {
        *reinterpret_cast<const void**>(pInterface) = &e->engineVtable;
        return SL_RESULT_SUCCESS;
    }
    return SL_RESULT_FEATURE_UNSUPPORTED;
}
void engine_Destroy(SLObjectItf self) {
    auto* e = strip_const<EngineObject>(self);
    e->state.store(SL_OBJECT_STATE_UNREALIZED);
    delete e;
}

struct OutputMixObject {
    const SLObjectItf_* objectVtable = nullptr;
    const SLOutputMixItf_* outputMixVtable = nullptr;
    std::atomic<SLuint32> state{SL_OBJECT_STATE_UNREALIZED};
};

SLresult outputmix_GetDestinationOutputDeviceIDs(SLOutputMixItf,
                                                 SLint32* pNumDevices,
                                                 SLuint32*) {
    if (pNumDevices != nullptr) *pNumDevices = 0;
    return SL_RESULT_SUCCESS;
}
SLresult outputmix_RegisterDeviceChangeCallback(SLOutputMixItf, void*, void*) {
    return SL_RESULT_SUCCESS;
}
SLresult outputmix_ReRoute(SLOutputMixItf, SLint32, SLuint32*) {
    return SL_RESULT_FEATURE_UNSUPPORTED;
}
SLresult outputmixobj_Realize(SLObjectItf self, SLboolean) {
    strip_const<OutputMixObject>(self)->state.store(SL_OBJECT_STATE_REALIZED);
    return SL_RESULT_SUCCESS;
}
SLresult outputmixobj_GetState(SLObjectItf self, SLuint32* pState) {
    if (pState == nullptr) return SL_RESULT_PARAMETER_INVALID;
    *pState = strip_const<OutputMixObject>(self)->state.load();
    return SL_RESULT_SUCCESS;
}
SLresult outputmixobj_GetInterface(SLObjectItf self, SLInterfaceID iid,
                                   void* pInterface) {
    if (pInterface == nullptr) return SL_RESULT_PARAMETER_INVALID;
    auto* m = strip_const<OutputMixObject>(self);
    if (iid == SL_IID_OUTPUTMIX) {
        *reinterpret_cast<const void**>(pInterface) = &m->outputMixVtable;
        return SL_RESULT_SUCCESS;
    }
    return SL_RESULT_FEATURE_UNSUPPORTED;
}
void outputmixobj_Destroy(SLObjectItf self) {
    auto* m = strip_const<OutputMixObject>(self);
    m->state.store(SL_OBJECT_STATE_UNREALIZED);
    delete m;
}

struct AudioPlayerObject {
    const SLObjectItf_* objectVtable = nullptr;
    const SLPlayItf_* playVtable = nullptr;
    const SLAndroidSimpleBufferQueueItf_* bufferQueueVtable = nullptr;
    const SLBufferQueueItf_* genericQueueVtable = nullptr;
    const SLVolumeItf_* volumeVtable = nullptr;
    const SLAndroidConfigurationItf_* androidConfigVtable = nullptr;

    std::atomic<SLuint32> state{SL_OBJECT_STATE_UNREALIZED};
    std::atomic<SLuint32> playState{SL_PLAYSTATE_STOPPED};
    std::atomic<SLmillibel> volumeLevel{0};
    std::atomic<bool> muted{false};
    std::atomic<SLmillisecond> markerPositionMs{0};
    std::atomic<SLmillisecond> positionUpdatePeriodMs{0};

    struct QueuedBuffer {
        const void* data;
        SLuint32 size;
    };

    std::mutex queueMutex;
    std::condition_variable queueCv;
    std::deque<QueuedBuffer> pending;
    SLuint32 maxBuffers = 2;
    SLuint32 enqueuedIndex = 0;
    slAndroidSimpleBufferQueueCallback callback = nullptr;
    void* callbackContext = nullptr;

    std::mutex pumpJoinMutex;
    std::thread pump;
    std::atomic<bool> pumping{false};
    std::atomic<std::thread::id> pumpId{};
    std::atomic<bool> abandoned{false};

    bool on_pump_thread() const {
        return pumpId.load() == std::this_thread::get_id();
    }

    void run_pump() {
        pumpId.store(std::this_thread::get_id());
        for (;;) {
            slAndroidSimpleBufferQueueCallback cb = nullptr;
            void* ctx = nullptr;
            bool have = false;
            {
                std::unique_lock<std::mutex> lock(queueMutex);
                queueCv.wait_for(lock, kCallbackInterval, [this] {
                    return !pumping.load(std::memory_order_acquire);
                });
                if (!pumping.load(std::memory_order_acquire)) break;
                if (playState.load(std::memory_order_relaxed) !=
                    SL_PLAYSTATE_PLAYING) {
                    continue;
                }
                if (pending.empty()) continue;
                pending.pop_front();
                cb = callback;
                ctx = callbackContext;
                have = true;
            }
            if (have && cb != nullptr) {
                cb(reinterpret_cast<SLAndroidSimpleBufferQueueItf>(
                       &bufferQueueVtable),
                   ctx);
            }
        }
        pumpId.store(std::thread::id{});
        if (abandoned.load(std::memory_order_acquire)) {
            delete this;
        }
    }

    bool start_pump() {
        if (on_pump_thread()) {
            return pumping.load(std::memory_order_acquire);
        }
        std::lock_guard<std::mutex> join_lock(pumpJoinMutex);
        if (pumping.load(std::memory_order_acquire)) {
            return true;
        }
        if (pump.joinable()) {
            pump.join();
        }
        pumping.store(true, std::memory_order_release);
        try {
            pump = std::thread([this] { run_pump(); });
        } catch (...) {
            pumping.store(false, std::memory_order_release);
            return false;
        }
        return true;
    }

    void stop_pump() {
        pumping.store(false, std::memory_order_release);
        queueCv.notify_all();
        if (on_pump_thread()) {
            return;
        }
        std::lock_guard<std::mutex> join_lock(pumpJoinMutex);
        if (pump.joinable()) {
            pump.join();
        }
    }
};

SLresult player_Realize(SLObjectItf self, SLboolean) {
    strip_const<AudioPlayerObject>(self)->state.store(SL_OBJECT_STATE_REALIZED);
    return SL_RESULT_SUCCESS;
}
SLresult player_GetState(SLObjectItf self, SLuint32* pState) {
    if (pState == nullptr) return SL_RESULT_PARAMETER_INVALID;
    *pState = strip_const<AudioPlayerObject>(self)->state.load();
    return SL_RESULT_SUCCESS;
}
SLresult player_GetInterface(SLObjectItf self, SLInterfaceID iid,
                             void* pInterface) {
    if (pInterface == nullptr) return SL_RESULT_PARAMETER_INVALID;
    auto* p = strip_const<AudioPlayerObject>(self);
    if (iid == SL_IID_PLAY) {
        *reinterpret_cast<const void**>(pInterface) = &p->playVtable;
        return SL_RESULT_SUCCESS;
    }
    if (iid == SL_IID_ANDROIDSIMPLEBUFFERQUEUE) {
        *reinterpret_cast<const void**>(pInterface) =
            &p->bufferQueueVtable;
        return SL_RESULT_SUCCESS;
    }
    // Android's simple buffer queue is what Roblox's players use, but the
    // engine also links SL_IID_BUFFERQUEUE; expose a vtable with its exact
    // generic function-pointer types rather than reinterpreting the Android one.
    if (iid == SL_IID_BUFFERQUEUE) {
        *reinterpret_cast<const void**>(pInterface) =
            &p->genericQueueVtable;
        return SL_RESULT_SUCCESS;
    }
    if (iid == SL_IID_VOLUME) {
        *reinterpret_cast<const void**>(pInterface) = &p->volumeVtable;
        return SL_RESULT_SUCCESS;
    }
    if (iid == SL_IID_ANDROIDCONFIGURATION) {
        *reinterpret_cast<const void**>(pInterface) =
            &p->androidConfigVtable;
        return SL_RESULT_SUCCESS;
    }
    return SL_RESULT_FEATURE_UNSUPPORTED;
}
void player_Destroy(SLObjectItf self) {
    auto* p = strip_const<AudioPlayerObject>(self);
    {
        std::lock_guard<std::mutex> lock(p->queueMutex);
        p->callback = nullptr;
        p->callbackContext = nullptr;
        p->pending.clear();
    }
    p->pumping.store(false, std::memory_order_release);
    p->queueCv.notify_all();
    p->state.store(SL_OBJECT_STATE_UNREALIZED);
    if (p->on_pump_thread()) {
        if (p->pump.joinable()) p->pump.detach();
        p->abandoned.store(true, std::memory_order_release);
        return;
    }
    {
        std::lock_guard<std::mutex> join_lock(p->pumpJoinMutex);
        if (p->pump.joinable()) p->pump.join();
    }
    delete p;
}

AudioPlayerObject* player_from_play(SLPlayItf self) {
    return reinterpret_cast<AudioPlayerObject*>(
        strip_const<char>(self) - offsetof(AudioPlayerObject, playVtable));
}

SLresult play_SetPlayState(SLPlayItf self, SLuint32 state) {
    auto* p = player_from_play(self);
    switch (state) {
        case SL_PLAYSTATE_PLAYING: {
            p->playState.store(SL_PLAYSTATE_PLAYING);
            bool has_callback = false;
            {
                std::lock_guard<std::mutex> lock(p->queueMutex);
                has_callback = p->callback != nullptr;
                if (!has_callback) {
                    p->pending.clear();
                }
            }
            p->queueCv.notify_all();
            if (has_callback && !p->start_pump()) {
                return SL_RESULT_RESOURCE_ERROR;
            }
            break;
        }
        case SL_PLAYSTATE_PAUSED:
            p->playState.store(SL_PLAYSTATE_PAUSED);
            p->stop_pump();
            break;
        case SL_PLAYSTATE_STOPPED:
            p->playState.store(SL_PLAYSTATE_STOPPED);
            p->stop_pump();
            {
                std::lock_guard<std::mutex> lock(p->queueMutex);
                p->pending.clear();
            }
            break;
        default:
            return SL_RESULT_PARAMETER_INVALID;
    }
    return SL_RESULT_SUCCESS;
}
SLresult play_GetPlayState(SLPlayItf self, SLuint32* pState) {
    if (pState == nullptr) return SL_RESULT_PARAMETER_INVALID;
    *pState = player_from_play(self)->playState.load();
    return SL_RESULT_SUCCESS;
}
SLresult play_GetDuration(SLPlayItf, SLmillisecond* pMsec) {
    if (pMsec != nullptr) *pMsec = SL_TIME_UNKNOWN;
    return SL_RESULT_SUCCESS;
}
SLresult play_GetPosition(SLPlayItf, SLmillisecond* pMsec) {
    if (pMsec != nullptr) *pMsec = 0;
    return SL_RESULT_SUCCESS;
}
SLresult play_RegisterCallback(SLPlayItf, void*, void*) {
    return SL_RESULT_SUCCESS;
}
SLresult play_SetCallbackEventsMask(SLPlayItf, SLuint32) {
    return SL_RESULT_SUCCESS;
}
SLresult play_GetCallbackEventsMask(SLPlayItf, SLuint32* pEventFlags) {
    if (pEventFlags != nullptr) *pEventFlags = 0;
    return SL_RESULT_SUCCESS;
}
SLresult play_SetMarkerPosition(SLPlayItf self, SLmillisecond mSec) {
    player_from_play(self)->markerPositionMs.store(mSec);
    return SL_RESULT_SUCCESS;
}
SLresult play_ClearMarkerPosition(SLPlayItf self) {
    player_from_play(self)->markerPositionMs.store(0);
    return SL_RESULT_SUCCESS;
}
SLresult play_GetMarkerPosition(SLPlayItf self, SLmillisecond* pMsec) {
    if (pMsec != nullptr) {
        *pMsec = player_from_play(self)->markerPositionMs.load();
    }
    return SL_RESULT_SUCCESS;
}
SLresult play_SetPositionUpdatePeriod(SLPlayItf self, SLmillisecond mSec) {
    player_from_play(self)->positionUpdatePeriodMs.store(mSec);
    return SL_RESULT_SUCCESS;
}
SLresult play_GetPositionUpdatePeriod(SLPlayItf self, SLmillisecond* pMsec) {
    if (pMsec != nullptr) {
        *pMsec = player_from_play(self)->positionUpdatePeriodMs.load();
    }
    return SL_RESULT_SUCCESS;
}

AudioPlayerObject* player_from_absq(SLAndroidSimpleBufferQueueItf self) {
    return reinterpret_cast<AudioPlayerObject*>(
        strip_const<char>(self) -
        offsetof(AudioPlayerObject, bufferQueueVtable));
}

AudioPlayerObject* player_from_buffer_queue(SLBufferQueueItf self) {
    return reinterpret_cast<AudioPlayerObject*>(
        strip_const<char>(self) -
        offsetof(AudioPlayerObject, genericQueueVtable));
}

SLresult queue_enqueue(AudioPlayerObject* p, const void* pBuffer, SLuint32 size) {
    if (pBuffer == nullptr || size == 0) return SL_RESULT_PARAMETER_INVALID;
    std::lock_guard<std::mutex> lock(p->queueMutex);
    const bool playing =
        p->playState.load(std::memory_order_relaxed) == SL_PLAYSTATE_PLAYING;
    if (playing && p->callback == nullptr) {
        ++p->enqueuedIndex;
        return SL_RESULT_SUCCESS;
    }
    if (p->pending.size() >= p->maxBuffers) {
        return SL_RESULT_BUFFER_INSUFFICIENT;
    }
    p->pending.push_back({pBuffer, size});
    ++p->enqueuedIndex;
    p->queueCv.notify_all();
    return SL_RESULT_SUCCESS;
}

SLresult queue_clear(AudioPlayerObject* p) {
    std::lock_guard<std::mutex> lock(p->queueMutex);
    p->pending.clear();
    return SL_RESULT_SUCCESS;
}

void queue_state(AudioPlayerObject* p, SLuint32* count, SLuint32* index) {
    std::lock_guard<std::mutex> lock(p->queueMutex);
    *count = static_cast<SLuint32>(p->pending.size());
    *index = p->enqueuedIndex;
}

SLresult absq_Enqueue(SLAndroidSimpleBufferQueueItf self, const void* pBuffer,
                      SLuint32 size) {
    return queue_enqueue(player_from_absq(self), pBuffer, size);
}
SLresult absq_Clear(SLAndroidSimpleBufferQueueItf self) {
    return queue_clear(player_from_absq(self));
}
SLresult absq_GetState(SLAndroidSimpleBufferQueueItf self,
                       SLAndroidSimpleBufferQueueState* pState) {
    if (pState == nullptr) return SL_RESULT_PARAMETER_INVALID;
    queue_state(player_from_absq(self), &pState->count, &pState->index);
    return SL_RESULT_SUCCESS;
}
SLresult absq_RegisterCallback(SLAndroidSimpleBufferQueueItf self,
                               slAndroidSimpleBufferQueueCallback callback,
                               void* pContext) {
    auto* p = player_from_absq(self);
    bool playing = false;
    {
        std::lock_guard<std::mutex> lock(p->queueMutex);
        p->callback = callback;
        p->callbackContext = pContext;
        playing =
            p->playState.load(std::memory_order_relaxed) == SL_PLAYSTATE_PLAYING;
    }
    if (playing) {
        if (callback != nullptr) {
            if (!p->start_pump()) return SL_RESULT_RESOURCE_ERROR;
        } else {
            p->stop_pump();
        }
    }
    return SL_RESULT_SUCCESS;
}

SLresult bq_Enqueue(SLBufferQueueItf self, const void* pBuffer, SLuint32 size) {
    return queue_enqueue(player_from_buffer_queue(self), pBuffer, size);
}
SLresult bq_Clear(SLBufferQueueItf self) {
    return queue_clear(player_from_buffer_queue(self));
}
SLresult bq_GetState(SLBufferQueueItf self, SLBufferQueueState* pState) {
    if (pState == nullptr) return SL_RESULT_PARAMETER_INVALID;
    queue_state(player_from_buffer_queue(self), &pState->count, &pState->index);
    return SL_RESULT_SUCCESS;
}

AudioPlayerObject* player_from_volume(SLVolumeItf self) {
    return reinterpret_cast<AudioPlayerObject*>(
        strip_const<char>(self) -
        offsetof(AudioPlayerObject, volumeVtable));
}
SLresult volume_SetVolumeLevel(SLVolumeItf self, SLmillibel level) {
    player_from_volume(self)->volumeLevel.store(level);
    return SL_RESULT_SUCCESS;
}
SLresult volume_GetVolumeLevel(SLVolumeItf self, SLmillibel* pLevel) {
    if (pLevel == nullptr) return SL_RESULT_PARAMETER_INVALID;
    *pLevel = player_from_volume(self)->volumeLevel.load();
    return SL_RESULT_SUCCESS;
}
SLresult volume_GetMaxVolumeLevel(SLVolumeItf, SLmillibel* pMaxLevel) {
    if (pMaxLevel != nullptr) *pMaxLevel = 0;
    return SL_RESULT_SUCCESS;
}
SLresult volume_SetMute(SLVolumeItf self, SLboolean mute) {
    player_from_volume(self)->muted.store(mute != SL_BOOLEAN_FALSE);
    return SL_RESULT_SUCCESS;
}
SLresult volume_GetMute(SLVolumeItf self, SLboolean* pMute) {
    if (pMute == nullptr) return SL_RESULT_PARAMETER_INVALID;
    *pMute = player_from_volume(self)->muted.load() ? SL_BOOLEAN_TRUE
                                                     : SL_BOOLEAN_FALSE;
    return SL_RESULT_SUCCESS;
}
SLresult volume_EnableStereoPosition(SLVolumeItf, SLboolean) {
    return SL_RESULT_FEATURE_UNSUPPORTED;
}
SLresult volume_IsEnabledStereoPosition(SLVolumeItf, SLboolean* pEnable) {
    if (pEnable != nullptr) *pEnable = SL_BOOLEAN_FALSE;
    return SL_RESULT_SUCCESS;
}
SLresult volume_SetStereoPosition(SLVolumeItf, SLpermille) {
    return SL_RESULT_FEATURE_UNSUPPORTED;
}
SLresult volume_GetStereoPosition(SLVolumeItf, SLpermille* pStereoPosition) {
    if (pStereoPosition != nullptr) *pStereoPosition = 0;
    return SL_RESULT_SUCCESS;
}

SLresult androidconfig_SetConfiguration(SLAndroidConfigurationItf,
                                        const SLchar*, const void*,
                                        SLuint32) {
    return SL_RESULT_SUCCESS;
}
SLresult androidconfig_GetConfiguration(SLAndroidConfigurationItf,
                                        const SLchar*, SLuint32* pValueSize,
                                        void*) {
    if (pValueSize != nullptr) *pValueSize = 0;
    return SL_RESULT_PARAMETER_INVALID;
}
SLresult androidconfig_AcquireJavaProxy(SLAndroidConfigurationItf, SLuint32,
                                        void** pProxyObj) {
    if (pProxyObj != nullptr) *pProxyObj = nullptr;
    return SL_RESULT_FEATURE_UNSUPPORTED;
}
SLresult androidconfig_ReleaseJavaProxy(SLAndroidConfigurationItf, SLuint32) {
    return SL_RESULT_SUCCESS;
}

constexpr SLObjectItf_ kEngineObjectMethods = {
    engine_Realize,
    object_Resume,
    engine_GetState,
    engine_GetInterface,
    object_RegisterCallback,
    object_AbortAsyncOperation,
    engine_Destroy,
    object_SetPriority,
    object_GetPriority,
    object_SetLossOfControlInterfaces,
};

constexpr SLObjectItf_ kOutputMixObjectMethods = {
    outputmixobj_Realize,
    object_Resume,
    outputmixobj_GetState,
    outputmixobj_GetInterface,
    object_RegisterCallback,
    object_AbortAsyncOperation,
    outputmixobj_Destroy,
    object_SetPriority,
    object_GetPriority,
    object_SetLossOfControlInterfaces,
};

constexpr SLObjectItf_ kAudioPlayerObjectMethods = {
    player_Realize,
    object_Resume,
    player_GetState,
    player_GetInterface,
    object_RegisterCallback,
    object_AbortAsyncOperation,
    player_Destroy,
    object_SetPriority,
    object_GetPriority,
    object_SetLossOfControlInterfaces,
};

constexpr SLOutputMixItf_ kOutputMixMethods = {
    outputmix_GetDestinationOutputDeviceIDs,
    outputmix_RegisterDeviceChangeCallback,
    outputmix_ReRoute,
};

constexpr SLPlayItf_ kPlayMethods = {
    play_SetPlayState,
    play_GetPlayState,
    play_GetDuration,
    play_GetPosition,
    play_RegisterCallback,
    play_SetCallbackEventsMask,
    play_GetCallbackEventsMask,
    play_SetMarkerPosition,
    play_ClearMarkerPosition,
    play_GetMarkerPosition,
    play_SetPositionUpdatePeriod,
    play_GetPositionUpdatePeriod,
};

constexpr SLAndroidSimpleBufferQueueItf_ kAndroidSimpleBufferQueueMethods = {
    absq_Enqueue,
    absq_Clear,
    absq_GetState,
    absq_RegisterCallback,
};

constexpr SLBufferQueueItf_ kBufferQueueMethods = {
    bq_Enqueue,
    bq_Clear,
    bq_GetState,
};

constexpr SLVolumeItf_ kVolumeMethods = {
    volume_SetVolumeLevel,
    volume_GetVolumeLevel,
    volume_GetMaxVolumeLevel,
    volume_SetMute,
    volume_GetMute,
    volume_EnableStereoPosition,
    volume_IsEnabledStereoPosition,
    volume_SetStereoPosition,
    volume_GetStereoPosition,
};

constexpr SLAndroidConfigurationItf_ kAndroidConfigurationMethods = {
    androidconfig_SetConfiguration,
    androidconfig_GetConfiguration,
    androidconfig_AcquireJavaProxy,
    androidconfig_ReleaseJavaProxy,
};

SLresult unsupported_object(SLObjectItf* pObject) {
    if (pObject != nullptr) *pObject = nullptr;
    return SL_RESULT_FEATURE_UNSUPPORTED;
}

SLresult engine_CreateLEDDevice(SLEngineItf, SLObjectItf* pDevice, SLuint32,
                                SLuint32, const SLInterfaceID*,
                                const SLboolean*) {
    return unsupported_object(pDevice);
}
SLresult engine_CreateVibraDevice(SLEngineItf, SLObjectItf* pDevice, SLuint32,
                                  SLuint32, const SLInterfaceID*,
                                  const SLboolean*) {
    return unsupported_object(pDevice);
}
SLresult engine_CreateAudioPlayer(SLEngineItf, SLObjectItf* pPlayer,
                                  SLDataSource* pAudioSrc, SLDataSink* pAudioSnk,
                                  SLuint32 numInterfaces,
                                  const SLInterfaceID* pInterfaceIds,
                                  const SLboolean* pInterfaceRequired) {
    if (pPlayer == nullptr) return SL_RESULT_PARAMETER_INVALID;
    *pPlayer = nullptr;
    if (pAudioSrc == nullptr || pAudioSnk == nullptr ||
        pAudioSrc->pLocator == nullptr || pAudioSrc->pFormat == nullptr ||
        pAudioSnk->pLocator == nullptr) {
        return SL_RESULT_PARAMETER_INVALID;
    }

    const SLuint32 src_locator =
        *static_cast<const SLuint32*>(pAudioSrc->pLocator);
    if (src_locator != SL_DATALOCATOR_ANDROIDSIMPLEBUFFERQUEUE &&
        src_locator != SL_DATALOCATOR_BUFFERQUEUE) {
        return SL_RESULT_CONTENT_UNSUPPORTED;
    }
    const auto* src_locator_data =
        static_cast<const SLDataLocator_AndroidSimpleBufferQueue*>(
            pAudioSrc->pLocator);

    SLuint32 format_type = *static_cast<const SLuint32*>(pAudioSrc->pFormat);
    SLuint32 num_channels = 0;
    SLuint32 samples_per_sec_milli = 0;
    SLuint32 bits_per_sample = 0;
    SLuint32 container_size = 0;
    SLuint32 endianness = 0;
    if (format_type == SL_DATAFORMAT_PCM) {
        const auto* fmt =
            static_cast<const SLDataFormat_PCM*>(pAudioSrc->pFormat);
        num_channels = fmt->numChannels;
        samples_per_sec_milli = fmt->samplesPerSec;
        bits_per_sample = fmt->bitsPerSample;
        container_size = fmt->containerSize;
        endianness = fmt->endianness;
    } else if (format_type == SL_ANDROID_DATAFORMAT_PCM_EX) {
        const auto* fmt = static_cast<const SLAndroidDataFormat_PCM_EX*>(
            pAudioSrc->pFormat);
        if (fmt->representation !=
            SL_ANDROID_PCM_REPRESENTATION_SIGNED_INT) {
            return SL_RESULT_CONTENT_UNSUPPORTED;
        }
        num_channels = fmt->numChannels;
        samples_per_sec_milli = fmt->sampleRate;
        bits_per_sample = fmt->bitsPerSample;
        container_size = fmt->containerSize;
        endianness = fmt->endianness;
    } else {
        return SL_RESULT_CONTENT_UNSUPPORTED;
    }

    if (num_channels == 0 || num_channels > 32 ||
        samples_per_sec_milli == 0 || container_size == 0 ||
        container_size > 64 || container_size % 8 != 0 ||
        bits_per_sample == 0 || bits_per_sample > container_size ||
        (endianness != SL_BYTEORDER_LITTLEENDIAN &&
         endianness != SL_BYTEORDER_BIGENDIAN)) {
        return SL_RESULT_CONTENT_UNSUPPORTED;
    }

    if (*static_cast<const SLuint32*>(pAudioSnk->pLocator) !=
        SL_DATALOCATOR_OUTPUTMIX) {
        return SL_RESULT_CONTENT_UNSUPPORTED;
    }
    const auto* sink_locator =
        static_cast<const SLDataLocator_OutputMix*>(pAudioSnk->pLocator);
    if (sink_locator->outputMix == nullptr) {
        return SL_RESULT_PARAMETER_INVALID;
    }

    if (numInterfaces > 0 && pInterfaceIds == nullptr) {
        return SL_RESULT_PARAMETER_INVALID;
    }
    for (SLuint32 i = 0; i < numInterfaces; ++i) {
        SLInterfaceID id = pInterfaceIds[i];
        bool required = pInterfaceRequired == nullptr ||
                        pInterfaceRequired[i] != SL_BOOLEAN_FALSE;
        bool known = id == SL_IID_PLAY ||
                     id == SL_IID_ANDROIDSIMPLEBUFFERQUEUE ||
                     id == SL_IID_BUFFERQUEUE || id == SL_IID_VOLUME ||
                     id == SL_IID_ANDROIDCONFIGURATION;
        if (required && !known) return SL_RESULT_FEATURE_UNSUPPORTED;
    }

    auto* player = new (std::nothrow) AudioPlayerObject();
    if (player == nullptr) return SL_RESULT_RESOURCE_ERROR;
    player->objectVtable = &kAudioPlayerObjectMethods;
    player->playVtable = &kPlayMethods;
    player->bufferQueueVtable = &kAndroidSimpleBufferQueueMethods;
    player->genericQueueVtable = &kBufferQueueMethods;
    player->volumeVtable = &kVolumeMethods;
    player->androidConfigVtable = &kAndroidConfigurationMethods;
    player->maxBuffers =
        src_locator_data->numBuffers != 0 ? src_locator_data->numBuffers : 2;
    *pPlayer = reinterpret_cast<SLObjectItf>(&player->objectVtable);
    return SL_RESULT_SUCCESS;
}
SLresult engine_CreateAudioRecorder(SLEngineItf, SLObjectItf* pRecorder,
                                    SLDataSource*, SLDataSink*, SLuint32,
                                    const SLInterfaceID*, const SLboolean*) {
    return unsupported_object(pRecorder);
}
SLresult engine_CreateMidiPlayer(SLEngineItf, SLObjectItf* pPlayer,
                                 SLDataSource*, SLDataSource*, SLDataSink*,
                                 SLDataSink*, SLDataSink*, SLuint32,
                                 const SLInterfaceID*, const SLboolean*) {
    return unsupported_object(pPlayer);
}
SLresult engine_CreateListener(SLEngineItf, SLObjectItf* pListener, SLuint32,
                               const SLInterfaceID*, const SLboolean*) {
    return unsupported_object(pListener);
}
SLresult engine_Create3DGroup(SLEngineItf, SLObjectItf* pGroup, SLuint32,
                              const SLInterfaceID*, const SLboolean*) {
    return unsupported_object(pGroup);
}
SLresult engine_CreateOutputMix(SLEngineItf, SLObjectItf* pMix,
                                SLuint32 numInterfaces,
                                const SLInterfaceID* pInterfaceIds,
                                const SLboolean* pInterfaceRequired) {
    if (pMix == nullptr) return SL_RESULT_PARAMETER_INVALID;
    *pMix = nullptr;
    if (numInterfaces > 0 && pInterfaceIds == nullptr) {
        return SL_RESULT_PARAMETER_INVALID;
    }
    for (SLuint32 i = 0; i < numInterfaces; ++i) {
        bool required = pInterfaceRequired == nullptr ||
                        pInterfaceRequired[i] != SL_BOOLEAN_FALSE;
        if (required && pInterfaceIds[i] != SL_IID_OUTPUTMIX) {
            return SL_RESULT_FEATURE_UNSUPPORTED;
        }
    }
    auto* mix = new (std::nothrow) OutputMixObject();
    if (mix == nullptr) return SL_RESULT_RESOURCE_ERROR;
    mix->objectVtable = &kOutputMixObjectMethods;
    mix->outputMixVtable = &kOutputMixMethods;
    *pMix = reinterpret_cast<SLObjectItf>(&mix->objectVtable);
    return SL_RESULT_SUCCESS;
}
SLresult engine_CreateMetadataExtractor(SLEngineItf,
                                        SLObjectItf* pMetadataExtractor,
                                        SLDataSource*, SLuint32,
                                        const SLInterfaceID*,
                                        const SLboolean*) {
    return unsupported_object(pMetadataExtractor);
}
SLresult engine_CreateExtensionObject(SLEngineItf, SLObjectItf* pObject, void*,
                                      SLuint32, SLuint32,
                                      const SLInterfaceID*,
                                      const SLboolean*) {
    return unsupported_object(pObject);
}
SLresult engine_QueryNumSupportedInterfaces(SLEngineItf, SLuint32,
                                            SLuint32* pNumSupportedInterfaces) {
    if (pNumSupportedInterfaces != nullptr) *pNumSupportedInterfaces = 0;
    return SL_RESULT_SUCCESS;
}
SLresult engine_QuerySupportedInterfaces(SLEngineItf, SLuint32, SLuint32,
                                         SLInterfaceID*) {
    return SL_RESULT_PARAMETER_INVALID;
}
SLresult engine_QueryNumSupportedExtensions(SLEngineItf, SLuint32* pNumExtensions) {
    if (pNumExtensions != nullptr) *pNumExtensions = 0;
    return SL_RESULT_SUCCESS;
}
SLresult engine_QuerySupportedExtension(SLEngineItf, SLuint32, SLchar*,
                                        SLint16* pNameLength) {
    if (pNameLength != nullptr) *pNameLength = 0;
    return SL_RESULT_PARAMETER_INVALID;
}
SLresult engine_IsExtensionSupported(SLEngineItf, const SLchar*,
                                     SLboolean* pSupported) {
    if (pSupported != nullptr) *pSupported = SL_BOOLEAN_FALSE;
    return SL_RESULT_SUCCESS;
}

constexpr SLEngineItf_ kEngineMethods = {
    engine_CreateLEDDevice,
    engine_CreateVibraDevice,
    engine_CreateAudioPlayer,
    engine_CreateAudioRecorder,
    engine_CreateMidiPlayer,
    engine_CreateListener,
    engine_Create3DGroup,
    engine_CreateOutputMix,
    engine_CreateMetadataExtractor,
    engine_CreateExtensionObject,
    engine_QueryNumSupportedInterfaces,
    engine_QuerySupportedInterfaces,
    engine_QueryNumSupportedExtensions,
    engine_QuerySupportedExtension,
    engine_IsExtensionSupported,
};

}  // namespace

extern "C" SLresult slCreateEngine(SLObjectItf* pEngine, SLuint32 numOptions,
                                    const SLEngineOption* pEngineOptions,
                                    SLuint32 numInterfaces,
                                    const SLInterfaceID* pInterfaceIds,
                                    const SLboolean* pInterfaceRequired) {
    g_opensl_calls.fetch_add(1, std::memory_order_relaxed);
    (void)numOptions;
    (void)pEngineOptions;
    if (pEngine == nullptr) return SL_RESULT_PARAMETER_INVALID;
    *pEngine = nullptr;
    if (numInterfaces > 0 && pInterfaceIds == nullptr) {
        return SL_RESULT_PARAMETER_INVALID;
    }
    for (SLuint32 i = 0; i < numInterfaces; ++i) {
        SLInterfaceID id = pInterfaceIds[i];
        bool required = pInterfaceRequired == nullptr ||
                        pInterfaceRequired[i] != SL_BOOLEAN_FALSE;
        if (required && id != SL_IID_ENGINE) {
            return SL_RESULT_FEATURE_UNSUPPORTED;
        }
    }
    auto* e = new (std::nothrow) EngineObject();
    if (e == nullptr) return SL_RESULT_RESOURCE_ERROR;
    e->objectVtable = &kEngineObjectMethods;
    e->engineVtable = &kEngineMethods;
    *pEngine = reinterpret_cast<SLObjectItf>(&e->objectVtable);
    g_engines_created.fetch_add(1, std::memory_order_relaxed);
    return SL_RESULT_SUCCESS;
}

extern "C" uint64_t tonic_opensl_engines_created(void) {
    return g_engines_created.load(std::memory_order_relaxed);
}

extern "C" uint64_t tonic_opensl_calls(void) {
    return g_opensl_calls.load(std::memory_order_relaxed);
}

struct TonicAudioSymbol {
    const char* name;
    void* address;
};

static const TonicAudioSymbol kTonicOpenslSymbols[] = {
    {"slCreateEngine", reinterpret_cast<void*>(&slCreateEngine)},
    {"SL_IID_ENGINE", static_cast<void*>(&SL_IID_ENGINE)},
    {"SL_IID_PLAY", static_cast<void*>(&SL_IID_PLAY)},
    {"SL_IID_RECORD", static_cast<void*>(&SL_IID_RECORD)},
    {"SL_IID_VOLUME", static_cast<void*>(&SL_IID_VOLUME)},
    {"SL_IID_BUFFERQUEUE", static_cast<void*>(&SL_IID_BUFFERQUEUE)},
    {"SL_IID_ANDROIDSIMPLEBUFFERQUEUE",
     static_cast<void*>(&SL_IID_ANDROIDSIMPLEBUFFERQUEUE)},
    {"SL_IID_ANDROIDCONFIGURATION",
     static_cast<void*>(&SL_IID_ANDROIDCONFIGURATION)},
};

extern "C" const TonicAudioSymbol* tonic_opensles_symbols(size_t* count) {
    if (count) *count = sizeof(kTonicOpenslSymbols) / sizeof(kTonicOpenslSymbols[0]);
    return kTonicOpenslSymbols;
}
