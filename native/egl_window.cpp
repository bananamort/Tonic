// Inspired by Cordial's raw Wayland protocol/listener style and X11 dlopen
// windowing (references/cordial/crates/cordial-runtime/src/android/wayland.rs
// and window.rs), reduced here to the single cpu-render window Tonic needs:
// Xlib and Wayland/EGL/xkbcommon are all loaded lazily with dlopen so a
// headless host never links a display server.
#include "egl_window.h"

#include <algorithm>
#include <chrono>
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <deque>
#include <dlfcn.h>
#include <mutex>
#include <poll.h>
#include <string>
#include <sys/mman.h>
#include <unistd.h>
#include <unordered_map>
#include <utility>

namespace tonic_window {
namespace {

constexpr uint32_t kEglPlatformX11Ext = 0x31D5;
constexpr uint32_t kEglPlatformWaylandKhr = 0x31D8;
constexpr uint32_t kWlMarshalFlagDestroy = 1;

template <typename Fn>
bool load_sym(void* lib, const char* name, Fn& out) {
    if (lib == nullptr) {
        return false;
    }
    ::dlerror();
    void* sym = ::dlsym(lib, name);
    if (sym == nullptr) {
        return false;
    }
    static_assert(sizeof(Fn) == sizeof(void*), "function pointer size mismatch");
    std::memcpy(&out, &sym, sizeof(out));
    return true;
}

// ------------------------------------------------------------------ X11 ----

using XDisplay = void*;
using XWindow = unsigned long;
using XAtom = unsigned long;

struct XKeyEvent {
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
    unsigned int keycode;
    int same_screen;
};

struct XButtonEvent {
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
    unsigned int button;
    int same_screen;
};

struct XMotionEvent {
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
    char is_hint;
    int same_screen;
};

struct XConfigureEvent {
    int type;
    unsigned long serial;
    int send_event;
    void* display;
    unsigned long event;
    unsigned long window;
    int x;
    int y;
    int width;
    int height;
    int border_width;
    unsigned long above;
    int override_redirect;
};

struct XExposeEvent {
    int type;
    unsigned long serial;
    int send_event;
    void* display;
    unsigned long window;
    int x;
    int y;
    int width;
    int height;
    int count;
};

struct XClientMessageEvent {
    int type;
    unsigned long serial;
    int send_event;
    void* display;
    unsigned long window;
    unsigned long message_type;
    int format;
    long data[5];
};

// Xlib's LP64 event ABI is identical on x86_64 and aarch64 Linux. These
// assertions keep the hand-declared dlopen-side layouts honest without pulling
// X11 headers into the core translation unit.
static_assert(sizeof(unsigned long) == 8, "Xlib LP64 requires 8-byte unsigned long");
static_assert(sizeof(XKeyEvent) == 96, "unexpected XKeyEvent size");
static_assert(sizeof(XButtonEvent) == 96, "unexpected XButtonEvent size");
static_assert(sizeof(XMotionEvent) == 96, "unexpected XMotionEvent size");
static_assert(offsetof(XMotionEvent, same_screen) == 88,
              "unexpected XMotionEvent same_screen offset");
static_assert(offsetof(XConfigureEvent, above) == 72,
              "unexpected XConfigureEvent above offset");
static_assert(offsetof(XClientMessageEvent, message_type) == 40,
              "unexpected XClientMessageEvent message_type offset");
static_assert(offsetof(XClientMessageEvent, format) == 48,
              "unexpected XClientMessageEvent format offset");
static_assert(offsetof(XClientMessageEvent, data) == 56,
              "unexpected XClientMessageEvent data offset");

struct XlibApi {
    void* handle = nullptr;
    XDisplay (*open_display)(const char*) = nullptr;
    int (*close_display)(XDisplay) = nullptr;
    XWindow (*default_root_window)(XDisplay) = nullptr;
    XWindow (*create_simple_window)(XDisplay, XWindow, int, int, unsigned int,
                                    unsigned int, unsigned int, unsigned long,
                                    unsigned long) = nullptr;
    int (*store_name)(XDisplay, XWindow, const char*) = nullptr;
    int (*select_input)(XDisplay, XWindow, long) = nullptr;
    int (*map_window)(XDisplay, XWindow) = nullptr;
    int (*flush)(XDisplay) = nullptr;
    int (*sync)(XDisplay, int) = nullptr;
    XAtom (*intern_atom)(XDisplay, const char*, int) = nullptr;
    int (*set_wm_protocols)(XDisplay, XWindow, XAtom*, int) = nullptr;
    int (*destroy_window)(XDisplay, XWindow) = nullptr;
    int (*pending)(XDisplay) = nullptr;
    int (*next_event)(XDisplay, void*) = nullptr;
    int (*lookup_string)(void*, char*, int, unsigned long*, void*) = nullptr;
    int (*connection_number)(XDisplay) = nullptr;
    int (*set_detectable_autorepeat)(XDisplay, int, int*) = nullptr;
};

const XlibApi& xlib_api() {
    static XlibApi api;
    static std::once_flag once;
    std::call_once(once, [] {
        api.handle = ::dlopen("libX11.so.6", RTLD_NOW | RTLD_LOCAL);
        if (api.handle == nullptr) {
            return;
        }
        bool ok = true;
        auto require = [&](const char* name, auto& out) {
            if (!load_sym(api.handle, name, out)) {
                ok = false;
            }
        };
        require("XOpenDisplay", api.open_display);
        require("XCloseDisplay", api.close_display);
        require("XDefaultRootWindow", api.default_root_window);
        require("XCreateSimpleWindow", api.create_simple_window);
        require("XStoreName", api.store_name);
        require("XSelectInput", api.select_input);
        require("XMapWindow", api.map_window);
        require("XFlush", api.flush);
        require("XSync", api.sync);
        require("XInternAtom", api.intern_atom);
        require("XSetWMProtocols", api.set_wm_protocols);
        require("XDestroyWindow", api.destroy_window);
        require("XPending", api.pending);
        require("XNextEvent", api.next_event);
        require("XLookupString", api.lookup_string);
        require("XConnectionNumber", api.connection_number);
        load_sym(api.handle, "XkbSetDetectableAutoRepeat",
                 api.set_detectable_autorepeat);
        if (!ok) {
            api.open_display = nullptr;
        }
    });
    return api;
}

// -------------------------------------------------------------- Wayland ----

struct WlInterface;

struct WlMessage {
    const char* name;
    const char* signature;
    const WlInterface* const* types;
};

struct WlInterface {
    const char* name;
    int version;
    int method_count;
    const WlMessage* methods;
    int event_count;
    const WlMessage* events;
};

struct WlArray {
    size_t size;
    size_t alloc;
    void* data;
};

const WlInterface* const kNoTypes[8] = {nullptr, nullptr, nullptr, nullptr,
                                        nullptr, nullptr, nullptr, nullptr};

static const WlMessage kXdgWmBaseMethods[] = {
    {"destroy", "", kNoTypes},
    {"create_positioner", "n", kNoTypes},
    {"get_xdg_surface", "no", kNoTypes},
    {"pong", "u", kNoTypes},
};
static const WlMessage kXdgWmBaseEvents[] = {
    {"ping", "u", kNoTypes},
};
static const WlInterface kXdgWmBaseInterface = {
    "xdg_wm_base", 1, 4, kXdgWmBaseMethods, 1, kXdgWmBaseEvents,
};

static const WlMessage kXdgSurfaceMethods[] = {
    {"destroy", "", kNoTypes},
    {"get_toplevel", "n", kNoTypes},
    {"get_popup", "n?oo", kNoTypes},
    {"set_window_geometry", "iiii", kNoTypes},
    {"ack_configure", "u", kNoTypes},
};
static const WlMessage kXdgSurfaceEvents[] = {
    {"configure", "u", kNoTypes},
};
static const WlInterface kXdgSurfaceInterface = {
    "xdg_surface", 1, 5, kXdgSurfaceMethods, 1, kXdgSurfaceEvents,
};

static const WlMessage kXdgToplevelMethods[] = {
    {"destroy", "", kNoTypes},
    {"set_parent", "?o", kNoTypes},
    {"set_title", "s", kNoTypes},
    {"set_app_id", "s", kNoTypes},
    {"show_window_menu", "ouii", kNoTypes},
    {"move", "ou", kNoTypes},
    {"resize", "ouu", kNoTypes},
    {"set_max_size", "ii", kNoTypes},
    {"set_min_size", "ii", kNoTypes},
    {"set_maximized", "", kNoTypes},
    {"unset_maximized", "", kNoTypes},
    {"set_fullscreen", "?o", kNoTypes},
    {"unset_fullscreen", "", kNoTypes},
    {"set_minimized", "", kNoTypes},
};
static const WlMessage kXdgToplevelEvents[] = {
    {"configure", "iia", kNoTypes},
    {"close", "", kNoTypes},
};
static const WlInterface kXdgToplevelInterface = {
    "xdg_toplevel", 1, 14, kXdgToplevelMethods, 2, kXdgToplevelEvents,
};

using PFN_marshal_flags = void* (*)(void*, uint32_t, const WlInterface*,
                                    uint32_t, uint32_t, ...);

struct WaylandApi {
    void* handle = nullptr;
    void* (*display_connect)(const char*) = nullptr;
    void (*display_disconnect)(void*) = nullptr;
    int (*display_get_fd)(void*) = nullptr;
    int (*display_flush)(void*) = nullptr;
    int (*display_dispatch_pending)(void*) = nullptr;
    int (*display_prepare_read)(void*) = nullptr;
    int (*display_read_events)(void*) = nullptr;
    int (*display_cancel_read)(void*) = nullptr;
    int (*display_roundtrip)(void*) = nullptr;
    PFN_marshal_flags marshal_flags = nullptr;
    int (*proxy_add_listener)(void*, const void*, void*) = nullptr;
    void (*proxy_destroy)(void*) = nullptr;

    const WlInterface* registry_interface = nullptr;
    const WlInterface* compositor_interface = nullptr;
    const WlInterface* surface_interface = nullptr;
    const WlInterface* seat_interface = nullptr;
    const WlInterface* pointer_interface = nullptr;
    const WlInterface* keyboard_interface = nullptr;
    const WlInterface* touch_interface = nullptr;
};

const WaylandApi& wayland_api() {
    static WaylandApi api;
    static std::once_flag once;
    std::call_once(once, [] {
        api.handle = ::dlopen("libwayland-client.so.0", RTLD_NOW | RTLD_LOCAL);
        if (api.handle == nullptr) {
            return;
        }
        bool ok = true;
        auto require_fn = [&](const char* name, auto& out) {
            if (!load_sym(api.handle, name, out)) {
                ok = false;
            }
        };
        require_fn("wl_display_connect", api.display_connect);
        require_fn("wl_display_disconnect", api.display_disconnect);
        require_fn("wl_display_get_fd", api.display_get_fd);
        require_fn("wl_display_flush", api.display_flush);
        require_fn("wl_display_dispatch_pending", api.display_dispatch_pending);
        require_fn("wl_display_prepare_read", api.display_prepare_read);
        require_fn("wl_display_read_events", api.display_read_events);
        require_fn("wl_display_cancel_read", api.display_cancel_read);
        require_fn("wl_display_roundtrip", api.display_roundtrip);
        require_fn("wl_proxy_marshal_flags", api.marshal_flags);
        require_fn("wl_proxy_add_listener", api.proxy_add_listener);
        require_fn("wl_proxy_destroy", api.proxy_destroy);
        auto require_data = [&](const char* name, const WlInterface*& out) {
            if (!load_sym(api.handle, name, out)) {
                ok = false;
            }
        };
        require_data("wl_registry_interface", api.registry_interface);
        require_data("wl_compositor_interface", api.compositor_interface);
        require_data("wl_surface_interface", api.surface_interface);
        require_data("wl_seat_interface", api.seat_interface);
        require_data("wl_pointer_interface", api.pointer_interface);
        require_data("wl_keyboard_interface", api.keyboard_interface);
        require_data("wl_touch_interface", api.touch_interface);
        if (!ok) {
            api.display_connect = nullptr;
        }
    });
    return api;
}

struct WaylandEglApi {
    void* handle = nullptr;
    void* (*create)(void*, int, int) = nullptr;
    void (*resize)(void*, int, int, int, int) = nullptr;
    void (*destroy)(void*) = nullptr;
};

const WaylandEglApi& wayland_egl_api() {
    static WaylandEglApi api;
    static std::once_flag once;
    std::call_once(once, [] {
        api.handle = ::dlopen("libwayland-egl.so.1", RTLD_NOW | RTLD_LOCAL);
        if (api.handle == nullptr) {
            return;
        }
        bool ok = true;
        ok &= load_sym(api.handle, "wl_egl_window_create", api.create);
        ok &= load_sym(api.handle, "wl_egl_window_resize", api.resize);
        ok &= load_sym(api.handle, "wl_egl_window_destroy", api.destroy);
        if (!ok) {
            api.create = nullptr;
        }
    });
    return api;
}

struct XkbApi {
    void* handle = nullptr;
    void* (*context_new)(uint32_t) = nullptr;
    void (*context_unref)(void*) = nullptr;
    void* (*keymap_new_from_string)(void*, const char*, uint32_t, uint32_t) = nullptr;
    void (*keymap_unref)(void*) = nullptr;
    uint32_t (*keymap_mod_get_index)(void*, const char*) = nullptr;
    void* (*state_new)(void*) = nullptr;
    void (*state_unref)(void*) = nullptr;
    uint32_t (*state_update_mask)(void*, uint32_t, uint32_t, uint32_t, uint32_t,
                                  uint32_t, uint32_t) = nullptr;
    uint32_t (*state_key_get_one_sym)(void*, uint32_t) = nullptr;
    int (*state_key_get_utf8)(void*, uint32_t, char*, uint32_t) = nullptr;
    int (*state_mod_index_is_active)(void*, uint32_t, uint32_t) = nullptr;
};

const XkbApi& xkb_api() {
    static XkbApi api;
    static std::once_flag once;
    std::call_once(once, [] {
        api.handle = ::dlopen("libxkbcommon.so.0", RTLD_NOW | RTLD_LOCAL);
        if (api.handle == nullptr) {
            return;
        }
        bool ok = true;
        ok &= load_sym(api.handle, "xkb_context_new", api.context_new);
        ok &= load_sym(api.handle, "xkb_context_unref", api.context_unref);
        ok &= load_sym(api.handle, "xkb_keymap_new_from_string",
                       api.keymap_new_from_string);
        ok &= load_sym(api.handle, "xkb_keymap_unref", api.keymap_unref);
        ok &= load_sym(api.handle, "xkb_keymap_mod_get_index",
                       api.keymap_mod_get_index);
        ok &= load_sym(api.handle, "xkb_state_new", api.state_new);
        ok &= load_sym(api.handle, "xkb_state_unref", api.state_unref);
        ok &= load_sym(api.handle, "xkb_state_update_mask",
                       api.state_update_mask);
        ok &= load_sym(api.handle, "xkb_state_key_get_one_sym",
                       api.state_key_get_one_sym);
        ok &= load_sym(api.handle, "xkb_state_key_get_utf8",
                       api.state_key_get_utf8);
        ok &= load_sym(api.handle, "xkb_state_mod_index_is_active",
                       api.state_mod_index_is_active);
        if (!ok) {
            api.handle = nullptr;
            api.context_new = nullptr;
        }
    });
    return api;
}

struct WaylandGlobals {
    uint32_t compositor_name = 0;
    uint32_t compositor_version = 0;
    bool have_compositor = false;
    uint32_t wm_base_name = 0;
    uint32_t wm_base_version = 0;
    bool have_wm_base = false;
    uint32_t seat_name = 0;
    uint32_t seat_version = 0;
    bool have_seat = false;
};

// Listener tables. The arrays carry every slot the host libwayland declares,
// with unused later-version events as no-ops, so a compositor can never index
// past a short listener array.
struct WlRegistryListener {
    void (*global)(void*, void*, uint32_t, const char*, uint32_t);
    void (*global_remove)(void*, void*, uint32_t);
};

struct WlSeatListener {
    void (*capabilities)(void*, void*, uint32_t);
    void (*name)(void*, void*, const char*);
};

struct WlPointerListener {
    void (*enter)(void*, void*, uint32_t, void*, int32_t, int32_t);
    void (*leave)(void*, void*, uint32_t, void*);
    void (*motion)(void*, void*, uint32_t, int32_t, int32_t);
    void (*button)(void*, void*, uint32_t, uint32_t, uint32_t, uint32_t);
    void (*axis)(void*, void*, uint32_t, uint32_t, int32_t);
    void (*frame)(void*, void*);
    void (*axis_source)(void*, void*, uint32_t);
    void (*axis_stop)(void*, void*, uint32_t, uint32_t);
    void (*axis_discrete)(void*, void*, uint32_t, int32_t);
    void (*axis_value120)(void*, void*, uint32_t, int32_t);
    void (*axis_relative_direction)(void*, void*, uint32_t, uint32_t);
};

struct WlKeyboardListener {
    void (*keymap)(void*, void*, uint32_t, int32_t, uint32_t);
    void (*enter)(void*, void*, uint32_t, void*, const WlArray*);
    void (*leave)(void*, void*, uint32_t, void*);
    void (*key)(void*, void*, uint32_t, uint32_t, uint32_t, uint32_t);
    void (*modifiers)(void*, void*, uint32_t, uint32_t, uint32_t, uint32_t,
                      uint32_t);
    void (*repeat_info)(void*, void*, int32_t, int32_t);
};

struct WlTouchListener {
    void (*down)(void*, void*, uint32_t, uint32_t, void*, int32_t, int32_t,
                 int32_t);
    void (*up)(void*, void*, uint32_t, uint32_t, int32_t);
    void (*motion)(void*, void*, uint32_t, int32_t, int32_t, int32_t);
    void (*frame)(void*, void*);
    void (*cancel)(void*, void*);
    void (*shape)(void*, void*, int32_t, int32_t, int32_t);
    void (*orientation)(void*, void*, int32_t, int32_t);
};

struct XdgWmBaseListener {
    void (*ping)(void*, void*, uint32_t);
};

struct XdgSurfaceListener {
    void (*configure)(void*, void*, uint32_t);
};

struct XdgToplevelListener {
    void (*configure)(void*, void*, int32_t, int32_t, const WlArray*);
    void (*close)(void*, void*);
};

int32_t fixed_to_int(int32_t value) {
    return static_cast<int32_t>(
        std::lround(static_cast<double>(value) / 256.0));
}

double fixed_to_double(int32_t value) {
    return static_cast<double>(value) / 256.0;
}

int32_t first_utf8_codepoint(const char* text, int len) {
    if (text == nullptr || len <= 0) {
        return 0;
    }
    const auto* s = reinterpret_cast<const unsigned char*>(text);
    if (s[0] < 0x80) {
        return s[0];
    }
    if ((s[0] & 0xE0) == 0xC0 && len >= 2 && (s[1] & 0xC0) == 0x80) {
        return ((s[0] & 0x1F) << 6) | (s[1] & 0x3F);
    }
    if ((s[0] & 0xF0) == 0xE0 && len >= 3 && (s[1] & 0xC0) == 0x80 &&
        (s[2] & 0xC0) == 0x80) {
        return ((s[0] & 0x0F) << 12) | ((s[1] & 0x3F) << 6) | (s[2] & 0x3F);
    }
    if ((s[0] & 0xF8) == 0xF0 && len >= 4 && (s[1] & 0xC0) == 0x80 &&
        (s[2] & 0xC0) == 0x80 && (s[3] & 0xC0) == 0x80) {
        return ((s[0] & 0x07) << 18) | ((s[1] & 0x3F) << 12) |
               ((s[2] & 0x3F) << 6) | (s[3] & 0x3F);
    }
    return 0;
}

}  // namespace

struct HostWindow::Impl {
    enum class Backend { None, X11, Wayland };
    Backend backend = Backend::None;
    bool display_ok = false;
    bool window_ok = false;
    std::string error;

    void* x_display = nullptr;
    XWindow x_window = 0;
    XAtom wm_protocols = 0;
    XAtom wm_delete_window = 0;

    void* wl_display = nullptr;
    void* wl_registry = nullptr;
    void* wl_compositor = nullptr;
    void* wl_surface = nullptr;
    void* wl_xdg_wm_base = nullptr;
    void* wl_xdg_surface = nullptr;
    void* wl_xdg_toplevel = nullptr;
    void* wl_seat = nullptr;
    void* wl_pointer = nullptr;
    void* wl_keyboard = nullptr;
    void* wl_touch = nullptr;
    void* wl_egl_window = nullptr;
    WaylandGlobals globals;
    uint32_t seat_caps = 0;
    bool configured = false;
    bool in_initial_create = false;
    int32_t pending_width = 0;
    int32_t pending_height = 0;
    int32_t pointer_x = 0;
    int32_t pointer_y = 0;
    std::unordered_map<int32_t, std::pair<int32_t, int32_t>> touch_pos;
    void* xkb_context = nullptr;
    void* xkb_keymap = nullptr;
    void* xkb_state = nullptr;
    uint32_t shift_idx = 0xffffffffu;
    uint32_t ctrl_idx = 0xffffffffu;
    uint32_t alt_idx = 0xffffffffu;
    uint32_t caps_idx = 0xffffffffu;

    int width = 0;
    int height = 0;

    std::mutex queue_mutex;
    std::deque<TonicWindowEvent> queue;

    void push_event(TonicWindowEvent event) {
        constexpr size_t kMaxQueuedEvents = 4096;
        std::lock_guard<std::mutex> lock(queue_mutex);
        if (queue.size() >= kMaxQueuedEvents) {
            queue.pop_front();
        }
        queue.push_back(event);
    }

    void set_error(const char* message) {
        error = message != nullptr ? message : "";
    }

    bool wayland_pump(int timeout_ms);
    bool connect_x11(const char* display_name);
    bool connect_wayland(const char* display_name);
    bool create_x11_window(int w, int h, const char* title);
    bool create_wayland_window(int w, int h, const char* title);
    void disconnect_x11();
    void disconnect_wayland();
    void destroy_x11_window();
    void destroy_wayland_window();
    void sync_wayland_seat_devices();
    void pump_x11_events();
    void handle_x11_event(const unsigned char* buf);
    void apply_wayland_resize(int32_t w, int32_t h);
    void push_pointer_motion(int32_t x, int32_t y);
    void push_button(int32_t android_button, bool press);
    void push_scroll(float hscroll, float vscroll);
    void push_key(bool down, uint64_t keysym, int32_t evdev,
                  int32_t unicode, uint32_t modifiers);
    void push_touch(int32_t phase, int32_t id, int32_t x, int32_t y);
    void push_key_state_workaround(bool down, uint32_t evdev, uint32_t& mods) const;
};

namespace {

void registry_global_cb(void* data, void*, uint32_t name,
                        const char* interface, uint32_t version) {
    auto* globals = static_cast<WaylandGlobals*>(data);
    if (interface == nullptr) {
        return;
    }
    if (std::strcmp(interface, "wl_compositor") == 0) {
        globals->compositor_name = name;
        globals->compositor_version = version;
        globals->have_compositor = true;
    } else if (std::strcmp(interface, "xdg_wm_base") == 0) {
        globals->wm_base_name = name;
        globals->wm_base_version = version;
        globals->have_wm_base = true;
    } else if (std::strcmp(interface, "wl_seat") == 0) {
        globals->seat_name = name;
        globals->seat_version = version;
        globals->have_seat = true;
    }
}

void registry_global_remove_cb(void*, void*, uint32_t) {}

const WlRegistryListener kRegistryListener = {
    registry_global_cb,
    registry_global_remove_cb,
};

void seat_capabilities_cb(void* data, void*, uint32_t caps) {
    auto* impl = static_cast<HostWindow::Impl*>(data);
    impl->seat_caps = caps;
    impl->sync_wayland_seat_devices();
}

void seat_name_cb(void*, void*, const char*) {}

const WlSeatListener kSeatListener = {
    seat_capabilities_cb,
    seat_name_cb,
};

void pointer_enter_cb(void* data, void*, uint32_t, void* surface,
                      int32_t sx, int32_t sy) {
    auto* impl = static_cast<HostWindow::Impl*>(data);
    if (surface != impl->wl_surface) {
        return;
    }
    impl->pointer_x = fixed_to_int(sx);
    impl->pointer_y = fixed_to_int(sy);
    impl->push_pointer_motion(impl->pointer_x, impl->pointer_y);
}

void pointer_leave_cb(void*, void*, uint32_t, void*) {}

void pointer_motion_cb(void* data, void*, uint32_t, int32_t sx, int32_t sy) {
    auto* impl = static_cast<HostWindow::Impl*>(data);
    impl->pointer_x = fixed_to_int(sx);
    impl->pointer_y = fixed_to_int(sy);
    impl->push_pointer_motion(impl->pointer_x, impl->pointer_y);
}

void pointer_button_cb(void* data, void*, uint32_t, uint32_t,
                       uint32_t button, uint32_t state) {
    auto* impl = static_cast<HostWindow::Impl*>(data);
    int32_t android = 0;
    switch (button) {
        case 0x110: android = 1; break;  // BTN_LEFT
        case 0x111: android = 2; break;  // BTN_RIGHT
        case 0x112: android = 4; break;  // BTN_MIDDLE
        case 0x113: android = 8; break;  // BTN_SIDE
        case 0x114: android = 16; break; // BTN_EXTRA
        default: return;
    }
    impl->push_button(android, state == 1);
}

void pointer_axis_cb(void* data, void*, uint32_t, uint32_t axis, int32_t value) {
    auto* impl = static_cast<HostWindow::Impl*>(data);
    const double notches = fixed_to_double(value) / 10.0;
    if (axis == 0) {
        impl->push_scroll(0.0f, static_cast<float>(-notches));
    } else if (axis == 1) {
        impl->push_scroll(static_cast<float>(notches), 0.0f);
    }
}

void pointer_frame_cb(void*, void*) {}
void pointer_axis_source_cb(void*, void*, uint32_t) {}
void pointer_axis_stop_cb(void*, void*, uint32_t, uint32_t) {}
void pointer_axis_discrete_cb(void*, void*, uint32_t, int32_t) {}
void pointer_axis_value120_cb(void*, void*, uint32_t, int32_t) {}
void pointer_axis_relative_direction_cb(void*, void*, uint32_t, uint32_t) {}

const WlPointerListener kPointerListener = {
    pointer_enter_cb,
    pointer_leave_cb,
    pointer_motion_cb,
    pointer_button_cb,
    pointer_axis_cb,
    pointer_frame_cb,
    pointer_axis_source_cb,
    pointer_axis_stop_cb,
    pointer_axis_discrete_cb,
    pointer_axis_value120_cb,
    pointer_axis_relative_direction_cb,
};

void keyboard_keymap_cb(void* data, void*, uint32_t format, int32_t fd,
                        uint32_t size) {
    auto* impl = static_cast<HostWindow::Impl*>(data);
    const XkbApi& xkb = xkb_api();
    if (format != 1 || xkb.context_new == nullptr || size == 0) {
        ::close(fd);
        return;
    }
    void* map = ::mmap(nullptr, size, PROT_READ, MAP_PRIVATE, fd, 0);
    ::close(fd);
    if (map == MAP_FAILED) {
        return;
    }
    const size_t map_size = static_cast<size_t>(size);
    const char* map_text = static_cast<const char*>(map);
    const size_t map_len = ::strnlen(map_text, map_size);
    std::string keymap_text(map_text, map_len);
    ::munmap(map, map_size);
    void* context = xkb.context_new(0);
    void* keymap = nullptr;
    if (context != nullptr) {
        keymap = xkb.keymap_new_from_string(context, keymap_text.c_str(), 1, 0);
    }
    if (context == nullptr || keymap == nullptr) {
        if (keymap != nullptr) {
            xkb.keymap_unref(keymap);
        }
        if (context != nullptr) {
            xkb.context_unref(context);
        }
        return;
    }
    void* state = xkb.state_new(keymap);
    if (state == nullptr) {
        xkb.keymap_unref(keymap);
        xkb.context_unref(context);
        return;
    }
    if (impl->xkb_state != nullptr) {
        xkb.state_unref(impl->xkb_state);
    }
    if (impl->xkb_keymap != nullptr) {
        xkb.keymap_unref(impl->xkb_keymap);
    }
    if (impl->xkb_context != nullptr) {
        xkb.context_unref(impl->xkb_context);
    }
    impl->xkb_context = context;
    impl->xkb_keymap = keymap;
    impl->xkb_state = state;
    impl->shift_idx = xkb.keymap_mod_get_index(keymap, "Shift");
    impl->ctrl_idx = xkb.keymap_mod_get_index(keymap, "Control");
    impl->alt_idx = xkb.keymap_mod_get_index(keymap, "Mod1");
    impl->caps_idx = xkb.keymap_mod_get_index(keymap, "Lock");
}

void keyboard_enter_cb(void*, void*, uint32_t, void*, const WlArray*) {}
void keyboard_leave_cb(void*, void*, uint32_t, void*) {}

void keyboard_key_cb(void* data, void*, uint32_t, uint32_t, uint32_t key,
                     uint32_t state) {
    auto* impl = static_cast<HostWindow::Impl*>(data);
    const XkbApi& xkb = xkb_api();
    uint64_t keysym = 0;
    int32_t unicode = 0;
    uint32_t mods = 0;
    if (impl->xkb_state != nullptr && xkb.state_key_get_one_sym != nullptr) {
        const uint32_t xkb_code = key + 8;
        keysym = xkb.state_key_get_one_sym(impl->xkb_state, xkb_code);
        char text[8] = {};
        int n = 0;
        if (xkb.state_key_get_utf8 != nullptr) {
            n = xkb.state_key_get_utf8(impl->xkb_state, xkb_code, text,
                                       sizeof(text));
        }
        unicode = first_utf8_codepoint(text, n);
        auto active = [&](uint32_t idx) {
            return idx != 0xffffffffu &&
                   xkb.state_mod_index_is_active(impl->xkb_state, idx,
                                                 1u << 3) == 1;
        };
        if (active(impl->shift_idx)) mods |= TONIC_MOD_SHIFT;
        if (active(impl->ctrl_idx)) mods |= TONIC_MOD_CTRL;
        if (active(impl->alt_idx)) mods |= TONIC_MOD_ALT;
        if (active(impl->caps_idx)) mods |= TONIC_MOD_CAPS;
    }
    const bool down = state == 1;
    impl->push_key_state_workaround(down, key, mods);
    impl->push_key(down, keysym, static_cast<int32_t>(key), unicode, mods);
}

void keyboard_modifiers_cb(void* data, void*, uint32_t, uint32_t depressed,
                           uint32_t latched, uint32_t locked, uint32_t group) {
    auto* impl = static_cast<HostWindow::Impl*>(data);
    const XkbApi& xkb = xkb_api();
    if (impl->xkb_state != nullptr && xkb.state_update_mask != nullptr) {
        xkb.state_update_mask(impl->xkb_state, depressed, latched, locked, 0, 0,
                              group);
    }
}

void keyboard_repeat_info_cb(void*, void*, int32_t, int32_t) {}

const WlKeyboardListener kKeyboardListener = {
    keyboard_keymap_cb,
    keyboard_enter_cb,
    keyboard_leave_cb,
    keyboard_key_cb,
    keyboard_modifiers_cb,
    keyboard_repeat_info_cb,
};

void touch_down_cb(void* data, void*, uint32_t, uint32_t,
                   void* surface, int32_t id, int32_t sx, int32_t sy) {
    auto* impl = static_cast<HostWindow::Impl*>(data);
    if (surface != impl->wl_surface) {
        return;
    }
    const int32_t x = fixed_to_int(sx);
    const int32_t y = fixed_to_int(sy);
    impl->touch_pos[id] = {x, y};
    impl->push_touch(TONIC_TOUCH_DOWN, static_cast<int32_t>(id), x, y);
}

void touch_up_cb(void* data, void*, uint32_t, uint32_t, int32_t id) {
    auto* impl = static_cast<HostWindow::Impl*>(data);
    int32_t x = 0;
    int32_t y = 0;
    auto it = impl->touch_pos.find(id);
    if (it != impl->touch_pos.end()) {
        x = it->second.first;
        y = it->second.second;
        impl->touch_pos.erase(it);
    }
    impl->push_touch(TONIC_TOUCH_UP, static_cast<int32_t>(id), x, y);
}

void touch_motion_cb(void* data, void*, uint32_t, int32_t id,
                     int32_t sx, int32_t sy) {
    auto* impl = static_cast<HostWindow::Impl*>(data);
    const int32_t x = fixed_to_int(sx);
    const int32_t y = fixed_to_int(sy);
    impl->touch_pos[id] = {x, y};
    impl->push_touch(TONIC_TOUCH_MOTION, id, x, y);
}

void touch_frame_cb(void*, void*) {}

void touch_cancel_cb(void* data, void*) {
    auto* impl = static_cast<HostWindow::Impl*>(data);
    for (const auto& entry : impl->touch_pos) {
        impl->push_touch(TONIC_TOUCH_CANCEL, entry.first, entry.second.first,
                         entry.second.second);
    }
    impl->touch_pos.clear();
}

void touch_shape_cb(void*, void*, int32_t, int32_t, int32_t) {}
void touch_orientation_cb(void*, void*, int32_t, int32_t) {}

const WlTouchListener kTouchListener = {
    touch_down_cb,
    touch_up_cb,
    touch_motion_cb,
    touch_frame_cb,
    touch_cancel_cb,
    touch_shape_cb,
    touch_orientation_cb,
};

void xdg_wm_base_ping_cb(void* data, void*, uint32_t serial) {
    auto* impl = static_cast<HostWindow::Impl*>(data);
    const WaylandApi& wl = wayland_api();
    if (impl->wl_xdg_wm_base != nullptr && wl.marshal_flags != nullptr) {
        wl.marshal_flags(impl->wl_xdg_wm_base, 3, nullptr, 1, 0, serial);
    }
}

const XdgWmBaseListener kXdgWmBaseListener = {xdg_wm_base_ping_cb};

void xdg_surface_configure_cb(void* data, void*, uint32_t serial) {
    auto* impl = static_cast<HostWindow::Impl*>(data);
    const WaylandApi& wl = wayland_api();
    if (impl->wl_xdg_surface != nullptr && wl.marshal_flags != nullptr) {
        wl.marshal_flags(impl->wl_xdg_surface, 4, nullptr, 1, 0, serial);
    }
    impl->configured = true;
    if (!impl->in_initial_create && impl->pending_width > 0 &&
        impl->pending_height > 0) {
        impl->apply_wayland_resize(impl->pending_width, impl->pending_height);
    }
}

const XdgSurfaceListener kXdgSurfaceListener = {xdg_surface_configure_cb};

void xdg_toplevel_configure_cb(void* data, void*, int32_t width, int32_t height,
                               const WlArray*) {
    auto* impl = static_cast<HostWindow::Impl*>(data);
    if (width > 0 && height > 0) {
        impl->pending_width = width;
        impl->pending_height = height;
    }
}

void xdg_toplevel_close_cb(void* data, void*) {
    auto* impl = static_cast<HostWindow::Impl*>(data);
    TonicWindowEvent ev{};
    ev.type = TONIC_WINDOW_EVENT_CLOSE;
    impl->push_event(ev);
}

const XdgToplevelListener kXdgToplevelListener = {
    xdg_toplevel_configure_cb,
    xdg_toplevel_close_cb,
};

}  // namespace

void HostWindow::Impl::push_pointer_motion(int32_t x, int32_t y) {
    TonicWindowEvent ev{};
    ev.type = TONIC_WINDOW_EVENT_MOTION;
    ev.x = x;
    ev.y = y;
    push_event(ev);
}

void HostWindow::Impl::push_button(int32_t android_button, bool press) {
    TonicWindowEvent ev{};
    ev.type = TONIC_WINDOW_EVENT_BUTTON;
    ev.action = press ? 1 : 0;
    ev.x = pointer_x;
    ev.y = pointer_y;
    ev.button = android_button;
    push_event(ev);
}

void HostWindow::Impl::push_scroll(float hscroll, float vscroll) {
    TonicWindowEvent ev{};
    ev.type = TONIC_WINDOW_EVENT_SCROLL;
    ev.x = pointer_x;
    ev.y = pointer_y;
    ev.scroll_h = hscroll;
    ev.scroll_v = vscroll;
    push_event(ev);
}

void HostWindow::Impl::push_key(bool down, uint64_t keysym, int32_t evdev,
                                int32_t unicode, uint32_t modifiers) {
    TonicWindowEvent ev{};
    ev.type = TONIC_WINDOW_EVENT_KEY;
    ev.action = down ? 1 : 0;
    ev.keysym = keysym;
    ev.evdev = evdev;
    ev.unicode = unicode;
    ev.modifiers = modifiers;
    push_event(ev);
}

void HostWindow::Impl::push_touch(int32_t phase, int32_t id,
                                  int32_t x, int32_t y) {
    TonicWindowEvent ev{};
    ev.type = TONIC_WINDOW_EVENT_TOUCH;
    ev.action = phase;
    ev.touch_id = id;
    ev.x = x;
    ev.y = y;
    push_event(ev);
}

void HostWindow::Impl::push_key_state_workaround(bool down, uint32_t evdev,
                                                 uint32_t& mods) const {
    // Wayland sends key before the modifiers event for the same keystroke, so
    // a modifier key's own event otherwise reports the mask from before itself.
    uint32_t self_bit = 0;
    switch (evdev) {
        case 42:
        case 54: self_bit = TONIC_MOD_SHIFT; break;
        case 29:
        case 97: self_bit = TONIC_MOD_CTRL; break;
        case 56:
        case 100: self_bit = TONIC_MOD_ALT; break;
        default: break;
    }
    if (self_bit != 0) {
        if (down) {
            mods |= self_bit;
        } else {
            mods &= ~self_bit;
        }
    }
}

bool HostWindow::Impl::wayland_pump(int timeout_ms) {
    if (wl_display == nullptr) {
        return false;
    }
    const WaylandApi& wl = wayland_api();
    int guard = 0;
    while (wl.display_prepare_read(wl_display) != 0) {
        if (wl.display_dispatch_pending(wl_display) < 0) {
            return false;
        }
        if (++guard > 16) {
            return false;
        }
    }
    if (wl.display_flush(wl_display) < 0) {
        wl.display_cancel_read(wl_display);
        return false;
    }
    pollfd pfd{};
    pfd.fd = wl.display_get_fd(wl_display);
    pfd.events = POLLIN;
    const int ready = ::poll(&pfd, 1, timeout_ms);
    if (ready > 0 && (pfd.revents & (POLLIN | POLLERR | POLLHUP)) != 0) {
        if (wl.display_read_events(wl_display) < 0) {
            return false;
        }
    } else {
        wl.display_cancel_read(wl_display);
    }
    return wl.display_dispatch_pending(wl_display) >= 0;
}

bool HostWindow::Impl::connect_x11(const char* display_name) {
    const XlibApi& x = xlib_api();
    if (x.open_display == nullptr) {
        set_error("libX11.so.6 is not available");
        return false;
    }
    x_display = x.open_display(display_name);
    if (x_display == nullptr) {
        set_error("XOpenDisplay failed (is DISPLAY reachable?)");
        return false;
    }
    if (x.set_detectable_autorepeat != nullptr) {
        int supported = 0;
        x.set_detectable_autorepeat(x_display, 1, &supported);
    }
    backend = Backend::X11;
    display_ok = true;
    return true;
}

bool HostWindow::Impl::connect_wayland(const char* display_name) {
    const WaylandApi& wl = wayland_api();
    if (wl.display_connect == nullptr) {
        set_error("libwayland-client.so.0 is not available");
        return false;
    }
    globals = WaylandGlobals{};
    seat_caps = 0;
    configured = false;
    pending_width = 0;
    pending_height = 0;
    wl_display = wl.display_connect(display_name);
    if (wl_display == nullptr) {
        set_error("wl_display_connect failed (is WAYLAND_DISPLAY reachable?)");
        return false;
    }
    auto bind = [&](uint32_t name, uint32_t version, const WlInterface* iface,
                    const char* iface_name, uint32_t target_version) {
        const uint32_t v = std::min(version, target_version);
        return wl.marshal_flags(wl_registry, 0, iface, v, 0, name, iface_name,
                                v, static_cast<void*>(nullptr));
    };
    wl_registry = wl.marshal_flags(wl_display, 1, wl.registry_interface, 1, 0,
                                   static_cast<void*>(nullptr));
    if (wl_registry == nullptr) {
        set_error("wl_display_get_registry failed");
        disconnect_wayland();
        return false;
    }
    wl.proxy_add_listener(wl_registry, &kRegistryListener, &globals);
    if (wl.display_roundtrip(wl_display) < 0 || !globals.have_compositor ||
        !globals.have_wm_base) {
        set_error("Wayland compositor lacks wl_compositor or xdg_wm_base");
        disconnect_wayland();
        return false;
    }
    wl_compositor = bind(globals.compositor_name, globals.compositor_version,
                         wl.compositor_interface, "wl_compositor", 1);
    wl_xdg_wm_base = bind(globals.wm_base_name, globals.wm_base_version,
                          &kXdgWmBaseInterface, "xdg_wm_base", 1);
    if (wl_compositor == nullptr || wl_xdg_wm_base == nullptr) {
        set_error("binding Wayland compositor/xdg_wm_base failed");
        disconnect_wayland();
        return false;
    }
    wl.proxy_add_listener(wl_xdg_wm_base, &kXdgWmBaseListener, this);
    if (globals.have_seat) {
        wl_seat = bind(globals.seat_name, globals.seat_version,
                       wl.seat_interface, "wl_seat", 1);
        if (wl_seat != nullptr) {
            wl.proxy_add_listener(wl_seat, &kSeatListener, this);
        }
    }
    if (wl.display_roundtrip(wl_display) < 0) {
        set_error("Wayland roundtrip failed after binding globals");
        disconnect_wayland();
        return false;
    }
    sync_wayland_seat_devices();
    backend = Backend::Wayland;
    display_ok = true;
    return true;
}

bool HostWindow::Impl::create_x11_window(int w, int h, const char* title) {
    const XlibApi& x = xlib_api();
    if (!display_ok || x_display == nullptr) {
        set_error("no X11 display connected");
        return false;
    }
    if (x_window != 0) {
        return true;
    }
    const XWindow root = x.default_root_window(x_display);
    const XWindow window = x.create_simple_window(
        x_display, root, 0, 0, static_cast<unsigned int>(w),
        static_cast<unsigned int>(h), 0, 0, 0);
    if (window == 0) {
        set_error("XCreateSimpleWindow failed");
        return false;
    }
    x.store_name(x_display, window, title != nullptr ? title : "Tonic");
    wm_protocols = x.intern_atom(x_display, "WM_PROTOCOLS", 0);
    wm_delete_window = x.intern_atom(x_display, "WM_DELETE_WINDOW", 0);
    if (wm_protocols != 0 && wm_delete_window != 0) {
        XAtom proto = wm_delete_window;
        x.set_wm_protocols(x_display, window, &proto, 1);
    }
    constexpr long kInputMask = 0x1L | 0x2L | 0x4L | 0x8L | 0x40L | 0x8000L |
                                0x20000L | 0x200000L;
    x.select_input(x_display, window, kInputMask);
    x.map_window(x_display, window);
    x.sync(x_display, 0);
    x_window = window;
    width = w;
    height = h;
    window_ok = true;
    return true;
}

bool HostWindow::Impl::create_wayland_window(int w, int h, const char* title) {
    const WaylandApi& wl = wayland_api();
    const WaylandEglApi& wl_egl = wayland_egl_api();
    if (!display_ok || wl_display == nullptr) {
        set_error("no Wayland display connected");
        return false;
    }
    if (wl_egl_window != nullptr) {
        return true;
    }
    if (wl_egl.create == nullptr) {
        set_error("libwayland-egl.so.1 is not available");
        return false;
    }
    wl_surface = wl.marshal_flags(wl_compositor, 0, wl.surface_interface, 1, 0,
                                  static_cast<void*>(nullptr));
    if (wl_surface == nullptr) {
        set_error("wl_compositor.create_surface failed");
        destroy_wayland_window();
        return false;
    }
    wl_xdg_surface = wl.marshal_flags(wl_xdg_wm_base, 2,
                                      &kXdgSurfaceInterface, 1, 0,
                                      static_cast<void*>(nullptr), wl_surface);
    if (wl_xdg_surface == nullptr) {
        set_error("xdg_wm_base.get_xdg_surface failed");
        destroy_wayland_window();
        return false;
    }
    wl.proxy_add_listener(wl_xdg_surface, &kXdgSurfaceListener, this);
    wl_xdg_toplevel = wl.marshal_flags(wl_xdg_surface, 1,
                                       &kXdgToplevelInterface, 1, 0,
                                       static_cast<void*>(nullptr));
    if (wl_xdg_toplevel == nullptr) {
        set_error("xdg_surface.get_toplevel failed");
        destroy_wayland_window();
        return false;
    }
    wl.proxy_add_listener(wl_xdg_toplevel, &kXdgToplevelListener, this);
    const char* window_title = title != nullptr ? title : "Tonic";
    wl.marshal_flags(wl_xdg_toplevel, 2, nullptr, 1, 0, window_title);
    wl.marshal_flags(wl_xdg_toplevel, 3, nullptr, 1, 0, "tonic");
    wl.marshal_flags(wl_surface, 6, nullptr, 1, 0);
    if (wl.display_flush(wl_display) < 0) {
        set_error("Wayland flush failed while creating window");
        destroy_wayland_window();
        return false;
    }
    width = w;
    height = h;
    pending_width = 0;
    pending_height = 0;
    configured = false;
    in_initial_create = true;
    const auto deadline =
        std::chrono::steady_clock::now() + std::chrono::seconds(2);
    while (!configured &&
           std::chrono::steady_clock::now() < deadline) {
        if (!wayland_pump(100)) {
            set_error("Wayland display error waiting for xdg_surface.configure");
            in_initial_create = false;
            destroy_wayland_window();
            return false;
        }
    }
    in_initial_create = false;
    if (!configured) {
        set_error("timed out waiting for Wayland xdg_surface.configure");
        destroy_wayland_window();
        return false;
    }
    if (pending_width > 0 && pending_height > 0) {
        width = pending_width;
        height = pending_height;
    }
    wl_egl_window = wl_egl.create(wl_surface, width, height);
    if (wl_egl_window == nullptr) {
        set_error("wl_egl_window_create failed");
        destroy_wayland_window();
        return false;
    }
    window_ok = true;
    return true;
}

void HostWindow::Impl::apply_wayland_resize(int32_t w, int32_t h) {
    if (wl_egl_window == nullptr || w <= 0 || h <= 0) {
        return;
    }
    if (w == width && h == height) {
        return;
    }
    const WaylandEglApi& wl_egl = wayland_egl_api();
    if (wl_egl.resize != nullptr) {
        wl_egl.resize(wl_egl_window, w, h, 0, 0);
    }
    width = w;
    height = h;
    TonicWindowEvent ev{};
    ev.type = TONIC_WINDOW_EVENT_RESIZE;
    ev.width = w;
    ev.height = h;
    push_event(ev);
}

void HostWindow::Impl::destroy_x11_window() {
    if (x_display != nullptr && x_window != 0) {
        const XlibApi& x = xlib_api();
        if (x.destroy_window != nullptr) {
            x.destroy_window(x_display, x_window);
        }
        if (x.sync != nullptr) {
            x.sync(x_display, 0);
        }
    }
    x_window = 0;
    window_ok = false;
}

void HostWindow::Impl::destroy_wayland_window() {
    const WaylandEglApi& wl_egl = wayland_egl_api();
    if (wl_egl_window != nullptr && wl_egl.destroy != nullptr) {
        wl_egl.destroy(wl_egl_window);
    }
    wl_egl_window = nullptr;
    const WaylandApi& wl = wayland_api();
    auto destroy_request = [&](void*& proxy) {
        if (proxy == nullptr) {
            return;
        }
        if (wl.marshal_flags != nullptr) {
            wl.marshal_flags(proxy, 0, nullptr, 1, kWlMarshalFlagDestroy);
        } else if (wl.proxy_destroy != nullptr) {
            wl.proxy_destroy(proxy);
        }
        proxy = nullptr;
    };
    destroy_request(wl_xdg_toplevel);
    destroy_request(wl_xdg_surface);
    destroy_request(wl_surface);
    if (wl_display != nullptr && wl.display_flush != nullptr) {
        (void)wl.display_flush(wl_display);
    }
    configured = false;
    in_initial_create = false;
    pending_width = 0;
    pending_height = 0;
    touch_pos.clear();
    window_ok = false;
}

void HostWindow::Impl::disconnect_x11() {
    destroy_x11_window();
    if (x_display != nullptr) {
        const XlibApi& x = xlib_api();
        if (x.close_display != nullptr) {
            x.close_display(x_display);
        }
    }
    x_display = nullptr;
    display_ok = false;
    if (backend == Backend::X11) {
        backend = Backend::None;
    }
}

void HostWindow::Impl::disconnect_wayland() {
    destroy_wayland_window();
    const XkbApi& xkb = xkb_api();
    if (xkb_state != nullptr && xkb.state_unref != nullptr) {
        xkb.state_unref(xkb_state);
    }
    if (xkb_keymap != nullptr && xkb.keymap_unref != nullptr) {
        xkb.keymap_unref(xkb_keymap);
    }
    if (xkb_context != nullptr && xkb.context_unref != nullptr) {
        xkb.context_unref(xkb_context);
    }
    xkb_state = nullptr;
    xkb_keymap = nullptr;
    xkb_context = nullptr;
    const WaylandApi& wl = wayland_api();
    auto destroy_proxy = [&](void*& proxy) {
        if (proxy != nullptr && wl.proxy_destroy != nullptr) {
            wl.proxy_destroy(proxy);
        }
        proxy = nullptr;
    };
    destroy_proxy(wl_pointer);
    destroy_proxy(wl_keyboard);
    destroy_proxy(wl_touch);
    destroy_proxy(wl_seat);
    if (wl_xdg_wm_base != nullptr) {
        if (wl.marshal_flags != nullptr) {
            wl.marshal_flags(wl_xdg_wm_base, 0, nullptr, 1,
                             kWlMarshalFlagDestroy);
        } else if (wl.proxy_destroy != nullptr) {
            wl.proxy_destroy(wl_xdg_wm_base);
        }
        wl_xdg_wm_base = nullptr;
    }
    destroy_proxy(wl_compositor);
    destroy_proxy(wl_registry);
    if (wl_display != nullptr && wl.display_disconnect != nullptr) {
        wl.display_disconnect(wl_display);
    }
    wl_display = nullptr;
    wl_surface = nullptr;
    wl_xdg_surface = nullptr;
    wl_xdg_toplevel = nullptr;
    touch_pos.clear();
    globals = WaylandGlobals{};
    seat_caps = 0;
    display_ok = false;
    if (backend == Backend::Wayland) {
        backend = Backend::None;
    }
}

void HostWindow::Impl::sync_wayland_seat_devices() {
    const WaylandApi& wl = wayland_api();
    if (wl_seat == nullptr || wl.marshal_flags == nullptr) {
        return;
    }
    auto destroy_proxy = [&](void*& proxy) {
        if (proxy != nullptr && wl.proxy_destroy != nullptr) {
            wl.proxy_destroy(proxy);
        }
        proxy = nullptr;
    };
    auto sync_device = [&](uint32_t cap, uint32_t opcode,
                           const WlInterface* iface, const void* listener,
                           void*& proxy) {
        if ((seat_caps & cap) == 0) {
            destroy_proxy(proxy);
            return;
        }
        if (proxy != nullptr) {
            return;
        }
        void* created = wl.marshal_flags(
            wl_seat, opcode, iface, 1, 0, static_cast<void*>(nullptr));
        if (created != nullptr) {
            if (wl.proxy_add_listener != nullptr) {
                wl.proxy_add_listener(created, listener, this);
            }
            proxy = created;
        }
    };
    sync_device(1u, 0, wl.pointer_interface, &kPointerListener, wl_pointer);
    sync_device(2u, 1, wl.keyboard_interface, &kKeyboardListener, wl_keyboard);
    sync_device(4u, 2, wl.touch_interface, &kTouchListener, wl_touch);
    if (wl_touch == nullptr) {
        touch_pos.clear();
    }
}

void HostWindow::Impl::handle_x11_event(const unsigned char* buf) {
    int type = 0;
    std::memcpy(&type, buf, sizeof(type));
    switch (type) {
        case 4:  // ButtonPress
        case 5:  // ButtonRelease
        {
            const auto* ev = reinterpret_cast<const XButtonEvent*>(buf);
            const bool press = type == 4;
            const unsigned int button = ev->button;
            if (button >= 4 && button <= 7) {
                if (press) {
                    if (button == 4) push_scroll(0.0f, 1.0f);
                    else if (button == 5) push_scroll(0.0f, -1.0f);
                    else if (button == 6) push_scroll(-1.0f, 0.0f);
                    else if (button == 7) push_scroll(1.0f, 0.0f);
                }
                return;
            }
            int32_t android = 0;
            switch (button) {
                case 1: android = 1; break;
                case 2: android = 4; break;
                case 3: android = 2; break;
                case 8: android = 8; break;
                case 9: android = 16; break;
                default: return;
            }
            pointer_x = ev->x;
            pointer_y = ev->y;
            push_button(android, press);
            return;
        }
        case 6:  // MotionNotify
        {
            const auto* ev = reinterpret_cast<const XMotionEvent*>(buf);
            pointer_x = ev->x;
            pointer_y = ev->y;
            push_pointer_motion(pointer_x, pointer_y);
            return;
        }
        case 2:  // KeyPress
        case 3:  // KeyRelease
        {
            const auto* ev = reinterpret_cast<const XKeyEvent*>(buf);
            const XlibApi& x = xlib_api();
            char text[8] = {};
            unsigned long keysym = 0;
            int n = 0;
            if (x.lookup_string != nullptr) {
                n = x.lookup_string(const_cast<XKeyEvent*>(ev), text,
                                    sizeof(text), &keysym, nullptr);
            }
            uint32_t mods = 0;
            if ((ev->state & 0x1u) != 0) mods |= TONIC_MOD_SHIFT;
            if ((ev->state & 0x2u) != 0) mods |= TONIC_MOD_CAPS;
            if ((ev->state & 0x4u) != 0) mods |= TONIC_MOD_CTRL;
            if ((ev->state & 0x8u) != 0) mods |= TONIC_MOD_ALT;
            const int32_t evdev =
                ev->keycode >= 8 ? static_cast<int32_t>(ev->keycode) - 8 : 0;
            const int32_t unicode =
                type == 2 && n == 1
                    ? static_cast<int32_t>(
                          static_cast<unsigned char>(text[0]))
                    : 0;
            push_key(type == 2, keysym, evdev, unicode, mods);
            return;
        }
        case 12:  // Expose
        {
            const auto* ev = reinterpret_cast<const XExposeEvent*>(buf);
            if (ev->count == 0) {
                TonicWindowEvent out{};
                out.type = TONIC_WINDOW_EVENT_REDRAW;
                push_event(out);
            }
            return;
        }
        case 22:  // ConfigureNotify
        {
            const auto* ev = reinterpret_cast<const XConfigureEvent*>(buf);
            if (ev->width > 0 && ev->height > 0 &&
                (ev->width != width || ev->height != height)) {
                width = ev->width;
                height = ev->height;
                TonicWindowEvent out{};
                out.type = TONIC_WINDOW_EVENT_RESIZE;
                out.width = ev->width;
                out.height = ev->height;
                push_event(out);
            }
            return;
        }
        case 33:  // ClientMessage
        {
            const auto* ev = reinterpret_cast<const XClientMessageEvent*>(buf);
            if (ev->message_type == wm_protocols &&
                static_cast<unsigned long>(ev->data[0]) == wm_delete_window) {
                TonicWindowEvent out{};
                out.type = TONIC_WINDOW_EVENT_CLOSE;
                push_event(out);
            }
            return;
        }
        default:
            return;
    }
}

void HostWindow::Impl::pump_x11_events() {
    const XlibApi& x = xlib_api();
    if (!display_ok || x_display == nullptr || x.pending == nullptr ||
        x.next_event == nullptr) {
        return;
    }
    // Render-thread-only: pump_events() is called from the swap path.
    constexpr int kMaxEventsPerPump = 256;
    for (int i = 0; i < kMaxEventsPerPump; ++i) {
        if (x.pending(x_display) <= 0) {
            break;
        }
        alignas(8) unsigned char buf[256] = {};
        x.next_event(x_display, buf);
        handle_x11_event(buf);
    }
}

HostWindow::HostWindow() : impl_(new Impl()) {}
HostWindow::~HostWindow() {
    disconnect();
    delete impl_;
}

bool HostWindow::connect_display(const char* wayland_name,
                                 const char* x11_name) {
    if (impl_->display_ok) {
        return true;
    }
    const bool have_wayland = wayland_name != nullptr && wayland_name[0] != '\0';
    const bool have_x11 = x11_name != nullptr && x11_name[0] != '\0';
    if (have_wayland && impl_->connect_wayland(wayland_name)) {
        return true;
    }
    if (have_x11 && impl_->connect_x11(x11_name)) {
        return true;
    }
    if (impl_->error.empty()) {
        impl_->set_error("no usable DISPLAY/WAYLAND_DISPLAY for a cpu-render window");
    }
    return false;
}

void HostWindow::disconnect() {
    if (impl_->backend == Impl::Backend::Wayland) {
        impl_->disconnect_wayland();
    } else if (impl_->backend == Impl::Backend::X11) {
        impl_->disconnect_x11();
    } else {
        impl_->destroy_x11_window();
        impl_->destroy_wayland_window();
        impl_->display_ok = false;
    }
    std::lock_guard<std::mutex> lock(impl_->queue_mutex);
    impl_->queue.clear();
}

bool HostWindow::create_window(int width, int height, const char* title) {
    if (!impl_->display_ok) {
        return false;
    }
    if (impl_->backend == Impl::Backend::X11) {
        return impl_->create_x11_window(width, height, title);
    }
    if (impl_->backend == Impl::Backend::Wayland) {
        return impl_->create_wayland_window(width, height, title);
    }
    return false;
}

void HostWindow::destroy_window() {
    impl_->destroy_x11_window();
    impl_->destroy_wayland_window();
}

bool HostWindow::display_connected() const { return impl_->display_ok; }
bool HostWindow::has_window() const { return impl_->window_ok; }

int HostWindow::backend() const {
    switch (impl_->backend) {
        case Impl::Backend::X11: return TONIC_WINDOW_BACKEND_X11;
        case Impl::Backend::Wayland: return TONIC_WINDOW_BACKEND_WAYLAND;
        default: return TONIC_WINDOW_BACKEND_NONE;
    }
}

uint32_t HostWindow::egl_platform() const {
    switch (impl_->backend) {
        case Impl::Backend::X11: return kEglPlatformX11Ext;
        case Impl::Backend::Wayland: return kEglPlatformWaylandKhr;
        default: return 0;
    }
}

void* HostWindow::egl_native_display() const {
    if (impl_->backend == Impl::Backend::X11) {
        return impl_->x_display;
    }
    if (impl_->backend == Impl::Backend::Wayland) {
        return impl_->wl_display;
    }
    return nullptr;
}

void* HostWindow::egl_native_window() const {
    if (!impl_->window_ok) {
        return nullptr;
    }
    if (impl_->backend == Impl::Backend::X11) {
        return reinterpret_cast<void*>(
            static_cast<uintptr_t>(impl_->x_window));
    }
    if (impl_->backend == Impl::Backend::Wayland) {
        return impl_->wl_egl_window;
    }
    return nullptr;
}

int HostWindow::width() const { return impl_->width; }
int HostWindow::height() const { return impl_->height; }

unsigned long HostWindow::x11_window_id() const {
    return impl_->backend == Impl::Backend::X11 ? impl_->x_window : 0;
}

void HostWindow::pump_events() {
    if (!impl_->display_ok || !impl_->window_ok) {
        return;
    }
    if (impl_->backend == Impl::Backend::X11) {
        impl_->pump_x11_events();
    } else if (impl_->backend == Impl::Backend::Wayland) {
        if (!impl_->wayland_pump(0)) {
            impl_->set_error("Wayland display dispatch error");
        }
    }
}

int HostWindow::poll_event(TonicWindowEvent* out) {
    if (out == nullptr) {
        return 0;
    }
    std::lock_guard<std::mutex> lock(impl_->queue_mutex);
    if (impl_->queue.empty()) {
        return 0;
    }
    *out = impl_->queue.front();
    impl_->queue.pop_front();
    return 1;
}

const char* HostWindow::last_error() const { return impl_->error.c_str(); }

}  // namespace tonic_window
