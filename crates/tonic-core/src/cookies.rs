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

/// Converts Netscape `cookies.txt` records (joined by `; ` or newlines, as
/// returned by `nativeGetCookiesForDomain`) into `name=value` cookie pairs for
/// `nativeSetMultipleCookies`.
pub fn to_settable(netscape_records: &str) -> Vec<String> {
    let mut pairs = Vec::new();
    for raw_line in netscape_records
        .split(['\n', '\r'])
        .flat_map(|l| l.split("; "))
    {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fields: Vec<&str> = line.split('\t').collect();
        if fields.len() != 7 {
            continue;
        }
        let name = fields[5].trim();
        let value = fields[6].trim();
        if !is_valid_cookie_name(name) || !is_valid_cookie_value(value) {
            continue;
        }
        pairs.push(format!("{name}={value}"));
    }
    pairs
}

fn is_valid_cookie_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b > 0x20 && b < 0x7f && b != b'=' && b != b';' && b != b',')
}

fn is_valid_cookie_value(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|b| (0x21..0x7f).contains(&b) && b != b';')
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
        assert_eq!(host_of("https:///missing-host"), None);
    }

    #[test]
    fn converts_netscape_jar_records_to_settable_pairs() {
        let jar = ".roblox.com\tTRUE\t/\tTRUE\t2147483647\t.ROBLOSECURITY\tDUMMY_TOKEN; \
                   .roblox.com\tTRUE\t/\tFALSE\t2147483647\tRBXEventTrackerV2\tCreateDate=1";
        assert_eq!(
            to_settable(jar),
            vec![
                ".ROBLOSECURITY=DUMMY_TOKEN".to_string(),
                "RBXEventTrackerV2=CreateDate=1".to_string()
            ]
        );
    }
}
