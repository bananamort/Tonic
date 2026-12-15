#pragma once

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define TONIC_WINDOW_FORMAT_RGBA_8888 1
#define TONIC_VIRTUAL_WINDOW_DEFAULT_WIDTH 1280
#define TONIC_VIRTUAL_WINDOW_DEFAULT_HEIGHT 720

typedef enum TonicLifecycleState {
    TONIC_LIFECYCLE_NONE = 0,
    TONIC_LIFECYCLE_CREATED = 1,
    TONIC_LIFECYCLE_STARTED = 2,
    TONIC_LIFECYCLE_RESUMED = 3,
    TONIC_LIFECYCLE_PAUSED = 4,
    TONIC_LIFECYCLE_STOPPED = 5,
    TONIC_LIFECYCLE_DESTROYED = 6
} TonicLifecycleState;

// Virtual GameActivity lifecycle/focus state; requires no display server.
void tonic_game_activity_reset(void);
int tonic_game_activity_start(int width, int height, int format);
int tonic_game_activity_set_focus(int focused);
int tonic_game_activity_pause(void);
int tonic_game_activity_resume(void);
int tonic_game_activity_stop(void);
int tonic_game_activity_destroy(void);
int tonic_game_activity_set_surface_size(int width, int height, int format);
int tonic_game_activity_state(void);
const char* tonic_game_activity_state_name(void);
int tonic_game_activity_has_focus(void);
int tonic_game_activity_width(void);
int tonic_game_activity_height(void);
int tonic_game_activity_format(void);
int tonic_game_activity_surface_active(void);
uint64_t tonic_game_activity_lifecycle_events(void);
void* tonic_game_activity_native_window(void);

// Exported ANativeWindow ABI subset backed by the virtual window above.
void* ANativeWindow_fromSurface(void* env, void* surface);
void ANativeWindow_acquire(void* window);
void ANativeWindow_release(void* window);
int32_t ANativeWindow_getWidth(void* window);
int32_t ANativeWindow_getHeight(void* window);
int32_t ANativeWindow_getFormat(void* window);
int32_t ANativeWindow_setBuffersGeometry(void* window, int32_t width,
                                         int32_t height, int32_t format);
int32_t ANativeWindow_lock(void* window, void* outBuffer,
                           void* inOutDirtyBounds);
int32_t ANativeWindow_unlockAndPost(void* window);

// Table of {const char* name, void* address} ANativeWindow_* entries for symtab.
const void* tonic_game_activity_symbols(size_t* count);

#ifdef __cplusplus
}
#endif
