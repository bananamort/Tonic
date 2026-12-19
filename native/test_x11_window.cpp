// X11 window/EGL/input integration test. Run under Xvfb with DISPLAY set by
// CI; outside a display it skips cleanly (unless TONIC_X11_REQUIRE=1).
#include "egl_headless.h"

#include <algorithm>
#include <cassert>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <dlfcn.h>
#include <string>
#include <vector>

namespace {

using EGLDisplay = void*;
using EGLConfig = void*;
using EGLSurface = void*;
using EGLContext = void*;
using EGLBoolean = uint32_t;
using EGLint = int32_t;
using EGLenum = uint32_t;
using XDisplay = void*;
using XWindow = unsigned long;
using XAtom = unsigned long;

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
EGLBoolean eglDestroySurface(EGLDisplay display, EGLSurface surface);
EGLBoolean eglDestroyContext(EGLDisplay display, EGLContext context);
EGLBoolean eglTerminate(EGLDisplay display);
void* eglGetProcAddress(const char* procname);
}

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
constexpr EGLenum kEglOpenGLESApi = 0x30A0;
constexpr uint32_t kGlColorBufferBit = 0x4000;

struct Xlib {
    void* handle = nullptr;
    XDisplay (*open_display)(const char*) = nullptr;
    int (*close_display)(XDisplay) = nullptr;
    unsigned long (*default_root_window)(XDisplay) = nullptr;
    int (*resize_window)(XDisplay, XWindow, unsigned int, unsigned int) = nullptr;
    int (*sync)(XDisplay, int) = nullptr;
    int (*flush)(XDisplay) = nullptr;
    int (*send_event)(XDisplay, XWindow, int, long, void*) = nullptr;
    XAtom (*intern_atom)(XDisplay, const char*, int) = nullptr;
};

template <typename Fn>
bool load_sym(void* lib, const char* name, Fn& out) {
    void* p = ::dlsym(lib, name);
    if (p == nullptr) {
        return false;
    }
    std::memcpy(&out, &p, sizeof(out));
    return true;
}

bool load_xlib(Xlib& x) {
    x.handle = ::dlopen("libX11.so.6", RTLD_NOW | RTLD_LOCAL);
    if (x.handle == nullptr) {
        return false;
    }
    return load_sym(x.handle, "XOpenDisplay", x.open_display) &&
           load_sym(x.handle, "XCloseDisplay", x.close_display) &&
           load_sym(x.handle, "XDefaultRootWindow", x.default_root_window) &&
           load_sym(x.handle, "XResizeWindow", x.resize_window) &&
           load_sym(x.handle, "XSync", x.sync) &&
           load_sym(x.handle, "XFlush", x.flush) &&
           load_sym(x.handle, "XSendEvent", x.send_event) &&
           load_sym(x.handle, "XInternAtom", x.intern_atom);
}

struct InputEvent {
    int type;
    unsigned long serial;
    int send_event;
    void* display;
    unsigned long window;
    unsigned long root;
    unsigned long subwindow;
    unsigned long time;
    int x;
    int y;
    int x_root;
    int y_root;
    unsigned int state;
    unsigned int detail;
    int same_screen;
};

void send_input(const Xlib& x, XDisplay dpy, XWindow window, XWindow root,
                int type, unsigned int detail, int px, int py,
                unsigned int state, long mask) {
    alignas(8) unsigned char buf[256] = {};
    InputEvent ev{};
    ev.type = type;
    ev.display = dpy;
    ev.window = window;
    ev.root = root;
    ev.x = px;
    ev.y = py;
    ev.x_root = px;
    ev.y_root = py;
    ev.state = state;
    ev.detail = detail;
    ev.same_screen = 1;
    static_assert(sizeof(ev) <= sizeof(buf), "X event buffer too small");
    std::memcpy(buf, &ev, sizeof(ev));
    assert(x.send_event(dpy, window, 0, mask, buf) != 0);
    x.flush(dpy);
}

void send_client_message(const Xlib& x, XDisplay dpy, XWindow window,
                         XAtom message_type, XAtom data0) {
    alignas(8) unsigned char buf[256] = {};
    auto* wp = reinterpret_cast<int*>(buf);
    int type = 33;  // ClientMessage
    std::memcpy(wp, &type, sizeof(type));
    std::memcpy(buf + 24, &dpy, sizeof(dpy));
    std::memcpy(buf + 32, &window, sizeof(window));
    std::memcpy(buf + 40, &message_type, sizeof(message_type));
    int format = 32;
    std::memcpy(buf + 48, &format, sizeof(format));
    std::memcpy(buf + 56, &data0, sizeof(data0));
    assert(x.send_event(dpy, window, 0, 0, buf) != 0);
    x.flush(dpy);
}

bool poll_event(TonicWindowEvent* wanted, int wanted_type, int max_events = 64) {
    for (int i = 0; i < max_events; ++i) {
        TonicWindowEvent ev{};
        if (tonic_headless_egl_poll_window_event(&ev) == 0) {
            return false;
        }
        if (ev.type == wanted_type) {
            *wanted = ev;
            return true;
        }
    }
    return false;
}

struct GlApi {
    void (*clear_color)(float, float, float, float) = nullptr;
    void (*clear)(uint32_t) = nullptr;
    void (*finish)() = nullptr;
    void (*viewport)(int32_t, int32_t, int32_t, int32_t) = nullptr;
    uint32_t (*get_error)() = nullptr;
};

void load_gl(GlApi& gl) {
    auto sym = [](const char* name) {
        void* p = eglGetProcAddress(name);
        assert(p != nullptr);
        return p;
    };
    std::memcpy(&gl.clear_color, sym("glClearColor"), sizeof(void*));
    std::memcpy(&gl.clear, sym("glClear"), sizeof(void*));
    std::memcpy(&gl.finish, sym("glFinish"), sizeof(void*));
    std::memcpy(&gl.viewport, sym("glViewport"), sizeof(void*));
    std::memcpy(&gl.get_error, sym("glGetError"), sizeof(void*));
}

void assert_pixel(const uint8_t* rgba, size_t count, uint8_t r, uint8_t g,
                  uint8_t b, uint8_t a) {
    for (size_t i = 0; i + 4 <= count; i += 4) {
        assert(rgba[i + 0] == r);
        assert(rgba[i + 1] == g);
        assert(rgba[i + 2] == b);
        assert(rgba[i + 3] == a);
    }
}

}  // namespace

#define STAGE(...)                                  \
    do {                                            \
        std::fprintf(stderr, "stage: " __VA_ARGS__); \
        std::fprintf(stderr, "\n");                  \
        std::fflush(stderr);                         \
    } while (0)

int main() {
    const char* display_env = std::getenv("DISPLAY");
    if (display_env == nullptr || display_env[0] == '\0') {
        if (std::getenv("TONIC_X11_REQUIRE") != nullptr) {
            std::fprintf(stderr, "tonic_x11_test: DISPLAY is not set\n");
            return 1;
        }
        std::printf("tonic_x11_test: skipped (DISPLAY not set)\n");
        return 0;
    }
    Xlib x;
    if (!load_xlib(x)) {
        std::fprintf(stderr, "tonic_x11_test: libX11.so.6 is unavailable\n");
        return 1;
    }
    XDisplay probe_dpy = x.open_display(nullptr);
    if (probe_dpy == nullptr) {
        if (std::getenv("TONIC_X11_REQUIRE") != nullptr) {
            std::fprintf(stderr, "tonic_x11_test: XOpenDisplay failed\n");
            return 1;
        }
        std::printf("tonic_x11_test: skipped (XOpenDisplay failed)\n");
        return 0;
    }
    const XWindow root = x.default_root_window(probe_dpy);

    // ---- Windowed cpu-render: create, swap, readback, resize, input, close ----
    assert(tonic_headless_egl_configure(TONIC_GRAPHICS_MODE_CPU_RENDER, 320, 240,
                                        320, 240, 0, TONIC_DRAW_SKIP_OFF, 1,
                                        120) == 0);
    assert(tonic_headless_egl_software_env_forced() == 1);
    const char* soft = std::getenv("LIBGL_ALWAYS_SOFTWARE");
    assert(soft != nullptr && std::strcmp(soft, "1") == 0);

    STAGE("eglGetDisplay");
    EGLDisplay display = eglGetDisplay(nullptr);
    assert(display != nullptr);
    EGLint major = 0;
    EGLint minor = 0;
    assert(eglInitialize(display, &major, &minor) != 0);
    assert(eglBindAPI(kEglOpenGLESApi) != 0);
    STAGE("eglChooseConfig");
    const EGLint config_attribs[] = {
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
    assert(eglChooseConfig(display, config_attribs, &config, 1, &num_config) != 0);
    assert(num_config >= 1 && config != nullptr);
    // A non-null native window token requests the real X11 window path.
    STAGE("before eglCreateWindowSurface");
    EGLSurface surface =
        eglCreateWindowSurface(display, config, reinterpret_cast<void*>(1), nullptr);
    STAGE("after eglCreateWindowSurface surface=%p", surface);
    assert(surface != nullptr);
    const EGLint context_attribs[] = {kEglContextClientVersion, 3, kEglNone};
    EGLContext context =
        eglCreateContext(display, config, nullptr, context_attribs);
    assert(context != nullptr);
    assert(eglMakeCurrent(display, surface, surface, context) != 0);
    STAGE("make current ok");

    assert(tonic_headless_egl_window_backend() == TONIC_WINDOW_BACKEND_X11);
    const unsigned long window_id = tonic_headless_egl_window_x11_id();
    assert(window_id != 0);
    assert(tonic_headless_egl_window_width() == 320);
    assert(tonic_headless_egl_window_height() == 240);
    STAGE("window checks ok id=%lu", window_id);

    GlApi gl;
    load_gl(gl);
    STAGE("gl loaded");
    STAGE("viewport");
    gl.viewport(0, 0, 320, 240);
    STAGE("clear_color");
    gl.clear_color(0x24 / 255.0f, 0x68 / 255.0f, 0xAC / 255.0f, 1.0f);
    STAGE("clear");
    gl.clear(kGlColorBufferBit);
    STAGE("finish");
    gl.finish();
    STAGE("get_error");
    assert(gl.get_error() == 0);
    STAGE("cleared");
    assert(eglSwapBuffers(display, surface) != 0);
    STAGE("swap1 ok");
    assert(tonic_headless_egl_swaps_performed() >= 1);

    std::vector<uint8_t> frame(320 * 240 * 4, 0);
    int frame_w = 0;
    int frame_h = 0;
    assert(tonic_headless_egl_read_frame_rgba(frame.data(), frame.size(),
                                              &frame_w, &frame_h) == 0);
    STAGE("read frame ok %dx%d", frame_w, frame_h);
    assert(frame_w == 320 && frame_h == 240);
    assert_pixel(frame.data(), frame.size(), 0x24, 0x68, 0xAC, 0xFF);
    STAGE("pixel ok");

    // Resize through the real X server, pump via eglSwapBuffers, observe event
    // and updated target/readback.
    STAGE("resize");
    x.resize_window(probe_dpy, window_id, 200, 150);
    x.sync(probe_dpy, 0);
    assert(eglSwapBuffers(display, surface) != 0);
    STAGE("resize swap ok");
    TonicWindowEvent ev{};
    bool saw_resize = false;
    for (int i = 0; i < 64; ++i) {
        if (poll_event(&ev, TONIC_WINDOW_EVENT_RESIZE)) {
            assert(ev.width == 200 && ev.height == 150);
            saw_resize = true;
            break;
        }
    }
    assert(saw_resize);
    assert(tonic_headless_egl_window_width() == 200);
    assert(tonic_headless_egl_window_height() == 150);
    assert(tonic_headless_egl_target_width() == 200);
    assert(tonic_headless_egl_target_height() == 150);
    gl.viewport(0, 0, 200, 150);
    gl.clear_color(0x11 / 255.0f, 0x22 / 255.0f, 0x33 / 255.0f, 1.0f);
    gl.clear(kGlColorBufferBit);
    gl.finish();
    std::vector<uint8_t> resized(200 * 150 * 4, 0);
    assert(tonic_headless_egl_read_frame_rgba(resized.data(), resized.size(),
                                              &frame_w, &frame_h) == 0);
    assert(frame_w == 200 && frame_h == 150);
    assert_pixel(resized.data(), resized.size(), 0x11, 0x22, 0x33, 0xFF);

    // Pointer motion, button press/release, scroll and keyboard forwarding.
    constexpr long kKeyPressMask = 1L << 0;
    constexpr long kKeyReleaseMask = 1L << 1;
    constexpr long kButtonPressMask = 1L << 2;
    constexpr long kButtonReleaseMask = 1L << 3;
    constexpr long kPointerMotionMask = 1L << 6;
    STAGE("after resize swap, sending input");
    send_input(x, probe_dpy, window_id, root, 6, 0, 50, 60, 0,
               kPointerMotionMask);
    STAGE("sent motion");
    send_input(x, probe_dpy, window_id, root, 4, 1, 50, 60, 0,
               kButtonPressMask);
    send_input(x, probe_dpy, window_id, root, 5, 1, 50, 60, 0,
               kButtonReleaseMask);
    send_input(x, probe_dpy, window_id, root, 4, 4, 50, 60, 0,
               kButtonPressMask);
    send_input(x, probe_dpy, window_id, root, 2, 38, 50, 60, 0,
               kKeyPressMask);
    send_input(x, probe_dpy, window_id, root, 3, 38, 50, 60, 0,
               kKeyReleaseMask);
    x.sync(probe_dpy, 0);
    STAGE("input sent; swap");
    assert(eglSwapBuffers(display, surface) != 0);
    STAGE("input swap done; polling events");

    bool saw_motion = false;
    bool saw_press = false;
    bool saw_release = false;
    bool saw_scroll = false;
    bool saw_key_down = false;
    bool saw_key_up = false;
    for (int i = 0; i < 128; ++i) {
        TonicWindowEvent e{};
        if (tonic_headless_egl_poll_window_event(&e) == 0) {
            break;
        }
        if (e.type == TONIC_WINDOW_EVENT_MOTION) {
            assert(e.x == 50 && e.y == 60);
            saw_motion = true;
        } else if (e.type == TONIC_WINDOW_EVENT_BUTTON) {
            if (e.action == 1 && e.button == 1) {
                saw_press = true;
            }
            if (e.action == 0 && e.button == 1) {
                saw_release = true;
            }
        } else if (e.type == TONIC_WINDOW_EVENT_SCROLL) {
            assert(e.scroll_v == 1.0f);
            saw_scroll = true;
        } else if (e.type == TONIC_WINDOW_EVENT_KEY) {
            assert(e.evdev == 30);
            assert(e.keysym != 0);
            if (e.action == 1) {
                saw_key_down = true;
            } else {
                saw_key_up = true;
            }
        }
    }
    assert(saw_motion && saw_press && saw_release && saw_scroll &&
           saw_key_down && saw_key_up);

    STAGE("events ok; send close");
    // Close request through WM_DELETE_WINDOW.
    const XAtom wm_protocols = x.intern_atom(probe_dpy, "WM_PROTOCOLS", 0);
    const XAtom wm_delete = x.intern_atom(probe_dpy, "WM_DELETE_WINDOW", 0);
    send_client_message(x, probe_dpy, window_id, wm_protocols, wm_delete);
    x.sync(probe_dpy, 0);
    STAGE("close sent; swap");
    assert(eglSwapBuffers(display, surface) != 0);
    STAGE("close swap done");
    TonicWindowEvent close_ev{};
    assert(poll_event(&close_ev, TONIC_WINDOW_EVENT_CLOSE));
    assert(close_ev.type == TONIC_WINDOW_EVENT_CLOSE);
    STAGE("close event ok");

    // Clean teardown removes the window/display connection.
    STAGE("teardown");
    assert(eglMakeCurrent(display, nullptr, nullptr, nullptr) != 0);
    assert(eglDestroyContext(display, context) != 0);
    assert(eglDestroySurface(display, surface) != 0);
    STAGE("before terminate");
    assert(eglTerminate(display) != 0);
    STAGE("terminated");
    assert(tonic_headless_egl_window_backend() == TONIC_WINDOW_BACKEND_NONE);

    // ---- Minimal stays strictly surfaceless/offscreen even with DISPLAY set ----
    STAGE("minimal configure");
    assert(tonic_headless_egl_configure(TONIC_GRAPHICS_MODE_MINIMAL, 1280, 720,
                                        TONIC_HEADLESS_MINIMAL_TARGET_SIZE,
                                        TONIC_HEADLESS_MINIMAL_TARGET_SIZE,
                                        1, TONIC_DRAW_SKIP_OFF, 1, 120) == 0);
    assert(tonic_headless_egl_software_env_forced() == 1);
    const char* minimal_display = std::getenv("DISPLAY");
    assert(minimal_display == nullptr || minimal_display[0] == '\0');
    const char* wayland = std::getenv("WAYLAND_DISPLAY");
    assert(wayland == nullptr || wayland[0] == '\0');
    const char* egl_platform = std::getenv("EGL_PLATFORM");
    assert(egl_platform != nullptr &&
           std::strcmp(egl_platform, "surfaceless") == 0);
    EGLDisplay minimal_display_handle = eglGetDisplay(nullptr);
    assert(minimal_display_handle != nullptr);
    assert(eglInitialize(minimal_display_handle, &major, &minor) != 0);
    assert(eglBindAPI(kEglOpenGLESApi) != 0);
    EGLConfig minimal_config = nullptr;
    assert(eglChooseConfig(minimal_display_handle, config_attribs,
                           &minimal_config, 1, &num_config) != 0);
    assert(num_config >= 1 && minimal_config != nullptr);
    EGLSurface minimal_surface = eglCreateWindowSurface(
        minimal_display_handle, minimal_config, reinterpret_cast<void*>(1),
        nullptr);
    assert(minimal_surface != nullptr);
    assert(tonic_headless_egl_window_backend() == TONIC_WINDOW_BACKEND_NONE);
    EGLContext minimal_context = eglCreateContext(
        minimal_display_handle, minimal_config, nullptr, context_attribs);
    assert(minimal_context != nullptr);
    assert(eglMakeCurrent(minimal_display_handle, minimal_surface,
                          minimal_surface, minimal_context) != 0);
    uint8_t probe[4] = {};
    assert(tonic_headless_egl_read_frame_rgba(probe, sizeof(probe), &frame_w,
                                              &frame_h) < 0);
    assert(eglMakeCurrent(minimal_display_handle, nullptr, nullptr, nullptr) != 0);
    assert(eglDestroyContext(minimal_display_handle, minimal_context) != 0);
    assert(eglDestroySurface(minimal_display_handle, minimal_surface) != 0);
    assert(eglTerminate(minimal_display_handle) != 0);

    x.close_display(probe_dpy);
    std::printf("tonic_x11_test: ok\n");
    return 0;
}
