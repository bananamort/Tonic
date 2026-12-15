//! Where the Roblox build comes from, as interchangeable sources.
//!
//! Adapted from Cordial's `crates/cordial-update/src/provider/mod.rs`
//! (GPL-3.0-or-later), keeping the provider abstraction and mandatory pinned
//! signature verification while dropping local imports, metered settings and
//! the Quest store.

use crate::update::{download, url_policy, Sha256Hash, Unreachable};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

pub mod mirror;

#[derive(Debug, Default)]
pub struct Cancel(AtomicBool);

impl Cancel {
    pub fn new() -> Self {
        Cancel(AtomicBool::new(false))
    }
    pub fn stop(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
    pub fn stopped(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
    pub fn check(&self) -> Result<(), Unreachable> {
        if self.stopped() {
            return Err(Unreachable::Cancelled);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Available {
    pub name: String,
    pub code: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Archives {
    pub base: PathBuf,
    pub split: PathBuf,
}

impl Archives {
    pub fn distinct(&self) -> Vec<&Path> {
        if self.base == self.split {
            vec![self.base.as_path()]
        } else {
            vec![self.base.as_path(), self.split.as_path()]
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Progress {
    Asking {
        provider: &'static str,
    },
    Fetching {
        file: String,
        done: u64,
        total: Option<u64>,
    },
    Verifying {
        file: String,
    },
}

pub trait Provider {
    fn name(&self) -> &'static str;
    fn needs_network(&self) -> bool;
    fn newest(&self, progress: &mut dyn FnMut(Progress)) -> Result<Available, Unreachable>;
    fn fetch(
        &self,
        version: &Available,
        cancel: &Cancel,
        into: &Path,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<Archives, Unreachable>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Want {
    Any,
    Newest,
}

pub fn all() -> Vec<Box<dyn Provider>> {
    vec![Box::new(mirror::ApkPure)]
}

pub fn named(name: &str) -> Option<Box<dyn Provider>> {
    all()
        .into_iter()
        .find(|p| p.name().eq_ignore_ascii_case(name))
}

/// A build that was obtained and checked against Roblox's pinned certificate.
///
/// Fields are private so every extraction path either goes through
/// [`Obtained`]'s verified constructors or retains responsibility for the
/// signature check itself.
#[derive(Debug, Clone)]
pub struct Obtained {
    archives: Archives,
    version: Available,
    provider: &'static str,
    certificate_sha256: String,
}

impl Obtained {
    pub fn archives(&self) -> &Archives {
        &self.archives
    }
    pub fn version(&self) -> &Available {
        &self.version
    }
    pub fn provider(&self) -> &'static str {
        self.provider
    }
    pub fn certificate_sha256(&self) -> &str {
        &self.certificate_sha256
    }
}

pub fn obtain(
    preferred: Option<&str>,
    want: Want,
    cancel: &Cancel,
    into: &Path,
    progress: &mut dyn FnMut(Progress),
) -> Result<Obtained, Unreachable> {
    cancel.check()?;
    let sources = match preferred {
        Some(name) => vec![named(name).ok_or_else(|| Unreachable::NoSource {
            why: format!(
                "there is no source called {name}. Tonic knows: {}",
                all()
                    .iter()
                    .map(|p| p.name())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        })?],
        None => all(),
    };
    obtain_from(
        sources,
        want,
        cancel,
        &crate::apk_signature::pinned(),
        into,
        progress,
    )
}

pub(crate) fn obtain_from(
    sources: Vec<Box<dyn Provider>>,
    _want: Want,
    cancel: &Cancel,
    trusted: &[String],
    into: &Path,
    progress: &mut dyn FnMut(Progress),
) -> Result<Obtained, Unreachable> {
    let mut absent: Vec<String> = Vec::new();
    for source in sources {
        let version = match source.newest(progress) {
            Ok(v) => v,
            Err(Unreachable::NoSource { why }) => {
                absent.push(format!("{}: {why}", source.name()));
                continue;
            }
            Err(e) => return Err(e),
        };
        cancel.check()?;
        let archives = match source.fetch(&version, cancel, into, progress) {
            Ok(a) => a,
            Err(Unreachable::NoSource { why }) => {
                absent.push(format!("{}: {why}", source.name()));
                continue;
            }
            Err(e) => return Err(e),
        };
        let certificate = verify_archives(&archives, cancel, trusted, progress)?;
        return Ok(Obtained {
            archives,
            version,
            provider: source.name(),
            certificate_sha256: certificate,
        });
    }
    Err(Unreachable::NoSource {
        why: format!("no source had a Roblox build.\n  {}", absent.join("\n  ")),
    })
}

/// Download one caller-supplied HTTPS URL and verify its Roblox signature.
///
/// The URL is checked against `url_policy` (HTTPS only, no credentials, host
/// locked across redirects, with subdomains of that host allowed so CDN
/// redirects work). The optional SHA-256 is an extra content check; the pinned
/// signing certificate is mandatory before the result is returned.
pub fn obtain_url(
    url: &str,
    hash: Option<Sha256Hash>,
    cancel: &Cancel,
    into: &Path,
    progress: &mut dyn FnMut(Progress),
) -> Result<Obtained, Unreachable> {
    cancel.check()?;
    let allowed = url_policy::Allowed::any_of([url_policy::host_of(url)?]);
    url_policy::check(url, &allowed)?;
    ensure_room(into)?;
    progress(Progress::Asking { provider: "url" });
    let source = download::Source {
        url: url.to_string(),
        hash,
    };
    let mut report = |done: u64, total: Option<u64>| {
        progress(Progress::Fetching {
            file: crate::update::install::BASE_APK.to_string(),
            done,
            total,
        });
    };
    let path = download::fetch_named(&source, into, crate::update::install::BASE_APK, &mut report)
        .map_err(download_refusal_to_unreachable)?;
    let archives = Archives {
        base: path.clone(),
        split: path,
    };
    let certificate =
        verify_archives(&archives, cancel, &crate::apk_signature::pinned(), progress)?;
    Ok(Obtained {
        archives,
        version: Available {
            name: "external".to_string(),
            code: 0,
        },
        provider: "url",
        certificate_sha256: certificate,
    })
}

fn download_refusal_to_unreachable(e: download::Refusal) -> Unreachable {
    let why = e.to_string();
    match e {
        download::Refusal::Unreachable(u) => u,
        download::Refusal::HashMismatch { .. } => Unreachable::Refused {
            what: "download hash".to_string(),
            why,
        },
        _ => Unreachable::NoSource { why },
    }
}

pub(crate) fn verify_archives(
    archives: &Archives,
    cancel: &Cancel,
    trusted: &[String],
    progress: &mut dyn FnMut(Progress),
) -> Result<String, Unreachable> {
    let mut certificate: Option<String> = None;
    for file in archives.distinct() {
        cancel.check()?;
        progress(Progress::Verifying {
            file: file
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string(),
        });
        let signer = crate::apk_signature::verify_signed_by(file, trusted).map_err(|e| {
            Unreachable::Refused {
                what: file
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_string(),
                why: e.to_string(),
            }
        })?;
        match &certificate {
            None => certificate = Some(signer.certificate_sha256),
            Some(first) if *first != signer.certificate_sha256 => {
                return Err(Unreachable::Refused {
                    what: file
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_string(),
                    why: "the two halves of this build were signed by different certificates"
                        .into(),
                })
            }
            Some(_) => {}
        }
    }
    certificate.ok_or_else(|| Unreachable::NoSource {
        why: "the source returned no archives at all".into(),
    })
}

fn ensure_room(dir: &Path) -> Result<(), Unreachable> {
    let mut probe = dir.to_path_buf();
    while !probe.exists() {
        match probe.parent() {
            Some(parent) => probe = parent.to_path_buf(),
            None => return Ok(()),
        }
    }
    let Ok(output) = std::process::Command::new("df")
        .args(["-Pk", "--output=avail"])
        .arg(&probe)
        .output()
    else {
        return Ok(());
    };
    let Ok(text) = String::from_utf8(output.stdout) else {
        return Ok(());
    };
    let Some(kb) = text
        .lines()
        .nth(1)
        .and_then(|l| l.trim().parse::<u64>().ok())
    else {
        return Ok(());
    };
    const NEEDED: u64 = 700 * 1024 * 1024;
    if kb.saturating_mul(1024) < NEEDED {
        return Err(Unreachable::NoSource {
            why: format!(
                "not enough room to install a build in {}: about {} MB free, {} MB needed",
                probe.display(),
                kb / 1024,
                NEEDED / 1_048_576
            ),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unsigned_archive_is_refused_before_it_is_returned() {
        let dir =
            std::env::temp_dir().join(format!("tonic-provider-refuse-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let apk = dir.join("base.apk");
        std::fs::write(&apk, b"not a signed zip").unwrap();
        let archives = Archives {
            base: apk.clone(),
            split: apk,
        };
        let err = verify_archives(
            &archives,
            &Cancel::new(),
            &crate::apk_signature::pinned(),
            &mut |_| {},
        )
        .unwrap_err();
        assert!(matches!(err, Unreachable::Refused { .. }), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cancel_stops_before_any_source_is_asked() {
        let c = Cancel::new();
        c.stop();
        let dir =
            std::env::temp_dir().join(format!("tonic-provider-cancel-{}", std::process::id()));
        let err = obtain(None, Want::Any, &c, &dir, &mut |_| {}).unwrap_err();
        assert_eq!(err, Unreachable::Cancelled);
    }
}
