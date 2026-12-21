//! `Linking.openURL` — the engine asking the host to open a link.
//!
//! Adapted from Cordial's `linking.rs` (GPL-3.0-or-later). Tonic runs headless
//! with no desktop browser, so it logs a safe host/scheme diagnostic and
//! refuses honestly rather than claiming a link opened.

use std::ffi::{c_char, c_int, c_void, CString};

extern "C" {
    fn cordial_messagebus_set_request_handler(
        f: *mut c_void,
        protocol: *const c_char,
        method: *const c_char,
        sink: extern "C" fn(*const c_char, *mut c_char, usize) -> c_int,
        err: *mut c_char,
        err_len: usize,
    ) -> c_int;
}

const PROTOCOL: &str = "Linking";
const METHOD: &str = "openURL";
const URL_KEY: &str = "url";

extern "C" fn on_open_url(request: *const c_char, out: *mut c_char, out_len: usize) -> c_int {
    // SAFETY: the bus hands over a NUL-terminated string valid for this call.
    let Some(raw) = (unsafe { crate::ffi_util::borrow_request(request) }) else {
        return 0;
    };
    let opened = open_from_request(&raw.to_string_lossy());
    let body = if opened {
        "{\"success\":true}"
    } else {
        "{\"success\":false}"
    };
    let Ok(c) = CString::new(body) else {
        return 0;
    };
    if crate::ffi_util::write_response(c.as_bytes_with_nul(), out, out_len) {
        1
    } else {
        0
    }
}

/// Parse the request and headlessly log/refuse opening the URL.
///
/// Never logs the URL's path, query or userinfo: links can carry private-server
/// codes or one-time tickets. Headless has no browser, so success is always
/// false.
fn open_from_request(raw: &str) -> bool {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(raw) else {
        eprintln!("[linking] openURL request was not JSON");
        return false;
    };
    let Some(url) = value.get(URL_KEY).and_then(|u| u.as_str()) else {
        eprintln!("[linking] openURL request carried no {URL_KEY:?}");
        return false;
    };
    let Ok(uri) = url.parse::<http::Uri>() else {
        eprintln!("[linking] openURL refused: not a valid URL");
        return false;
    };
    let scheme = uri.scheme_str().unwrap_or("");
    if scheme != "http" && scheme != "https" {
        eprintln!("[linking] openURL refused: scheme {scheme:?} is not http or https");
        return false;
    }
    let host = uri.host().unwrap_or("(missing host)");
    println!("[linking] openURL refused in headless mode: {scheme}://{host} (no browser)");
    false
}

pub fn arm(lib: tonic_linker_sys::Library) {
    let Some(set) = crate::roblox_abi::resolve(
        &lib,
        crate::roblox_abi::HookId::MessageBusSetRequestHandlerRaw,
    ) else {
        println!("  linking: setRequestHandlerRaw is not exported; external links will not open");
        return;
    };
    let protocol = CString::new(PROTOCOL).expect("literal");
    let method = CString::new(METHOD).expect("literal");
    let mut err = vec![0u8; 512];
    // SAFETY: both strings outlive the call and `err` is a writable buffer.
    let rc = unsafe {
        cordial_messagebus_set_request_handler(
            set,
            protocol.as_ptr(),
            method.as_ptr(),
            on_open_url,
            err.as_mut_ptr() as *mut c_char,
            err.len(),
        )
    };
    if rc == 0 {
        println!("  linking: {PROTOCOL}.{METHOD} handler bound");
    } else {
        let msg = String::from_utf8_lossy(&err);
        println!(
            "  linking: could not bind {PROTOCOL}.{METHOD}: {}",
            msg.trim_end_matches('\0')
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_with_no_url_is_refused() {
        assert!(!open_from_request("{}"));
        assert!(!open_from_request(r#"{"notaurl":"https://example.com"}"#));
    }

    #[test]
    fn a_malformed_request_is_refused() {
        assert!(!open_from_request("not json at all"));
        assert!(!open_from_request(""));
    }

    #[test]
    fn hostile_schemes_are_refused_and_headless_refuses_http() {
        for hostile in [
            r#"{"url":"file:///etc/passwd"}"#,
            r#"{"url":"javascript:alert(1)"}"#,
            r#"{"url":"mailto:someone@example.com"}"#,
            r#"{"url":"example.com"}"#,
            r#"{"url":"https://example.com/secret?thread=1"}"#,
            r#"{"url":"http://example.com/"}"#,
        ] {
            assert!(!open_from_request(hostile), "{hostile}");
        }
    }
}
