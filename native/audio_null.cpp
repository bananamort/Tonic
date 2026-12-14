// Null AAudio + OpenSL ES audio shim for Tonic.
//
// All calls succeed without touching PipeWire, PulseAudio, ALSA, or a device.
// AAudio streams are state machines that report a stable 48 kHz format and
// immediately consume playback callbacks; OpenSL ES exposes an engine,
// output mix, and an audio player whose Android simple buffer queue drops
// submitted PCM instead of waiting for a drain callback. Audio init therefore
// never blocks on an audio daemon.

#include "audio_null.h"

#include <atomic>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <new>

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

struct AAudioStream {
    aaudio_direction_t direction = AAUDIO_DIRECTION_OUTPUT;
    aaudio_format_t format = AAUDIO_FORMAT_PCM_FLOAT;
    int32_t channels = 2;
    int32_t sample_rate = 48000;
    int32_t frames_per_burst = 1024;
    int32_t buffer_capacity = 1024;
    int32_t buffer_size = 1024;
    std::atomic<aaudio_stream_state_t> state{AAUDIO_STREAM_STATE_OPEN};
    AAudioStream_dataCallback data_callback = nullptr;
    void* data_user = nullptr;
    AAudioStream_errorCallback error_callback = nullptr;
    void* error_user = nullptr;
};

namespace {

std::atomic<uint64_t> g_aaudio_opened{0};
std::atomic<uint64_t> g_aaudio_closed{0};
std::atomic<uint64_t> g_opensl_engines{0};

TonicSlInterfaceId g_engine{};
TonicSlInterfaceId g_play{};
TonicSlInterfaceId g_record{};
TonicSlInterfaceId g_volume{};
TonicSlInterfaceId g_buffer_queue{};
TonicSlInterfaceId g_android_simple_buffer_queue{};
TonicSlInterfaceId g_android_configuration{};
TonicSlInterfaceId g_output_mix{};

template <typename Concrete, typename Itf>
Concrete* strip_const(Itf self) {
    return reinterpret_cast<Concrete*>(const_cast<void*>(static_cast<const void*>(self)));
}

SLresult object_Resume(SLObjectItf, SLboolean);
SLresult object_RegisterCallback(SLObjectItf, void*, void*);
void object_AbortAsyncOperation(SLObjectItf);
SLresult object_SetPriority(SLObjectItf, SLint32, SLboolean);
SLresult object_GetPriority(SLObjectItf, SLint32*, SLboolean*);
SLresult object_SetLossOfControlInterfaces(SLObjectItf, SLint16, SLInterfaceID*,
                                            SLboolean);

SLresult engine_Realize(SLObjectItf, SLboolean);
SLresult engine_GetState(SLObjectItf, SLuint32*);
SLresult engine_GetInterface(SLObjectItf, SLInterfaceID, void*);
void engine_Destroy(SLObjectItf);

SLresult outputmix_GetDestinationOutputDeviceIDs(SLOutputMixItf, SLint32*, SLuint32*);
SLresult outputmix_RegisterDeviceChangeCallback(SLOutputMixItf, void*, void*);
SLresult outputmix_ReRoute(SLOutputMixItf, SLint32, SLuint32*);
SLresult outputmixobj_Realize(SLObjectItf, SLboolean);
SLresult outputmixobj_GetState(SLObjectItf, SLuint32*);
SLresult outputmixobj_GetInterface(SLObjectItf, SLInterfaceID, void*);
void outputmixobj_Destroy(SLObjectItf);

SLresult player_Realize(SLObjectItf, SLboolean);
SLresult player_GetState(SLObjectItf, SLuint32*);
SLresult player_GetInterface(SLObjectItf, SLInterfaceID, void*);
void player_Destroy(SLObjectItf);

SLresult play_SetPlayState(SLPlayItf, SLuint32);
SLresult play_GetPlayState(SLPlayItf, SLuint32*);
SLresult play_GetDuration(SLPlayItf, SLmillisecond*);
SLresult play_GetPosition(SLPlayItf, SLmillisecond*);
SLresult play_RegisterCallback(SLPlayItf, void*, void*);
SLresult play_SetCallbackEventsMask(SLPlayItf, SLuint32);
SLresult play_GetCallbackEventsMask(SLPlayItf, SLuint32*);
SLresult play_SetMarkerPosition(SLPlayItf, SLmillisecond);
SLresult play_ClearMarkerPosition(SLPlayItf);
SLresult play_GetMarkerPosition(SLPlayItf, SLmillisecond*);
SLresult play_SetPositionUpdatePeriod(SLPlayItf, SLmillisecond);
SLresult play_GetPositionUpdatePeriod(SLPlayItf, SLmillisecond*);

SLresult absq_Enqueue(SLAndroidSimpleBufferQueueItf, const void*, SLuint32);
SLresult absq_Clear(SLAndroidSimpleBufferQueueItf);
SLresult absq_GetState(SLAndroidSimpleBufferQueueItf,
                       SLAndroidSimpleBufferQueueState*);
SLresult absq_RegisterCallback(SLAndroidSimpleBufferQueueItf,
                               slAndroidSimpleBufferQueueCallback, void*);

SLresult volume_SetVolumeLevel(SLVolumeItf, SLmillibel);
SLresult volume_GetVolumeLevel(SLVolumeItf, SLmillibel*);
SLresult volume_GetMaxVolumeLevel(SLVolumeItf, SLmillibel*);
SLresult volume_SetMute(SLVolumeItf, SLboolean);
SLresult volume_GetMute(SLVolumeItf, SLboolean*);
SLresult volume_EnableStereoPosition(SLVolumeItf, SLboolean);
SLresult volume_IsEnabledStereoPosition(SLVolumeItf, SLboolean*);
SLresult volume_SetStereoPosition(SLVolumeItf, SLpermille);
SLresult volume_GetStereoPosition(SLVolumeItf, SLpermille*);

SLresult androidconfig_SetConfiguration(SLAndroidConfigurationItf, const SLchar*,
                                        const void*, SLuint32);
SLresult androidconfig_GetConfiguration(SLAndroidConfigurationItf, const SLchar*,
                                        SLuint32*, void*);
SLresult androidconfig_AcquireJavaProxy(SLAndroidConfigurationItf, SLuint32, void**);
SLresult androidconfig_ReleaseJavaProxy(SLAndroidConfigurationItf, SLuint32);

SLresult engine_CreateLEDDevice(SLEngineItf, SLObjectItf*, SLuint32, SLuint32,
                                const SLInterfaceID*, const SLboolean*);
SLresult engine_CreateVibraDevice(SLEngineItf, SLObjectItf*, SLuint32, SLuint32,
                                  const SLInterfaceID*, const SLboolean*);
SLresult engine_CreateAudioPlayer(SLEngineItf, SLObjectItf*, SLDataSource*,
                                  SLDataSink*, SLuint32, const SLInterfaceID*,
                                  const SLboolean*);
SLresult engine_CreateAudioRecorder(SLEngineItf, SLObjectItf*, SLDataSource*,
                                    SLDataSink*, SLuint32, const SLInterfaceID*,
                                    const SLboolean*);
SLresult engine_CreateMidiPlayer(SLEngineItf, SLObjectItf*, SLDataSource*,
                                 SLDataSource*, SLDataSink*, SLDataSink*,
                                 SLDataSink*, SLuint32, const SLInterfaceID*,
                                 const SLboolean*);
SLresult engine_CreateListener(SLEngineItf, SLObjectItf*, SLuint32,
                               const SLInterfaceID*, const SLboolean*);
SLresult engine_Create3DGroup(SLEngineItf, SLObjectItf*, SLuint32,
                              const SLInterfaceID*, const SLboolean*);
SLresult engine_CreateOutputMix(SLEngineItf, SLObjectItf*, SLuint32,
                                const SLInterfaceID*, const SLboolean*);
SLresult engine_CreateMetadataExtractor(SLEngineItf, SLObjectItf*, SLDataSource*,
                                        SLuint32, const SLInterfaceID*,
                                        const SLboolean*);
SLresult engine_CreateExtensionObject(SLEngineItf, SLObjectItf*, void*, SLuint32,
                                      SLuint32, const SLInterfaceID*,
                                      const SLboolean*);
SLresult engine_QueryNumSupportedInterfaces(SLEngineItf, SLuint32, SLuint32*);
SLresult engine_QuerySupportedInterfaces(SLEngineItf, SLuint32, SLuint32,
                                         SLInterfaceID*);
SLresult engine_QueryNumSupportedExtensions(SLEngineItf, SLuint32*);
SLresult engine_QuerySupportedExtension(SLEngineItf, SLuint32, SLchar*,
                                        SLint16*);
SLresult engine_IsExtensionSupported(SLEngineItf, const SLchar*, SLboolean*);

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

constexpr SLOutputMixItf_ kOutputMixMethods = {
    outputmix_GetDestinationOutputDeviceIDs,
    outputmix_RegisterDeviceChangeCallback,
    outputmix_ReRoute,
};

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

SLresult object_Resume(SLObjectItf, SLboolean) { return SL_RESULT_SUCCESS; }
SLresult object_RegisterCallback(SLObjectItf, void*, void*) { return SL_RESULT_SUCCESS; }
void object_AbortAsyncOperation(SLObjectItf) {}
SLresult object_SetPriority(SLObjectItf, SLint32, SLboolean) { return SL_RESULT_SUCCESS; }
SLresult object_GetPriority(SLObjectItf, SLint32* pPriority, SLboolean* pPreemptable) {
    if (pPriority != nullptr) *pPriority = 0;
    if (pPreemptable != nullptr) *pPreemptable = SL_BOOLEAN_TRUE;
    return SL_RESULT_SUCCESS;
}
SLresult object_SetLossOfControlInterfaces(SLObjectItf, SLint16, SLInterfaceID*, SLboolean) {
    return SL_RESULT_SUCCESS;
}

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
SLresult engine_GetInterface(SLObjectItf self, SLInterfaceID iid, void* pInterface) {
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

SLresult outputmix_GetDestinationOutputDeviceIDs(SLOutputMixItf, SLint32* pNumDevices,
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
SLresult outputmixobj_GetInterface(SLObjectItf self, SLInterfaceID iid, void* pInterface) {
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
    const SLVolumeItf_* volumeVtable = nullptr;
    const SLAndroidConfigurationItf_* androidConfigVtable = nullptr;
    std::atomic<SLuint32> state{SL_OBJECT_STATE_UNREALIZED};
    std::atomic<SLuint32> playState{SL_PLAYSTATE_STOPPED};
    std::atomic<SLint32> volumeLevel{0};
    std::atomic<bool> muted{false};
    std::atomic<SLuint32> queueIndex{0};
    std::atomic<SLmillisecond> markerPositionMs{0};
    std::atomic<SLmillisecond> positionUpdatePeriodMs{0};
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
SLresult player_GetInterface(SLObjectItf self, SLInterfaceID iid, void* pInterface) {
    if (pInterface == nullptr) return SL_RESULT_PARAMETER_INVALID;
    auto* p = strip_const<AudioPlayerObject>(self);
    if (iid == SL_IID_PLAY) {
        *reinterpret_cast<const void**>(pInterface) = &p->playVtable;
        return SL_RESULT_SUCCESS;
    }
    if (iid == SL_IID_ANDROIDSIMPLEBUFFERQUEUE) {
        *reinterpret_cast<const void**>(pInterface) = &p->bufferQueueVtable;
        return SL_RESULT_SUCCESS;
    }
    if (iid == SL_IID_VOLUME) {
        *reinterpret_cast<const void**>(pInterface) = &p->volumeVtable;
        return SL_RESULT_SUCCESS;
    }
    if (iid == SL_IID_ANDROIDCONFIGURATION) {
        *reinterpret_cast<const void**>(pInterface) = &p->androidConfigVtable;
        return SL_RESULT_SUCCESS;
    }
    return SL_RESULT_FEATURE_UNSUPPORTED;
}
void player_Destroy(SLObjectItf self) {
    auto* p = strip_const<AudioPlayerObject>(self);
    p->state.store(SL_OBJECT_STATE_UNREALIZED);
    delete p;
}

AudioPlayerObject* player_from_play(SLPlayItf self) {
    return reinterpret_cast<AudioPlayerObject*>(
        strip_const<char>(self) - offsetof(AudioPlayerObject, playVtable));
}
SLresult play_SetPlayState(SLPlayItf self, SLuint32 state) {
    if (state != SL_PLAYSTATE_STOPPED && state != SL_PLAYSTATE_PAUSED &&
        state != SL_PLAYSTATE_PLAYING) {
        return SL_RESULT_PARAMETER_INVALID;
    }
    player_from_play(self)->playState.store(state);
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
SLresult play_RegisterCallback(SLPlayItf, void*, void*) { return SL_RESULT_SUCCESS; }
SLresult play_SetCallbackEventsMask(SLPlayItf, SLuint32) { return SL_RESULT_SUCCESS; }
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
    if (pMsec != nullptr) *pMsec = player_from_play(self)->markerPositionMs.load();
    return SL_RESULT_SUCCESS;
}
SLresult play_SetPositionUpdatePeriod(SLPlayItf self, SLmillisecond mSec) {
    player_from_play(self)->positionUpdatePeriodMs.store(mSec);
    return SL_RESULT_SUCCESS;
}
SLresult play_GetPositionUpdatePeriod(SLPlayItf self, SLmillisecond* pMsec) {
    if (pMsec != nullptr) *pMsec = player_from_play(self)->positionUpdatePeriodMs.load();
    return SL_RESULT_SUCCESS;
}

AudioPlayerObject* player_from_absq(SLAndroidSimpleBufferQueueItf self) {
    return reinterpret_cast<AudioPlayerObject*>(
        strip_const<char>(self) -
        offsetof(AudioPlayerObject, bufferQueueVtable));
}
SLresult absq_Enqueue(SLAndroidSimpleBufferQueueItf self, const void* pBuffer,
                      SLuint32 size) {
    if (pBuffer == nullptr || size == 0) return SL_RESULT_PARAMETER_INVALID;
    auto* p = player_from_absq(self);
    // Null sink: the submitted PCM is dropped immediately and the queue stays
    // empty, so callers never block waiting for a drain callback.
    p->queueIndex.fetch_add(1);
    return SL_RESULT_SUCCESS;
}
SLresult absq_Clear(SLAndroidSimpleBufferQueueItf) { return SL_RESULT_SUCCESS; }
SLresult absq_GetState(SLAndroidSimpleBufferQueueItf self,
                       SLAndroidSimpleBufferQueueState* pState) {
    if (pState == nullptr) return SL_RESULT_PARAMETER_INVALID;
    auto* p = player_from_absq(self);
    pState->count = 0;
    pState->index = p->queueIndex.load();
    return SL_RESULT_SUCCESS;
}
SLresult absq_RegisterCallback(SLAndroidSimpleBufferQueueItf,
                               slAndroidSimpleBufferQueueCallback, void*) {
    return SL_RESULT_SUCCESS;
}

AudioPlayerObject* player_from_volume(SLVolumeItf self) {
    return reinterpret_cast<AudioPlayerObject*>(
        strip_const<char>(self) - offsetof(AudioPlayerObject, volumeVtable));
}
SLresult volume_SetVolumeLevel(SLVolumeItf self, SLmillibel level) {
    player_from_volume(self)->volumeLevel.store(level);
    return SL_RESULT_SUCCESS;
}
SLresult volume_GetVolumeLevel(SLVolumeItf self, SLmillibel* pLevel) {
    if (pLevel == nullptr) return SL_RESULT_PARAMETER_INVALID;
    *pLevel = static_cast<SLmillibel>(player_from_volume(self)->volumeLevel.load());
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
    *pMute = player_from_volume(self)->muted.load() ? SL_BOOLEAN_TRUE : SL_BOOLEAN_FALSE;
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
                                        const SLchar*,
                                        const void*,
                                        SLuint32) {
    return SL_RESULT_SUCCESS;
}
SLresult androidconfig_GetConfiguration(SLAndroidConfigurationItf,
                                        const SLchar*,
                                        SLuint32* pValueSize,
                                        void*) {
    if (pValueSize != nullptr) *pValueSize = 0;
    return SL_RESULT_PARAMETER_INVALID;
}
SLresult androidconfig_AcquireJavaProxy(SLAndroidConfigurationItf,
                                        SLuint32,
                                        void** pProxyObj) {
    if (pProxyObj != nullptr) *pProxyObj = nullptr;
    return SL_RESULT_FEATURE_UNSUPPORTED;
}
SLresult androidconfig_ReleaseJavaProxy(SLAndroidConfigurationItf, SLuint32) {
    return SL_RESULT_SUCCESS;
}

SLresult engine_CreateUnsupportedObject(SLObjectItf* pObject) {
    if (pObject != nullptr) *pObject = nullptr;
    return SL_RESULT_FEATURE_UNSUPPORTED;
}

SLresult engine_CreateLEDDevice(SLEngineItf, SLObjectItf* pDevice, SLuint32,
                                SLuint32, const SLInterfaceID*, const SLboolean*) {
    return engine_CreateUnsupportedObject(pDevice);
}
SLresult engine_CreateVibraDevice(SLEngineItf, SLObjectItf* pDevice, SLuint32,
                                  SLuint32, const SLInterfaceID*, const SLboolean*) {
    return engine_CreateUnsupportedObject(pDevice);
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
    const SLuint32 src_locator = *static_cast<const SLuint32*>(pAudioSrc->pLocator);
    if (src_locator != SL_DATALOCATOR_ANDROIDSIMPLEBUFFERQUEUE &&
        src_locator != SL_DATALOCATOR_BUFFERQUEUE) {
        return SL_RESULT_CONTENT_UNSUPPORTED;
    }
    const SLuint32 format_type = *static_cast<const SLuint32*>(pAudioSrc->pFormat);
    if (format_type != SL_DATAFORMAT_PCM &&
        format_type != SL_ANDROID_DATAFORMAT_PCM_EX) {
        return SL_RESULT_CONTENT_UNSUPPORTED;
    }
    const SLuint32 sink_locator = *static_cast<const SLuint32*>(pAudioSnk->pLocator);
    if (sink_locator != SL_DATALOCATOR_OUTPUTMIX) {
        return SL_RESULT_CONTENT_UNSUPPORTED;
    }
    const auto* sink =
        static_cast<const SLDataLocator_OutputMix*>(pAudioSnk->pLocator);
    if (sink->outputMix == nullptr) return SL_RESULT_PARAMETER_INVALID;

    for (SLuint32 i = 0; i < numInterfaces; ++i) {
        SLInterfaceID id = pInterfaceIds != nullptr ? pInterfaceIds[i] : nullptr;
        bool required = pInterfaceRequired == nullptr ||
                        pInterfaceRequired[i] != SL_BOOLEAN_FALSE;
        bool known = id == SL_IID_PLAY || id == SL_IID_ANDROIDSIMPLEBUFFERQUEUE ||
                     id == SL_IID_BUFFERQUEUE || id == SL_IID_VOLUME ||
                     id == SL_IID_ANDROIDCONFIGURATION;
        if (required && !known) return SL_RESULT_FEATURE_UNSUPPORTED;
    }

    auto* player = new (std::nothrow) AudioPlayerObject();
    if (player == nullptr) return SL_RESULT_RESOURCE_ERROR;
    player->objectVtable = &kAudioPlayerObjectMethods;
    player->playVtable = &kPlayMethods;
    player->bufferQueueVtable = &kAndroidSimpleBufferQueueMethods;
    player->volumeVtable = &kVolumeMethods;
    player->androidConfigVtable = &kAndroidConfigurationMethods;
    *pPlayer = reinterpret_cast<SLObjectItf>(&player->objectVtable);
    return SL_RESULT_SUCCESS;
}
SLresult engine_CreateAudioRecorder(SLEngineItf, SLObjectItf* pRecorder,
                                    SLDataSource*, SLDataSink*, SLuint32,
                                    const SLInterfaceID*, const SLboolean*) {
    return engine_CreateUnsupportedObject(pRecorder);
}
SLresult engine_CreateMidiPlayer(SLEngineItf, SLObjectItf* pPlayer, SLDataSource*,
                                 SLDataSource*, SLDataSink*, SLDataSink*,
                                 SLDataSink*, SLuint32, const SLInterfaceID*,
                                 const SLboolean*) {
    return engine_CreateUnsupportedObject(pPlayer);
}
SLresult engine_CreateListener(SLEngineItf, SLObjectItf* pListener, SLuint32,
                               const SLInterfaceID*, const SLboolean*) {
    return engine_CreateUnsupportedObject(pListener);
}
SLresult engine_Create3DGroup(SLEngineItf, SLObjectItf* pGroup, SLuint32,
                              const SLInterfaceID*, const SLboolean*) {
    return engine_CreateUnsupportedObject(pGroup);
}
SLresult engine_CreateOutputMix(SLEngineItf, SLObjectItf* pMix,
                                SLuint32 numInterfaces,
                                const SLInterfaceID* pInterfaceIds,
                                const SLboolean* pInterfaceRequired) {
    if (pMix == nullptr) return SL_RESULT_PARAMETER_INVALID;
    *pMix = nullptr;
    for (SLuint32 i = 0; i < numInterfaces; ++i) {
        SLInterfaceID id = pInterfaceIds != nullptr ? pInterfaceIds[i] : nullptr;
        bool required = pInterfaceRequired == nullptr ||
                        pInterfaceRequired[i] != SL_BOOLEAN_FALSE;
        if (required && id != SL_IID_OUTPUTMIX) {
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
SLresult engine_CreateMetadataExtractor(SLEngineItf, SLObjectItf* pExtractor,
                                        SLDataSource*, SLuint32,
                                        const SLInterfaceID*, const SLboolean*) {
    return engine_CreateUnsupportedObject(pExtractor);
}
SLresult engine_CreateExtensionObject(SLEngineItf, SLObjectItf* pObject, void*,
                                      SLuint32, SLuint32,
                                      const SLInterfaceID*, const SLboolean*) {
    return engine_CreateUnsupportedObject(pObject);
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
SLresult engine_IsExtensionSupported(SLEngineItf, const SLchar*, SLboolean* pSupported) {
    if (pSupported != nullptr) *pSupported = SL_BOOLEAN_FALSE;
    return SL_RESULT_SUCCESS;
}

}  // namespace

extern "C" {

SLInterfaceID SL_IID_ENGINE = &g_engine;
SLInterfaceID SL_IID_PLAY = &g_play;
SLInterfaceID SL_IID_RECORD = &g_record;
SLInterfaceID SL_IID_VOLUME = &g_volume;
SLInterfaceID SL_IID_BUFFERQUEUE = &g_buffer_queue;
SLInterfaceID SL_IID_ANDROIDSIMPLEBUFFERQUEUE = &g_android_simple_buffer_queue;
SLInterfaceID SL_IID_ANDROIDCONFIGURATION = &g_android_configuration;
SLInterfaceID SL_IID_OUTPUTMIX = &g_output_mix;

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
    aaudio_format_t format = builder->format;
    if (format == AAUDIO_FORMAT_UNSPECIFIED) {
        format = builder->direction == AAUDIO_DIRECTION_INPUT
                     ? AAUDIO_FORMAT_PCM_I16
                     : AAUDIO_FORMAT_PCM_FLOAT;
    }
    if (format != AAUDIO_FORMAT_PCM_I16 && format != AAUDIO_FORMAT_PCM_FLOAT &&
        format != AAUDIO_FORMAT_PCM_I24_PACKED && format != AAUDIO_FORMAT_PCM_I32) {
        return AAUDIO_ERROR_ILLEGAL_ARGUMENT;
    }
    auto* stream = new (std::nothrow) AAudioStream();
    if (stream == nullptr) return AAUDIO_ERROR_NO_MEMORY;
    stream->direction = builder->direction;
    stream->format = format;
    const bool input = builder->direction == AAUDIO_DIRECTION_INPUT;
    stream->channels = input ? 1 : 2;
    stream->sample_rate = 48000;
    stream->frames_per_burst = input ? 480 : 1024;
    stream->buffer_capacity = input ? 24000 : stream->frames_per_burst;
    stream->buffer_size = stream->buffer_capacity;
    stream->data_callback = builder->data_callback;
    stream->data_user = builder->data_user;
    stream->error_callback = builder->error_callback;
    stream->error_user = builder->error_user;
    stream->state.store(AAUDIO_STREAM_STATE_OPEN);
    g_aaudio_opened.fetch_add(1);
    *streamOut = stream;
    return AAUDIO_OK;
}

aaudio_result_t AAudioStream_close(AAudioStream* stream) {
    if (stream == nullptr) return AAUDIO_ERROR_NULL;
    stream->state.store(AAUDIO_STREAM_STATE_CLOSED);
    g_aaudio_closed.fetch_add(1);
    delete stream;
    return AAUDIO_OK;
}

aaudio_result_t AAudioStream_requestStart(AAudioStream* stream) {
    if (stream == nullptr) return AAUDIO_ERROR_NULL;
    stream->state.store(AAUDIO_STREAM_STATE_STARTED);
    return AAUDIO_OK;
}

aaudio_result_t AAudioStream_requestPause(AAudioStream* stream) {
    if (stream == nullptr) return AAUDIO_ERROR_NULL;
    stream->state.store(AAUDIO_STREAM_STATE_PAUSED);
    return AAUDIO_OK;
}

aaudio_result_t AAudioStream_requestStop(AAudioStream* stream) {
    if (stream == nullptr) return AAUDIO_ERROR_NULL;
    stream->state.store(AAUDIO_STREAM_STATE_STOPPED);
    return AAUDIO_OK;
}

aaudio_stream_state_t AAudioStream_getState(AAudioStream* stream) {
    if (stream == nullptr) return AAUDIO_STREAM_STATE_CLOSED;
    return stream->state.load();
}

aaudio_result_t AAudioStream_waitForStateChange(AAudioStream* stream,
                                                aaudio_stream_state_t currentState,
                                                aaudio_stream_state_t* nextState,
                                                int64_t timeoutNanoseconds) {
    (void)timeoutNanoseconds;
    if (stream == nullptr) return AAUDIO_ERROR_NULL;
    if (nextState != nullptr) {
        const auto state = stream->state.load();
        *nextState = state != currentState ? state : currentState;
    }
    return AAUDIO_OK;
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
    if (numFrames <= 0) return AAUDIO_ERROR_ILLEGAL_ARGUMENT;
    const int32_t actual =
        numFrames < stream->buffer_capacity ? numFrames : stream->buffer_capacity;
    stream->buffer_size = actual;
    return actual;
}

int32_t AAudioStream_getXRunCount(AAudioStream* stream) {
    (void)stream;
    return 0;
}

aaudio_result_t AAudioStream_read(AAudioStream* stream, void* buffer,
                                  int32_t numFrames,
                                  int64_t timeoutNanoseconds) {
    (void)timeoutNanoseconds;
    if (stream == nullptr || buffer == nullptr) return AAUDIO_ERROR_NULL;
    if (stream->direction != AAUDIO_DIRECTION_INPUT) {
        return AAUDIO_ERROR_UNIMPLEMENTED;
    }
    if (numFrames < 0) return AAUDIO_ERROR_ILLEGAL_ARGUMENT;
    if (numFrames == 0) return 0;
    if (stream->state.load() != AAUDIO_STREAM_STATE_STARTED) {
        return AAUDIO_ERROR_INVALID_STATE;
    }
    int32_t bytes_per_sample = 0;
    switch (stream->format) {
        case AAUDIO_FORMAT_PCM_I16:
            bytes_per_sample = 2;
            break;
        case AAUDIO_FORMAT_PCM_FLOAT:
        case AAUDIO_FORMAT_PCM_I32:
            bytes_per_sample = 4;
            break;
        case AAUDIO_FORMAT_PCM_I24_PACKED:
            bytes_per_sample = 3;
            break;
        default:
            return AAUDIO_ERROR_ILLEGAL_ARGUMENT;
    }
    const size_t bytes = static_cast<size_t>(numFrames) *
                         static_cast<size_t>(stream->channels) *
                         static_cast<size_t>(bytes_per_sample);
    std::memset(buffer, 0, bytes);
    return numFrames;
}

SLresult slCreateEngine(SLObjectItf* pEngine, SLuint32 numOptions,
                        const SLEngineOption* pEngineOptions, SLuint32 numInterfaces,
                        const SLInterfaceID* pInterfaceIds,
                        const SLboolean* pInterfaceRequired) {
    (void)numOptions;
    (void)pEngineOptions;
    if (pEngine == nullptr) return SL_RESULT_PARAMETER_INVALID;
    *pEngine = nullptr;
    for (SLuint32 i = 0; i < numInterfaces; ++i) {
        SLInterfaceID id = pInterfaceIds != nullptr ? pInterfaceIds[i] : nullptr;
        bool required = pInterfaceRequired == nullptr ||
                        pInterfaceRequired[i] != SL_BOOLEAN_FALSE;
        if (required && id != SL_IID_ENGINE) {
            return SL_RESULT_FEATURE_UNSUPPORTED;
        }
    }
    auto* engine = new (std::nothrow) EngineObject();
    if (engine == nullptr) return SL_RESULT_RESOURCE_ERROR;
    engine->objectVtable = &kEngineObjectMethods;
    engine->engineVtable = &kEngineMethods;
    *pEngine = reinterpret_cast<SLObjectItf>(&engine->objectVtable);
    g_opensl_engines.fetch_add(1);
    return SL_RESULT_SUCCESS;
}

int tonic_audio_null_available(void) { return 1; }

const char* tonic_audio_null_backend_name(void) { return "null"; }

uint64_t tonic_audio_null_aaudio_streams_opened(void) {
    return g_aaudio_opened.load();
}

uint64_t tonic_audio_null_aaudio_streams_closed(void) {
    return g_aaudio_closed.load();
}

uint64_t tonic_audio_null_opensl_engines_created(void) {
    return g_opensl_engines.load();
}

}  // extern "C"
