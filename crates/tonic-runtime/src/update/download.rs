//! Streaming APK downloads with size limits and optional SHA-256 checking.
//!
//! Adapted from Cordial's `crates/cordial-update/src/download.rs`
//! (GPL-3.0-or-later), with metered/update-setting gating removed and every
//! request routed through `url_policy`'s redirect-safe walker. Signature
//! verification against `roblox-signing-certificates.json` is the stronger
//! trust check and still runs before extraction.

use super::url_policy;
use super::Unreachable;
use crate::sha256::{Hasher, Sha256Hash};
use std::fmt;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub url: String,
    pub hash: Option<Sha256Hash>,
}

pub const URL_ENV: &str = "TONIC_ROBLOX_APK_URL";
pub const HASH_ENV: &str = "TONIC_ROBLOX_APK_SHA256";
pub const SPLIT_URL_ENV: &str = "TONIC_ROBLOX_SPLIT_APK_URL";
pub const SPLIT_HASH_ENV: &str = "TONIC_ROBLOX_SPLIT_APK_SHA256";

pub const DEPLOY_HISTORY: &str = "https://setup.rbxcdn.com/DeployHistory.txt";
pub const ANDROID_DEPLOY_HISTORY: &str = "https://setup.rbxcdn.com/android/DeployHistory.txt";

impl Source {
    pub fn new(url: impl Into<String>, hash: Sha256Hash) -> Result<Self, Refusal> {
        Self::new_url(url).map(|mut s| {
            s.hash = Some(hash);
            s
        })
    }

    pub fn new_url(url: impl Into<String>) -> Result<Self, Refusal> {
        let url = url.into();
        if !url.starts_with("https://") {
            return Err(Refusal::NotHttps(url));
        }
        Ok(Source { url, hash: None })
    }

    pub fn official() -> Result<Self, Refusal> {
        Err(Refusal::NoSource(
            "Roblox publishes no standalone Android download; Tonic downloads from \
             the APKPure mirror only when Roblox's signing certificate signs the archive."
                .to_string(),
        ))
    }

    pub fn configured() -> Result<Self, Refusal> {
        Source::from_env(URL_ENV, HASH_ENV).unwrap_or_else(Source::official)
    }

    pub fn from_env(url_env: &str, hash_env: &str) -> Option<Result<Self, Refusal>> {
        let url = std::env::var(url_env).ok().filter(|s| !s.trim().is_empty());
        let hash = std::env::var(hash_env)
            .ok()
            .filter(|s| !s.trim().is_empty());
        match (url, hash) {
            (None, None) => None,
            (Some(_), None) => Some(Err(Refusal::NoSource(format!(
                "{url_env} is set and {hash_env} is not. Tonic will not download a build \
                 whose hash it cannot check."
            )))),
            (None, Some(_)) => Some(Err(Refusal::NoSource(format!(
                "{hash_env} is set and {url_env} is not, so there is nothing to fetch."
            )))),
            (Some(url), Some(hash)) => Some(
                Sha256Hash::parse(hash.trim())
                    .map_err(|why| Refusal::NoSource(format!("{hash_env}: {why}")))
                    .and_then(|hash| Source::new(url.trim(), hash)),
            ),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parts {
    pub base: Source,
    pub split: Option<Source>,
}

impl Parts {
    pub fn named(&self) -> Vec<(&'static str, &Source)> {
        let mut parts: Vec<(&'static str, &Source)> = vec![(super::install::BASE_APK, &self.base)];
        if let Some(split) = &self.split {
            parts.push((super::install::SPLIT_APK, split));
        }
        parts
    }

    pub fn official() -> Result<Self, Refusal> {
        Source::official().map(|base| Parts { base, split: None })
    }

    pub fn configured() -> Result<Self, Refusal> {
        let Some(base) = Source::from_env(URL_ENV, HASH_ENV) else {
            return Parts::official();
        };
        let base = base?;
        let split = Source::from_env(SPLIT_URL_ENV, SPLIT_HASH_ENV).transpose()?;
        Ok(Parts { base, split })
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub max_bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_bytes: 512 * 1024 * 1024,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    NoSource(String),
    NotHttps(String),
    Unreachable(Unreachable),
    TooLarge {
        url: String,
        limit: u64,
    },
    HashMismatch {
        url: String,
        expected: String,
        actual: String,
    },
    Io {
        path: String,
        why: String,
    },
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::NoSource(why) => f.write_str(why),
            Refusal::NotHttps(url) => {
                write!(f, "Tonic only downloads over https, and {url} is not")
            }
            Refusal::Unreachable(u) => write!(f, "{u}"),
            Refusal::TooLarge { url, limit } => {
                write!(f, "the download from {url} was over {limit} bytes")
            }
            Refusal::HashMismatch {
                url,
                expected,
                actual,
            } => write!(
                f,
                "the download from {url} did not match its checksum ({actual}, expected {expected})"
            ),
            Refusal::Io { path, why } => write!(f, "{path}: {why}"),
        }
    }
}

impl std::error::Error for Refusal {}

impl From<Unreachable> for Refusal {
    fn from(u: Unreachable) -> Self {
        Refusal::Unreachable(u)
    }
}

pub type Progress<'a> = &'a mut dyn FnMut(u64, Option<u64>);

pub fn fetch(source: &Source, into: &Path, progress: Progress<'_>) -> Result<PathBuf, Refusal> {
    fetch_with(source, into, Limits::default(), progress)
}

pub fn fetch_named(
    source: &Source,
    into: &Path,
    name: &str,
    progress: Progress<'_>,
) -> Result<PathBuf, Refusal> {
    fetch_named_with(source, into, name, Limits::default(), progress)
}

pub fn fetch_named_with(
    source: &Source,
    into: &Path,
    name: &str,
    limits: Limits,
    progress: Progress<'_>,
) -> Result<PathBuf, Refusal> {
    std::fs::create_dir_all(into).map_err(|e| Refusal::Io {
        path: into.display().to_string(),
        why: e.to_string(),
    })?;
    let partial = into.join(format!("{name}.partial"));
    let final_path = into.join(name);
    match stream_to(source, &partial, limits, progress) {
        Ok(()) => {
            std::fs::rename(&partial, &final_path).map_err(|e| {
                let _ = std::fs::remove_file(&partial);
                Refusal::Io {
                    path: final_path.display().to_string(),
                    why: e.to_string(),
                }
            })?;
            Ok(final_path)
        }
        Err(e) => {
            let _ = std::fs::remove_file(&partial);
            Err(e)
        }
    }
}

pub fn fetch_with(
    source: &Source,
    into: &Path,
    limits: Limits,
    progress: Progress<'_>,
) -> Result<PathBuf, Refusal> {
    fetch_named_with(source, into, &file_name_for(&source.url), limits, progress)
}

fn stream_to(
    source: &Source,
    partial: &Path,
    limits: Limits,
    progress: Progress<'_>,
) -> Result<(), Refusal> {
    let host = url_policy::host_of(&source.url)?;
    // Subdomains of the caller-supplied host are allowed so CDN redirects
    // work; redirects to any other domain remain refused.
    let allowed = url_policy::Allowed::any_of([host]);
    let agent = url_policy::agent_with_user_agent(
        Duration::from_secs(30),
        Duration::from_secs(900),
        super::http::MIRROR_USER_AGENT,
    );
    let (final_url, mut response) = url_policy::walk(&agent, &source.url, &allowed, &[])?;

    let status = response.status().as_u16();
    if !(200..300).contains(&status) {
        let body = response
            .body_mut()
            .with_config()
            .limit(4096)
            .read_to_string()
            .unwrap_or_default();
        return Err(Unreachable::Status {
            url: final_url,
            status,
            body,
        }
        .into());
    }
    let declared = response.body().content_length();

    let mut body = response
        .body_mut()
        .with_config()
        .limit(limits.max_bytes + 1)
        .reader();
    let mut file = std::fs::File::create(partial).map_err(|e| Refusal::Io {
        path: partial.display().to_string(),
        why: e.to_string(),
    })?;

    let mut hasher = Hasher::new();
    let mut buf = vec![0u8; 256 * 1024];
    let mut total = 0u64;
    loop {
        let n = body.read(&mut buf).map_err(|e| Unreachable::Transport {
            url: final_url.clone(),
            why: e.to_string(),
        })?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > limits.max_bytes {
            return Err(Refusal::TooLarge {
                url: final_url,
                limit: limits.max_bytes,
            });
        }
        hasher.update(&buf[..n]);
        file.write_all(&buf[..n]).map_err(|e| Refusal::Io {
            path: partial.display().to_string(),
            why: e.to_string(),
        })?;
        progress(total, declared);
    }
    file.flush().map_err(|e| Refusal::Io {
        path: partial.display().to_string(),
        why: e.to_string(),
    })?;
    drop(file);

    if let Some(expected) = source.hash {
        let actual = hasher.finish();
        if actual != expected {
            return Err(Refusal::HashMismatch {
                url: final_url,
                expected: expected.to_string(),
                actual: actual.to_string(),
            });
        }
    }
    Ok(())
}

fn file_name_for(url: &str) -> String {
    let without_query = url.split(['?', '#']).next().unwrap_or(url);
    let last = without_query.rsplit('/').next().unwrap_or("");
    let plausible = !last.is_empty()
        && last != "."
        && last != ".."
        && !last.contains('/')
        && !last.contains('\\')
        && last.len() <= 128;
    if plausible {
        last.to_string()
    } else {
        super::install::BASE_APK.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_but_https_is_downloaded_from() {
        let h = Sha256Hash::of(b"");
        assert!(matches!(
            Source::new("http://example.invalid/base.apk", h),
            Err(Refusal::NotHttps(_))
        ));
        assert!(Source::new("file:///etc/passwd", h).is_err());
        assert!(Source::new("https://example.invalid/base.apk", h).is_ok());
        assert!(Source::new_url("https://example.invalid/base.apk").is_ok());
    }

    #[test]
    fn there_is_no_built_in_url_and_the_refusal_says_where_the_build_lives() {
        let e = Source::official().unwrap_err().to_string();
        assert!(e.contains("APKPure"), "{e}");
        assert!(e.contains("signing certificate"), "{e}");
    }

    #[test]
    fn the_file_name_comes_from_the_url_and_never_from_the_server() {
        assert_eq!(file_name_for("https://x.invalid/a/b/base.apk"), "base.apk");
        assert_eq!(
            file_name_for("https://x.invalid/base.apk?token=1"),
            "base.apk"
        );
        assert_eq!(file_name_for("https://x.invalid/"), "base.apk");
        assert_eq!(file_name_for("https://x.invalid/.."), "base.apk");
    }
}
