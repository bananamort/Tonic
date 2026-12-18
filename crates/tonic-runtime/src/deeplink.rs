//! Engine-side delivery of validated `roblox://` / `roblox-player://` links.
//!
//! Pure validation and translation live in `tonic_core::deeplink`; this module
//! adapts Cordial's runtime `deeplink.rs` delivery path (GPL-3.0-or-later) to
//! Tonic's `tonic-linker-sys` bindings.

use std::ffi::c_void;
use tonic_core::deeplink::{translate, Translated};
pub use tonic_core::deeplink::{validate, JoinUrl};

/// `com.roblox.universalapp.linking.JNIBaseUrlProtocol`.
const BASE_URL: &str = "com/roblox/universalapp/linking/JNIBaseUrlProtocol";
/// `com.roblox.universalapp.linking.JNIWebLoginProtocol`.
const WEB_LOGIN: &str = "com/roblox/universalapp/linking/JNIWebLoginProtocol";
/// `com.roblox.universalapp.messagebus.MessageBus`.
const BUS: &str = "com/roblox/universalapp/messagebus/MessageBus";
const DETECT_URL: &str = "Linking.detectURL";
const GAME_LAUNCH: &str = "Game.launch";

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Claimed(&'static str),
    Published,
    NoSurface,
}

pub fn deliver(lib: tonic_linker_sys::Library, url: &JoinUrl) -> Outcome {
    println!("[deeplink] delivering {}", url.describe());

    let translated = translate(url);
    let url = match &translated {
        Translated::AsIs => url,
        Translated::To {
            url: rewritten,
            dropped,
        } => {
            println!(
                "[deeplink] translated desktop link to {}",
                rewritten.describe()
            );
            if !dropped.is_empty() {
                println!(
                    "[deeplink] launcher URL parameters not carried: {}",
                    dropped.join(", ")
                );
            }
            rewritten
        }
        Translated::Refused(why) => {
            println!("[deeplink] not translating this link: {why}");
            url
        }
    };

    if url.scheme() == "roblox-player" {
        println!(
            "[deeplink] warning: engine link pattern expects roblox:// or robloxmobile://, \
             so a roblox-player:// link is not expected to join"
        );
    }

    if std::env::var_os("TONIC_DEEPLINK_PROBE").is_some() {
        probe(lib);
    }

    let mut any_surface = false;
    for (class, tag) in [
        (BASE_URL, "JNIBaseUrlProtocol"),
        (WEB_LOGIN, "JNIWebLoginProtocol"),
    ] {
        let init_sym = format!("Java_{}_init", class.replace('/', "_"));
        if let Some(f) = lib.symbol(&init_sym) {
            // SAFETY: `f` is the resolved protocol init export from libroblox.so.
            match unsafe { tonic_linker_sys::game_activity::protocol_init(f, class) } {
                Ok(()) => println!("[deeplink] {tag}.init ok"),
                Err(e) => println!("[deeplink] {tag}.init failed: {e}"),
            }
        }
        let sym = format!(
            "Java_{}_maybeHandleColdStartProtocolLaunch",
            class.replace('/', "_")
        );
        let Some(f) = lib.symbol(&sym) else {
            println!("[deeplink] {tag}.maybeHandleColdStartProtocolLaunch is not exported");
            continue;
        };
        any_surface = true;
        // SAFETY: `f` is the resolved cold-start protocol export from libroblox.so.
        match unsafe {
            tonic_linker_sys::game_activity::cold_start_protocol_launch(f, class, url.expose())
        } {
            Ok(true) => {
                println!("[deeplink] {tag} took the link");
                return Outcome::Claimed(tag);
            }
            Ok(false) => println!("[deeplink] {tag} did not claim this link"),
            Err(e) => println!("[deeplink] {tag} failed: {e}"),
        }
    }

    if publish_url(lib, url, "cold start") {
        any_surface = true;
    }
    if !any_surface {
        return Outcome::NoSurface;
    }
    arm(lib, url);
    println!("[deeplink] handed to the engine; the app shell will act on it when it starts");
    Outcome::Published
}

static ARMED: std::sync::Mutex<Option<(tonic_linker_sys::Library, JoinUrl)>> =
    std::sync::Mutex::new(None);
static APP_READY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

extern "C" fn on_app_ready(_state: *const std::ffi::c_char) {
    APP_READY.store(true, std::sync::atomic::Ordering::Release);
}

fn arm(lib: tonic_linker_sys::Library, url: &JoinUrl) {
    *ARMED.lock().unwrap_or_else(|e| e.into_inner()) = Some((lib, url.clone()));
    tonic_linker_sys::game_activity::app_ready_set_sink(Some(on_app_ready));
}

pub fn tick() {
    if !APP_READY.swap(false, std::sync::atomic::Ordering::AcqRel) {
        return;
    }
    let taken = ARMED.lock().unwrap_or_else(|e| e.into_inner()).take();
    let Some((lib, _url)) = taken else {
        return;
    };
    let launched = lib
        .symbol("Java_com_roblox_universalapp_messagebus_MessageBus_getLastRaw")
        .and_then(|f| read_last(f, GAME_LAUNCH));
    if launched.is_none() && crate::game_launch::arrived() {
        println!(
            "[deeplink] the app shell asked to launch an experience; Game.launch reached the app-bridge subscriber"
        );
        return;
    }
    match launched {
        Some(_) => println!(
            "[deeplink] the app shell asked to launch an experience; the link reached the engine"
        ),
        None => println!(
            "[deeplink] app shell is up; no Game.launch observed (may require sign-in or more time)"
        ),
    }
}

fn publish_url(lib: tonic_linker_sys::Library, url: &JoinUrl, phase: &str) -> bool {
    let Some(publish) = lib.symbol("Java_com_roblox_universalapp_messagebus_MessageBus_publishRaw")
    else {
        println!("[deeplink] MessageBus.publishRaw is not exported by this build");
        return false;
    };
    let payload = format!("{{\"url\":\"{}\"}}", escape_json(url.expose()));
    if std::env::var_os("TONIC_DEEPLINK_NO_PUBLISH").is_some() {
        println!("[deeplink] ({phase}) not publishing (TONIC_DEEPLINK_NO_PUBLISH)");
        return true;
    }
    // SAFETY: `publish` is the resolved MessageBus.publishRaw export and both
    // strings outlive the call.
    match unsafe {
        tonic_linker_sys::game_activity::call_static_strings(publish, BUS, &[DETECT_URL, &payload])
    } {
        Ok(()) => println!("[deeplink] ({phase}) published {DETECT_URL}"),
        Err(e) => {
            println!("[deeplink] ({phase}) publishing {DETECT_URL} failed: {e}");
            return false;
        }
    }
    true
}

fn read_last(f: *mut c_void, id: &str) -> Option<String> {
    // SAFETY: `f` is the resolved getLastRaw export from libroblox.so.
    match unsafe { tonic_linker_sys::game_activity::call_static_string_ret_string(f, BUS, id) } {
        Ok(v) if v.is_empty() => None,
        Ok(v) => Some(v),
        Err(e) => {
            println!("[deeplink] getLastRaw({id}) failed: {e}");
            None
        }
    }
}

fn escape_json(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c == '"' || c == '\\' {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn cold_start_flag(lib: tonic_linker_sys::Library) -> Option<bool> {
    let f = lib.symbol("Java_com_roblox_engine_jni_NativeGLInterface_isColdStartDeeplinkToGame")?;
    // SAFETY: `f` is the resolved boolean getter export from libroblox.so.
    unsafe {
        tonic_linker_sys::game_activity::call_static_bare_bool(
            f,
            "com/roblox/engine/jni/NativeGLInterface",
        )
    }
    .ok()
}

fn probe(lib: tonic_linker_sys::Library) {
    const GETTERS: [&str; 18] = [
        "getProtocolName",
        "getOpenURLId",
        "getOpenURLRequestId",
        "getOpenURLResponseId",
        "getDetectURLId",
        "getPendingURLId",
        "getRegisterURLId",
        "getIsURLRegisteredId",
        "getIsURLRegisteredRequestId",
        "getIsURLRegisteredResponseId",
        "getHandleEngineURLId",
        "getHandleLuaURLId",
        "getHandlePlatformURLId",
        "getUrlKey",
        "getMatchedUrlKey",
        "getAttributionUrlKey",
        "getIsRegisteredKey",
        "getSuccessKey",
    ];
    const LINKING: &str = "com/roblox/universalapp/linking/JNILinkingProtocol";
    let prefix = format!("Java_{}_", LINKING.replace('/', "_"));
    for name in GETTERS {
        match lib.symbol(&format!("{prefix}{name}")) {
            None => println!("[deeplink probe] {name}: not exported"),
            Some(f) => {
                // SAFETY: resolved zero-argument string getter export.
                match unsafe { tonic_linker_sys::game_activity::call_static_ret_string(f, LINKING) }
                {
                    Ok(v) => println!("[deeplink probe] {name} -> {v:?}"),
                    Err(e) => println!("[deeplink probe] {name} failed: {e}"),
                }
            }
        }
    }
    let _ = cold_start_flag(lib);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validation_is_shared_with_the_control_plane() {
        let u = validate("roblox-player://placeId=1818&accessCode=SECRETVALUE").unwrap();
        let d = u.describe();
        assert!(!d.contains("SECRETVALUE"));
        assert!(validate("http://roblox.com").is_err());
        assert!(matches!(
            translate(&validate("roblox-player:1+launchmode:play+placelauncherurl:https%3A%2F%2Fx%3FplaceId%3D1818").unwrap()),
            Translated::To { .. }
        ));
    }

    #[test]
    fn quotes_are_escaped_in_bus_payloads() {
        assert_eq!(escape_json(r#"a"b\c"#), r#"a\"b\\c"#);
    }
}
