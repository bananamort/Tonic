//! Pure deeplink validation and desktop-link translation for Tonic's control
//! plane.
//!
//! Adapted from `references/cordial/crates/cordial-runtime/src/deeplink.rs`
//! (GPL-3.0-or-later). Cordial's engine publishing (`Linking.detectURL`),
//! hybrid-launch interception and desktop shell plumbing are intentionally
//! omitted; this module keeps the hostile-input checks, the redacted
//! `JoinUrl::describe`, and the full `roblox-player:` -> `roblox://` translation
//! with server-selecting parameters carried under the engine's own names.
//!
//! The desktop link's `gameinfo` one-time authentication ticket is dropped by
//! default. Nothing here logs a parameter value; `describe` reports only the
//! scheme, parameter names and byte length.

const MAX_LEN: usize = 2048;

const SCHEMES: [&str; 2] = ["roblox-player", "roblox"];

/// A URL that has passed [`validate`]. Construct it no other way.
#[derive(Clone, PartialEq, Eq)]
pub struct JoinUrl {
    raw: String,
    scheme: &'static str,
}

impl JoinUrl {
    /// The URL itself, for the one caller that hands it to the engine.
    pub fn expose(&self) -> &str {
        &self.raw
    }

    /// Which of the two schemes this arrived on.
    pub fn scheme(&self) -> &'static str {
        self.scheme
    }

    /// What is safe to print: the scheme, the parameter names, and the length.
    /// Never a parameter value (private-server codes and `gameinfo` tickets are
    /// credentials).
    pub fn describe(&self) -> String {
        let names = self.parameter_names();
        if names.is_empty() {
            return format!(
                "{}:// ({} bytes, no parameters)",
                self.scheme,
                self.raw.len()
            );
        }
        format!(
            "{}:// with {} ({} bytes; values not shown)",
            self.scheme,
            names.join(", "),
            self.raw.len()
        )
    }

    /// The parameter names in this link, in the order they appear, and nothing
    /// else. Values (private-server codes, sign-in tickets) never leave this
    /// method.
    ///
    /// Fails closed in both directions: a token with no separator is dropped,
    /// and anything that does not look like an identifier is dropped too.
    pub fn parameter_names(&self) -> Vec<&str> {
        let mut names: Vec<&str> = match self.desktop_payload() {
            Some(payload) => payload
                .split('+')
                .filter_map(|t| t.split_once(':').map(|(k, _)| k))
                .filter(|k| is_identifier(k))
                .collect(),
            None => self
                .payload()
                .split(['&', '?'])
                .filter_map(|t| t.split_once('=').map(|(k, _)| k))
                .filter(|k| is_identifier(k))
                .collect(),
        };
        names.dedup();
        names
    }

    fn payload(&self) -> &str {
        self.raw
            .split_once(':')
            .map(|(_, rest)| rest.trim_start_matches('/'))
            .unwrap_or_default()
    }

    fn desktop_payload(&self) -> Option<&str> {
        if self.scheme != "roblox-player" {
            return None;
        }
        let payload = self.payload();
        let (version, _) = payload.split_once('+')?;
        let numbered = !version.is_empty() && version.bytes().all(|b| b.is_ascii_digit());
        numbered.then_some(payload)
    }
}

fn is_identifier(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 40
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

impl std::fmt::Debug for JoinUrl {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "JoinUrl({})", self.describe())
    }
}

/// Accept a URL, or say precisely why not.
pub fn validate(raw: &str) -> Result<JoinUrl, String> {
    if raw.is_empty() {
        return Err("deeplink is empty".into());
    }
    if raw.len() > MAX_LEN {
        return Err(format!(
            "deeplink is {} bytes and the limit is {MAX_LEN}",
            raw.len()
        ));
    }
    if let Some(bad) = raw.bytes().position(|b| !(0x21..=0x7e).contains(&b)) {
        return Err(format!(
            "deeplink has a character that is not printable ASCII at byte {bad}"
        ));
    }
    let (scheme, _) = raw
        .split_once(':')
        .ok_or_else(|| "deeplink has no scheme".to_string())?;
    let lower = scheme.to_ascii_lowercase();
    let scheme = SCHEMES.iter().find(|s| **s == lower).ok_or_else(|| {
        format!(
            "deeplink has scheme {lower:?}; Tonic handles {}",
            SCHEMES.join(" and ")
        )
    })?;
    Ok(JoinUrl {
        raw: raw.to_string(),
        scheme,
    })
}

const SERVER_SELECTING: [&str; 5] = [
    "accesscode",
    "linkcode",
    "reservedserveraccesscode",
    "gameid",
    "jobid",
];

fn server_key(launcher_key: &str) -> Option<&'static str> {
    match launcher_key {
        "accesscode" => Some("accessCode"),
        "linkcode" => Some("linkCode"),
        "reservedserveraccesscode" => Some("reservedServerAccessCode"),
        "gameid" | "jobid" => Some("gameInstanceId"),
        _ => None,
    }
}

/// What [`translate`] made of the link.
#[derive(Debug)]
pub enum Translated {
    /// Already in a form the engine's own pattern matches. Deliver it unchanged.
    AsIs,
    /// A desktop link, rewritten into the mobile form. `dropped` names the
    /// launcher-URL parameters that were not carried.
    To { url: JoinUrl, dropped: Vec<String> },
    /// A desktop link this will not translate, and why — in parameter names,
    /// never values.
    Refused(String),
}

/// `TONIC_DEEPLINK_CARRY_TICKET=1` — pass the browser's sign-in ticket on.
/// Off unless asked for because `gameinfo` is a live one-time credential.
pub fn carry_ticket() -> bool {
    carry_ticket_cell().load(std::sync::atomic::Ordering::Relaxed)
}

fn carry_ticket_cell() -> &'static std::sync::atomic::AtomicBool {
    static ON: std::sync::OnceLock<std::sync::atomic::AtomicBool> = std::sync::OnceLock::new();
    ON.get_or_init(|| {
        std::sync::atomic::AtomicBool::new(matches!(
            std::env::var("TONIC_DEEPLINK_CARRY_TICKET").ok().as_deref(),
            Some("1")
        ))
    })
}

/// Change whether a browser sign-in ticket is passed on, in a running client.
pub fn set_carry_ticket(on: bool) {
    carry_ticket_cell().store(on, std::sync::atomic::Ordering::Relaxed);
}

fn ticket_shaped(ticket: &str) -> bool {
    !ticket.is_empty()
        && ticket.len() <= 2048
        && ticket
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~'))
}

fn url_value_safe(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 256
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~'))
}

/// Rewrite roblox.com's desktop launch link into the mobile one the engine
/// matches, or say why not.
pub fn translate(url: &JoinUrl) -> Translated {
    let Some(payload) = url.desktop_payload() else {
        return Translated::AsIs;
    };

    let mut launch_mode = None;
    let mut launcher = None;
    let mut ticket = None;
    for token in payload.split('+') {
        let Some((key, value)) = token.split_once(':') else {
            continue;
        };
        match key.to_ascii_lowercase().as_str() {
            "launchmode" => launch_mode = Some(value),
            "placelauncherurl" => launcher = Some(value),
            "gameinfo" => ticket = Some(value),
            _ => {}
        }
    }

    if let Some(mode) = launch_mode {
        if !mode.eq_ignore_ascii_case("play") {
            return Translated::Refused(
                "this link's launchmode is not play, so it is not a request to join an experience"
                    .into(),
            );
        }
    }

    let Some(launcher) = launcher else {
        return Translated::Refused(
            "this link carries no placelauncherurl, so there is no place id in it to translate"
                .into(),
        );
    };
    let launcher = match percent_decode(launcher) {
        Ok(v) => v,
        Err(e) => return Translated::Refused(format!("its placelauncherurl {e}")),
    };

    let query = launcher.split_once('?').map(|(_, q)| q).unwrap_or_default();
    let mut place = None;
    let mut server: Vec<(&'static str, &str)> = Vec::new();
    let mut blocking: Vec<&str> = Vec::new();
    let mut dropped: Vec<String> = Vec::new();
    for pair in query.split('&') {
        let Some((key, value)) = pair.split_once('=') else {
            continue;
        };
        let lower = key.to_ascii_lowercase();
        if lower == "placeid" {
            place = Some(value);
        } else if let Some(known) = SERVER_SELECTING.iter().find(|s| **s == lower) {
            match (server_key(known), url_value_safe(value)) {
                (Some(engine_key), true) => server.push((engine_key, value)),
                _ => blocking.push(known),
            }
        } else if is_identifier(key) {
            dropped.push(key.to_string());
        }
    }

    if !blocking.is_empty() {
        return Translated::Refused(format!(
            "its placelauncherurl carries {} in a form Tonic cannot pass on safely; carrying \
             only the place id would join a different server from the one clicked",
            blocking.join(", ")
        ));
    }
    let Some(place) = place else {
        return Translated::Refused(
            "its placelauncherurl names no placeId, so there is nothing to join".into(),
        );
    };
    if place.is_empty() || place.len() > 20 || !place.bytes().all(|b| b.is_ascii_digit()) {
        return Translated::Refused(
            "its placelauncherurl's placeId is not a number, and Tonic will not invent one".into(),
        );
    }

    let carried = ticket
        .filter(|_| carry_ticket())
        .filter(|t| ticket_shaped(t));
    let suffix = match carried {
        Some(t) => format!("&ticket={t}"),
        None => String::new(),
    };

    let mut selecting = String::new();
    for (key, value) in &server {
        selecting.push('&');
        selecting.push_str(key);
        selecting.push('=');
        selecting.push_str(value);
    }
    match validate(&format!(
        "roblox://experiences/start?placeId={place}{selecting}{suffix}"
    )) {
        Ok(url) => Translated::To { url, dropped },
        Err(e) => Translated::Refused(format!(
            "the link it translates to is not one Tonic takes: {e}"
        )),
    }
}

/// Undo the percent-encoding on a desktop link's `placelauncherurl`.
fn percent_decode(s: &str) -> Result<String, String> {
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'%' {
            out.push(bytes[i] as char);
            i += 1;
            continue;
        }
        let hex = bytes
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok())
            .ok_or_else(|| "ends in a percent escape that is cut short".to_string())?;
        let byte = u8::from_str_radix(hex, 16)
            .map_err(|_| "has a percent escape that is not two hexadecimal digits".to_string())?;
        if !(0x20..=0x7e).contains(&byte) {
            return Err("has a percent escape for a character that is not printable".into());
        }
        out.push(byte as char);
        i += 3;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "roblox-player://placeId=1818&launchData=hello";

    fn desktop(launcher_query: &str) -> String {
        let encoded = launcher_query
            .replace('%', "%25")
            .replace(':', "%3A")
            .replace('/', "%2F")
            .replace('?', "%3F")
            .replace('&', "%26")
            .replace('=', "%3D");
        format!(
            "roblox-player:1+launchmode:play+gameinfo:SYNTHETIC-NOT-A-TICKET\
             +placelauncherurl:{encoded}+launchtime:1754179200000+browsertrackerid:1\
             +robloxLocale:en_us+gameLocale:en_us"
        )
    }

    const LAUNCHER: &str =
        "https://assetgame.roblox.com/game/PlaceLauncher.ashx?request=RequestGame\
         &browserTrackerId=1&placeId=1818&isPlayTogetherGame=false";

    #[test]
    fn accepts_both_schemes() {
        assert_eq!(validate(SAMPLE).unwrap().scheme(), "roblox-player");
        assert_eq!(
            validate("roblox://placeId=1818").unwrap().scheme(),
            "roblox"
        );
    }

    #[test]
    fn scheme_is_case_insensitive() {
        assert_eq!(
            validate("ROBLOX-PLAYER://placeId=1").unwrap().scheme(),
            "roblox-player"
        );
    }

    #[test]
    fn rejects_other_schemes() {
        for bad in [
            "http://roblox.com",
            "file:///etc/passwd",
            "javascript:alert(1)",
        ] {
            assert!(validate(bad).is_err(), "{bad} should not be accepted");
        }
    }

    #[test]
    fn rejects_a_missing_scheme() {
        assert!(validate("placeId=1818").is_err());
    }

    #[test]
    fn rejects_control_characters() {
        assert!(validate("roblox://placeId=1\n[deeplink] joined").is_err());
        assert!(validate("roblox://place\0id=1").is_err());
        assert!(validate("roblox://placeId=1 2").is_err());
    }

    #[test]
    fn rejects_an_overlong_url() {
        let long = format!("roblox://launchData={}", "a".repeat(MAX_LEN));
        assert!(validate(&long).is_err());
    }

    #[test]
    fn rejects_an_empty_url() {
        assert!(validate("").is_err());
    }

    #[test]
    fn describe_never_shows_a_value() {
        let u = validate("roblox-player://placeId=1818&accessCode=SECRETVALUE").unwrap();
        let d = u.describe();
        assert!(d.contains("placeId"), "{d}");
        assert!(d.contains("accessCode"), "{d}");
        assert!(!d.contains("SECRETVALUE"), "{d}");
        assert!(!d.contains("1818"), "{d}");
        assert!(!format!("{u:?}").contains("SECRETVALUE"));
    }

    #[test]
    fn parameter_names_are_visible_without_values() {
        let u = validate("roblox://experiences/start?placeId=1&ticket=SECRETVALUE").unwrap();
        assert_eq!(u.parameter_names(), vec!["placeId", "ticket"]);
        let u = validate(SAMPLE).unwrap();
        assert_eq!(u.parameter_names(), vec!["placeId", "launchData"]);
    }

    #[test]
    fn expose_returns_the_url_unchanged() {
        assert_eq!(validate(SAMPLE).unwrap().expose(), SAMPLE);
    }

    #[test]
    fn the_ticket_is_not_carried_by_default() {
        assert!(
            !super::carry_ticket(),
            "no variable set, so nothing is carried"
        );
    }

    #[test]
    fn a_ticket_with_url_syntax_in_it_cannot_add_a_parameter() {
        for bad in [
            "a&b=c",
            "x?y",
            "has space",
            "semi;colon",
            "hash#frag",
            "",
            "sla/sh",
        ] {
            assert!(
                !super::ticket_shaped(bad),
                "{bad:?} must not pass the shape check"
            );
        }
        for good in [
            "AbC123",
            "with-dash",
            "with.dot",
            "with_under",
            "with~tilde",
        ] {
            assert!(
                super::ticket_shaped(good),
                "{good:?} is ticket-shaped and must pass"
            );
        }
        assert!(
            !super::ticket_shaped(&"a".repeat(2049)),
            "a ticket has a length bound"
        );
    }

    #[test]
    fn a_desktop_link_never_prints_its_ticket() {
        let u = validate(&desktop(LAUNCHER)).unwrap();
        for rendered in [u.describe(), format!("{u:?}")] {
            assert!(!rendered.contains("SYNTHETIC"), "{rendered}");
            assert!(!rendered.contains("1818"), "{rendered}");
            assert!(!rendered.contains("assetgame"), "{rendered}");
            assert!(rendered.contains("gameinfo"), "{rendered}");
            assert!(rendered.contains("placelauncherurl"), "{rendered}");
            assert!(rendered.contains("launchmode"), "{rendered}");
        }
    }

    #[test]
    fn a_plus_inside_a_ticket_does_not_become_a_parameter_name() {
        let u = validate("roblox-player:1+gameinfo:AAAA+BBBB==+launchmode:play").unwrap();
        let d = u.describe();
        assert!(!d.contains("BBBB"), "{d}");
        assert!(d.contains("gameinfo") && d.contains("launchmode"), "{d}");
    }

    #[test]
    fn a_desktop_link_becomes_the_mobile_link_that_was_measured_to_work() {
        match translate(&validate(&desktop(LAUNCHER)).unwrap()) {
            Translated::To { url, dropped } => {
                assert_eq!(url.expose(), "roblox://experiences/start?placeId=1818");
                assert_eq!(url.scheme(), "roblox");
                assert!(dropped.contains(&"request".to_string()), "{dropped:?}");
                assert!(
                    dropped.contains(&"browserTrackerId".to_string()),
                    "{dropped:?}"
                );
                assert!(!dropped.contains(&"placeId".to_string()), "{dropped:?}");
            }
            other => panic!("a plain play link should translate: {other:?}"),
        }
    }

    #[test]
    fn a_desktop_link_reshaped_into_a_url_still_translates() {
        let reshaped = desktop(LAUNCHER).replacen("roblox-player:", "roblox-player:///", 1);
        match translate(&validate(&reshaped).unwrap()) {
            Translated::To { url, .. } => {
                assert_eq!(url.expose(), "roblox://experiences/start?placeId=1818")
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_link_that_picks_a_particular_server_carries_it() {
        for (query, engine_key) in [
            (
                "https://x/PlaceLauncher.ashx?placeId=1818&accessCode=abc",
                "accessCode",
            ),
            (
                "https://x/PlaceLauncher.ashx?placeId=1818&linkCode=abc",
                "linkCode",
            ),
            (
                "https://x/PlaceLauncher.ashx?placeId=1818&gameId=abc",
                "gameInstanceId",
            ),
            (
                "https://x/PlaceLauncher.ashx?placeId=1818&jobId=abc",
                "gameInstanceId",
            ),
            (
                "https://x/PlaceLauncher.ashx?placeId=1818&reservedServerAccessCode=abc",
                "reservedServerAccessCode",
            ),
        ] {
            match translate(&validate(&desktop(query)).unwrap()) {
                Translated::To { url, .. } => {
                    let want = format!("placeId=1818&{engine_key}=abc");
                    assert!(
                        url.expose().contains(&want),
                        "{query} gave {}",
                        url.expose()
                    );
                }
                other => panic!("{query} should translate: {other:?}"),
            }
        }
    }

    #[test]
    fn a_server_code_that_cannot_be_carried_is_refused_by_name() {
        let query = "https://x/PlaceLauncher.ashx?placeId=1818&accessCode=ab/cd";
        match translate(&validate(&desktop(query)).unwrap()) {
            Translated::Refused(why) => {
                assert!(why.contains("accesscode"), "{why}");
                assert!(
                    !why.contains("ab/cd"),
                    "the reason must not carry a value: {why}"
                );
            }
            other => panic!("{query} should be refused: {other:?}"),
        }
    }

    #[test]
    fn a_launcher_url_with_no_place_id_is_refused_rather_than_invented() {
        let l = "https://x/PlaceLauncher.ashx?request=RequestFollowUser&userId=1";
        assert!(matches!(
            translate(&validate(&desktop(l)).unwrap()),
            Translated::Refused(_)
        ));
    }

    #[test]
    fn a_place_id_that_is_not_a_number_is_refused() {
        for bad in [
            "1818x",
            "1818%26accessCode%3Dabc",
            "",
            "9".repeat(21).as_str(),
        ] {
            let l = format!("https://x/PlaceLauncher.ashx?placeId={bad}");
            match translate(&validate(&desktop(&l)).unwrap()) {
                Translated::Refused(_) => {}
                other => panic!("placeId={bad:?} should be refused: {other:?}"),
            }
        }
    }

    #[test]
    fn a_link_that_is_not_asking_to_play_is_refused() {
        let link = desktop(LAUNCHER).replace("launchmode:play", "launchmode:edit");
        match translate(&validate(&link).unwrap()) {
            Translated::Refused(why) => assert!(why.contains("launchmode"), "{why}"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_desktop_link_without_a_launcher_url_is_refused() {
        let link = "roblox-player:1+launchmode:play+gameinfo:SYNTHETIC-NOT-A-TICKET";
        match translate(&validate(link).unwrap()) {
            Translated::Refused(why) => assert!(why.contains("placelauncherurl"), "{why}"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_mobile_link_is_left_alone() {
        for link in [
            "roblox://experiences/start?placeId=1818",
            "roblox-player://placeId=1818",
        ] {
            assert!(
                matches!(translate(&validate(link).unwrap()), Translated::AsIs),
                "{link}"
            );
        }
    }

    #[test]
    fn a_malformed_percent_escape_refuses_rather_than_salvages() {
        for launcher in [
            "https%3A%2F%2Fx%3FplaceId%3D1818%2",
            "https%3A%2Fx%3FplaceId%3D18%ZZ",
        ] {
            let link = format!("roblox-player:1+launchmode:play+placelauncherurl:{launcher}");
            assert!(matches!(
                translate(&validate(&link).unwrap()),
                Translated::Refused(_)
            ));
        }
    }

    #[test]
    fn percent_decoding_is_exact() {
        assert_eq!(percent_decode("a%3Db%26c").unwrap(), "a=b&c");
        assert_eq!(percent_decode("%25").unwrap(), "%");
        assert_eq!(percent_decode("plain").unwrap(), "plain");
        assert!(percent_decode("a%0Ab").is_err());
        assert!(percent_decode("a%00b").is_err());
    }
}
