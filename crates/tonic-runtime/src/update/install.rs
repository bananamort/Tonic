//! Installing a verified APK into Tonic's cache directory.
//!
//! Adapted from Cordial's `crates/cordial-update/src/install.rs`
//! (GPL-3.0-or-later). The pinned signing-certificate check is mandatory and
//! happens before any archive is extracted.

use crate::apk;
use crate::update::cache;
use crate::update::engine;
use crate::update::provider::{self, Archives, Cancel, Obtained};
use std::fmt;
use std::path::{Path, PathBuf};

pub const BASE_APK: &str = "base.apk";

#[cfg(target_arch = "x86_64")]
pub const SPLIT_APK: &str = "split_config.x86_64.apk";
#[cfg(target_arch = "aarch64")]
pub const SPLIT_APK: &str = "split_config.arm64_v8a.apk";

#[derive(Debug)]
pub struct Installed {
    pub apk: PathBuf,
    pub split_apk: Option<PathBuf>,
    pub lib_dir: PathBuf,
    pub library: PathBuf,
    pub version: String,
    pub certificate_sha256: String,
}

#[derive(Debug)]
pub enum Failed {
    Archive(apk::Refusal),
    NoEngine { fetched: Vec<String> },
    Io { path: String, why: String },
}

impl fmt::Display for Failed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Failed::Archive(r) => write!(f, "{r}"),
            Failed::NoEngine { fetched } => write!(
                f,
                "none of the supplied archive(s) contains the Roblox engine ({}); it lives in {SPLIT_APK} on a split build",
                fetched.join(", ")
            ),
            Failed::Io { path, why } => write!(f, "{path}: {why}"),
        }
    }
}

impl std::error::Error for Failed {}

impl From<apk::Refusal> for Failed {
    fn from(r: apk::Refusal) -> Self {
        Failed::Archive(r)
    }
}

fn io(path: &Path, e: std::io::Error) -> Failed {
    Failed::Io {
        path: path.display().to_string(),
        why: e.to_string(),
    }
}

fn is_valid_version(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 128
        && v != "."
        && v != ".."
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

/// Install an archive set that has already passed [`provider::verify_archives`].
///
/// Obtained can only be constructed by the verified provider entry points, so
/// this cannot extract an archive whose pinned-certificate check was skipped.
pub fn install_obtained(obtained: &Obtained, dest: &Path) -> Result<Installed, Failed> {
    install_verified_archives(obtained.archives(), obtained.certificate_sha256(), dest)
}

/// Verify an archive set against `trusted` and install it.
pub fn install_archives(
    archives: &Archives,
    dest: &Path,
    trusted: &[String],
    cancel: &Cancel,
) -> Result<Installed, String> {
    let certificate = provider::verify_archives(archives, cancel, trusted, &mut |_| {})
        .map_err(|e| e.to_string())?;
    install_verified_archives(archives, &certificate, dest).map_err(|e| e.to_string())
}

fn install_verified_archives(
    archives: &Archives,
    certificate: &str,
    dest: &Path,
) -> Result<Installed, Failed> {
    for file in archives.distinct() {
        apk::inspect(file, apk::Limits::default())?;
    }
    let mut carrier: Option<PathBuf> = None;
    for file in archives.distinct() {
        if apk::holds(file, apk::LIBRARY_IN_APK)? {
            carrier = Some(file.to_path_buf());
            break;
        }
    }
    let Some(carrier) = carrier else {
        return Err(Failed::NoEngine {
            fetched: archives
                .distinct()
                .iter()
                .map(|p| p.display().to_string())
                .collect(),
        });
    };

    std::fs::create_dir_all(dest).map_err(|e| io(dest, e))?;
    let base_dest = dest.join(BASE_APK);
    copy_atomic(&archives.base, &base_dest)?;
    let split_dest = if archives.split != archives.base {
        let path = dest.join(SPLIT_APK);
        copy_atomic(&archives.split, &path)?;
        Some(path)
    } else {
        None
    };

    let lib_dir = dest.join("lib").join(apk::HOST_ABI);
    let library = apk::extract(&carrier, apk::LIBRARY_IN_APK, &lib_dir)?;
    let version = engine::version_of(&library)
        .filter(|v| is_valid_version(v))
        .ok_or_else(|| Failed::Io {
            path: library.display().to_string(),
            why: "the engine carries no version Tonic can read".into(),
        })?;
    cache::record_version(&lib_dir, &version).map_err(|e| io(&lib_dir, e))?;
    cache::write_stamp(&lib_dir, &base_dest).map_err(|e| io(&lib_dir, e))?;
    cache::record_signer(&lib_dir, certificate, &base_dest).map_err(|e| io(&lib_dir, e))?;

    Ok(Installed {
        apk: base_dest,
        split_apk: split_dest,
        lib_dir,
        library,
        version,
        certificate_sha256: certificate.to_string(),
    })
}

fn copy_atomic(from: &Path, to: &Path) -> Result<(), Failed> {
    if from == to {
        return Ok(());
    }
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent).map_err(|e| io(parent, e))?;
    }
    let partial = to.with_extension("partial");
    match std::fs::copy(from, &partial) {
        Ok(_) => {}
        Err(e) => {
            let _ = std::fs::remove_file(&partial);
            return Err(io(to, e));
        }
    }
    if let Err(e) = std::fs::rename(&partial, to) {
        let _ = std::fs::remove_file(&partial);
        return Err(io(to, e));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn unsigned_archives_are_refused_before_extraction() {
        let dir = std::env::temp_dir().join(format!(
            "tonic-install-refuse-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let staging = dir.join("staging");
        let dest = dir.join("dest");
        std::fs::create_dir_all(&staging).unwrap();
        let apk_path = staging.join("base.apk");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&apk_path).unwrap());
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        zip.start_file("assets/hello.txt", opts).unwrap();
        zip.write_all(b"hello").unwrap();
        zip.start_file(apk::LIBRARY_IN_APK, opts).unwrap();
        zip.write_all(b"\x7fELF").unwrap();
        zip.finish().unwrap();
        let archives = Archives {
            base: apk_path.clone(),
            split: apk_path,
        };
        let err = install_archives(
            &archives,
            &dest,
            &crate::apk_signature::pinned(),
            &Cancel::new(),
        )
        .unwrap_err();
        assert!(
            err.contains("sign") || err.contains("signing") || err.contains("certificate"),
            "{err}"
        );
        assert!(
            !dest.join("lib").exists(),
            "nothing may be extracted before verification"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[cfg(target_arch = "aarch64")]
    fn arm64_split_install_copies_arm64_split_and_extracts_versioned_engine() {
        assert_eq!(SPLIT_APK, "split_config.arm64_v8a.apk");
        let dir = std::env::temp_dir().join(format!(
            "tonic-install-arm64-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let staging = dir.join("staging");
        let dest = dir.join("dest");
        std::fs::create_dir_all(&staging).unwrap();

        let base_path = staging.join("base.apk");
        let mut base = zip::ZipWriter::new(std::fs::File::create(&base_path).unwrap());
        let opts = zip::write::SimpleFileOptions::default();
        base.start_file("assets/hello.txt", opts).unwrap();
        base.write_all(b"hello").unwrap();
        base.finish().unwrap();

        let split_path = staging.join("split_config.arm64_v8a.apk");
        let mut split = zip::ZipWriter::new(std::fs::File::create(&split_path).unwrap());
        split
            .start_file("lib/arm64-v8a/libroblox.so", opts)
            .unwrap();
        split.write_all(b"2.745.0.1234").unwrap();
        split.finish().unwrap();

        let archives = Archives {
            base: base_path.clone(),
            split: split_path.clone(),
        };
        let installed = install_verified_archives(&archives, "abc123", &dest)
            .expect("arm64 split archive set installs");
        assert_eq!(installed.apk, dest.join(BASE_APK));
        assert_eq!(installed.split_apk, Some(dest.join(SPLIT_APK)));
        assert_eq!(installed.lib_dir, dest.join("lib").join("arm64-v8a"));
        assert_eq!(installed.library, dest.join("lib/arm64-v8a/libroblox.so"));
        assert_eq!(installed.version, "2.745.0.1234");
        assert_eq!(installed.certificate_sha256, "abc123");
        assert_eq!(
            std::fs::read(&installed.apk).unwrap(),
            std::fs::read(&base_path).unwrap()
        );
        assert_eq!(
            std::fs::read(dest.join(SPLIT_APK)).unwrap(),
            std::fs::read(&split_path).unwrap()
        );
        assert_eq!(
            crate::update::cache::recorded_version(&installed.lib_dir).as_deref(),
            Some("2.745.0.1234")
        );
        assert_eq!(
            crate::update::cache::recorded_signer(&installed.lib_dir, &installed.apk).as_deref(),
            Some("abc123")
        );
        assert!(crate::update::cache::is_current(
            &installed.lib_dir,
            &installed.apk
        ));

        // A split carrying only the wrong ABI is refused honestly by name.
        let wrong_path = staging.join("wrong_split.apk");
        let mut wrong = zip::ZipWriter::new(std::fs::File::create(&wrong_path).unwrap());
        wrong.start_file("lib/x86_64/libroblox.so", opts).unwrap();
        wrong.write_all(b"\x7fELF x86_64").unwrap();
        wrong.finish().unwrap();
        let wrong_archives = Archives {
            base: base_path,
            split: wrong_path,
        };
        let err = install_verified_archives(&wrong_archives, "abc123", &dir.join("wrong-dest"))
            .unwrap_err();
        assert!(matches!(err, Failed::NoEngine { .. }), "{err}");
        assert!(!dir.join("wrong-dest").join("lib").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
