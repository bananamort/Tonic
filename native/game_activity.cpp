// Minimal virtual GameActivity / ANativeWindow bridge for Tonic.
//
// Maintains the window geometry, pixel format, focus flag, and Activity
// lifecycle state in process memory. There is no SurfaceFlinger, Wayland,
// X11, or display server behind any of it; EGL surfaces render offscreen.

#include "game_activity.h"

#include <atomic>
#include <cstddef>
#include <cstdint>

namespace {

constexpr int32_t kInvalidArgument = -22;  // -EINVAL
constexpr int32_t kNotImplemented = -38;   // -ENOSYS

std::atomic<int32_t> g_width{TONIC_VIRTUAL_WINDOW_DEFAULT_WIDTH};
std::atomic<int32_t> g_height{TONIC_VIRTUAL_WINDOW_DEFAULT_HEIGHT};
std::atomic<int32_t> g_format{TONIC_WINDOW_FORMAT_RGBA_8888};
std::atomic<int32_t> g_has_focus{1};
std::atomic<int32_t> g_surface_active{0};
std::atomic<int32_t> g_lifecycle{TONIC_LIFECYCLE_CREATED};
std::atomic<uint64_t> g_lifecycle_events{0};
std::atomic<int32_t> g_window_refs{1};

// Non-null opaque token returned as the virtual ANativeWindow*.
int32_t g_window_sentinel = 0;

void* window_handle() { return static_cast<void*>(&g_window_sentinel); }

void record_event() { g_lifecycle_events.fetch_add(1); }

}  // namespace

extern "C" {

void tonic_game_activity_reset(void) {
    g_width.store(TONIC_VIRTUAL_WINDOW_DEFAULT_WIDTH);
    g_height.store(TONIC_VIRTUAL_WINDOW_DEFAULT_HEIGHT);
    g_format.store(TONIC_WINDOW_FORMAT_RGBA_8888);
    g_has_focus.store(1);
    g_surface_active.store(0);
    g_lifecycle.store(TONIC_LIFECYCLE_CREATED);
    g_lifecycle_events.store(0);
    g_window_refs.store(1);
}

int tonic_game_activity_start(int width, int height, int format) {
    if (width <= 0 || height <= 0) return kInvalidArgument;
    if (format <= 0) format = TONIC_WINDOW_FORMAT_RGBA_8888;
    g_width.store(width);
    g_height.store(height);
    g_format.store(format);
    g_has_focus.store(1);
    g_surface_active.store(1);
    g_lifecycle.store(TONIC_LIFECYCLE_RESUMED);
    record_event();
    return 0;
}

int tonic_game_activity_set_focus(int focused) {
    g_has_focus.store(focused != 0 ? 1 : 0);
    record_event();
    return 0;
}

int tonic_game_activity_pause(void) {
    g_lifecycle.store(TONIC_LIFECYCLE_PAUSED);
    record_event();
    return 0;
}

int tonic_game_activity_resume(void) {
    g_lifecycle.store(TONIC_LIFECYCLE_RESUMED);
    g_has_focus.store(1);
    record_event();
    return 0;
}

int tonic_game_activity_stop(void) {
    g_lifecycle.store(TONIC_LIFECYCLE_STOPPED);
    g_surface_active.store(0);
    record_event();
    return 0;
}

int tonic_game_activity_destroy(void) {
    g_lifecycle.store(TONIC_LIFECYCLE_DESTROYED);
    g_has_focus.store(0);
    g_surface_active.store(0);
    record_event();
    return 0;
}

int tonic_game_activity_set_surface_size(int width, int height, int format) {
    if (width <= 0 || height <= 0) return kInvalidArgument;
    g_width.store(width);
    g_height.store(height);
    if (format > 0) g_format.store(format);
    record_event();
    return 0;
}

int tonic_game_activity_state(void) { return g_lifecycle.load(); }

const char* tonic_game_activity_state_name(void) {
    switch (g_lifecycle.load()) {
        case TONIC_LIFECYCLE_NONE:
            return "none";
        case TONIC_LIFECYCLE_CREATED:
            return "created";
        case TONIC_LIFECYCLE_STARTED:
            return "started";
        case TONIC_LIFECYCLE_RESUMED:
            return "resumed";
        case TONIC_LIFECYCLE_PAUSED:
            return "paused";
        case TONIC_LIFECYCLE_STOPPED:
            return "stopped";
        case TONIC_LIFECYCLE_DESTROYED:
            return "destroyed";
        default:
            return "unknown";
    }
}

int tonic_game_activity_has_focus(void) { return g_has_focus.load(); }
int tonic_game_activity_width(void) { return g_width.load(); }
int tonic_game_activity_height(void) { return g_height.load(); }
int tonic_game_activity_format(void) { return g_format.load(); }
int tonic_game_activity_surface_active(void) { return g_surface_active.load(); }

uint64_t tonic_game_activity_lifecycle_events(void) {
    return g_lifecycle_events.load();
}

void* tonic_game_activity_native_window(void) { return window_handle(); }

void* ANativeWindow_fromSurface(void* env, void* surface) {
    (void)env;
    (void)surface;
    g_window_refs.fetch_add(1);
    return window_handle();
}

void ANativeWindow_acquire(void* window) {
    if (window == nullptr) return;
    g_window_refs.fetch_add(1);
}

void ANativeWindow_release(void* window) {
    if (window == nullptr) return;
    int32_t current = g_window_refs.load();
    while (current > 0 && !g_window_refs.compare_exchange_weak(current, current - 1)) {
    }
}

int32_t ANativeWindow_getWidth(void* window) {
    if (window == nullptr) return 0;
    return g_width.load();
}

int32_t ANativeWindow_getHeight(void* window) {
    if (window == nullptr) return 0;
    return g_height.load();
}

int32_t ANativeWindow_getFormat(void* window) {
    if (window == nullptr) return 0;
    return g_format.load();
}

int32_t ANativeWindow_setBuffersGeometry(void* window, int32_t width,
                                         int32_t height, int32_t format) {
    if (window == nullptr) return kInvalidArgument;
    if (width > 0) g_width.store(width);
    if (height > 0) g_height.store(height);
    if (format > 0) g_format.store(format);
    record_event();
    return 0;
}

int32_t ANativeWindow_lock(void* window, void* outBuffer,
                           void* inOutDirtyBounds) {
    (void)outBuffer;
    (void)inOutDirtyBounds;
    if (window == nullptr) return kInvalidArgument;
    return kNotImplemented;
}

int32_t ANativeWindow_unlockAndPost(void* window) {
    if (window == nullptr) return kInvalidArgument;
    return kNotImplemented;
}

}  // extern "C"
