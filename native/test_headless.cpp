#include "aaudio.h"
#include "egl_headless.h"
#include "game_activity.h"
#include "opensles.h"

#include <atomic>
#include <cassert>
#include <chrono>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <string>
#include <thread>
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
constexpr uint32_t kGlFramebuffer = 0x8D40;
constexpr uint32_t kGlFramebufferBinding = 0x8CA6;
constexpr uint32_t kGlPackAlignment = 0x0D05;

using FnGlClearColor = void (*)(float, float, float, float);
using FnGlClear = void (*)(uint32_t);
using FnGlFinish = void (*)();
using FnGlViewport = void (*)(int32_t, int32_t, int32_t, int32_t);
using FnGlGetString = const uint8_t* (*)(uint32_t);
using FnGlGetError = uint32_t (*)();
using FnGlGenFramebuffers = void (*)(int32_t, uint32_t*);
using FnGlBindFramebuffer = void (*)(uint32_t, uint32_t);
using FnGlDeleteFramebuffers = void (*)(int32_t, const uint32_t*);
using FnGlGetIntegerv = void (*)(uint32_t, int32_t*);
using FnGlPixelStorei = void (*)(uint32_t, int32_t);
using FnGlDrawArrays = void (*)(uint32_t, int32_t, int32_t);
using FnGlDrawElements = void (*)(uint32_t, int32_t, uint32_t, const void*);
using FnGlDrawArraysInstanced = void (*)(uint32_t, int32_t, int32_t, int32_t);
using FnGlDrawElementsInstanced =
    void (*)(uint32_t, int32_t, uint32_t, const void*, int32_t);
using FnGlDrawRangeElements =
    void (*)(uint32_t, uint32_t, uint32_t, int32_t, uint32_t, const void*);
using FnGlScissor = void (*)(int32_t, int32_t, int32_t, int32_t);
using FnGlEnable = void (*)(uint32_t);
using FnGlDisable = void (*)(uint32_t);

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

struct GlTestApi {
    FnGlClearColor clear_color = load_gl<FnGlClearColor>("glClearColor");
    FnGlClear clear = load_gl<FnGlClear>("glClear");
    FnGlFinish finish = load_gl<FnGlFinish>("glFinish");
    FnGlViewport viewport = load_gl<FnGlViewport>("glViewport");
    FnGlGetString get_string = load_gl<FnGlGetString>("glGetString");
    FnGlGetError get_error = load_gl<FnGlGetError>("glGetError");
};

struct EglSession {
    EGLDisplay display = nullptr;
    EGLSurface surface = nullptr;
    EGLContext context = nullptr;

    EglSession() {
        display = eglGetDisplay(nullptr);
        assert(display != nullptr);
        EGLint major = 0;
        EGLint minor = 0;
        assert(eglInitialize(display, &major, &minor) != 0);
        assert(eglBindAPI(kEglOpenGLESApi) != 0);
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
        EGLint count = 0;
        assert(eglChooseConfig(display, attribs, &config, 1, &count) != 0);
        assert(count >= 1 && config != nullptr);
        void* native_window = tonic_game_activity_native_window();
        surface = eglCreateWindowSurface(display, config, native_window, nullptr);
        assert(surface != nullptr);
        const EGLint context_attribs[] = {kEglContextClientVersion, 3, kEglNone};
        context = eglCreateContext(display, config, nullptr, context_attribs);
        assert(context != nullptr);
        assert(eglMakeCurrent(display, surface, surface, context) != 0);
    }

    ~EglSession() {
        assert(eglMakeCurrent(display, nullptr, nullptr, nullptr) != 0);
        assert(eglDestroyContext(display, context) != 0);
        assert(eglDestroySurface(display, surface) != 0);
        assert(eglTerminate(display) != 0);
    }
};

void assert_llvmpipe_gles3(const GlTestApi& gl) {
    const std::string renderer = gl_string(gl.get_string, kGlRenderer);
    const std::string version = gl_string(gl.get_string, kGlVersion);
    assert(contains_ci(renderer, "llvmpipe"));
    assert(version.rfind("OpenGL ES 3.", 0) == 0);
}

void assert_surface_size(EGLDisplay display, EGLSurface surface, EGLint want_w, EGLint want_h) {
    EGLint width = 0;
    EGLint height = 0;
    assert(eglQuerySurface(display, surface, kEglWidth, &width) != 0);
    assert(eglQuerySurface(display, surface, kEglHeight, &height) != 0);
    assert(width == want_w);
    assert(height == want_h);
}

std::string read_env(const char* name) {
    const char* value = std::getenv(name);
    return value != nullptr ? std::string(value) : std::string();
}

void test_minimal_egl() {
    tonic_game_activity_reset();
    const std::string display_before = read_env("DISPLAY");
    const std::string wayland_before = read_env("WAYLAND_DISPLAY");
    const std::string egl_platform_before = read_env("EGL_PLATFORM");
    assert(tonic_game_activity_start(1280, 720, TONIC_WINDOW_FORMAT_RGBA_8888) == 0);
    assert(tonic_headless_egl_configure(TONIC_GRAPHICS_MODE_MINIMAL, 1280, 720,
                                        TONIC_HEADLESS_MINIMAL_TARGET_SIZE,
                                        TONIC_HEADLESS_MINIMAL_TARGET_SIZE,
                                        1, TONIC_DRAW_SKIP_OFF, 1, 240) == 0);
    assert(tonic_headless_egl_target_width() == TONIC_HEADLESS_MINIMAL_TARGET_SIZE);
    assert(tonic_headless_egl_target_height() == TONIC_HEADLESS_MINIMAL_TARGET_SIZE);
    assert(tonic_headless_egl_window_backend() == TONIC_WINDOW_BACKEND_NONE);
    assert(tonic_headless_egl_software_env_forced() == 1);
    const char* software = std::getenv("LIBGL_ALWAYS_SOFTWARE");
    assert(software != nullptr && std::strcmp(software, "1") == 0);
    // Display selection is native state; minimal mode must not mutate the
    // process environment to force surfaceless/offscreen operation.
    assert(read_env("DISPLAY") == display_before);
    assert(read_env("WAYLAND_DISPLAY") == wayland_before);
    assert(read_env("EGL_PLATFORM") == egl_platform_before);

    EglSession egl;
    assert_surface_size(egl.display, egl.surface, 1280, 720);
    GlTestApi gl;
    assert_llvmpipe_gles3(gl);
    gl.viewport(0, 0, 1280, 720);
    gl.clear_color(0.2f, 0.4f, 0.6f, 1.0f);
    gl.clear(kGlColorBufferBit);
    gl.finish();
    assert(gl.get_error() == 0);

    uint8_t probe[4] = {};
    int frame_width = 0;
    int frame_height = 0;
    assert(tonic_headless_egl_read_frame_rgba(probe, sizeof(probe),
                                              &frame_width, &frame_height) < 0);
    assert(tonic_headless_egl_last_error()[0] != '\0');

    for (int i = 0; i < 6; ++i) {
        assert(eglSwapBuffers(egl.display, egl.surface) != 0);
    }
    assert(tonic_headless_egl_swap_requests() == 6);
    assert(tonic_headless_egl_swaps_performed() == 0);
    assert(tonic_headless_egl_swaps_skipped() == 6);
}

void test_cpu_render_egl() {
    assert(tonic_headless_egl_configure(TONIC_GRAPHICS_MODE_CPU_RENDER, 1280, 720,
                                        1280, 720, 0, TONIC_DRAW_SKIP_OFF, 1, 240) == 0);
    assert(tonic_headless_egl_target_width() == 1280);
    assert(tonic_headless_egl_target_height() == 720);
    assert(tonic_headless_egl_swap_requests() == 0);
    assert(tonic_headless_egl_swaps_performed() == 0);
    assert(tonic_headless_egl_swaps_skipped() == 0);

    EglSession egl;
    assert(tonic_headless_egl_window_backend() == TONIC_WINDOW_BACKEND_NONE);
    assert_surface_size(egl.display, egl.surface, 1280, 720);
    GlTestApi gl;
    assert_llvmpipe_gles3(gl);

    const uint8_t expected[4] = {0x24, 0x68, 0xAC, 0xFF};
    gl.viewport(0, 0, 1280, 720);
    gl.clear_color(static_cast<float>(expected[0]) / 255.0f,
                   static_cast<float>(expected[1]) / 255.0f,
                   static_cast<float>(expected[2]) / 255.0f,
                   static_cast<float>(expected[3]) / 255.0f);
    gl.clear(kGlColorBufferBit);
    gl.finish();
    assert(gl.get_error() == 0);

    // Bind a non-zero framebuffer to prove readback reads the default
    // framebuffer and restores the previous binding afterwards.
    auto gen_framebuffers = load_gl<FnGlGenFramebuffers>("glGenFramebuffers");
    auto bind_framebuffer = load_gl<FnGlBindFramebuffer>("glBindFramebuffer");
    auto delete_framebuffers = load_gl<FnGlDeleteFramebuffers>("glDeleteFramebuffers");
    auto get_integer_v = load_gl<FnGlGetIntegerv>("glGetIntegerv");
    auto pixel_store_i = load_gl<FnGlPixelStorei>("glPixelStorei");
    constexpr int32_t kSavedPackAlignment = 8;
    pixel_store_i(kGlPackAlignment, kSavedPackAlignment);
    int32_t pack_alignment = -1;
    get_integer_v(kGlPackAlignment, &pack_alignment);
    assert(pack_alignment == kSavedPackAlignment);
    uint32_t fbo = 0;
    gen_framebuffers(1, &fbo);
    assert(fbo != 0);
    bind_framebuffer(kGlFramebuffer, fbo);
    int32_t bound = -1;
    get_integer_v(kGlFramebufferBinding, &bound);
    assert(bound == static_cast<int32_t>(fbo));

    constexpr size_t kWidth = 1280;
    constexpr size_t kHeight = 720;
    std::vector<uint8_t> frame(kWidth * kHeight * 4, 0);
    int frame_width = 0;
    int frame_height = 0;
    assert(tonic_headless_egl_read_frame_rgba(
               frame.data(), frame.size(), &frame_width, &frame_height) == 0);
    assert(frame_width == static_cast<int>(kWidth));
    assert(frame_height == static_cast<int>(kHeight));
    pack_alignment = -1;
    get_integer_v(kGlPackAlignment, &pack_alignment);
    assert(pack_alignment == kSavedPackAlignment);
    for (size_t i = 0; i < frame.size(); i += 4) {
        assert(frame[i + 0] == expected[0]);
        assert(frame[i + 1] == expected[1]);
        assert(frame[i + 2] == expected[2]);
        assert(frame[i + 3] == expected[3]);
    }
    bound = -1;
    get_integer_v(kGlFramebufferBinding, &bound);
    assert(bound == static_cast<int32_t>(fbo));
    bind_framebuffer(kGlFramebuffer, 0);
    delete_framebuffers(1, &fbo);

    assert(eglSwapBuffers(egl.display, egl.surface) != 0);
    assert(eglSwapBuffers(egl.display, egl.surface) != 0);
    assert(tonic_headless_egl_swap_requests() == 2);
    assert(tonic_headless_egl_swaps_performed() == 2);
    assert(tonic_headless_egl_swaps_skipped() == 0);
}

void test_explicit_target_and_overrides() {
    {
        assert(tonic_headless_egl_configure(
                   TONIC_GRAPHICS_MODE_MINIMAL, 800, 600, 160, 120,
                   0, TONIC_DRAW_SKIP_OFF, 1, 240) == 0);
        assert(tonic_headless_egl_target_width() == 160);
        assert(tonic_headless_egl_target_height() == 120);
        assert(tonic_headless_egl_virtual_width() == 800);
        assert(tonic_headless_egl_virtual_height() == 600);
        EglSession egl;
        assert_surface_size(egl.display, egl.surface, 800, 600);
        assert(eglSwapBuffers(egl.display, egl.surface) != 0);
        assert(tonic_headless_egl_swap_requests() == 1);
        assert(tonic_headless_egl_swaps_performed() == 1);
        assert(tonic_headless_egl_swaps_skipped() == 0);
    }
    {
        assert(tonic_headless_egl_configure(
                   TONIC_GRAPHICS_MODE_CPU_RENDER, 320, 180, 160, 90,
                   1, TONIC_DRAW_SKIP_OFF, 1, 240) == 0);
        assert(tonic_headless_egl_target_width() == 160);
        assert(tonic_headless_egl_target_height() == 90);
        EglSession egl;
        assert_surface_size(egl.display, egl.surface, 320, 180);
        GlTestApi gl;
        const uint8_t expected[4] = {0x11, 0x22, 0x33, 0xFF};
        gl.viewport(0, 0, 320, 180);
        gl.clear_color(static_cast<float>(expected[0]) / 255.0f,
                       static_cast<float>(expected[1]) / 255.0f,
                       static_cast<float>(expected[2]) / 255.0f,
                       static_cast<float>(expected[3]) / 255.0f);
        gl.clear(kGlColorBufferBit);
        gl.finish();
        std::vector<uint8_t> frame(160 * 90 * 4, 0);
        int frame_width = 0;
        int frame_height = 0;
        assert(tonic_headless_egl_read_frame_rgba(
                   frame.data(), frame.size(), &frame_width, &frame_height) == 0);
        assert(frame_width == 160);
        assert(frame_height == 90);
        for (size_t i = 0; i < frame.size(); i += 4) {
            assert(frame[i + 0] == expected[0]);
            assert(frame[i + 1] == expected[1]);
            assert(frame[i + 2] == expected[2]);
            assert(frame[i + 3] == expected[3]);
        }
        assert(eglSwapBuffers(egl.display, egl.surface) != 0);
        assert(eglSwapBuffers(egl.display, egl.surface) != 0);
        assert(tonic_headless_egl_swap_requests() == 2);
        assert(tonic_headless_egl_swaps_performed() == 0);
        assert(tonic_headless_egl_swaps_skipped() == 2);
    }
}

void test_draw_skip() {
    auto draw_arrays = load_gl<FnGlDrawArrays>("glDrawArrays");
    auto draw_elements = load_gl<FnGlDrawElements>("glDrawElements");
    auto draw_arrays_instanced =
        load_gl<FnGlDrawArraysInstanced>("glDrawArraysInstanced");
    auto draw_elements_instanced =
        load_gl<FnGlDrawElementsInstanced>("glDrawElementsInstanced");
    auto draw_range_elements =
        load_gl<FnGlDrawRangeElements>("glDrawRangeElements");
    constexpr int32_t kTriangles = 0x0004;
    constexpr uint32_t kUnsignedInt = 0x1405;
    {
        assert(tonic_headless_egl_configure(
                   TONIC_GRAPHICS_MODE_MINIMAL, 64, 64, 64, 64,
                   1, TONIC_DRAW_SKIP_OFF, 1, 240) == 0);
        EglSession egl;
        draw_arrays(kTriangles, 0, 0);
        draw_arrays(kTriangles, 0, 0);
        draw_elements(kTriangles, 0, kUnsignedInt, nullptr);
        draw_elements(kTriangles, 0, kUnsignedInt, nullptr);
        draw_arrays_instanced(kTriangles, 0, 0, 1);
        draw_elements_instanced(kTriangles, 0, kUnsignedInt, nullptr, 1);
        draw_range_elements(kTriangles, 0, 0, 0, kUnsignedInt, nullptr);
        assert(tonic_headless_egl_draw_calls() == 7);
        assert(tonic_headless_egl_draws_performed() == 7);
        assert(tonic_headless_egl_draws_skipped() == 0);
    }
    {
        assert(tonic_headless_egl_configure(
                   TONIC_GRAPHICS_MODE_MINIMAL, 64, 64, 64, 64,
                   1, TONIC_DRAW_SKIP_EVERY_N, 3, 240) == 0);
        EglSession egl;
        for (int i = 0; i < 6; ++i) {
            draw_arrays(kTriangles, 0, 0);
        }
        assert(tonic_headless_egl_draw_calls() == 6);
        assert(tonic_headless_egl_draws_performed() == 2);
        assert(tonic_headless_egl_draws_skipped() == 4);
        for (int i = 0; i < 3; ++i) {
            draw_elements(kTriangles, 0, kUnsignedInt, nullptr);
        }
        assert(tonic_headless_egl_draw_calls() == 9);
        assert(tonic_headless_egl_draws_performed() == 3);
        assert(tonic_headless_egl_draws_skipped() == 6);
        for (int i = 0; i < 3; ++i) {
            draw_arrays_instanced(kTriangles, 0, 0, 1);
        }
        assert(tonic_headless_egl_draw_calls() == 12);
        assert(tonic_headless_egl_draws_performed() == 4);
        assert(tonic_headless_egl_draws_skipped() == 8);
        for (int i = 0; i < 3; ++i) {
            draw_elements_instanced(kTriangles, 0, kUnsignedInt, nullptr, 1);
        }
        assert(tonic_headless_egl_draw_calls() == 15);
        assert(tonic_headless_egl_draws_performed() == 5);
        assert(tonic_headless_egl_draws_skipped() == 10);
        for (int i = 0; i < 3; ++i) {
            draw_range_elements(kTriangles, 0, 0, 0, kUnsignedInt, nullptr);
        }
        assert(tonic_headless_egl_draw_calls() == 18);
        assert(tonic_headless_egl_draws_performed() == 6);
        assert(tonic_headless_egl_draws_skipped() == 12);
    }
    {
        assert(tonic_headless_egl_configure(
                   TONIC_GRAPHICS_MODE_MINIMAL, 64, 64, 64, 64,
                   1, TONIC_DRAW_SKIP_ALL, 1, 240) == 0);
        EglSession egl;
        draw_arrays(kTriangles, 0, 0);
        draw_elements(kTriangles, 0, kUnsignedInt, nullptr);
        draw_arrays_instanced(kTriangles, 0, 0, 1);
        draw_elements_instanced(kTriangles, 0, kUnsignedInt, nullptr, 1);
        draw_range_elements(kTriangles, 0, 0, 0, kUnsignedInt, nullptr);
        assert(tonic_headless_egl_draw_calls() == 5);
        assert(tonic_headless_egl_draws_performed() == 0);
        assert(tonic_headless_egl_draws_skipped() == 5);
    }
}

void test_scaled_default_framebuffer_viewport_and_scissor() {
    assert(tonic_headless_egl_configure(
               TONIC_GRAPHICS_MODE_CPU_RENDER, 800, 600, 160, 120,
               1, TONIC_DRAW_SKIP_OFF, 1, 240) == 0);
    EglSession egl;
    GlTestApi gl;
    auto viewport = load_gl<FnGlViewport>("glViewport");
    auto scissor = load_gl<FnGlScissor>("glScissor");
    auto enable = load_gl<FnGlEnable>("glEnable");
    auto disable = load_gl<FnGlDisable>("glDisable");
    auto get_integer_v = load_gl<FnGlGetIntegerv>("glGetIntegerv");
    constexpr uint32_t kScissorTest = 0x0C11;
    constexpr uint32_t kViewportQuery = 0x0BA2;
    constexpr uint32_t kScissorBoxQuery = 0x0C10;

    const uint8_t background[4] = {0x10, 0x20, 0x30, 0xFF};
    const uint8_t foreground[4] = {0xD0, 0x40, 0x80, 0xFF};
    disable(kScissorTest);
    viewport(0, 0, 800, 600);
    gl.clear_color(static_cast<float>(background[0]) / 255.0f,
                   static_cast<float>(background[1]) / 255.0f,
                   static_cast<float>(background[2]) / 255.0f,
                   static_cast<float>(background[3]) / 255.0f);
    gl.clear(kGlColorBufferBit);
    gl.finish();

    // Virtual top-right quadrant must scale to (80, 60, 80, 60) on the
    // 160x120 default framebuffer instead of clipping outside it.
    scissor(400, 300, 400, 300);
    int32_t viewport_box[4] = {};
    int32_t scissor_box[4] = {};
    get_integer_v(kViewportQuery, viewport_box);
    get_integer_v(kScissorBoxQuery, scissor_box);
    assert(viewport_box[0] == 0 && viewport_box[1] == 0 &&
           viewport_box[2] == 160 && viewport_box[3] == 120);
    assert(scissor_box[0] == 80 && scissor_box[1] == 60 &&
           scissor_box[2] == 80 && scissor_box[3] == 60);

    // Non-zero scaled dimensions never truncate to zero.
    scissor(1, 1, 1, 1);
    get_integer_v(kScissorBoxQuery, scissor_box);
    assert(scissor_box[0] == 0 && scissor_box[1] == 0 &&
           scissor_box[2] == 1 && scissor_box[3] == 1);

    // i64 math keeps wide rects from overflowing: 800000000*160/800 is
    // 160000000, which would wrap in 32-bit arithmetic.
    scissor(0, 0, 800000000, 600000000);
    get_integer_v(kScissorBoxQuery, scissor_box);
    assert(scissor_box[2] == 160000000 && scissor_box[3] == 120000000);

    scissor(400, 300, 400, 300);
    enable(kScissorTest);
    gl.clear_color(static_cast<float>(foreground[0]) / 255.0f,
                   static_cast<float>(foreground[1]) / 255.0f,
                   static_cast<float>(foreground[2]) / 255.0f,
                   static_cast<float>(foreground[3]) / 255.0f);
    gl.clear(kGlColorBufferBit);
    gl.finish();
    disable(kScissorTest);

    std::vector<uint8_t> frame(160 * 120 * 4, 0);
    int frame_width = 0;
    int frame_height = 0;
    assert(tonic_headless_egl_read_frame_rgba(
               frame.data(), frame.size(), &frame_width, &frame_height) == 0);
    assert(frame_width == 160);
    assert(frame_height == 120);
    for (int y = 0; y < 120; ++y) {
        for (int x = 0; x < 160; ++x) {
            const bool inside = x >= 80 && x < 160 && y >= 60 && y < 120;
            const uint8_t* expected = inside ? foreground : background;
            const size_t offset = static_cast<size_t>(y * 160 + x) * 4;
            assert(frame[offset + 0] == expected[0]);
            assert(frame[offset + 1] == expected[1]);
            assert(frame[offset + 2] == expected[2]);
            assert(frame[offset + 3] == expected[3]);
        }
    }

    // Non-zero FBOs keep their own coordinate space; no scaling is applied.
    auto gen_framebuffers = load_gl<FnGlGenFramebuffers>("glGenFramebuffers");
    auto bind_framebuffer = load_gl<FnGlBindFramebuffer>("glBindFramebuffer");
    auto delete_framebuffers =
        load_gl<FnGlDeleteFramebuffers>("glDeleteFramebuffers");
    uint32_t fbo = 0;
    gen_framebuffers(1, &fbo);
    assert(fbo != 0);
    bind_framebuffer(kGlFramebuffer, fbo);
    viewport(400, 300, 400, 300);
    scissor(123, 45, 67, 89);
    int32_t fbo_viewport[4] = {};
    int32_t fbo_scissor[4] = {};
    get_integer_v(kViewportQuery, fbo_viewport);
    get_integer_v(kScissorBoxQuery, fbo_scissor);
    assert(fbo_viewport[0] == 400 && fbo_viewport[1] == 300 &&
           fbo_viewport[2] == 400 && fbo_viewport[3] == 300);
    assert(fbo_scissor[0] == 123 && fbo_scissor[1] == 45 &&
           fbo_scissor[2] == 67 && fbo_scissor[3] == 89);
    bind_framebuffer(kGlFramebuffer, 0);
    delete_framebuffers(1, &fbo);
}

void test_frame_pacing() {
    assert(tonic_headless_egl_configure(
               TONIC_GRAPHICS_MODE_MINIMAL, 1280, 720, 64, 64,
               1, TONIC_DRAW_SKIP_OFF, 1, 20) == 0);
    EglSession egl;
    const auto started = std::chrono::steady_clock::now();
    for (int i = 0; i < 4; ++i) {
        assert(eglSwapBuffers(egl.display, egl.surface) != 0);
    }
    const auto elapsed_ms = std::chrono::duration_cast<std::chrono::milliseconds>(
                                std::chrono::steady_clock::now() - started)
                                .count();
    // The first swap arms the deadline; the next three wait ~50 ms each.
    assert(elapsed_ms >= 120);
    assert(elapsed_ms < 1500);
}

void test_invalid_configure() {
    assert(tonic_headless_egl_configure(
               99, 1280, 720, 64, 64, 0, TONIC_DRAW_SKIP_OFF, 1, 5) < 0);
    assert(tonic_headless_egl_configure(
               TONIC_GRAPHICS_MODE_MINIMAL, 0, 720, 64, 64,
               0, TONIC_DRAW_SKIP_OFF, 1, 5) < 0);
    assert(tonic_headless_egl_configure(
               TONIC_GRAPHICS_MODE_MINIMAL, 1280, 720, 0, 64,
               0, TONIC_DRAW_SKIP_OFF, 1, 5) < 0);
    assert(tonic_headless_egl_configure(
               TONIC_GRAPHICS_MODE_MINIMAL, 1280, 720,
               TONIC_HEADLESS_MAX_DIMENSION + 1, 64,
               0, TONIC_DRAW_SKIP_OFF, 1, 5) < 0);
    assert(tonic_headless_egl_configure(
               TONIC_GRAPHICS_MODE_MINIMAL, 1280, 720, 64, 64,
               2, TONIC_DRAW_SKIP_OFF, 1, 5) < 0);
    assert(tonic_headless_egl_configure(
               TONIC_GRAPHICS_MODE_MINIMAL, 1280, 720, 64, 64,
               0, 99, 1, 5) < 0);
    assert(tonic_headless_egl_configure(
               TONIC_GRAPHICS_MODE_MINIMAL, 1280, 720, 64, 64,
               0, TONIC_DRAW_SKIP_EVERY_N, 1, 5) < 0);
    assert(tonic_headless_egl_configure(
               TONIC_GRAPHICS_MODE_MINIMAL, 1280, 720, 64, 64,
               0, TONIC_DRAW_SKIP_OFF, 1, 0) < 0);
    assert(tonic_headless_egl_configure(
               TONIC_GRAPHICS_MODE_MINIMAL, 1280, 720, 64, 64,
               0, TONIC_DRAW_SKIP_OFF, 1, 241) < 0);
    assert(tonic_headless_egl_last_error()[0] != '\0');
}

bool wait_until(const std::atomic<int>& value, int want) {
    for (int i = 0; i < 400; ++i) {
        if (value.load() >= want) return true;
        std::this_thread::sleep_for(std::chrono::milliseconds(5));
    }
    return value.load() >= want;
}

struct AaudioCallbackCtx {
    std::atomic<int> calls{0};
    std::atomic<bool> saw_nonzero{false};
    int stop_after = 0;
    size_t bytes_per_frame = 4;
};

aaudio_data_callback_result_t test_aaudio_callback(AAudioStream*, void* user,
                                                   void* audio_data,
                                                   int32_t num_frames) {
    auto* ctx = static_cast<AaudioCallbackCtx*>(user);
    const auto* bytes = static_cast<const uint8_t*>(audio_data);
    const size_t len = static_cast<size_t>(num_frames) * ctx->bytes_per_frame;
    for (size_t i = 0; i < len; ++i) {
        if (bytes[i] != 0) {
            ctx->saw_nonzero.store(true);
            break;
        }
    }
    const int calls = ctx->calls.fetch_add(1) + 1;
    if (ctx->stop_after > 0 && calls >= ctx->stop_after) {
        return AAUDIO_CALLBACK_RESULT_STOP;
    }
    return AAUDIO_CALLBACK_RESULT_CONTINUE;
}

void test_aaudio() {
    assert(tonic_audio_available() == 1);
    assert(std::strcmp(tonic_audio_backend_name(), "null") == 0);
    const uint64_t opened_before = tonic_aaudio_streams_opened();
    const uint64_t closed_before = tonic_aaudio_streams_closed();

    AAudioStreamBuilder* builder = nullptr;
    assert(AAudio_createStreamBuilder(&builder) == AAUDIO_OK);
    AAudioStreamBuilder_setDirection(builder, AAUDIO_DIRECTION_OUTPUT);
    AAudioStreamBuilder_setFormat(builder, AAUDIO_FORMAT_PCM_FLOAT);
    AAudioStreamBuilder_setBufferCapacityInFrames(builder, 9216);
    AAudioStream* output = nullptr;
    assert(AAudioStreamBuilder_openStream(builder, &output) == AAUDIO_OK);
    assert(AAudioStreamBuilder_delete(builder) == AAUDIO_OK);
    assert(AAudioStream_getSampleRate(output) == 48000);
    assert(AAudioStream_getChannelCount(output) == 2);
    assert(AAudioStream_getFormat(output) == AAUDIO_FORMAT_PCM_FLOAT);
    assert(AAudioStream_getFramesPerBurst(output) == 1024);
    assert(AAudioStream_getBufferCapacityInFrames(output) == 9216);
    assert(AAudioStream_getBufferSizeInFrames(output) == 9216);
    assert(AAudioStream_getState(output) == AAUDIO_STREAM_STATE_OPEN);
    assert(AAudioStream_setBufferSizeInFrames(output, 512) == 512);
    assert(AAudioStream_getBufferSizeInFrames(output) == 512);
    assert(AAudioStream_setBufferSizeInFrames(output, 0) == 1);
    assert(AAudioStream_getBufferSizeInFrames(output) == 1);
    assert(AAudioStream_setBufferSizeInFrames(output, 20000) == 9216);
    assert(AAudioStream_getBufferSizeInFrames(output) == 9216);
    aaudio_stream_state_t next_state = AAUDIO_STREAM_STATE_UNINITIALIZED;
    assert(AAudioStream_waitForStateChange(output, AAUDIO_STREAM_STATE_OPEN,
                                           &next_state, 0) == AAUDIO_ERROR_TIMEOUT);
    assert(next_state == AAUDIO_STREAM_STATE_OPEN);
    next_state = AAUDIO_STREAM_STATE_UNINITIALIZED;
    assert(AAudioStream_waitForStateChange(
               output, AAUDIO_STREAM_STATE_UNINITIALIZED, &next_state, 0) == AAUDIO_OK);
    assert(next_state == AAUDIO_STREAM_STATE_OPEN);
    assert(AAudioStream_requestStart(output) == AAUDIO_OK);
    assert(AAudioStream_getState(output) == AAUDIO_STREAM_STATE_STARTED);
    next_state = AAUDIO_STREAM_STATE_UNINITIALIZED;
    assert(AAudioStream_waitForStateChange(output, AAUDIO_STREAM_STATE_OPEN,
                                           &next_state, 0) == AAUDIO_OK);
    assert(next_state == AAUDIO_STREAM_STATE_STARTED);
    assert(AAudioStream_getXRunCount(output) == 0);
    assert(AAudioStream_requestPause(output) == AAUDIO_OK);
    assert(AAudioStream_getState(output) == AAUDIO_STREAM_STATE_PAUSED);
    assert(AAudioStream_requestStop(output) == AAUDIO_OK);
    assert(AAudioStream_getState(output) == AAUDIO_STREAM_STATE_STOPPED);
    assert(AAudioStream_close(output) == AAUDIO_OK);

    AAudioStreamBuilder* input_builder = nullptr;
    assert(AAudio_createStreamBuilder(&input_builder) == AAUDIO_OK);
    AAudioStreamBuilder_setDirection(input_builder, AAUDIO_DIRECTION_INPUT);
    AAudioStreamBuilder_setFormat(input_builder, AAUDIO_FORMAT_PCM_I16);
    AAudioStream* input = nullptr;
    assert(AAudioStreamBuilder_openStream(input_builder, &input) == AAUDIO_OK);
    assert(AAudioStreamBuilder_delete(input_builder) == AAUDIO_OK);
    assert(AAudioStream_getSampleRate(input) == 48000);
    assert(AAudioStream_getChannelCount(input) == 1);
    assert(AAudioStream_getFormat(input) == AAUDIO_FORMAT_PCM_I16);
    assert(AAudioStream_getFramesPerBurst(input) == 480);
    assert(AAudioStream_getBufferCapacityInFrames(input) == 24000);
    uint8_t probe[2] = {};
    assert(AAudioStream_read(input, probe, 1, 0) == AAUDIO_ERROR_INVALID_STATE);
    assert(AAudioStream_requestStart(input) == AAUDIO_OK);
    uint8_t zeros[480 * 2];
    std::memset(zeros, 0xAA, sizeof(zeros));
    assert(AAudioStream_read(input, zeros, 480, 1000000000) == 480);
    for (uint8_t byte : zeros) {
        assert(byte == 0);
    }
    // A huge request is a short read, never an oversized memset.
    std::vector<uint8_t> guarded(480 * 2 + 16, 0xAA);
    assert(AAudioStream_read(input, guarded.data(), 1000000000, 0) == 480);
    for (size_t i = 0; i < 480 * 2; ++i) {
        assert(guarded[i] == 0);
    }
    for (size_t i = 480 * 2; i < guarded.size(); ++i) {
        assert(guarded[i] == 0xAA);
    }
    assert(AAudioStream_requestStop(input) == AAUDIO_OK);
    assert(AAudioStream_close(input) == AAUDIO_OK);

    // Non-null data callback: started stream pumps zero-filled silent bursts.
    AaudioCallbackCtx ctx;
    AAudioStreamBuilder* cb_builder = nullptr;
    assert(AAudio_createStreamBuilder(&cb_builder) == AAUDIO_OK);
    AAudioStreamBuilder_setDirection(cb_builder, AAUDIO_DIRECTION_OUTPUT);
    AAudioStreamBuilder_setFormat(cb_builder, AAUDIO_FORMAT_PCM_I16);
    AAudioStreamBuilder_setDataCallback(cb_builder, test_aaudio_callback, &ctx);
    AAudioStream* cb_stream = nullptr;
    assert(AAudioStreamBuilder_openStream(cb_builder, &cb_stream) == AAUDIO_OK);
    assert(AAudioStreamBuilder_delete(cb_builder) == AAUDIO_OK);
    assert(AAudioStream_requestStart(cb_stream) == AAUDIO_OK);
    assert(wait_until(ctx.calls, 2));
    assert(!ctx.saw_nonzero.load());
    assert(AAudioStream_requestStop(cb_stream) == AAUDIO_OK);
    const int calls_after_stop = ctx.calls.load();
    std::this_thread::sleep_for(std::chrono::milliseconds(25));
    assert(ctx.calls.load() == calls_after_stop);
    assert(AAudioStream_close(cb_stream) == AAUDIO_OK);

    // Returning AAUDIO_CALLBACK_RESULT_STOP transitions to STOPPED and joins.
    AaudioCallbackCtx stop_ctx;
    stop_ctx.stop_after = 1;
    stop_ctx.bytes_per_frame = 8;
    AAudioStreamBuilder* stop_builder = nullptr;
    assert(AAudio_createStreamBuilder(&stop_builder) == AAUDIO_OK);
    AAudioStreamBuilder_setDirection(stop_builder, AAUDIO_DIRECTION_OUTPUT);
    AAudioStreamBuilder_setFormat(stop_builder, AAUDIO_FORMAT_PCM_FLOAT);
    AAudioStreamBuilder_setDataCallback(stop_builder, test_aaudio_callback, &stop_ctx);
    AAudioStream* stop_stream = nullptr;
    assert(AAudioStreamBuilder_openStream(stop_builder, &stop_stream) == AAUDIO_OK);
    assert(AAudioStreamBuilder_delete(stop_builder) == AAUDIO_OK);
    assert(AAudioStream_requestStart(stop_stream) == AAUDIO_OK);
    for (int i = 0; i < 400 && AAudioStream_getState(stop_stream) != AAUDIO_STREAM_STATE_STOPPED; ++i) {
        std::this_thread::sleep_for(std::chrono::milliseconds(5));
    }
    assert(AAudioStream_getState(stop_stream) == AAUDIO_STREAM_STATE_STOPPED);
    assert(stop_ctx.calls.load() >= 1);
    assert(AAudioStream_close(stop_stream) == AAUDIO_OK);

    // Input callback also pumps zero-filled bursts.
    AaudioCallbackCtx input_ctx;
    input_ctx.bytes_per_frame = 2;
    AAudioStreamBuilder* input_cb_builder = nullptr;
    assert(AAudio_createStreamBuilder(&input_cb_builder) == AAUDIO_OK);
    AAudioStreamBuilder_setDirection(input_cb_builder, AAUDIO_DIRECTION_INPUT);
    AAudioStreamBuilder_setFormat(input_cb_builder, AAUDIO_FORMAT_PCM_I16);
    AAudioStreamBuilder_setDataCallback(input_cb_builder, test_aaudio_callback, &input_ctx);
    AAudioStream* input_cb = nullptr;
    assert(AAudioStreamBuilder_openStream(input_cb_builder, &input_cb) == AAUDIO_OK);
    assert(AAudioStreamBuilder_delete(input_cb_builder) == AAUDIO_OK);
    assert(AAudioStream_requestStart(input_cb) == AAUDIO_OK);
    assert(wait_until(input_ctx.calls, 1));
    assert(!input_ctx.saw_nonzero.load());
    uint8_t not_read[2] = {};
    assert(AAudioStream_read(input_cb, not_read, 1, 0) == AAUDIO_ERROR_INVALID_STATE);
    assert(AAudioStream_requestStop(input_cb) == AAUDIO_OK);
    assert(AAudioStream_close(input_cb) == AAUDIO_OK);

    assert(tonic_aaudio_streams_opened() - opened_before == 5);
    assert(tonic_aaudio_streams_closed() - closed_before == 5);
}

struct OpenSlCallbackCtx {
    const void* pcm = nullptr;
    SLuint32 pcm_size = 0;
    std::atomic<int> calls{0};
    bool requeue = true;
};

void test_opensl_callback(SLAndroidSimpleBufferQueueItf caller, void* user) {
    auto* ctx = static_cast<OpenSlCallbackCtx*>(user);
    ctx->calls.fetch_add(1);
    if (ctx->requeue) {
        assert((*caller)->Enqueue(caller, ctx->pcm, ctx->pcm_size) == SL_RESULT_SUCCESS);
    }
}

struct OpenSlRig {
    SLObjectItf engine = nullptr;
    SLEngineItf engine_iface = nullptr;
    SLObjectItf mix = nullptr;

    OpenSlRig() {
        assert(slCreateEngine(&engine, 0, nullptr, 0, nullptr, nullptr) ==
               SL_RESULT_SUCCESS);
        assert(engine != nullptr);
        assert((*engine)->Realize(engine, SL_BOOLEAN_FALSE) == SL_RESULT_SUCCESS);
        SLuint32 state = 0;
        assert((*engine)->GetState(engine, &state) == SL_RESULT_SUCCESS);
        assert(state == SL_OBJECT_STATE_REALIZED);
        assert((*engine)->GetInterface(engine, SL_IID_ENGINE, &engine_iface) ==
               SL_RESULT_SUCCESS);
        assert(engine_iface != nullptr);
        assert((*engine_iface)->CreateOutputMix(engine_iface, &mix, 0, nullptr,
                                                 nullptr) == SL_RESULT_SUCCESS);
        assert((*mix)->Realize(mix, SL_BOOLEAN_FALSE) == SL_RESULT_SUCCESS);
    }

    ~OpenSlRig() {
        (*mix)->Destroy(mix);
        (*engine)->Destroy(engine);
    }

    SLObjectItf create_player(SLDataFormat_PCM* format) {
        SLDataLocator_AndroidSimpleBufferQueue src_locator = {
            SL_DATALOCATOR_ANDROIDSIMPLEBUFFERQUEUE, 4};
        SLDataLocator_OutputMix sink_locator = {
            SL_DATALOCATOR_OUTPUTMIX,
            const_cast<void*>(static_cast<const void*>(mix))};
        SLDataSource source = {&src_locator, format};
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
        assert((*engine_iface)
                   ->CreateAudioPlayer(engine_iface, &player, &source, &sink, 5,
                                       requested_ids, required) ==
               SL_RESULT_SUCCESS);
        assert(player != nullptr);
        assert((*player)->Realize(player, SL_BOOLEAN_FALSE) == SL_RESULT_SUCCESS);
        SLuint32 state = 0;
        assert((*player)->GetState(player, &state) == SL_RESULT_SUCCESS);
        assert(state == SL_OBJECT_STATE_REALIZED);
        return player;
    }
};

void test_opensl() {
    const SLInterfaceID iids[] = {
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
    const uint64_t engines_before = tonic_opensl_engines_created();
    OpenSlRig rig;
    SLDataFormat_PCM format = {
        SL_DATAFORMAT_PCM, 2, 48000 * 1000, 16, 16, 3,
        SL_BYTEORDER_LITTLEENDIAN,
    };
    SLObjectItf player = rig.create_player(&format);

    SLPlayItf play = nullptr;
    assert((*player)->GetInterface(player, SL_IID_PLAY, &play) ==
           SL_RESULT_SUCCESS);
    SLuint32 state = 0;
    assert((*play)->GetPlayState(play, &state) == SL_RESULT_SUCCESS);
    assert(state == SL_PLAYSTATE_STOPPED);
    assert((*play)->SetPlayState(play, SL_PLAYSTATE_PLAYING) ==
           SL_RESULT_SUCCESS);
    assert((*play)->GetPlayState(play, &state) == SL_RESULT_SUCCESS);
    assert(state == SL_PLAYSTATE_PLAYING);

    SLAndroidSimpleBufferQueueItf queue = nullptr;
    SLBufferQueueItf generic_queue = nullptr;
    assert((*player)->GetInterface(player, SL_IID_ANDROIDSIMPLEBUFFERQUEUE,
                                   &queue) == SL_RESULT_SUCCESS);
    assert(queue != nullptr);
    assert((*player)->GetInterface(player, SL_IID_BUFFERQUEUE,
                                   &generic_queue) == SL_RESULT_SUCCESS);
    assert(generic_queue != nullptr);

    // No callback registered: enqueued buffers are dropped immediately with no
    // pump thread, keeping the queue empty and advancing the index.
    const uint8_t pcm[16] = {};
    assert((*queue)->Enqueue(queue, pcm, sizeof(pcm)) == SL_RESULT_SUCCESS);
    SLAndroidSimpleBufferQueueState queue_state = {};
    assert((*queue)->GetState(queue, &queue_state) == SL_RESULT_SUCCESS);
    assert(queue_state.count == 0);
    assert(queue_state.index == 1);
    assert((*queue)->Clear(queue) == SL_RESULT_SUCCESS);

    // SL_IID_BUFFERQUEUE exposes its own vtable with exact generic signatures.
    assert((*generic_queue)->Enqueue(generic_queue, pcm, sizeof(pcm)) ==
           SL_RESULT_SUCCESS);
    SLBufferQueueState generic_state = {};
    assert((*generic_queue)->GetState(generic_queue, &generic_state) ==
           SL_RESULT_SUCCESS);
    assert(generic_state.count == 0);
    assert(generic_state.index == 2);
    assert((*generic_queue)->Clear(generic_queue) == SL_RESULT_SUCCESS);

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
    const SLuint32 value = 0;
    assert((*config)->SetConfiguration(
               config, reinterpret_cast<const SLchar*>(key_text), &value,
               sizeof(value)) == SL_RESULT_SUCCESS);

    assert((*play)->SetPlayState(play, SL_PLAYSTATE_STOPPED) ==
           SL_RESULT_SUCCESS);
    (*player)->Destroy(player);

    // Non-null callback: playing pumps drain callbacks; stopping joins cleanly.
    SLObjectItf cb_player = rig.create_player(&format);
    SLPlayItf cb_play = nullptr;
    SLAndroidSimpleBufferQueueItf cb_queue = nullptr;
    assert((*cb_player)->GetInterface(cb_player, SL_IID_PLAY, &cb_play) ==
           SL_RESULT_SUCCESS);
    assert((*cb_player)->GetInterface(
               cb_player, SL_IID_ANDROIDSIMPLEBUFFERQUEUE, &cb_queue) ==
           SL_RESULT_SUCCESS);
    OpenSlCallbackCtx ctx;
    ctx.pcm = pcm;
    ctx.pcm_size = sizeof(pcm);
    assert((*cb_queue)->RegisterCallback(cb_queue, test_opensl_callback, &ctx) ==
           SL_RESULT_SUCCESS);
    assert((*cb_queue)->Enqueue(cb_queue, pcm, sizeof(pcm)) ==
           SL_RESULT_SUCCESS);
    assert((*cb_play)->SetPlayState(cb_play, SL_PLAYSTATE_PLAYING) ==
           SL_RESULT_SUCCESS);
    assert(wait_until(ctx.calls, 2));
    assert((*cb_play)->SetPlayState(cb_play, SL_PLAYSTATE_STOPPED) ==
           SL_RESULT_SUCCESS);
    const int calls_after_stop = ctx.calls.load();
    std::this_thread::sleep_for(std::chrono::milliseconds(25));
    assert(ctx.calls.load() == calls_after_stop);
    (*cb_player)->Destroy(cb_player);

    assert(tonic_opensl_engines_created() - engines_before == 1);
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
    assert(ANativeWindow_getWidth(nullptr) == 0);
    assert(ANativeWindow_setBuffersGeometry(nullptr, 10, 10, 1) == -22);

    assert(tonic_game_activity_start(1280, 720, TONIC_WINDOW_FORMAT_RGBA_8888) == 0);
    assert(tonic_game_activity_state() == TONIC_LIFECYCLE_RESUMED);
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
    assert(tonic_game_activity_stop() == 0);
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
    test_explicit_target_and_overrides();
    test_draw_skip();
    test_scaled_default_framebuffer_viewport_and_scissor();
    test_frame_pacing();
    test_invalid_configure();
    test_aaudio();
    test_opensl();
    test_virtual_window();
    std::printf("tonic_headless_test: ok\n");
    return 0;
}
