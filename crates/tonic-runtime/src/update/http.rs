//! The one HTTP client the updater and runtime metadata fetches use.
//!
//! Adapted from Cordial's `crates/cordial-update/src/http.rs`
//! (GPL-3.0-or-later): status codes are not transport errors, redirects are
//! followed by `url_policy` with every hop re-checked against the original
//! host. Roblox-facing requests carry the active Android device profile's
//! User-Agent; the APKPure mirror keeps its own separate client identity.

use super::url_policy;
use super::Unreachable;
use std::io::Read as _;
use std::time::Duration;

/// User-Agent sent to the APKPure mirror and its download CDN, which are not
/// Roblox services and should not see a Roblox Android client identity.
pub const MIRROR_USER_AGENT: &str = concat!("Tonic/", env!("CARGO_PKG_VERSION"), " (Linux)");

/// User-Agent for Roblox-facing requests: the active device profile's Android
/// client string, matching the engine's `InitParams.userAgent`.
pub fn active_user_agent() -> String {
    crate::device_profile::active_user_agent()
}

const CONNECT: Duration = Duration::from_secs(10);
const TIMEOUT: Duration = Duration::from_secs(20);
const MAX_BODY: u64 = 8 * 1024 * 1024;

/// GET `url` with optional request headers and return the response body text.
pub fn get_text_with_headers(url: &str, headers: &[(&str, &str)]) -> Result<String, Unreachable> {
    get_text_with_headers_capture(url, headers).map(|(body, _)| body)
}

/// GET `url` and return the body text plus every `Set-Cookie` response header.
///
/// Roblox rotates `.ROBLOSECURITY` through `Set-Cookie`; callers that send an
/// authenticated request must inspect these values rather than assuming their
/// stored cookie remains current.
pub fn get_text_with_headers_capture(
    url: &str,
    headers: &[(&str, &str)],
) -> Result<(String, Vec<String>), Unreachable> {
    let host = url_policy::host_of(url)?;
    let agent = url_policy::agent(CONNECT, TIMEOUT);
    let (final_url, mut response) =
        url_policy::walk(&agent, url, &url_policy::Allowed::exactly(host), headers)?;

    let status = response.status().as_u16();
    let set_cookies: Vec<String> = response
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .map(str::to_owned)
        .collect();
    let body = response
        .body_mut()
        .with_config()
        .limit(MAX_BODY)
        .read_to_string()
        .map_err(|e| Unreachable::Transport {
            url: final_url.clone(),
            why: e.to_string(),
        })?;

    if !(200..300).contains(&status) {
        return Err(Unreachable::Status {
            url: final_url,
            status,
            body,
        });
    }
    Ok((body, set_cookies))
}

pub fn get_text(url: &str) -> Result<String, Unreachable> {
    get_text_with_headers(url, &[])
}

/// GET `url` and return raw bytes, for compressed responses.
pub fn get_bytes_with_headers(url: &str, headers: &[(&str, &str)]) -> Result<Vec<u8>, Unreachable> {
    let host = url_policy::host_of(url)?;
    let agent = url_policy::agent(CONNECT, TIMEOUT);
    let (final_url, mut response) =
        url_policy::walk(&agent, url, &url_policy::Allowed::exactly(host), headers)?;

    let status = response.status().as_u16();
    if !(200..300).contains(&status) {
        let body = response
            .body_mut()
            .with_config()
            .limit(MAX_BODY)
            .read_to_string()
            .unwrap_or_default();
        return Err(Unreachable::Status {
            url: final_url,
            status,
            body,
        });
    }
    let mut buf = Vec::new();
    response
        .body_mut()
        .with_config()
        .limit(MAX_BODY)
        .reader()
        .read_to_end(&mut buf)
        .map_err(|e| Unreachable::Transport {
            url: final_url,
            why: e.to_string(),
        })?;
    Ok(buf)
}

pub fn get_bytes(url: &str) -> Result<Vec<u8>, Unreachable> {
    get_bytes_with_headers(url, &[])
}

pub fn get_json(url: &str) -> Result<serde_json::Value, Unreachable> {
    let body = get_text(url)?;
    serde_json::from_str(&body).map_err(|e| Unreachable::Malformed {
        url: url.to_string(),
        why: e.to_string(),
    })
}
