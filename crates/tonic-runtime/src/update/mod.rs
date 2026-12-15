//! APK acquisition, verification and extraction cache.
//!
//! Adapted from Cordial's `crates/cordial-update` (GPL-3.0-or-later) with
//! `zbus`, Deno, Quest and metered-download integration removed. Tonic reuses
//! its own `apk`, `apk_signature`, `sha256` and `version` modules for the
//! archive guards, Roblox signing-certificate pinning and version comparison.

pub mod cache;
pub mod download;
pub mod engine;
pub mod http;
pub mod install;
pub mod provider;
pub mod url_policy;

pub use crate::sha256::Sha256Hash;

/// Why something Tonic had to reach did not answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unreachable {
    Transport {
        url: String,
        why: String,
    },
    Status {
        url: String,
        status: u16,
        body: String,
    },
    Malformed {
        url: String,
        why: String,
    },
    Refused {
        what: String,
        why: String,
    },
    Cancelled,
    NoSource {
        why: String,
    },
}

impl std::fmt::Display for Unreachable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Unreachable::Refused { what, why } => write!(
                f,
                "the downloaded build was refused rather than installed: {why} ({what})"
            ),
            Unreachable::Cancelled => write!(f, "download stopped"),
            Unreachable::NoSource { why } => write!(f, "{why}"),
            Unreachable::Transport { url, why } => write!(f, "could not reach {url}: {why}"),
            Unreachable::Status { url, status, body } => {
                let body = body.trim();
                if body.is_empty() {
                    write!(f, "{url} answered HTTP {status}")
                } else {
                    write!(f, "{url} answered HTTP {status}: {}", first_line(body))
                }
            }
            Unreachable::Malformed { url, why } => {
                write!(f, "{url} sent a reply Tonic could not read: {why}")
            }
        }
    }
}

impl std::error::Error for Unreachable {}

fn first_line(body: &str) -> String {
    let line = body.lines().next().unwrap_or_default().trim();
    match line.char_indices().nth(200) {
        Some((cut, _)) => format!("{}…", &line[..cut]),
        None => line.to_string(),
    }
}
