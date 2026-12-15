//! Roblox's client settings document, fetched, cached and merged with flags.
//!
//! Adapted from Cordial's `client_settings.rs` (GPL-3.0-or-later). The default
//! document is the engine's own `/v2/settings-compressed/application/
//! GoogleAndroidApp.zst` fetched through `ureq` and decompressed with `zstd`.

use crate::update::http;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const ENGINE_URL: &str =
    "https://clientsettingscdn.roblox.com/v2/settings-compressed/application/GoogleAndroidApp.zst";
const URL: &str = "https://clientsettingscdn.roblox.com/v2/settings/application/AndroidApp";
const MAX_AGE: Duration = Duration::from_secs(6 * 60 * 60);

fn cache_base() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .unwrap_or_else(std::env::temp_dir)
        .join("tonic")
}

fn cache_path() -> PathBuf {
    cache_base().join("clientsettings.json")
}

fn engine_cache_path() -> PathBuf {
    cache_base().join("enginesettings.json")
}

fn fetch_and_decompress_with(
    url: &str,
    fetch: &mut dyn FnMut(&str) -> Result<Vec<u8>, String>,
) -> Result<String, String> {
    let raw = fetch(url)?;
    if url.ends_with(".zst") {
        let decompressed =
            zstd::stream::decode_all(Cursor::new(raw)).map_err(|e| format!("zstd decode: {e}"))?;
        String::from_utf8(decompressed).map_err(|e| format!("not utf-8: {e}"))
    } else {
        String::from_utf8(raw).map_err(|e| format!("not utf-8: {e}"))
    }
}

fn fetch_url_bytes(url: &str) -> Result<Vec<u8>, String> {
    http::get_bytes(url).map_err(|e| e.to_string())
}

fn fresh(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    let age = SystemTime::now()
        .duration_since(meta.modified().ok()?)
        .ok()?;
    (age < MAX_AGE).then(|| std::fs::read_to_string(path).ok())?
}

fn plausible(body: &str) -> bool {
    body.contains("\"applicationSettings\"")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Explicit,
    FreshCache,
    Fetched,
    StaleCache,
    Nothing(String),
    EngineDocumentCached,
    EngineDocumentFetched,
}

impl std::fmt::Display for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Source::Explicit => write!(f, "--client-settings"),
            Source::FreshCache => write!(f, "cache"),
            Source::Fetched => write!(f, "fetched"),
            Source::EngineDocumentCached => write!(f, "engine document, cache"),
            Source::EngineDocumentFetched => write!(f, "engine document, fetched"),
            Source::StaleCache => write!(f, "stale cache, fetch failed"),
            Source::Nothing(why) => write!(f, "nothing: {why}"),
        }
    }
}

pub fn load(explicit: Option<&str>) -> Option<String> {
    load_reporting(explicit).0
}

pub fn load_reporting(explicit: Option<&str>) -> (Option<String>, Source) {
    let start = std::time::Instant::now();
    let (body, source) = load_base(explicit);
    println!(
        "  [settings] load took {}ms ({source})",
        start.elapsed().as_millis()
    );
    (body.map(apply_overrides), source)
}

fn load_base(explicit: Option<&str>) -> (Option<String>, Source) {
    load_base_with(explicit, &cache_base(), &mut fetch_url_bytes)
}

fn load_base_with(
    explicit: Option<&str>,
    cache_dir: &Path,
    fetch: &mut dyn FnMut(&str) -> Result<Vec<u8>, String>,
) -> (Option<String>, Source) {
    if let Some(path) = explicit {
        return match std::fs::read_to_string(path) {
            Ok(body) => (Some(body), Source::Explicit),
            Err(e) => {
                let why = format!("--client-settings {path}: {e}");
                println!("  [settings] {why}");
                (None, Source::Nothing(why))
            }
        };
    }

    if std::env::var("TONIC_ENGINE_SETTINGS").as_deref() != Ok("0") {
        let cache = cache_dir.join("enginesettings.json");
        if let Some(body) = fresh(&cache) {
            return (Some(body), Source::EngineDocumentCached);
        }
        return match fetch_and_decompress_with(ENGINE_URL, fetch) {
            Ok(body) if plausible(&body) => {
                let _ = std::fs::create_dir_all(cache_dir);
                let _ = std::fs::write(&cache, &body);
                (Some(body), Source::EngineDocumentFetched)
            }
            Ok(_) => {
                let why =
                    format!("{ENGINE_URL} answered with something that is not a settings document");
                match std::fs::read_to_string(&cache) {
                    Ok(body) => (Some(body), Source::StaleCache),
                    Err(_) => (None, Source::Nothing(why)),
                }
            }
            Err(why) => match std::fs::read_to_string(&cache) {
                Ok(body) => (Some(body), Source::StaleCache),
                Err(_) => (None, Source::Nothing(why)),
            },
        };
    }

    let cache = cache_dir.join("clientsettings.json");
    if let Some(body) = fresh(&cache) {
        return (Some(body), Source::FreshCache);
    }
    match fetch_and_decompress_with(URL, fetch) {
        Ok(body) if plausible(&body) => {
            let _ = std::fs::create_dir_all(cache_dir);
            let _ = std::fs::write(&cache, &body);
            (Some(body), Source::Fetched)
        }
        Ok(_) => {
            let why = format!("{URL} answered with something that is not a settings document");
            match std::fs::read_to_string(&cache) {
                Ok(body) => (Some(body), Source::StaleCache),
                Err(_) => (None, Source::Nothing(why)),
            }
        }
        Err(why) => match std::fs::read_to_string(&cache) {
            Ok(body) => (Some(body), Source::StaleCache),
            Err(_) => (None, Source::Nothing(why)),
        },
    }
}

/// Keys in the flag layers that belong to Tonic rather than to Roblox.
pub(crate) fn is_roblox_flag(key: &str) -> bool {
    !key.starts_with("Tonic") && !key.starts_with("Cordial")
}

fn apply_overrides(doc: String) -> String {
    let resolved = crate::flags::resolve(crate::flags::collect());
    if resolved.is_empty() {
        return doc;
    }
    let overrides = roblox_overrides(&resolved);
    match merge(&doc, overrides) {
        Ok((merged, _)) => {
            crate::flags::report(&resolved);
            merged
        }
        Err(why) => {
            println!("  [flags] {why}; ignoring overrides");
            doc
        }
    }
}

fn roblox_overrides(
    resolved: &std::collections::BTreeMap<String, crate::flags::Resolved>,
) -> serde_json::Map<String, serde_json::Value> {
    resolved
        .iter()
        .filter(|(k, _)| is_roblox_flag(k))
        .map(|(k, r)| (k.clone(), serde_json::Value::String(r.value.clone())))
        .collect()
}

pub struct Reapply {
    pub body: String,
    pub overrides: usize,
    pub source: Source,
    pub load: Duration,
    pub merge: Duration,
}

pub fn reapply_document(force: bool) -> Result<Option<Reapply>, String> {
    let t0 = std::time::Instant::now();
    let resolved = crate::flags::resolve(crate::flags::collect());
    if !force && !crate::flag_reapply::needs_reapply(&resolved) {
        return Ok(None);
    }
    let resolve_time = t0.elapsed();
    let t1 = std::time::Instant::now();
    let (base, source) = load_base(None);
    let load = t1.elapsed();
    let base = base.ok_or_else(|| match &source {
        Source::Nothing(why) => format!("no base document: {why}"),
        other => format!("no base document ({other})"),
    })?;
    let t2 = std::time::Instant::now();
    let (body, overrides) = merge(&base, roblox_overrides(&resolved)).map_err(str::to_string)?;
    Ok(Some(Reapply {
        body,
        overrides,
        source,
        load,
        merge: resolve_time + t2.elapsed(),
    }))
}

fn merge(
    doc: &str,
    overrides: serde_json::Map<String, serde_json::Value>,
) -> Result<(String, usize), &'static str> {
    let mut parsed: serde_json::Value =
        serde_json::from_str(doc).map_err(|_| "the settings document did not parse")?;
    let app = parsed
        .get_mut("applicationSettings")
        .and_then(serde_json::Value::as_object_mut)
        .ok_or("no applicationSettings object")?;
    let mut applied = 0usize;
    for (k, v) in overrides {
        let as_string = match v {
            serde_json::Value::String(s) => s,
            other => other.to_string(),
        };
        app.insert(k, serde_json::Value::String(as_string));
        applied += 1;
    }
    let out =
        serde_json::to_string(&parsed).map_err(|_| "the merged document did not serialise")?;
    Ok((out, applied))
}

/// Fuzz entry point for the settings parser/merger. Never panics.
pub fn fuzz_parse(data: &[u8]) -> usize {
    let doc = String::from_utf8_lossy(data);
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&doc) else {
        return 0;
    };
    let keys = value
        .get("applicationSettings")
        .and_then(serde_json::Value::as_object)
        .map(|o| o.len())
        .unwrap_or(0);
    let _ = merge(&doc, serde_json::Map::new());
    keys
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tonic-settings-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn an_error_body_is_not_mistaken_for_settings() {
        let err = r#"{"errors":[{"code":1,"message":"The application name is invalid."}]}"#;
        assert!(!plausible(err));
        assert!(plausible(r#"{"applicationSettings":{"FFlagX":"True"}}"#));
    }

    #[test]
    fn merge_replaces_existing_flags_and_converts_scalars() {
        let doc = r#"{"applicationSettings":{"DFFlagX":"True","FFlagY":"False"}}"#;
        let mut map = serde_json::Map::new();
        map.insert("DFFlagX".into(), serde_json::json!(false));
        map.insert("FIntA".into(), serde_json::json!(7));
        let (out, n) = merge(doc, map).unwrap();
        assert_eq!(n, 2);
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["applicationSettings"]["DFFlagX"], "false");
        assert_eq!(v["applicationSettings"]["FIntA"], "7");
        assert_eq!(v["applicationSettings"]["FFlagY"], "False");
    }

    #[test]
    fn an_explicit_path_bypasses_the_network() {
        let dir = scratch("explicit");
        let p = dir.join("settings.json");
        std::fs::write(&p, r#"{"applicationSettings":{}}"#).unwrap();
        let (body, source) = load_base_with(Some(p.to_str().unwrap()), &dir, &mut |_| {
            Err("no network".into())
        });
        assert_eq!(body.as_deref(), Some(r#"{"applicationSettings":{}}"#));
        assert!(matches!(source, Source::Explicit));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_unreadable_explicit_path_says_why() {
        let dir = scratch("missing");
        let (body, source) =
            load_base_with(Some("/nonexistent/tonic-settings.json"), &dir, &mut |_| {
                Err("no network".into())
            });
        assert!(body.is_none());
        let Source::Nothing(why) = source else {
            panic!("expected Nothing");
        };
        assert!(why.contains("/nonexistent/tonic-settings.json"), "{why}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mocked_compressed_fetch_populates_the_cache_without_network() {
        let dir = scratch("mock-fetch");
        let body = r#"{"applicationSettings":{"FFlagTest":"True"}}"#;
        let compressed = zstd::stream::encode_all(Cursor::new(body.as_bytes()), 0).unwrap();
        let mut asked = String::new();
        let (loaded, source) = load_base_with(None, &dir, &mut |url| {
            asked = url.to_string();
            Ok(compressed.clone())
        });
        assert_eq!(asked, ENGINE_URL);
        assert_eq!(loaded.as_deref(), Some(body));
        assert!(matches!(source, Source::EngineDocumentFetched));
        assert!(dir.join("enginesettings.json").is_file());
        // Second call uses the fresh cache and never invokes the fetch closure.
        let (again, source) = load_base_with(None, &dir, &mut |_| {
            panic!("cache should have answered");
        });
        assert_eq!(again.as_deref(), Some(body));
        assert!(matches!(source, Source::EngineDocumentCached));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_bad_mocked_response_is_not_cached() {
        let dir = scratch("mock-bad");
        let compressed = zstd::stream::encode_all(Cursor::new(b"{}"), 0).unwrap();
        let (loaded, source) = load_base_with(None, &dir, &mut |_| Ok(compressed.clone()));
        assert!(loaded.is_none());
        assert!(matches!(source, Source::Nothing(_)));
        assert!(!dir.join("enginesettings.json").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tonic_owned_keys_do_not_reach_roblox_settings() {
        assert!(!is_roblox_flag("TonicGraphicsMode"));
        assert!(!is_roblox_flag("CordialGraphicsBackend"));
        for key in ["DFFlagX", "FFlagDebugDisplayFPS", "FStringTest"] {
            assert!(is_roblox_flag(key), "{key}");
        }
    }

    #[test]
    fn fuzz_parse_never_panics() {
        assert_eq!(fuzz_parse(b"not json"), 0);
        assert_eq!(
            fuzz_parse(br#"{"applicationSettings":{"A":"1","B":"2"}}"#),
            2
        );
    }
}
