#pragma once

#include "egl_headless.h"

namespace tonic_window {

// Owns one optional host display connection (X11 or Wayland) and the single
// cpu-render window/event queue associated with it. All display protocol calls
// happen on the thread that drives eglSwapBuffers; the runtime drains queued
// events from its looper thread through poll_event().
class HostWindow {
public:
    HostWindow();
    ~HostWindow();

    HostWindow(const HostWindow&) = delete;
    HostWindow& operator=(const HostWindow&) = delete;

    // Connect to the saved WAYLAND_DISPLAY / DISPLAY names using dlopen'd host
    // libraries, without re-reading mutable process environment. Returns false
    // when no usable display exists.
    bool connect_display(const char* wayland_name, const char* x11_name);
    void disconnect();

    bool create_window(int width, int height, const char* title);
    void destroy_window();

    bool display_connected() const;
    bool has_window() const;
    int backend() const;
    uint32_t egl_platform() const;
    void* egl_native_display() const;
    void* egl_native_window() const;
    int width() const;
    int height() const;
    unsigned long x11_window_id() const;

    // Drain pending protocol/Xlib events into the thread-safe queue. Handles
    // resize (wl_egl_window_resize / size update) and close notifications.
    void pump_events();
    int poll_event(TonicWindowEvent* out);
    const char* last_error() const;

    struct Impl;

private:
    Impl* impl_;
};

}  // namespace tonic_window
