#pragma once

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

// Pure-CPU headless EGL/GLES3 adapter modes (see PLAN.md).
typedef enum TonicGraphicsMode {
    TONIC_GRAPHICS_MODE_MINIMAL = 0,
    TONIC_GRAPHICS_MODE_CPU_RENDER = 1
} TonicGraphicsMode;

// Host display backend chosen for a cpu-render window, if any.
typedef enum TonicWindowBackendKind {
    TONIC_WINDOW_BACKEND_NONE = 0,
    TONIC_WINDOW_BACKEND_X11 = 1,
    TONIC_WINDOW_BACKEND_WAYLAND = 2
} TonicWindowBackendKind;

// Events queued by the render thread's window/toolkit pump and drained from
// the runtime looper thread, then translated into android::input calls.
typedef enum TonicWindowEventType {
    TONIC_WINDOW_EVENT_NONE = 0,
    TONIC_WINDOW_EVENT_MOTION = 1,
    TONIC_WINDOW_EVENT_BUTTON = 2,
    TONIC_WINDOW_EVENT_SCROLL = 3,
    TONIC_WINDOW_EVENT_KEY = 4,
    TONIC_WINDOW_EVENT_TOUCH = 5,
    TONIC_WINDOW_EVENT_RESIZE = 6,
    TONIC_WINDOW_EVENT_CLOSE = 7,
    TONIC_WINDOW_EVENT_REDRAW = 8
} TonicWindowEventType;

typedef enum TonicTouchPhase {
    TONIC_TOUCH_DOWN = 0,
    TONIC_TOUCH_UP = 1,
    TONIC_TOUCH_MOTION = 2,
    TONIC_TOUCH_CANCEL = 3
} TonicTouchPhase;

// Generic modifier bits in TonicWindowEvent.modifiers.
#define TONIC_MOD_SHIFT 0x1u
#define TONIC_MOD_CTRL 0x2u
#define TONIC_MOD_ALT 0x4u
#define TONIC_MOD_CAPS 0x8u

// One queued host window event. `x`/`y` are window-local pixels; `button` is
// an Android MotionEvent.BUTTON_* bit for BUTTON; `action` is 1 for key/button
// press and 0 for release, and TonicTouchPhase for TOUCH.
typedef struct TonicWindowEvent {
    int32_t type;
    int32_t action;
    int32_t x;
    int32_t y;
    int32_t width;
    int32_t height;
    int32_t button;
    int32_t touch_id;
    int32_t evdev;
    int32_t unicode;
    uint32_t modifiers;
    uint64_t keysym;
    float scroll_h;
    float scroll_v;
} TonicWindowEvent;

#define TONIC_HEADLESS_DEFAULT_WIDTH 1280
#define TONIC_HEADLESS_DEFAULT_HEIGHT 720
#define TONIC_HEADLESS_MINIMAL_TARGET_SIZE 64
#define TONIC_HEADLESS_MAX_DIMENSION 16384

// Draw-call skipping policy for glDrawArrays/glDrawElements.
typedef enum TonicDrawSkipMode {
    TONIC_DRAW_SKIP_OFF = 0,
    TONIC_DRAW_SKIP_ALL = 1,
    TONIC_DRAW_SKIP_EVERY_N = 2
} TonicDrawSkipMode;

// Configures the process-wide adapter before any EGL surface is created.
// LIBGL_ALWAYS_SOFTWARE=1 is forced once at process init. Minimal mode keeps
// strict surfaceless/offscreen isolation via EGL_PLATFORM_SURFACELESS_MESA
// without mutating process environment; cpu-render uses the initial
// DISPLAY/WAYLAND_DISPLAY snapshot to open an OS window, and falls back to
// offscreen when neither is available.
// `target_width`/`target_height` are the offscreen render target dimensions
// (explicit rather than derived from the mode); `skip_swaps` selects whether
// eglSwapBuffers is forwarded; draw skipping applies to glDrawArrays and
// glDrawElements; `target_fps` (1..=240) drives native eglSwapBuffers pacing.
// Returns 0 on success and a negative value on invalid arguments.
int tonic_headless_egl_configure(int mode, int virtual_width, int virtual_height,
                                 int target_width, int target_height,
                                 int skip_swaps, int draw_skip_mode,
                                 int draw_skip_n, int target_fps);

// Live policy switch (SetMode) for the current EGL display. Offscreen displays
// can switch swaps/draws/target safely; switching a windowed OS display to
// minimal (or resizing its target) returns an explicit error instead of
// recreating or corrupting the active EGL display.
int tonic_headless_egl_apply_runtime_config(int mode, int virtual_width,
                                            int virtual_height, int target_width,
                                            int target_height, int skip_swaps,
                                            int draw_skip_mode, int draw_skip_n,
                                            int target_fps);

int tonic_headless_egl_mode(void);
int tonic_headless_egl_virtual_width(void);
int tonic_headless_egl_virtual_height(void);
int tonic_headless_egl_target_width(void);
int tonic_headless_egl_target_height(void);

uint64_t tonic_headless_egl_swap_requests(void);
uint64_t tonic_headless_egl_swaps_performed(void);
uint64_t tonic_headless_egl_swaps_skipped(void);

uint64_t tonic_headless_egl_draw_calls(void);
uint64_t tonic_headless_egl_draws_performed(void);
uint64_t tonic_headless_egl_draws_skipped(void);

// Returns 1 when LIBGL_ALWAYS_SOFTWARE=1 is in force, 0 otherwise.
int tonic_headless_egl_software_env_forced(void);

// Reads the currently bound CPU-rendered frame as tightly packed RGBA8.
// Only available in cpu-render mode with a current window-mapped surface.
// Returns 0 on success, negative on error. Rows are in GL bottom-up order.
int tonic_headless_egl_read_frame_rgba(uint8_t* out, size_t out_len,
                                       int* out_width, int* out_height);

// Dimensions of the frame the current thread's bound surface would read back.
// Returns 0 and fills the out pointers on success, negative when no
// cpu-render frame is currently bound. Must be called on the render thread.
int tonic_headless_egl_frame_dimensions(int* out_width, int* out_height);

// Register a callback invoked on the EGL/render thread from eglSwapBuffers.
// The runtime uses this to service screenshot requests without ever touching
// the thread-local GL context from the control-socket thread.
typedef void (*TonicFrameCallback)(void* user);
void tonic_headless_egl_set_frame_callback(TonicFrameCallback callback,
                                           void* user);

// Host window backend / geometry for the active cpu-render window.
int tonic_headless_egl_window_backend(void);
int tonic_headless_egl_window_width(void);
int tonic_headless_egl_window_height(void);
unsigned long tonic_headless_egl_window_x11_id(void);

// Pop one queued window event (1 = filled, 0 = empty). Safe to call from the
// runtime's looper thread while the render thread pumps the host display.
int tonic_headless_egl_poll_window_event(TonicWindowEvent* out);

const char* tonic_headless_egl_last_error(void);

// Table of {const char* name, void* address} pairs for symtab routing.
const void* tonic_egl_headless_symbols(size_t* count);

#ifdef __cplusplus
}
#endif
