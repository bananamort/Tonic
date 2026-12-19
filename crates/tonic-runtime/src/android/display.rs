//! Forwards host window events queued by the native EGL shim into the shared
//! Android input plumbing in [`super::input`].
//!
//! The native shim owns the X11/Wayland connection on the render thread and
//! queues pointer, touch, scroll, keyboard, resize, close and redraw events.
//! This module drains that queue from the engine's ALooper thread (never
//! blocking) and translates each event through the same `android::input`
//! functions the headless synthetic paths use.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;
use tonic_linker_sys::headless::{
    self, TonicWindowEvent, MOD_ALT, MOD_CAPS, MOD_CTRL, MOD_SHIFT, TOUCH_CANCEL, TOUCH_DOWN,
    TOUCH_MOTION, TOUCH_UP, WINDOW_EVENT_BUTTON, WINDOW_EVENT_CLOSE, WINDOW_EVENT_KEY,
    WINDOW_EVENT_MOTION, WINDOW_EVENT_REDRAW, WINDOW_EVENT_RESIZE, WINDOW_EVENT_SCROLL,
    WINDOW_EVENT_TOUCH,
};

const MAX_EVENTS_PER_PUMP: usize = 256;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WindowPumpStats {
    pub motion: u64,
    pub buttons: u64,
    pub scroll: u64,
    pub keys: u64,
    pub touch: u64,
    pub resize: u64,
    pub close: u64,
    pub redraw: u64,
}

static MOTION_EVENTS: AtomicU64 = AtomicU64::new(0);
static BUTTON_EVENTS: AtomicU64 = AtomicU64::new(0);
static SCROLL_EVENTS: AtomicU64 = AtomicU64::new(0);
static KEY_EVENTS: AtomicU64 = AtomicU64::new(0);
static TOUCH_EVENTS: AtomicU64 = AtomicU64::new(0);
static RESIZE_EVENTS: AtomicU64 = AtomicU64::new(0);
static CLOSE_EVENTS: AtomicU64 = AtomicU64::new(0);
static REDRAW_EVENTS: AtomicU64 = AtomicU64::new(0);

pub fn stats() -> WindowPumpStats {
    WindowPumpStats {
        motion: MOTION_EVENTS.load(Ordering::Relaxed),
        buttons: BUTTON_EVENTS.load(Ordering::Relaxed),
        scroll: SCROLL_EVENTS.load(Ordering::Relaxed),
        keys: KEY_EVENTS.load(Ordering::Relaxed),
        touch: TOUCH_EVENTS.load(Ordering::Relaxed),
        resize: RESIZE_EVENTS.load(Ordering::Relaxed),
        close: CLOSE_EVENTS.load(Ordering::Relaxed),
        redraw: REDRAW_EVENTS.load(Ordering::Relaxed),
    }
}

pub fn reset_stats() {
    MOTION_EVENTS.store(0, Ordering::Relaxed);
    BUTTON_EVENTS.store(0, Ordering::Relaxed);
    SCROLL_EVENTS.store(0, Ordering::Relaxed);
    KEY_EVENTS.store(0, Ordering::Relaxed);
    TOUCH_EVENTS.store(0, Ordering::Relaxed);
    RESIZE_EVENTS.store(0, Ordering::Relaxed);
    CLOSE_EVENTS.store(0, Ordering::Relaxed);
    REDRAW_EVENTS.store(0, Ordering::Relaxed);
}

struct PointerState {
    clock: Instant,
    buttons: i32,
    down_time_ms: i64,
}

static POINTER: OnceLock<Mutex<PointerState>> = OnceLock::new();

fn pointer_state() -> &'static Mutex<PointerState> {
    POINTER.get_or_init(|| {
        Mutex::new(PointerState {
            clock: Instant::now(),
            buttons: 0,
            down_time_ms: 0,
        })
    })
}

fn now_ms(clock: Instant) -> i64 {
    clock.elapsed().as_millis() as i64
}

fn scaled_position(event: &TonicWindowEvent) -> (f32, f32) {
    let (canvas_w, canvas_h) = super::canvas_size();
    let (window_w, window_h) = headless::window_dimensions();
    if window_w > 0 && window_h > 0 && canvas_w > 0 && canvas_h > 0 {
        (
            event.x as f32 * canvas_w as f32 / window_w as f32,
            event.y as f32 * canvas_h as f32 / window_h as f32,
        )
    } else {
        (event.x as f32, event.y as f32)
    }
}

fn android_meta(modifiers: u32) -> i32 {
    let mut meta = 0;
    if modifiers & MOD_SHIFT != 0 {
        meta |= super::input::META_SHIFT_ON;
    }
    if modifiers & MOD_CTRL != 0 {
        meta |= super::input::META_CTRL_ON;
    }
    if modifiers & MOD_ALT != 0 {
        meta |= super::input::META_ALT_ON;
    }
    if modifiers & MOD_CAPS != 0 {
        meta |= super::input::META_CAPS_LOCK_ON;
    }
    meta
}

fn dispatch_event(handle: i64, event: &TonicWindowEvent) {
    match event.event_type {
        WINDOW_EVENT_MOTION => {
            let (x, y) = scaled_position(event);
            let state = pointer_state().lock().unwrap_or_else(|e| e.into_inner());
            let now = now_ms(state.clock);
            let buttons = state.buttons;
            let down_time = state.down_time_ms;
            drop(state);
            let action = if buttons != 0 {
                super::input::ACTION_MOVE
            } else {
                super::input::ACTION_HOVER_MOVE
            };
            super::input::deliver_mouse(handle, action, x, y, buttons, 0, now, down_time);
            super::input::pass_mouse_move(x, y);
            MOTION_EVENTS.fetch_add(1, Ordering::Relaxed);
        }
        WINDOW_EVENT_BUTTON => {
            let (x, y) = scaled_position(event);
            let button = event.button;
            let press = event.action != 0;
            let mut state = pointer_state().lock().unwrap_or_else(|e| e.into_inner());
            let now = now_ms(state.clock);
            let before = state.buttons;
            if press {
                if before == 0 {
                    state.down_time_ms = now;
                }
                state.buttons |= button;
            } else {
                state.buttons &= !button;
            }
            let down_time = state.down_time_ms;
            drop(state);
            super::input::deliver_mouse_button(handle, press, before, button, x, y, now, down_time);
            super::input::pass_mouse_button(x, y, press, button);
            BUTTON_EVENTS.fetch_add(1, Ordering::Relaxed);
        }
        WINDOW_EVENT_SCROLL => {
            let (x, y) = scaled_position(event);
            let now = {
                let state = pointer_state().lock().unwrap_or_else(|e| e.into_inner());
                now_ms(state.clock)
            };
            super::input::wheel(handle, x, y, event.scroll_h, event.scroll_v, now);
            SCROLL_EVENTS.fetch_add(1, Ordering::Relaxed);
        }
        WINDOW_EVENT_KEY => {
            let down = event.action != 0;
            let meta = android_meta(event.modifiers);
            let unicode = if event.unicode != 0 {
                event.unicode
            } else {
                super::input::keysym_to_char(event.keysym as std::ffi::c_ulong)
                    .map(|c| c as i32)
                    .unwrap_or(0)
            };
            let now = {
                let state = pointer_state().lock().unwrap_or_else(|e| e.into_inner());
                now_ms(state.clock)
            };
            if let Some(keycode) =
                super::input::keysym_to_android(event.keysym as std::ffi::c_ulong)
            {
                super::input::deliver_key(
                    handle,
                    down,
                    keycode,
                    event.evdev,
                    meta,
                    0,
                    unicode,
                    now,
                    now,
                );
            }
            super::input::pass_key_event(down, event.evdev, meta);
            KEY_EVENTS.fetch_add(1, Ordering::Relaxed);
        }
        WINDOW_EVENT_TOUCH => {
            let (x, y) = scaled_position(event);
            let surface = super::canvas_size();
            let now = {
                let state = pointer_state().lock().unwrap_or_else(|e| e.into_inner());
                now_ms(state.clock)
            };
            let id = event.touch_id as i64;
            match event.action {
                TOUCH_DOWN => super::input::touch_down(handle, id, x, y, surface, now),
                TOUCH_UP => super::input::touch_up(handle, id, surface, now),
                TOUCH_MOTION => super::input::touch_motion(handle, id, x, y, surface, now),
                TOUCH_CANCEL => super::input::touch_cancel(handle, surface, now),
                _ => {}
            }
            TOUCH_EVENTS.fetch_add(1, Ordering::Relaxed);
        }
        WINDOW_EVENT_RESIZE => {
            if event.width > 0 && event.height > 0 {
                let format = tonic_linker_sys::game_activity::format().max(1);
                super::config::set_screen(event.width, event.height);
                tonic_linker_sys::game_activity::set_display_size(event.width, event.height);
                let _ = tonic_linker_sys::game_activity::set_surface_size(
                    event.width,
                    event.height,
                    format,
                );
                if handle != 0 {
                    let _ = tonic_linker_sys::game_activity::surface_resized(
                        handle,
                        format,
                        event.width,
                        event.height,
                    );
                }
                RESIZE_EVENTS.fetch_add(1, Ordering::Relaxed);
            }
        }
        WINDOW_EVENT_CLOSE => {
            CLOSE_EVENTS.fetch_add(1, Ordering::Relaxed);
            super::looper::request_quit();
        }
        WINDOW_EVENT_REDRAW => {
            REDRAW_EVENTS.fetch_add(1, Ordering::Relaxed);
            if handle != 0 {
                super::input::deliver_surface_redraw(handle);
            }
        }
        _ => {}
    }
}

/// Drain queued host window events into `android::input`.
pub fn pump_input_events(handle: i64) {
    for _ in 0..MAX_EVENTS_PER_PUMP {
        let Some(event) = headless::poll_window_event() else {
            break;
        };
        dispatch_event(handle, &event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metadata_maps_generic_modifier_bits_to_android_meta() {
        let meta = android_meta(MOD_SHIFT | MOD_CTRL | MOD_ALT | MOD_CAPS);
        assert_eq!(
            meta,
            super::super::input::META_SHIFT_ON
                | super::super::input::META_CTRL_ON
                | super::super::input::META_ALT_ON
                | super::super::input::META_CAPS_LOCK_ON
        );
    }

    #[test]
    fn touch_event_dispatches_without_a_live_engine() {
        // Synthetic touch event dispatches without needing a live engine.
        reset_stats();
        let before = stats();
        let event = TonicWindowEvent {
            event_type: WINDOW_EVENT_TOUCH,
            action: TOUCH_DOWN,
            x: 10,
            y: 20,
            touch_id: 7,
            ..TonicWindowEvent::default()
        };
        dispatch_event(0, &event);
        let after = stats();
        assert_eq!(after.touch, before.touch + 1);
        let up = TonicWindowEvent {
            event_type: WINDOW_EVENT_TOUCH,
            action: TOUCH_UP,
            touch_id: 7,
            ..TonicWindowEvent::default()
        };
        dispatch_event(0, &up);
        assert_eq!(stats().touch, after.touch + 1);
        let motion = TonicWindowEvent {
            event_type: WINDOW_EVENT_TOUCH,
            action: TOUCH_MOTION,
            touch_id: 7,
            ..TonicWindowEvent::default()
        };
        dispatch_event(0, &motion);
        assert_eq!(stats().touch, after.touch + 2);
        let cancel = TonicWindowEvent {
            event_type: WINDOW_EVENT_TOUCH,
            action: TOUCH_CANCEL,
            ..TonicWindowEvent::default()
        };
        dispatch_event(0, &cancel);
        assert_eq!(stats().touch, after.touch + 3);
    }
}
