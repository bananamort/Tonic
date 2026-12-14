use thiserror::Error;

/// Maximum accepted deeplink length before rejecting input.
pub const MAX_URL_LEN: usize = 2048;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum DeeplinkError {
    #[error("empty deeplink")]
    Empty,
    #[error("deeplink exceeds {MAX_URL_LEN} bytes")]
    TooLong,
    #[error("deeplink contains control characters or whitespace")]
    InvalidCharacters,
    #[error("unsupported deeplink scheme")]
    UnsupportedScheme,
    #[error("missing or invalid placeId")]
    MissingPlaceId,
    #[error("invalid percent-encoding or UTF-8 in deeplink")]
    InvalidEncoding,
}

/// Validates and translates desktop `roblox-player:` / `roblox://` links into
/// canonical `roblox://experiences/start?placeId=...` URLs.
///
/// Desktop `gameinfo` authentication tickets are intentionally dropped rather
/// than forwarded into the Android client.
pub fn translate(raw: &str) -> Result<String, DeeplinkError> {
    if raw.is_empty() {
        return Err(DeeplinkError::Empty);
    }
    if raw.len() > MAX_URL_LEN {
        return Err(DeeplinkError::TooLong);
    }
    if raw.bytes().any(|b| b <= 0x20 || b == 0x7f) {
        return Err(DeeplinkError::InvalidCharacters);
    }

    if let Some(rest) = raw.strip_prefix("roblox://") {
        let query = rest.split_once('?').map(|(_, q)| q).unwrap_or("");
        return build_start_url_from_query(query);
    }

    if let Some(rest) = raw.strip_prefix("roblox-player:") {
        let trimmed = rest.trim_start_matches('/');
        for segment in trimmed.split('+') {
            if let Some((key, value)) = segment.split_once(':') {
                if key.eq_ignore_ascii_case("placelauncherurl") {
                    let decoded = percent_decode(value)?;
                    let query = decoded.split_once('?').map(|(_, q)| q).unwrap_or("");
                    return build_start_url_from_query(query);
                }
            }
        }
        return Err(DeeplinkError::MissingPlaceId);
    }

    Err(DeeplinkError::UnsupportedScheme)
}

fn build_start_url_from_query(query: &str) -> Result<String, DeeplinkError> {
    let mut place_id: Option<u64> = None;
    let mut job_id: Option<String> = None;
    let mut link_code: Option<String> = None;

    for pair in query.split('&') {
        let Some((k, v)) = pair.split_once('=') else {
            continue;
        };
        let val = percent_decode(v)?;
        if k.eq_ignore_ascii_case("placeId") {
            let parsed = val
                .parse::<u64>()
                .map_err(|_| DeeplinkError::MissingPlaceId)?;
            if parsed == 0 {
                return Err(DeeplinkError::MissingPlaceId);
            }
            place_id = Some(parsed);
        } else if (k.eq_ignore_ascii_case("gameInstanceId") || k.eq_ignore_ascii_case("jobId"))
            && is_safe_token(&val)
        {
            job_id = Some(val);
        } else if (k.eq_ignore_ascii_case("linkCode")
            || k.eq_ignore_ascii_case("privateServerLinkCode"))
            && is_safe_token(&val)
        {
            link_code = Some(val);
        }
    }

    let place_id = place_id.ok_or(DeeplinkError::MissingPlaceId)?;
    let mut out = format!("roblox://experiences/start?placeId={place_id}");
    if let Some(job) = job_id {
        out.push_str("&gameInstanceId=");
        out.push_str(&job);
    }
    if let Some(code) = link_code {
        out.push_str("&linkCode=");
        out.push_str(&code);
    }
    Ok(out)
}

fn is_safe_token(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn percent_decode(input: &str) -> Result<String, DeeplinkError> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return Err(DeeplinkError::InvalidEncoding);
            }
            let hi = hex_val(bytes[i + 1]).ok_or(DeeplinkError::InvalidEncoding)?;
            let lo = hex_val(bytes[i + 2]).ok_or(DeeplinkError::InvalidEncoding)?;
            let decoded = (hi << 4) | lo;
            if decoded < 0x20 || decoded == 0x7f {
                return Err(DeeplinkError::InvalidCharacters);
            }
            out.push(decoded);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| DeeplinkError::InvalidEncoding)
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translates_desktop_launcher_link_and_drops_ticket() {
        let input = "roblox-player:1+launchmode:play+gameinfo:SECRET_TICKET+placelauncherurl:https%3A%2F%2Fassetgame.roblox.com%2Fgame%2FPlaceLauncher.ashx%3Frequest%3DRequestGame%26placeId%3D1818%26jobId%3Dabc-123";
        let out = translate(input).unwrap();
        assert_eq!(
            out,
            "roblox://experiences/start?placeId=1818&gameInstanceId=abc-123"
        );
        assert!(!out.contains("SECRET_TICKET"));
    }

    #[test]
    fn normalizes_mobile_deeplink() {
        let out = translate("roblox://experiences/start?placeId=1818&linkCode=priv_42").unwrap();
        assert_eq!(
            out,
            "roblox://experiences/start?placeId=1818&linkCode=priv_42"
        );
    }

    #[test]
    fn rejects_control_chars_and_other_schemes() {
        assert_eq!(
            translate("https://roblox.com"),
            Err(DeeplinkError::UnsupportedScheme)
        );
        assert_eq!(
            translate("roblox://experiences/start?placeId=1\n"),
            Err(DeeplinkError::InvalidCharacters)
        );
        assert_eq!(
            translate("roblox://experiences/start?placeId=0"),
            Err(DeeplinkError::MissingPlaceId)
        );
    }
}
