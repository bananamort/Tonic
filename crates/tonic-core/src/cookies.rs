//! Session cookie primitives adapted from
//! `references/cordial/crates/cordial-runtime/src/cookies.rs` and
//! `references/cordial/native/cookies.cpp` (GPL-3.0-or-later).
//!
//! Desktop keyring integration (`org.freedesktop.secrets`), profile storage and
//! engine JNI plumbing are intentionally omitted. What remains is the redacted
//! [`Jar`] newtype, [`to_settable`] conversion and [`host_of`] authority
//! extractor.

use std::fmt;

/// A cookie jar on its way between the engine and the profile directory.
///
/// The value is a live session: printing it to a log, trace or panic message
/// would hand somebody's account to whoever reads that log. `Debug` therefore
/// reports only the length, and `expose()` is the deliberate escape hatch.
#[derive(Clone, PartialEq, Eq)]
pub struct Jar(String);

impl Jar {
    /// The bytes, for handing back to the engine or writing to the profile.
    pub fn expose(&self) -> &str {
        &self.0
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn from_stored(value: String) -> Self {
        Jar(value)
    }
}

impl fmt::Debug for Jar {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Jar({} bytes)", self.0.len())
    }
}

/// Extracts the lowercase hostname from a URL without examining path or query
/// strings (which may hold one-time auth tickets).
pub fn host_of(url: &str) -> Option<String> {
    let after_scheme = match url.find("://") {
        Some(idx) => &url[idx + 3..],
        None => url,
    };
    let authority_end = after_scheme
        .find(['/', '?', '#'])
        .unwrap_or(after_scheme.len());
    let authority = &after_scheme[..authority_end];
    let host_port = match authority.rfind('@') {
        Some(at) => &authority[at + 1..],
        None => authority,
    };

    let host = if let Some(rest) = host_port.strip_prefix('[') {
        let end = rest.find(']')?;
        &rest[..end]
    } else if let Some(colon) = host_port.rfind(':') {
        &host_port[..colon]
    } else {
        host_port
    };

    if host.is_empty()
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b':')
    {
        return None;
    }
    Some(host.to_ascii_lowercase())
}

/// Converts the engine's Netscape `cookies.txt` records (joined by `; ` or
/// newlines, as returned by `nativeGetCookiesForDomain`) into the `name=value`
/// pairs `nativeSetMultipleCookies` accepts.
///
/// Adapted from Cordial: the two natives are not mirrors; feeding the getter's
/// raw output back to the setter is accepted quietly and leaves the jar empty.
pub fn to_settable(jar: &Jar) -> String {
    let mut pairs: Vec<String> = Vec::new();
    for record in jar
        .expose()
        .split(['\n', '\r'])
        .flat_map(|line| line.split("; "))
    {
        let fields: Vec<&str> = record.split('\t').collect();
        if fields.len() < 7 {
            continue;
        }
        let name = fields[fields.len() - 2];
        let value = fields[fields.len() - 1];
        if name.is_empty() {
            continue;
        }
        pairs.push(format!("{name}={value}"));
    }
    pairs.join("; ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_host_and_drops_userinfo_port_query() {
        assert_eq!(
            host_of("https://user@Apis.Roblox.com:443/v1/auth?ticket=SECRET"),
            Some("apis.roblox.com".to_string())
        );
        assert_eq!(host_of("http://[::1]:8080/health"), Some("::1".to_string()));
        assert_eq!(
            host_of("https://api.example/x"),
            Some("api.example".to_string())
        );
        assert_eq!(host_of("not a url"), None);
        assert_eq!(host_of("https:///missing-host"), None);
    }

    #[test]
    fn converts_netscape_jar_records_to_settable_pairs() {
        let jar = Jar::from_stored(
            ".roblox.com\tTRUE\t/\tTRUE\t2147483647\t.ROBLOSECURITY\tDUMMY_TOKEN; \
             .roblox.com\tTRUE\t/\tFALSE\t2147483647\tRBXEventTrackerV2\tCreateDate=1"
                .to_string(),
        );
        assert_eq!(
            to_settable(&jar),
            ".ROBLOSECURITY=DUMMY_TOKEN; RBXEventTrackerV2=CreateDate=1"
        );
    }

    #[test]
    fn converts_http_only_netscape_records_and_drops_malformed_ones() {
        let jar = Jar::from_stored(
            "#HttpOnly_.roblox.com\tTRUE\t/\tFALSE\t0\t.ROBLOSECURITY\tvalue; garbage".to_string(),
        );
        assert_eq!(to_settable(&jar), ".ROBLOSECURITY=value");
    }

    #[test]
    fn a_jar_does_not_print_its_contents() {
        let jar = Jar::from_stored(".ROBLOSECURITY=super-secret-value".into());
        let shown = format!("{jar:?}");
        assert!(!shown.contains("secret"), "Debug must not reveal a session");
        assert!(
            shown.contains("33 bytes"),
            "but it must still be useful: {shown}"
        );
    }
}
