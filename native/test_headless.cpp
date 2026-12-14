#include "audio_null.h"
#include "egl_headless.h"
#include "game_activity.h"

#include <cassert>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <string>
#include <vector>

using EGLDisplay = void*;
using EGLConfig = void*;
using EGLSurface = void*;
using EGLContext = void*;
using EGLBoolean = uint32_t;
using EGLint = int32_t;
using EGLenum = uint32_t;

extern "C" {
EGLDisplay eglGetDisplay(void* display_id);
EGLBoolean eglInitialize(EGLDisplay display, EGLint* major, EGLint* minor);
EGLBoolean eglBindAPI(EGLenum api);
EGLBoolean eglChooseConfig(EGLDisplay display, const EGLint* attrib_list,
                           EGLConfig* configs, EGLint config_size,
                           EGLint* num_config);
EGLSurface eglCreateWindowSurface(EGLDisplay display, EGLConfig config,
                                  void* win, const EGLint* attrib_list);
EGLContext eglCreateContext(EGLDisplay display, EGLConfig config,
                            EGLContext share_context,
                            const EGLint* attrib_list);
EGLBoolean eglMakeCurrent(EGLDisplay display, EGLSurface draw,
                          EGLSurface read_surface, EGLContext context);
EGLBoolean eglSwapBuffers(EGLDisplay display, EGLSurface surface);
EGLBoolean eglQuerySurface(EGLDisplay display, EGLSurface surface,
                           EGLint attribute, EGLint* value);
EGLBoolean eglDestroySurface(EGLDisplay display, EGLSurface surface);
EGLBoolean eglDestroyContext(EGLDisplay display, EGLContext context);
EGLBoolean eglTerminate(EGLDisplay display);
EGLint eglGetError(void);
void* eglGetProcAddress(const char* procname);
}

namespace {

constexpr EGLint kEglNone = 0x3038;
constexpr EGLint kEglSurfaceType = 0x3033;
constexpr EGLint kEglWindowBit = 0x0004;
constexpr EGLint kEglRenderableType = 0x3040;
constexpr EGLint kEglOpenGLES2Bit = 0x0004;
constexpr EGLint kEglRedSize = 0x3024;
constexpr EGLint kEglGreenSize = 0x3023;
constexpr EGLint kEglBlueSize = 0x3022;
constexpr EGLint kEglAlphaSize = 0x3021;
constexpr EGLint kEglContextClientVersion = 0x3098;
constexpr EGLint kEglWidth = 0x3057;
constexpr EGLint kEglHeight = 0x3056;
constexpr EGLenum kEglOpenGLESApi = 0x30A0;

constexpr uint32_t kGlColorBufferBit = 0x4000;
constexpr uint32_t kGlRenderer = 0x1F01;
constexpr uint32_t kGlVersion = 0x1F02;

using FnGlClearColor = void (*)(float, float, float, float);
using FnGlClear = void (*)(uint32_t);
using FnGlFinish = void (*)();
using FnGlViewport = void (*)(int32_t, int32_t, int32_t, int32_t);
using FnGlGetString = const uint8_t* (*)(uint32_t);
using FnGlGetError = uint32_t (*)();

template <typename Fn>
Fn load_gl(const char* name) {
    void* raw = eglGetProcAddress(name);
    assert(raw != nullptr);
    Fn fn = nullptr;
    static_assert(sizeof(fn) == sizeof(raw), "function pointer size mismatch");
    std::memcpy(&fn, &raw, sizeof(fn));
    return fn;
}

bool contains_ci(const std::string& haystack, const char* needle) {
    const std::string target(needle);
    if (target.empty()) return true;
    auto lower = [](char c) {
        return (c >= 'A' && c <= 'Z') ? static_cast<char>(c - 'A' + 'a') : c;
    };
    if (haystack.size() < target.size()) return false;
    for (size_t i = 0; i + target.size() <= haystack.size(); ++i) {
        bool match = true;
        for (size_t j = 0; j < target.size(); ++j) {
            if (lower(haystack[i + j]) != lower(target[j])) {
                match = false;
                break;
            }
        }
        if (match) return true;
    }
    return false;
}

std::string gl_string(FnGlGetString fn, uint32_t name) {
    const uint8_t* value = fn(name);
    assert(value != nullptr);
    return reinterpret_cast<const char*>(value);
}

void assert_llvmpipe_gles3() {
    const auto get_string = load_gl<FnGlGetString>("glGetString");
    const std::string renderer = gl_string(get_string, kGlRenderer);
    const std::string version = gl_string(get_string, kGlVersion);
    assert(contains_ci(renderer, "llvmpipe"));
    assert(version.rfind("OpenGL ES 3.", 0) == 0);
}

EGLConfig choose_rgba8_config(EGLDisplay display) {
    const EGLint attribs[] = {
        kEglSurfaceType, kEglWindowBit,
        kEglRenderableType, kEglOpenGLES2Bit,
        kEglRedSize, 8,
        kEglGreenSize, 8,
        kEglBlueSize, 8,
        kEglAlphaSize, 8,
        kEglNone,
    };
    EGLConfig config = nullptr;
    EGLint num_config = 0;
    const EGLBoolean ok =
        eglChooseConfig(display, attribs, &config, 1, &num_config);
    assert(ok != 0);
    assert(num_config >= 1);
    assert(config != nullptr);
    return config;
}

EGLContext create_gles3_context(EGLDisplay display, EGLConfig config) {
    const EGLint attribs[] = {
        kEglContextClientVersion, 3,
        kEglNone,
    };
    EGLContext context = eglCreateContext(display, config, nullptr, attribs);
    assert(context != nullptr);
    return context;
}

void test_minimal_egl() {
    tonic_game_activity_reset();
    assert(tonic_game_activity_start(1280, 720, TONIC_WINDOW_FORMAT_RGBA_8888) == 0);
    void* native_window = tonic_game_activity_native_window();
    assert(native_window != nullptr);

    assert(tonic_headless_egl_configure(TONIC_GRAPHICS_MODE_MINIMAL, 1280, 720) == 0);
    assert(tonic_headless_egl_mode() == TONIC_GRAPHICS_MODE_MINIMAL);
    assert(tonic_headless_egl_virtual_width() == 1280);
    assert(tonic_headless_egl_virtual_height() == 720);
    assert(tonic_headless_egl_target_width() == TONIC_HEADLESS_MINIMAL_TARGET_SIZE);
    assert(tonic_headless_egl_target_height() == TONIC_HEADLESS_MINIMAL_TARGET_SIZE);
    assert(tonic_headless_egl_software_env_forced() == 1);
    const char* software = std::getenv("LIBGL_ALWAYS_SOFTWARE");
    assert(software != nullptr && std::strcmp(software, "1") == 0);
    const char* x11 = std::getenv("DISPLAY");
    const char* wayland = std::getenv("WAYLAND_DISPLAY");
    assert(x11 == nullptr || x11[0] == '\0');
    assert(wayland == nullptr || wayland[0] == '\0');

    EGLDisplay display = eglGetDisplay(nullptr);
    assert(display != nullptr);
    EGLint major = 0;
    EGLint minor = 0;
    assert(eglInitialize(display, &major, &minor) != 0);
    assert(eglBindAPI(kEglOpenGLESApi) != 0);
    EGLConfig config = choose_rgba8_config(display);
    EGLSurface surface =
        eglCreateWindowSurface(display, config, native_window, nullptr);
    assert(surface != nullptr);

    EGLint width = 0;
    EGLint height = 0;
    assert(eglQuerySurface(display, surface, kEglWidth, &width) != 0);
    assert(eglQuerySurface(display, surface, kEglHeight, &height) != 0);
    assert(width == 1280);
    assert(height == 720);

    EGLContext context = create_gles3_context(display, config);
    assert(eglMakeCurrent(display, surface, surface, context) != 0);
    assert_llvmpipe_gles3();

    const auto clear_color = load_gl<FnGlClearColor>("glClearColor");
    const auto clear = load_gl<FnGlClear>("glClear");
    const auto finish = load_gl<FnGlFinish>("glFinish");
    const auto viewport = load_gl<FnGlViewport>("glViewport");
    const auto get_error = load_gl<FnGlGetError>("glGetError");
    viewport(0, 0, 1280, 720);
    clear_color(0.2f, 0.4f, 0.6f, 1.0f);
    clear(kGlColorBufferBit);
    finish();
    assert(get_error() == 0);

    uint8_t probe[4] = {};
    int frame_width = 0;
    int frame_height = 0;
    assert(tonic_headless_egl_read_frame_rgba(probe, sizeof(probe),
                                              &frame_width, &frame_height) < 0);
    assert(tonic_headless_egl_last_error()[0] != '\0');

    for (int i = 0; i < 6; ++i) {
        assert(eglSwapBuffers(display, surface) != 0);
    }
    assert(tonic_headless_egl_swap_requests() == 6);
    assert(tonic_headless_egl_swaps_performed() == 0);
    assert(tonic_headless_egl_swaps_skipped() == 6);

    assert(eglMakeCurrent(display, nullptr, nullptr, nullptr) != 0);
    assert(eglDestroyContext(display, context) != 0);
    assert(eglDestroySurface(display, surface) != 0);
    assert(eglTerminate(display) != 0);
}

void test_cpu_render_egl() {
    assert(tonic_headless_egl_configure(TONIC_GRAPHICS_MODE_CPU_RENDER, 1280, 720) == 0);
    assert(tonic_headless_egl_mode() == TONIC_GRAPHICS_MODE_CPU_RENDER);
    assert(tonic_headless_egl_target_width() == 1280);
    assert(tonic_headless_egl_target_height() == 720);
    assert(tonic_headless_egl_swap_requests() == 0);
    assert(tonic_headless_egl_swaps_performed() == 0);
    assert(tonic_headless_egl_swaps_skipped() == 0);

    EGLDisplay display = eglGetDisplay(nullptr);
    assert(display != nullptr);
    EGLint major = 0;
    EGLint minor = 0;
    assert(eglInitialize(display, &major, &minor) != 0);
    assert(eglBindAPI(kEglOpenGLESApi) != 0);
    EGLConfig config = choose_rgba8_config(display);
    void* native_window = tonic_game_activity_native_window();
    EGLSurface surface =
        eglCreateWindowSurface(display, config, native_window, nullptr);
    assert(surface != nullptr);

    EGLint width = 0;
    EGLint height = 0;
    assert(eglQuerySurface(display, surface, kEglWidth, &width) != 0);
    assert(eglQuerySurface(display, surface, kEglHeight, &height) != 0);
    assert(width == 1280);
    assert(height == 720);

    EGLContext context = create_gles3_context(display, config);
    assert(eglMakeCurrent(display, surface, surface, context) != 0);
    assert_llvmpipe_gles3();

    const auto clear_color = load_gl<FnGlClearColor>("glClearColor");
    const auto clear = load_gl<FnGlClear>("glClear");
    const auto finish = load_gl<FnGlFinish>("glFinish");
    const auto viewport = load_gl<FnGlViewport>("glViewport");
    const auto get_error = load_gl<FnGlGetError>("glGetError");

    const uint8_t expected[4] = {0x24, 0x68, 0xAC, 0xFF};
    viewport(0, 0, 1280, 720);
    clear_color(static_cast<float>(expected[0]) / 255.0f,
                static_cast<float>(expected[1]) / 255.0f,
                static_cast<float>(expected[2]) / 255.0f,
                static_cast<float>(expected[3]) / 255.0f);
    clear(kGlColorBufferBit);
    finish();
    assert(get_error() == 0);

    constexpr size_t kWidth = 1280;
    constexpr size_t kHeight = 720;
    std::vector<uint8_t> frame(kWidth * kHeight * 4, 0);
    int frame_width = 0;
    int frame_height = 0;
    assert(tonic_headless_egl_read_frame_rgba(
               frame.data(), frame.size(), &frame_width, &frame_height) == 0);
    assert(frame_width == static_cast<int>(kWidth));
    assert(frame_height == static_cast<int>(kHeight));
    for (size_t i = 0; i < frame.size(); i += 4) {
        assert(frame[i + 0] == expected[0]);
        assert(frame[i + 1] == expected[1]);
        assert(frame[i + 2] == expected[2]);
        assert(frame[i + 3] == expected[3]);
    }

    assert(eglSwapBuffers(display, surface) != 0);
    assert(eglSwapBuffers(display, surface) != 0);
    assert(tonic_headless_egl_swap_requests() == 2);
    assert(tonic_headless_egl_swaps_performed() == 2);
    assert(tonic_headless_egl_swaps_skipped() == 0);

    assert(eglMakeCurrent(display, nullptr, nullptr, nullptr) != 0);
    assert(eglDestroyContext(display, context) != 0);
    assert(eglDestroySurface(display, surface) != 0);
    assert(eglTerminate(display) != 0);
}

int32_t dummy_data_callback(AAudioStream*, void*, void*, int32_t num_frames) {
    return num_frames >= 0 ? AAUDIO_CALLBACK_RESULT_CONTINUE
                           : AAUDIO_CALLBACK_RESULT_STOP;
}

void dummy_error_callback(AAudioStream*, void*, aaudio_result_t) {}

void test_null_audio() {
    assert(tonic_audio_null_available() == 1);
    assert(std::strcmp(tonic_audio_null_backend_name(), "null") == 0);
    const uint64_t opened_before = tonic_audio_null_aaudio_streams_opened();
    const uint64_t closed_before = tonic_audio_null_aaudio_streams_closed();

    AAudioStreamBuilder* builder = nullptr;
    assert(AAudio_createStreamBuilder(&builder) == AAUDIO_OK);
    assert(builder != nullptr);
    AAudioStreamBuilder_setDirection(builder, AAUDIO_DIRECTION_OUTPUT);
    AAudioStreamBuilder_setFormat(builder, AAUDIO_FORMAT_PCM_FLOAT);
    AAudioStreamBuilder_setBufferCapacityInFrames(builder, 9216);
    AAudioStreamBuilder_setPerformanceMode(builder, 1);
    AAudioStreamBuilder_setUsage(builder, 1);
    AAudioStreamBuilder_setInputPreset(builder, 1);
    AAudioStreamBuilder_setDataCallback(builder, dummy_data_callback, nullptr);
    AAudioStreamBuilder_setErrorCallback(builder, dummy_error_callback, nullptr);
    AAudioStream* stream = nullptr;
    assert(AAudioStreamBuilder_openStream(builder, &stream) == AAUDIO_OK);
    assert(stream != nullptr);
    assert(AAudioStreamBuilder_delete(builder) == AAUDIO_OK);
    assert(AAudioStream_getSampleRate(stream) == 48000);
    assert(AAudioStream_getChannelCount(stream) == 2);
    assert(AAudioStream_getFormat(stream) == AAUDIO_FORMAT_PCM_FLOAT);
    assert(AAudioStream_getFramesPerBurst(stream) == 1024);
    assert(AAudioStream_getBufferCapacityInFrames(stream) == 1024);
    assert(AAudioStream_getBufferSizeInFrames(stream) == 1024);
    assert(AAudioStream_getState(stream) == AAUDIO_STREAM_STATE_OPEN);
    assert(AAudioStream_setBufferSizeInFrames(stream, 512) == 512);
    assert(AAudioStream_getBufferSizeInFrames(stream) == 512);
    assert(AAudioStream_requestStart(stream) == AAUDIO_OK);
    assert(AAudioStream_getState(stream) == AAUDIO_STREAM_STATE_STARTED);
    assert(AAudioStream_getXRunCount(stream) == 0);
    assert(AAudioStream_requestPause(stream) == AAUDIO_OK);
    assert(AAudioStream_getState(stream) == AAUDIO_STREAM_STATE_PAUSED);
    assert(AAudioStream_requestStop(stream) == AAUDIO_OK);
    assert(AAudioStream_getState(stream) == AAUDIO_STREAM_STATE_STOPPED);
    assert(AAudioStream_close(stream) == AAUDIO_OK);

    AAudioStreamBuilder* input_builder = nullptr;
    assert(AAudio_createStreamBuilder(&input_builder) == AAUDIO_OK);
    AAudioStreamBuilder_setDirection(input_builder, AAUDIO_DIRECTION_INPUT);
    AAudioStreamBuilder_setFormat(input_builder, AAUDIO_FORMAT_PCM_I16);
    AAudioStream* input = nullptr;
    assert(AAudioStreamBuilder_openStream(input_builder, &input) == AAUDIO_OK);
    assert(input != nullptr);
    assert(AAudioStreamBuilder_delete(input_builder) == AAUDIO_OK);
    assert(AAudioStream_getSampleRate(input) == 48000);
    assert(AAudioStream_getChannelCount(input) == 1);
    assert(AAudioStream_getFormat(input) == AAUDIO_FORMAT_PCM_I16);
    assert(AAudioStream_getFramesPerBurst(input) == 480);
    assert(AAudioStream_getBufferCapacityInFrames(input) == 24000);
    uint8_t zeros[480 * 2];
    std::memset(zeros, 0xAA, sizeof(zeros));
    assert(AAudioStream_read(input, zeros, 480, 1000000000) ==
           AAUDIO_ERROR_INVALID_STATE);
    assert(AAudioStream_requestStart(input) == AAUDIO_OK);
    assert(AAudioStream_read(input, zeros, 480, 1000000000) == 480);
    for (uint8_t byte : zeros) {
        assert(byte == 0);
    }
    assert(AAudioStream_requestStop(input) == AAUDIO_OK);
    assert(AAudioStream_close(input) == AAUDIO_OK);

    const uint64_t opened_after = tonic_audio_null_aaudio_streams_opened();
    const uint64_t closed_after = tonic_audio_null_aaudio_streams_closed();
    assert(opened_after - opened_before == 2);
    assert(closed_after - closed_before == 2);

    SLInterfaceID iids[] = {
        SL_IID_ENGINE, SL_IID_PLAY, SL_IID_RECORD, SL_IID_VOLUME,
        SL_IID_BUFFERQUEUE, SL_IID_ANDROIDSIMPLEBUFFERQUEUE,
        SL_IID_ANDROIDCONFIGURATION, SL_IID_OUTPUTMIX,
    };
    for (size_t i = 0; i < sizeof(iids) / sizeof(iids[0]); ++i) {
        assert(iids[i] != nullptr);
        for (size_t j = i + 1; j < sizeof(iids) / sizeof(iids[0]); ++j) {
            assert(iids[i] != iids[j]);
        }
    }

    const uint64_t engines_before = tonic_audio_null_opensl_engines_created();
    SLObjectItf engine = nullptr;
    assert(slCreateEngine(&engine, 0, nullptr, 0, nullptr, nullptr) ==
           SL_RESULT_SUCCESS);
    assert(engine != nullptr);
    assert((*engine)->Realize(engine, SL_BOOLEAN_FALSE) == SL_RESULT_SUCCESS);
    SLuint32 state = 0;
    assert((*engine)->GetState(engine, &state) == SL_RESULT_SUCCESS);
    assert(state == SL_OBJECT_STATE_REALIZED);
    SLEngineItf engine_itf = nullptr;
    assert((*engine)->GetInterface(engine, SL_IID_ENGINE, &engine_itf) ==
           SL_RESULT_SUCCESS);
    assert(engine_itf != nullptr);

    SLObjectItf mix = nullptr;
    assert((*engine_itf)->CreateOutputMix(engine_itf, &mix, 0, nullptr, nullptr) ==
           SL_RESULT_SUCCESS);
    assert(mix != nullptr);
    assert((*mix)->Realize(mix, SL_BOOLEAN_FALSE) == SL_RESULT_SUCCESS);
    state = 0;
    assert((*mix)->GetState(mix, &state) == SL_RESULT_SUCCESS);
    assert(state == SL_OBJECT_STATE_REALIZED);

    SLDataLocator_AndroidSimpleBufferQueue src_locator = {
        SL_DATALOCATOR_ANDROIDSIMPLEBUFFERQUEUE, 4,
    };
    SLDataFormat_PCM format = {
        SL_DATAFORMAT_PCM, 2, 48000 * 1000, 16, 16, 3,
        SL_BYTEORDER_LITTLEENDIAN,
    };
    SLDataLocator_OutputMix sink_locator = {
        SL_DATALOCATOR_OUTPUTMIX,
        const_cast<void*>(static_cast<const void*>(mix)),
    };
    SLDataSource source = {&src_locator, &format};
    SLDataSink sink = {&sink_locator, nullptr};
    const SLInterfaceID requested_ids[] = {
        SL_IID_PLAY,
        SL_IID_ANDROIDSIMPLEBUFFERQUEUE,
        SL_IID_VOLUME,
        SL_IID_ANDROIDCONFIGURATION,
    };
    const SLboolean required[] = {
        SL_BOOLEAN_TRUE,
        SL_BOOLEAN_TRUE,
        SL_BOOLEAN_TRUE,
        SL_BOOLEAN_TRUE,
    };
    SLObjectItf player = nullptr;
    assert((*engine_itf)->CreateAudioPlayer(
               engine_itf, &player, &source, &sink, 4, requested_ids,
               required) == SL_RESULT_SUCCESS);
    assert(player != nullptr);
    assert((*player)->Realize(player, SL_BOOLEAN_FALSE) == SL_RESULT_SUCCESS);
    state = 0;
    assert((*player)->GetState(player, &state) == SL_RESULT_SUCCESS);
    assert(state == SL_OBJECT_STATE_REALIZED);

    SLPlayItf play = nullptr;
    assert((*player)->GetInterface(player, SL_IID_PLAY, &play) ==
           SL_RESULT_SUCCESS);
    assert(play != nullptr);
    assert((*play)->GetPlayState(play, &state) == SL_RESULT_SUCCESS);
    assert(state == SL_PLAYSTATE_STOPPED);
    assert((*play)->SetPlayState(play, SL_PLAYSTATE_PLAYING) ==
           SL_RESULT_SUCCESS);
    assert((*play)->GetPlayState(play, &state) == SL_RESULT_SUCCESS);
    assert(state == SL_PLAYSTATE_PLAYING);

    SLAndroidSimpleBufferQueueItf buffer_queue = nullptr;
    assert((*player)->GetInterface(player, SL_IID_ANDROIDSIMPLEBUFFERQUEUE,
                                   &buffer_queue) == SL_RESULT_SUCCESS);
    assert(buffer_queue != nullptr);
    const uint8_t pcm[16] = {};
    assert((*buffer_queue)->Enqueue(buffer_queue, pcm, sizeof(pcm)) ==
           SL_RESULT_SUCCESS);
    SLAndroidSimpleBufferQueueState queue_state = {};
    assert((*buffer_queue)->GetState(buffer_queue, &queue_state) ==
           SL_RESULT_SUCCESS);
    assert(queue_state.count == 0);
    assert(queue_state.index == 1);
    assert((*buffer_queue)->Clear(buffer_queue) == SL_RESULT_SUCCESS);

    SLVolumeItf volume = nullptr;
    assert((*player)->GetInterface(player, SL_IID_VOLUME, &volume) ==
           SL_RESULT_SUCCESS);
    assert(volume != nullptr);
    SLmillibel max_level = -1;
    assert((*volume)->GetMaxVolumeLevel(volume, &max_level) ==
           SL_RESULT_SUCCESS);
    assert(max_level == 0);
    assert((*volume)->SetVolumeLevel(volume, -100) == SL_RESULT_SUCCESS);
    SLmillibel level = 0;
    assert((*volume)->GetVolumeLevel(volume, &level) == SL_RESULT_SUCCESS);
    assert(level == -100);
    assert((*volume)->SetMute(volume, SL_BOOLEAN_TRUE) == SL_RESULT_SUCCESS);
    SLboolean muted = SL_BOOLEAN_FALSE;
    assert((*volume)->GetMute(volume, &muted) == SL_RESULT_SUCCESS);
    assert(muted == SL_BOOLEAN_TRUE);

    SLAndroidConfigurationItf config = nullptr;
    assert((*player)->GetInterface(player, SL_IID_ANDROIDCONFIGURATION,
                                   &config) == SL_RESULT_SUCCESS);
    assert(config != nullptr);
    const char key_text[] = "androidPerformanceMode";
    const SLchar* key = reinterpret_cast<const SLchar*>(key_text);
    const SLuint32 value = 0;
    assert((*config)->SetConfiguration(config, key, &value, sizeof(value)) ==
           SL_RESULT_SUCCESS);

    assert((*play)->SetPlayState(play, SL_PLAYSTATE_STOPPED) ==
           SL_RESULT_SUCCESS);
    assert((*play)->GetPlayState(play, &state) == SL_RESULT_SUCCESS);
    assert(state == SL_PLAYSTATE_STOPPED);
    (*player)->Destroy(player);
    (*mix)->Destroy(mix);
    (*engine)->Destroy(engine);
    assert(tonic_audio_null_opensl_engines_created() - engines_before == 1);
}

void test_virtual_window() {
    tonic_game_activity_reset();
    assert(tonic_game_activity_state() == TONIC_LIFECYCLE_CREATED);
    assert(std::strcmp(tonic_game_activity_state_name(), "created") == 0);
    assert(tonic_game_activity_has_focus() == 1);
    assert(tonic_game_activity_surface_active() == 0);
    assert(tonic_game_activity_width() == 1280);
    assert(tonic_game_activity_height() == 720);
    assert(tonic_game_activity_format() == TONIC_WINDOW_FORMAT_RGBA_8888);

    void* window = tonic_game_activity_native_window();
    assert(window != nullptr);
    assert(ANativeWindow_fromSurface(nullptr, nullptr) == window);
    assert(ANativeWindow_getWidth(window) == 1280);
    assert(ANativeWindow_getHeight(window) == 720);
    assert(ANativeWindow_getFormat(window) == TONIC_WINDOW_FORMAT_RGBA_8888);
    assert(ANativeWindow_getWidth(nullptr) == 0);
    assert(ANativeWindow_setBuffersGeometry(nullptr, 10, 10, 1) == -22);

    assert(tonic_game_activity_start(1280, 720, TONIC_WINDOW_FORMAT_RGBA_8888) == 0);
    assert(tonic_game_activity_state() == TONIC_LIFECYCLE_RESUMED);
    assert(std::strcmp(tonic_game_activity_state_name(), "resumed") == 0);
    assert(tonic_game_activity_has_focus() == 1);
    assert(tonic_game_activity_surface_active() == 1);
    assert(tonic_game_activity_lifecycle_events() > 0);

    ANativeWindow_acquire(window);
    ANativeWindow_release(window);
    assert(tonic_game_activity_set_focus(0) == 0);
    assert(tonic_game_activity_has_focus() == 0);
    assert(tonic_game_activity_set_focus(1) == 0);
    assert(tonic_game_activity_has_focus() == 1);

    assert(ANativeWindow_setBuffersGeometry(window, 960, 540,
                                            TONIC_WINDOW_FORMAT_RGBA_8888) == 0);
    assert(ANativeWindow_getWidth(window) == 960);
    assert(ANativeWindow_getHeight(window) == 540);
    assert(tonic_game_activity_width() == 960);
    assert(tonic_game_activity_height() == 540);
    assert(tonic_game_activity_set_surface_size(1024, 600, 2) == 0);
    assert(tonic_game_activity_width() == 1024);
    assert(tonic_game_activity_height() == 600);
    assert(tonic_game_activity_format() == 2);

    assert(ANativeWindow_lock(window, nullptr, nullptr) == -38);
    assert(ANativeWindow_unlockAndPost(window) == -38);

    assert(tonic_game_activity_pause() == 0);
    assert(tonic_game_activity_state() == TONIC_LIFECYCLE_PAUSED);
    assert(tonic_game_activity_resume() == 0);
    assert(tonic_game_activity_state() == TONIC_LIFECYCLE_RESUMED);
    assert(tonic_game_activity_has_focus() == 1);
    assert(tonic_game_activity_stop() == 0);
    assert(tonic_game_activity_state() == TONIC_LIFECYCLE_STOPPED);
    assert(tonic_game_activity_surface_active() == 0);
    assert(tonic_game_activity_destroy() == 0);
    assert(tonic_game_activity_state() == TONIC_LIFECYCLE_DESTROYED);
    assert(std::strcmp(tonic_game_activity_state_name(), "destroyed") == 0);
    assert(tonic_game_activity_has_focus() == 0);
    assert(tonic_game_activity_surface_active() == 0);
}

}  // namespace

int main() {
    test_minimal_egl();
    test_cpu_render_egl();
    test_null_audio();
    test_virtual_window();
    std::printf("tonic_headless_test: ok\n");
    return 0;
}
