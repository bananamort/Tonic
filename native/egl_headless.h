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

#define TONIC_HEADLESS_DEFAULT_WIDTH 1280
#define TONIC_HEADLESS_DEFAULT_HEIGHT 720
#define TONIC_HEADLESS_MINIMAL_TARGET_SIZE 64

// Configures the process-wide adapter before any EGL surface is created.
// Enforces LIBGL_ALWAYS_SOFTWARE=1 and clears DISPLAY/WAYLAND_DISPLAY.
// Returns 0 on success and a negative value on invalid arguments.
int tonic_headless_egl_configure(int mode, int virtual_width, int virtual_height);

int tonic_headless_egl_mode(void);
int tonic_headless_egl_virtual_width(void);
int tonic_headless_egl_virtual_height(void);
int tonic_headless_egl_target_width(void);
int tonic_headless_egl_target_height(void);

uint64_t tonic_headless_egl_swap_requests(void);
uint64_t tonic_headless_egl_swaps_performed(void);
uint64_t tonic_headless_egl_swaps_skipped(void);

// Returns 1 when LIBGL_ALWAYS_SOFTWARE=1 is in force, 0 otherwise.
int tonic_headless_egl_software_env_forced(void);

// Reads the currently bound CPU-rendered frame as tightly packed RGBA8.
// Only available in cpu-render mode with a current window-mapped surface.
// Returns 0 on success, negative on error. Rows are in GL bottom-up order.
int tonic_headless_egl_read_frame_rgba(uint8_t* out, size_t out_len,
                                       int* out_width, int* out_height);

const char* tonic_headless_egl_last_error(void);

// Table of {const char* name, void* address} pairs for symtab routing.
const void* tonic_egl_headless_symbols(size_t* count);

#ifdef __cplusplus
}
#endif
