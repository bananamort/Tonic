#pragma once

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

// Tonic null audio sink metadata. No PipeWire, PulseAudio, or ALSA is linked.
int tonic_audio_null_available(void);
const char* tonic_audio_null_backend_name(void);
uint64_t tonic_audio_null_aaudio_streams_opened(void);
uint64_t tonic_audio_null_aaudio_streams_closed(void);
uint64_t tonic_audio_null_opensl_engines_created(void);

// ---------------------------------------------------------------- AAudio ABI
// Subset of AOSP media/libaaudio/include/aaudio/AAudio.h (Apache-2.0).
typedef int32_t aaudio_result_t;
typedef int32_t aaudio_stream_state_t;
typedef int32_t aaudio_direction_t;
typedef int32_t aaudio_format_t;
typedef int32_t aaudio_data_callback_result_t;
typedef int32_t aaudio_performance_mode_t;
typedef int32_t aaudio_usage_t;
typedef int32_t aaudio_input_preset_t;

#define AAUDIO_OK 0
#define AAUDIO_ERROR_DISCONNECTED (-899)
#define AAUDIO_ERROR_ILLEGAL_ARGUMENT (-898)
#define AAUDIO_ERROR_INVALID_STATE (-895)
#define AAUDIO_ERROR_UNIMPLEMENTED (-890)
#define AAUDIO_ERROR_UNAVAILABLE (-889)
#define AAUDIO_ERROR_NO_MEMORY (-887)
#define AAUDIO_ERROR_NULL (-886)

#define AAUDIO_DIRECTION_OUTPUT 0
#define AAUDIO_DIRECTION_INPUT 1

#define AAUDIO_FORMAT_INVALID (-1)
#define AAUDIO_FORMAT_UNSPECIFIED 0
#define AAUDIO_FORMAT_PCM_I16 1
#define AAUDIO_FORMAT_PCM_FLOAT 2
#define AAUDIO_FORMAT_PCM_I24_PACKED 3
#define AAUDIO_FORMAT_PCM_I32 4

#define AAUDIO_STREAM_STATE_OPEN 2
#define AAUDIO_STREAM_STATE_STARTED 4
#define AAUDIO_STREAM_STATE_PAUSED 6
#define AAUDIO_STREAM_STATE_STOPPED 10
#define AAUDIO_STREAM_STATE_CLOSED 12
#define AAUDIO_STREAM_STATE_DISCONNECTED 13

#define AAUDIO_CALLBACK_RESULT_CONTINUE 0
#define AAUDIO_CALLBACK_RESULT_STOP 1

struct AAudioStreamBuilder;
struct AAudioStream;
typedef struct AAudioStreamBuilder AAudioStreamBuilder;
typedef struct AAudioStream AAudioStream;

typedef aaudio_data_callback_result_t (*AAudioStream_dataCallback)(
    AAudioStream* stream, void* userData, void* audioData, int32_t numFrames);
typedef void (*AAudioStream_errorCallback)(AAudioStream* stream, void* userData,
                                            aaudio_result_t error);

aaudio_result_t AAudio_createStreamBuilder(AAudioStreamBuilder** builder);
aaudio_result_t AAudioStreamBuilder_delete(AAudioStreamBuilder* builder);
aaudio_result_t AAudioStreamBuilder_openStream(AAudioStreamBuilder* builder,
                                               AAudioStream** streamOut);
void AAudioStreamBuilder_setDirection(AAudioStreamBuilder* builder,
                                      aaudio_direction_t direction);
void AAudioStreamBuilder_setFormat(AAudioStreamBuilder* builder,
                                   aaudio_format_t format);
void AAudioStreamBuilder_setBufferCapacityInFrames(AAudioStreamBuilder* builder,
                                                   int32_t numFrames);
void AAudioStreamBuilder_setPerformanceMode(AAudioStreamBuilder* builder,
                                            aaudio_performance_mode_t mode);
void AAudioStreamBuilder_setUsage(AAudioStreamBuilder* builder,
                                  aaudio_usage_t usage);
void AAudioStreamBuilder_setInputPreset(AAudioStreamBuilder* builder,
                                        aaudio_input_preset_t preset);
void AAudioStreamBuilder_setDataCallback(AAudioStreamBuilder* builder,
                                         AAudioStream_dataCallback callback,
                                         void* userData);
void AAudioStreamBuilder_setErrorCallback(AAudioStreamBuilder* builder,
                                          AAudioStream_errorCallback callback,
                                          void* userData);

aaudio_result_t AAudioStream_close(AAudioStream* stream);
aaudio_result_t AAudioStream_requestStart(AAudioStream* stream);
aaudio_result_t AAudioStream_requestPause(AAudioStream* stream);
aaudio_result_t AAudioStream_requestStop(AAudioStream* stream);
aaudio_stream_state_t AAudioStream_getState(AAudioStream* stream);
aaudio_result_t AAudioStream_waitForStateChange(AAudioStream* stream,
                                                aaudio_stream_state_t currentState,
                                                aaudio_stream_state_t* nextState,
                                                int64_t timeoutNanoseconds);
int32_t AAudioStream_getSampleRate(AAudioStream* stream);
int32_t AAudioStream_getChannelCount(AAudioStream* stream);
aaudio_format_t AAudioStream_getFormat(AAudioStream* stream);
int32_t AAudioStream_getFramesPerBurst(AAudioStream* stream);
int32_t AAudioStream_getBufferCapacityInFrames(AAudioStream* stream);
int32_t AAudioStream_getBufferSizeInFrames(AAudioStream* stream);
aaudio_result_t AAudioStream_setBufferSizeInFrames(AAudioStream* stream,
                                                   int32_t numFrames);
int32_t AAudioStream_getXRunCount(AAudioStream* stream);
aaudio_result_t AAudioStream_read(AAudioStream* stream, void* buffer,
                                  int32_t numFrames,
                                  int64_t timeoutNanoseconds);

// --------------------------------------------------------------- OpenSL ES ABI
// Subset of Khronos OpenSL ES 1.0.1 and AOSP Android extensions.
typedef uint8_t SLchar;
typedef uint32_t SLuint32;
typedef int32_t SLint32;
typedef int16_t SLint16;
typedef int16_t SLmillibel;
typedef uint32_t SLmillisecond;
typedef int16_t SLpermille;
typedef uint32_t SLboolean;
typedef uint32_t SLresult;

#define SL_BOOLEAN_FALSE 0
#define SL_BOOLEAN_TRUE 1

#define SL_RESULT_SUCCESS 0x00000000
#define SL_RESULT_PARAMETER_INVALID 0x00000002
#define SL_RESULT_RESOURCE_ERROR 0x00000004
#define SL_RESULT_BUFFER_INSUFFICIENT 0x00000007
#define SL_RESULT_CONTENT_UNSUPPORTED 0x00000009
#define SL_RESULT_FEATURE_UNSUPPORTED 0x0000000C

#define SL_OBJECT_STATE_UNREALIZED 0x00000001
#define SL_OBJECT_STATE_REALIZED 0x00000002

#define SL_PLAYSTATE_STOPPED 0x00000001
#define SL_PLAYSTATE_PAUSED 0x00000002
#define SL_PLAYSTATE_PLAYING 0x00000003

#define SL_TIME_UNKNOWN 0xFFFFFFFF

#define SL_DATALOCATOR_OUTPUTMIX 0x00000004
#define SL_DATALOCATOR_BUFFERQUEUE 0x00000006
#define SL_DATALOCATOR_ANDROIDSIMPLEBUFFERQUEUE 0x800007BD

#define SL_DATAFORMAT_PCM 0x00000002
#define SL_ANDROID_DATAFORMAT_PCM_EX 0x00000004

#define SL_BYTEORDER_BIGENDIAN 0x00000001
#define SL_BYTEORDER_LITTLEENDIAN 0x00000002

typedef struct TonicSlInterfaceId {
    uint32_t time_low;
    uint16_t time_mid;
    uint16_t time_hi_and_version;
    uint16_t clock_seq;
    uint8_t node[6];
} TonicSlInterfaceId;
typedef TonicSlInterfaceId* SLInterfaceID;

extern SLInterfaceID SL_IID_ENGINE;
extern SLInterfaceID SL_IID_PLAY;
extern SLInterfaceID SL_IID_RECORD;
extern SLInterfaceID SL_IID_VOLUME;
extern SLInterfaceID SL_IID_BUFFERQUEUE;
extern SLInterfaceID SL_IID_ANDROIDSIMPLEBUFFERQUEUE;
extern SLInterfaceID SL_IID_ANDROIDCONFIGURATION;
extern SLInterfaceID SL_IID_OUTPUTMIX;

struct SLObjectItf_;
typedef const SLObjectItf_* const* SLObjectItf;
struct SLObjectItf_ {
    SLresult (*Realize)(SLObjectItf self, SLboolean async);
    SLresult (*Resume)(SLObjectItf self, SLboolean async);
    SLresult (*GetState)(SLObjectItf self, SLuint32* pState);
    SLresult (*GetInterface)(SLObjectItf self, SLInterfaceID iid, void* pInterface);
    SLresult (*RegisterCallback)(SLObjectItf self, void* callback, void* pContext);
    void (*AbortAsyncOperation)(SLObjectItf self);
    void (*Destroy)(SLObjectItf self);
    SLresult (*SetPriority)(SLObjectItf self, SLint32 priority, SLboolean preemptable);
    SLresult (*GetPriority)(SLObjectItf self, SLint32* pPriority,
                            SLboolean* pPreemptable);
    SLresult (*SetLossOfControlInterfaces)(SLObjectItf self, SLint16 numInterfaces,
                                            SLInterfaceID* pInterfaceIDs,
                                            SLboolean enabled);
};

struct SLOutputMixItf_;
typedef const SLOutputMixItf_* const* SLOutputMixItf;
struct SLOutputMixItf_ {
    SLresult (*GetDestinationOutputDeviceIDs)(SLOutputMixItf self, SLint32* pNumDevices,
                                               SLuint32* pDeviceIDs);
    SLresult (*RegisterDeviceChangeCallback)(SLOutputMixItf self, void* callback,
                                             void* pContext);
    SLresult (*ReRoute)(SLOutputMixItf self, SLint32 numOutputDevices,
                        SLuint32* pOutputDeviceIDs);
};

struct SLPlayItf_;
typedef const SLPlayItf_* const* SLPlayItf;
struct SLPlayItf_ {
    SLresult (*SetPlayState)(SLPlayItf self, SLuint32 state);
    SLresult (*GetPlayState)(SLPlayItf self, SLuint32* pState);
    SLresult (*GetDuration)(SLPlayItf self, SLmillisecond* pMsec);
    SLresult (*GetPosition)(SLPlayItf self, SLmillisecond* pMsec);
    SLresult (*RegisterCallback)(SLPlayItf self, void* callback, void* pContext);
    SLresult (*SetCallbackEventsMask)(SLPlayItf self, SLuint32 eventFlags);
    SLresult (*GetCallbackEventsMask)(SLPlayItf self, SLuint32* pEventFlags);
    SLresult (*SetMarkerPosition)(SLPlayItf self, SLmillisecond mSec);
    SLresult (*ClearMarkerPosition)(SLPlayItf self);
    SLresult (*GetMarkerPosition)(SLPlayItf self, SLmillisecond* pMsec);
    SLresult (*SetPositionUpdatePeriod)(SLPlayItf self, SLmillisecond mSec);
    SLresult (*GetPositionUpdatePeriod)(SLPlayItf self, SLmillisecond* pMsec);
};

struct SLAndroidSimpleBufferQueueItf_;
typedef const SLAndroidSimpleBufferQueueItf_* const* SLAndroidSimpleBufferQueueItf;
struct SLAndroidSimpleBufferQueueState {
    SLuint32 count;
    SLuint32 index;
};
typedef void (*slAndroidSimpleBufferQueueCallback)(
    SLAndroidSimpleBufferQueueItf caller, void* pContext);
struct SLAndroidSimpleBufferQueueItf_ {
    SLresult (*Enqueue)(SLAndroidSimpleBufferQueueItf self, const void* pBuffer,
                        SLuint32 size);
    SLresult (*Clear)(SLAndroidSimpleBufferQueueItf self);
    SLresult (*GetState)(SLAndroidSimpleBufferQueueItf self,
                         SLAndroidSimpleBufferQueueState* pState);
    SLresult (*RegisterCallback)(SLAndroidSimpleBufferQueueItf self,
                                 slAndroidSimpleBufferQueueCallback callback,
                                 void* pContext);
};

struct SLVolumeItf_;
typedef const SLVolumeItf_* const* SLVolumeItf;
struct SLVolumeItf_ {
    SLresult (*SetVolumeLevel)(SLVolumeItf self, SLmillibel level);
    SLresult (*GetVolumeLevel)(SLVolumeItf self, SLmillibel* pLevel);
    SLresult (*GetMaxVolumeLevel)(SLVolumeItf self, SLmillibel* pMaxLevel);
    SLresult (*SetMute)(SLVolumeItf self, SLboolean mute);
    SLresult (*GetMute)(SLVolumeItf self, SLboolean* pMute);
    SLresult (*EnableStereoPosition)(SLVolumeItf self, SLboolean enable);
    SLresult (*IsEnabledStereoPosition)(SLVolumeItf self, SLboolean* pEnable);
    SLresult (*SetStereoPosition)(SLVolumeItf self, SLpermille stereoPosition);
    SLresult (*GetStereoPosition)(SLVolumeItf self, SLpermille* pStereoPosition);
};

struct SLAndroidConfigurationItf_;
typedef const SLAndroidConfigurationItf_* const* SLAndroidConfigurationItf;
struct SLAndroidConfigurationItf_ {
    SLresult (*SetConfiguration)(SLAndroidConfigurationItf self, const SLchar* configKey,
                                  const void* pConfigValue, SLuint32 valueSize);
    SLresult (*GetConfiguration)(SLAndroidConfigurationItf self, const SLchar* configKey,
                                  SLuint32* pValueSize, void* pConfigValue);
    SLresult (*AcquireJavaProxy)(SLAndroidConfigurationItf self, SLuint32 proxyType,
                                  void** pProxyObj);
    SLresult (*ReleaseJavaProxy)(SLAndroidConfigurationItf self, SLuint32 proxyType);
};

typedef struct SLDataSource SLDataSource;
typedef SLDataSource SLDataSink;

struct SLEngineItf_;
typedef const SLEngineItf_* const* SLEngineItf;
struct SLEngineItf_ {
    SLresult (*CreateLEDDevice)(SLEngineItf self, SLObjectItf* pDevice, SLuint32 deviceID,
                                 SLuint32 numInterfaces, const SLInterfaceID* pInterfaceIds,
                                 const SLboolean* pInterfaceRequired);
    SLresult (*CreateVibraDevice)(SLEngineItf self, SLObjectItf* pDevice, SLuint32 deviceID,
                                   SLuint32 numInterfaces, const SLInterfaceID* pInterfaceIds,
                                   const SLboolean* pInterfaceRequired);
    SLresult (*CreateAudioPlayer)(SLEngineItf self, SLObjectItf* pPlayer,
                                   SLDataSource* pAudioSrc, SLDataSink* pAudioSnk,
                                   SLuint32 numInterfaces, const SLInterfaceID* pInterfaceIds,
                                   const SLboolean* pInterfaceRequired);
    SLresult (*CreateAudioRecorder)(SLEngineItf self, SLObjectItf* pRecorder,
                                     SLDataSource* pAudioSrc, SLDataSink* pAudioSnk,
                                     SLuint32 numInterfaces, const SLInterfaceID* pInterfaceIds,
                                     const SLboolean* pInterfaceRequired);
    SLresult (*CreateMidiPlayer)(SLEngineItf self, SLObjectItf* pPlayer,
                                  SLDataSource* pMIDISrc, SLDataSource* pBankSrc,
                                  SLDataSink* pAudioOutput, SLDataSink* pVibra,
                                  SLDataSink* pLEDArray, SLuint32 numInterfaces,
                                  const SLInterfaceID* pInterfaceIds,
                                  const SLboolean* pInterfaceRequired);
    SLresult (*CreateListener)(SLEngineItf self, SLObjectItf* pListener, SLuint32 numInterfaces,
                                const SLInterfaceID* pInterfaceIds,
                                const SLboolean* pInterfaceRequired);
    SLresult (*Create3DGroup)(SLEngineItf self, SLObjectItf* pGroup, SLuint32 numInterfaces,
                               const SLInterfaceID* pInterfaceIds,
                               const SLboolean* pInterfaceRequired);
    SLresult (*CreateOutputMix)(SLEngineItf self, SLObjectItf* pMix, SLuint32 numInterfaces,
                                 const SLInterfaceID* pInterfaceIds,
                                 const SLboolean* pInterfaceRequired);
    SLresult (*CreateMetadataExtractor)(SLEngineItf self, SLObjectItf* pMetadataExtractor,
                                         SLDataSource* pDataSource, SLuint32 numInterfaces,
                                         const SLInterfaceID* pInterfaceIds,
                                         const SLboolean* pInterfaceRequired);
    SLresult (*CreateExtensionObject)(SLEngineItf self, SLObjectItf* pObject, void* pParameters,
                                       SLuint32 objectID, SLuint32 numInterfaces,
                                       const SLInterfaceID* pInterfaceIds,
                                       const SLboolean* pInterfaceRequired);
    SLresult (*QueryNumSupportedInterfaces)(SLEngineItf self, SLuint32 objectID,
                                             SLuint32* pNumSupportedInterfaces);
    SLresult (*QuerySupportedInterfaces)(SLEngineItf self, SLuint32 objectID, SLuint32 index,
                                          SLInterfaceID* pInterfaceId);
    SLresult (*QueryNumSupportedExtensions)(SLEngineItf self, SLuint32* pNumExtensions);
    SLresult (*QuerySupportedExtension)(SLEngineItf self, SLuint32 index, SLchar* pExtensionName,
                                         SLint16* pNameLength);
    SLresult (*IsExtensionSupported)(SLEngineItf self, const SLchar* pExtensionName,
                                      SLboolean* pSupported);
};

struct SLDataSource {
    void* pLocator;
    void* pFormat;
};

typedef struct SLDataLocator_AndroidSimpleBufferQueue {
    SLuint32 locatorType;
    SLuint32 numBuffers;
} SLDataLocator_AndroidSimpleBufferQueue;

typedef struct SLDataLocator_OutputMix {
    SLuint32 locatorType;
    void* outputMix;
} SLDataLocator_OutputMix;

typedef struct SLDataFormat_PCM {
    SLuint32 formatType;
    SLuint32 numChannels;
    SLuint32 samplesPerSec;
    SLuint32 bitsPerSample;
    SLuint32 containerSize;
    SLuint32 channelMask;
    SLuint32 endianness;
} SLDataFormat_PCM;

typedef struct SLEngineOption {
    SLuint32 feature;
    SLuint32 data;
} SLEngineOption;

SLresult slCreateEngine(SLObjectItf* pEngine, SLuint32 numOptions,
                        const SLEngineOption* pEngineOptions, SLuint32 numInterfaces,
                        const SLInterfaceID* pInterfaceIds,
                        const SLboolean* pInterfaceRequired);

#ifdef __cplusplus
}
#endif
