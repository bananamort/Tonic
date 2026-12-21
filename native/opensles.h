#pragma once

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

// OpenSL ES 1.0.1 / Android extension ABI subset used by Tonic's silent-null
// sink. Structs, vtables and constants are adapted from Cordial's
// native/opensles.cpp (GPL-3.0-or-later), originally transcribed from Khronos
// and AOSP headers; every interface comparison is by pointer identity against
// the exported SL_IID_* globals below.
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

#define SL_RESULT_SUCCESS 0x00000000u
#define SL_RESULT_PARAMETER_INVALID 0x00000002u
#define SL_RESULT_RESOURCE_ERROR 0x00000004u
#define SL_RESULT_BUFFER_INSUFFICIENT 0x00000007u
#define SL_RESULT_CONTENT_UNSUPPORTED 0x00000009u
#define SL_RESULT_FEATURE_UNSUPPORTED 0x0000000Cu

#define SL_OBJECT_STATE_UNREALIZED 0x00000001u
#define SL_OBJECT_STATE_REALIZED 0x00000002u

#define SL_PLAYSTATE_STOPPED 0x00000001u
#define SL_PLAYSTATE_PAUSED 0x00000002u
#define SL_PLAYSTATE_PLAYING 0x00000003u

#define SL_TIME_UNKNOWN 0xFFFFFFFFu

#define SL_DATALOCATOR_OUTPUTMIX 0x00000004u
#define SL_DATALOCATOR_BUFFERQUEUE 0x00000006u
#define SL_DATALOCATOR_ANDROIDSIMPLEBUFFERQUEUE 0x800007BDu

#define SL_DATAFORMAT_PCM 0x00000002u
#define SL_ANDROID_DATAFORMAT_PCM_EX 0x00000004u
#define SL_ANDROID_PCM_REPRESENTATION_SIGNED_INT 0x00000001u

#define SL_BYTEORDER_BIGENDIAN 0x00000001u
#define SL_BYTEORDER_LITTLEENDIAN 0x00000002u

typedef struct SLInterfaceID_ {
    uint32_t time_low;
    uint16_t time_mid;
    uint16_t time_hi_and_version;
    uint16_t clock_seq;
    uint8_t node[6];
} *SLInterfaceID;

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
    SLresult (*GetInterface)(SLObjectItf self, SLInterfaceID iid,
                             void* pInterface);
    SLresult (*RegisterCallback)(SLObjectItf self, void* callback,
                                 void* pContext);
    void (*AbortAsyncOperation)(SLObjectItf self);
    void (*Destroy)(SLObjectItf self);
    SLresult (*SetPriority)(SLObjectItf self, SLint32 priority,
                            SLboolean preemptable);
    SLresult (*GetPriority)(SLObjectItf self, SLint32* pPriority,
                            SLboolean* pPreemptable);
    SLresult (*SetLossOfControlInterfaces)(SLObjectItf self,
                                            SLint16 numInterfaces,
                                            SLInterfaceID* pInterfaceIDs,
                                            SLboolean enabled);
};

struct SLOutputMixItf_;
typedef const SLOutputMixItf_* const* SLOutputMixItf;
struct SLOutputMixItf_ {
    SLresult (*GetDestinationOutputDeviceIDs)(SLOutputMixItf self,
                                               SLint32* pNumDevices,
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

struct SLBufferQueueItf_;
typedef const SLBufferQueueItf_* const* SLBufferQueueItf;
struct SLBufferQueueState {
    SLuint32 count;
    SLuint32 index;
};
struct SLBufferQueueItf_ {
    SLresult (*Enqueue)(SLBufferQueueItf self, const void* pBuffer,
                        SLuint32 size);
    SLresult (*Clear)(SLBufferQueueItf self);
    SLresult (*GetState)(SLBufferQueueItf self, SLBufferQueueState* pState);
};

struct SLAndroidSimpleBufferQueueItf_;
typedef const SLAndroidSimpleBufferQueueItf_* const*
    SLAndroidSimpleBufferQueueItf;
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

struct SLAndroidConfigurationItf_;
typedef const SLAndroidConfigurationItf_* const* SLAndroidConfigurationItf;
struct SLAndroidConfigurationItf_ {
    SLresult (*SetConfiguration)(SLAndroidConfigurationItf self,
                                  const SLchar* configKey,
                                  const void* pConfigValue, SLuint32 valueSize);
    SLresult (*GetConfiguration)(SLAndroidConfigurationItf self,
                                  const SLchar* configKey,
                                  SLuint32* pValueSize, void* pConfigValue);
    SLresult (*AcquireJavaProxy)(SLAndroidConfigurationItf self,
                                  SLuint32 proxyType, void** pProxyObj);
    SLresult (*ReleaseJavaProxy)(SLAndroidConfigurationItf self,
                                  SLuint32 proxyType);
};

typedef struct SLDataSource SLDataSource;
typedef SLDataSource SLDataSink;
struct SLDataSource {
    void* pLocator;
    void* pFormat;
};

struct SLEngineItf_;
typedef const SLEngineItf_* const* SLEngineItf;
struct SLEngineItf_ {
    SLresult (*CreateLEDDevice)(SLEngineItf self, SLObjectItf* pDevice,
                                 SLuint32 deviceID, SLuint32 numInterfaces,
                                 const SLInterfaceID* pInterfaceIds,
                                 const SLboolean* pInterfaceRequired);
    SLresult (*CreateVibraDevice)(SLEngineItf self, SLObjectItf* pDevice,
                                   SLuint32 deviceID, SLuint32 numInterfaces,
                                   const SLInterfaceID* pInterfaceIds,
                                   const SLboolean* pInterfaceRequired);
    SLresult (*CreateAudioPlayer)(SLEngineItf self, SLObjectItf* pPlayer,
                                   SLDataSource* pAudioSrc, SLDataSink* pAudioSnk,
                                   SLuint32 numInterfaces,
                                   const SLInterfaceID* pInterfaceIds,
                                   const SLboolean* pInterfaceRequired);
    SLresult (*CreateAudioRecorder)(SLEngineItf self, SLObjectItf* pRecorder,
                                     SLDataSource* pAudioSrc,
                                     SLDataSink* pAudioSnk,
                                     SLuint32 numInterfaces,
                                     const SLInterfaceID* pInterfaceIds,
                                     const SLboolean* pInterfaceRequired);
    SLresult (*CreateMidiPlayer)(SLEngineItf self, SLObjectItf* pPlayer,
                                  SLDataSource* pMIDISrc, SLDataSource* pBankSrc,
                                  SLDataSink* pAudioOutput, SLDataSink* pVibra,
                                  SLDataSink* pLEDArray, SLuint32 numInterfaces,
                                  const SLInterfaceID* pInterfaceIds,
                                  const SLboolean* pInterfaceRequired);
    SLresult (*CreateListener)(SLEngineItf self, SLObjectItf* pListener,
                                SLuint32 numInterfaces,
                                const SLInterfaceID* pInterfaceIds,
                                const SLboolean* pInterfaceRequired);
    SLresult (*Create3DGroup)(SLEngineItf self, SLObjectItf* pGroup,
                               SLuint32 numInterfaces,
                               const SLInterfaceID* pInterfaceIds,
                               const SLboolean* pInterfaceRequired);
    SLresult (*CreateOutputMix)(SLEngineItf self, SLObjectItf* pMix,
                                 SLuint32 numInterfaces,
                                 const SLInterfaceID* pInterfaceIds,
                                 const SLboolean* pInterfaceRequired);
    SLresult (*CreateMetadataExtractor)(
        SLEngineItf self, SLObjectItf* pMetadataExtractor, SLDataSource* pDataSource,
        SLuint32 numInterfaces, const SLInterfaceID* pInterfaceIds,
        const SLboolean* pInterfaceRequired);
    SLresult (*CreateExtensionObject)(SLEngineItf self, SLObjectItf* pObject,
                                       void* pParameters, SLuint32 objectID,
                                       SLuint32 numInterfaces,
                                       const SLInterfaceID* pInterfaceIds,
                                       const SLboolean* pInterfaceRequired);
    SLresult (*QueryNumSupportedInterfaces)(SLEngineItf self, SLuint32 objectID,
                                             SLuint32* pNumSupportedInterfaces);
    SLresult (*QuerySupportedInterfaces)(SLEngineItf self, SLuint32 objectID,
                                          SLuint32 index, SLInterfaceID* pInterfaceId);
    SLresult (*QueryNumSupportedExtensions)(SLEngineItf self,
                                             SLuint32* pNumExtensions);
    SLresult (*QuerySupportedExtension)(SLEngineItf self, SLuint32 index,
                                         SLchar* pExtensionName,
                                         SLint16* pNameLength);
    SLresult (*IsExtensionSupported)(SLEngineItf self,
                                      const SLchar* pExtensionName,
                                      SLboolean* pSupported);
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

typedef struct SLAndroidDataFormat_PCM_EX {
    SLuint32 formatType;
    SLuint32 numChannels;
    SLuint32 sampleRate;
    SLuint32 bitsPerSample;
    SLuint32 containerSize;
    SLuint32 channelMask;
    SLuint32 endianness;
    SLuint32 representation;
} SLAndroidDataFormat_PCM_EX;

typedef struct SLEngineOption {
    SLuint32 feature;
    SLuint32 data;
} SLEngineOption;

SLresult slCreateEngine(SLObjectItf* pEngine, SLuint32 numOptions,
                        const SLEngineOption* pEngineOptions,
                        SLuint32 numInterfaces,
                        const SLInterfaceID* pInterfaceIds,
                        const SLboolean* pInterfaceRequired);
uint64_t tonic_opensl_engines_created(void);
uint64_t tonic_opensl_calls(void);

#ifdef __cplusplus
}
#endif
