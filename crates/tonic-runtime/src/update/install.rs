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
    Preflight { detail: String },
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
            Failed::Preflight { detail } => write!(f, "preflight refused the staged APK: {detail}"),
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
    let staging = dest.join(format!(".staging-{}", unique_suffix()));
    let outcome = install_staged(archives, &carrier, certificate, dest, &staging);
    if outcome.is_err() {
        let _ = std::fs::remove_dir_all(&staging);
    }
    outcome
}

fn install_staged(
    archives: &Archives,
    carrier: &Path,
    certificate: &str,
    dest: &Path,
    staging: &Path,
) -> Result<Installed, Failed> {
    std::fs::create_dir_all(staging).map_err(|e| io(staging, e))?;
    let staged_base = staging.join(BASE_APK);
    copy_atomic(&archives.base, &staged_base)?;
    let staged_split = if archives.split != archives.base {
        let path = staging.join(SPLIT_APK);
        copy_atomic(&archives.split, &path)?;
        Some(path)
    } else {
        None
    };

    let staged_lib_dir = staging.join("lib").join(apk::HOST_ABI);
    let staged_library = apk::extract(carrier, apk::LIBRARY_IN_APK, &staged_lib_dir)?;
    let version = engine::version_of(&staged_library)
        .filter(|v| is_valid_version(v))
        .ok_or_else(|| Failed::Io {
            path: staged_library.display().to_string(),
            why: "the engine carries no version Tonic can read".into(),
        })?;

    // An incompatible APK must be refused here, before any rename touches the
    // working install already at dest.
    let report = crate::audit::audit_lib_dir(&staged_lib_dir);
    if !report.ok() {
        return Err(Failed::Preflight {
            detail: report.summary(),
        });
    }

    let final_base = dest.join(BASE_APK);
    let final_lib_dir = dest.join("lib").join(apk::HOST_ABI);
    cache::record_version(&staged_lib_dir, &version).map_err(|e| io(&staged_lib_dir, e))?;
    write_stamp_for(&staged_lib_dir, &staged_base, &final_base)?;
    write_signer_for(&staged_lib_dir, certificate, &staged_base, &final_base)?;

    commit_staged(dest, staging)?;
    let final_split = staged_split.map(|_| dest.join(SPLIT_APK));
    let library = final_lib_dir.join(engine::LIBRARY);
    Ok(Installed {
        apk: final_base,
        split_apk: final_split,
        lib_dir: final_lib_dir,
        library,
        version,
        certificate_sha256: certificate.to_string(),
    })
}

fn unique_suffix() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!(
        "{}-{nanos}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    )
}

/// The `.from`/`.signer` stamp uses the final APK path but the staged copy's
/// length and mtime; rename preserves both so `cache::stamp_for(final)` matches.
fn final_stamp(staged: &Path, final_apk: &Path) -> std::io::Result<String> {
    let meta = std::fs::metadata(staged)?;
    let secs = meta
        .modified()?
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    Ok(format!("{} {secs} {}", meta.len(), final_apk.display()))
}

fn write_stamp_for(stage_dir: &Path, staged_apk: &Path, final_apk: &Path) -> Result<(), Failed> {
    let stamp = final_stamp(staged_apk, final_apk).map_err(|e| io(stage_dir, e))?;
    std::fs::write(stage_dir.join(cache::STAMP), stamp).map_err(|e| io(stage_dir, e))
}

fn write_signer_for(
    stage_dir: &Path,
    certificate: &str,
    staged_apk: &Path,
    final_apk: &Path,
) -> Result<(), Failed> {
    let stamp = final_stamp(staged_apk, final_apk).map_err(|e| io(stage_dir, e))?;
    cache::record_signer_stamped(stage_dir, certificate, &stamp).map_err(|e| io(stage_dir, e))
}

#[cfg(target_os = "linux")]
fn exchange_paths(a: &Path, b: &Path) -> bool {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let Ok(a) = CString::new(a.as_os_str().as_bytes()) else {
        return false;
    };
    let Ok(b) = CString::new(b.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: both C strings are valid NUL-terminated paths that outlive the
    // call; renameat2 only reads them and exchanges the two directory entries.
    unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            a.as_ptr(),
            libc::AT_FDCWD,
            b.as_ptr(),
            libc::RENAME_EXCHANGE,
        ) == 0
    }
}

#[cfg(not(target_os = "linux"))]
fn exchange_paths(_a: &Path, _b: &Path) -> bool {
    false
}

/// Move the fully staged tree beside `dest` (same filesystem), then atomically
/// exchange it with the old install on Linux (`RENAME_EXCHANGE`), or fall back
/// to backup + rename where the filesystem does not support exchange. Any
/// failure restores the old tree.
fn commit_staged(dest: &Path, staging: &Path) -> Result<(), Failed> {
    let parent = dest.parent().unwrap_or_else(|| Path::new("."));
    let name = dest
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "tonic-install".to_string());
    let suffix = unique_suffix();
    let swap = parent.join(format!(".{name}.new-{suffix}"));
    let backup = parent.join(format!(".{name}.old-{suffix}"));
    std::fs::rename(staging, &swap).map_err(|e| io(&swap, e))?;
    let had_dest = dest.exists();
    if had_dest && exchange_paths(dest, &swap) {
        let _ = std::fs::remove_dir_all(&swap);
        return Ok(());
    }
    if had_dest {
        if let Err(e) = std::fs::rename(dest, &backup) {
            let _ = std::fs::remove_dir_all(&swap);
            return Err(io(&backup, e));
        }
    }
    if let Err(e) = std::fs::rename(&swap, dest) {
        if had_dest {
            let _ = std::fs::rename(&backup, dest);
        }
        let _ = std::fs::remove_dir_all(&swap);
        return Err(io(dest, e));
    }
    if had_dest {
        let _ = std::fs::remove_dir_all(&backup);
    }
    Ok(())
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
        let mut engine = crate::elf::test_support::SyntheticElf::valid(183);
        engine.version = Some("2.745.0.1234".to_string());
        split
            .start_file("lib/arm64-v8a/libroblox.so", opts)
            .unwrap();
        split.write_all(&engine.bytes()).unwrap();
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

    fn scratch(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "tonic-install-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_engine_apk(path: &Path, engine: &[u8]) {
        let opts = zip::write::SimpleFileOptions::default();
        let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        zip.start_file("assets/hello.txt", opts).unwrap();
        zip.write_all(b"hello").unwrap();
        zip.start_file(apk::LIBRARY_IN_APK, opts).unwrap();
        zip.write_all(engine).unwrap();
        zip.finish().unwrap();
    }

    fn assert_no_staging_leftovers(dir: &Path) {
        let names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            names.iter().all(|n| !n.starts_with(".staging-")),
            "staging directory left behind: {names:?}"
        );
    }

    #[test]
    fn synthetic_host_elf_installs_and_replaces_old_install_on_success() {
        let dir = scratch("valid");
        let dest = dir.join("dest");
        let old_lib = dest.join("lib").join(apk::HOST_ABI);
        std::fs::create_dir_all(&old_lib).unwrap();
        std::fs::write(dest.join(BASE_APK), b"old base").unwrap();
        std::fs::write(old_lib.join(engine::LIBRARY), b"old engine").unwrap();

        let apk_path = dir.join("base.apk");
        let synthetic = crate::elf::test_support::SyntheticElf::host_valid();
        write_engine_apk(&apk_path, &synthetic.bytes());
        let archives = Archives {
            base: apk_path.clone(),
            split: apk_path,
        };
        let installed = install_verified_archives(&archives, "cert-valid", &dest)
            .expect("valid synthetic engine installs");
        assert_eq!(installed.version, "2.749.0.1427");
        assert_eq!(
            std::fs::read(&installed.library).unwrap(),
            synthetic.bytes()
        );
        assert_eq!(
            crate::update::cache::recorded_version(&installed.lib_dir).as_deref(),
            Some("2.749.0.1427")
        );
        assert_eq!(
            crate::update::cache::recorded_signer(&installed.lib_dir, &installed.apk).as_deref(),
            Some("cert-valid")
        );
        assert!(crate::update::cache::is_current(
            &installed.lib_dir,
            &installed.apk
        ));
        assert_no_staging_leftovers(&dest);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn broken_synthetic_engines_are_refused_before_replacing_a_working_install() {
        let dir = scratch("rollback");
        let dest = dir.join("dest");
        let old_lib_dir = dest.join("lib").join(apk::HOST_ABI);
        std::fs::create_dir_all(&old_lib_dir).unwrap();
        std::fs::write(dest.join(BASE_APK), b"working base apk").unwrap();
        std::fs::write(old_lib_dir.join(engine::LIBRARY), b"working engine bytes").unwrap();
        std::fs::write(old_lib_dir.join(".version"), "2.700.0.1").unwrap();

        let mut cases: Vec<(&str, &str, crate::elf::test_support::SyntheticElf)> = Vec::new();
        let mut missing_required = crate::elf::test_support::SyntheticElf::host_valid();
        missing_required
            .exports
            .retain(|s| !s.contains("nativeAppBridgeV2StartAppWithParams"));
        cases.push(("missing hook", "missing_required_hook", missing_required));

        let mut strong = crate::elf::test_support::SyntheticElf::host_valid();
        strong
            .strong_imports
            .push("tonic_no_such_symbol_for_audit_test".into());
        cases.push(("strong unprovidable", "strong_unprovidable", strong));

        let mut bad_align = crate::elf::test_support::SyntheticElf::host_valid();
        bad_align.load_align = 3;
        cases.push(("bad p_align", "bad_p_align", bad_align));

        let reserve = tonic_linker_sys::guest_tls_reserve_size() as u64;
        let mut tls_memsz = crate::elf::test_support::SyntheticElf::valid(183);
        tls_memsz.tls = Some(crate::elf::TlsSegment {
            memsz: reserve + 4096,
            align: 64,
        });
        cases.push(("aarch64 tls memsz", "tls_memsz", tls_memsz));

        let mut tls_align = crate::elf::test_support::SyntheticElf::valid(183);
        tls_align.tls = Some(crate::elf::TlsSegment {
            memsz: 128,
            align: 128,
        });
        cases.push(("aarch64 tls align", "tls_align", tls_align));

        for (label, expected_code, synthetic) in cases {
            let apk_path = dir.join(format!("broken-{}.apk", label.replace(' ', "-")));
            write_engine_apk(&apk_path, &synthetic.bytes());
            let archives = Archives {
                base: apk_path.clone(),
                split: apk_path,
            };
            let err = install_verified_archives(&archives, "cert-broken", &dest)
                .expect_err("broken engine must be refused");
            let Failed::Preflight { detail } = &err else {
                panic!("{label}: expected Failed::Preflight, got {err}");
            };
            assert!(
                detail.contains(expected_code),
                "{label}: detail should name {expected_code}: {detail}"
            );
            assert_eq!(
                std::fs::read(dest.join(BASE_APK)).unwrap(),
                b"working base apk".as_slice(),
                "{label}: old base.apk must be untouched"
            );
            assert_eq!(
                std::fs::read(old_lib_dir.join(engine::LIBRARY)).unwrap(),
                b"working engine bytes".as_slice(),
                "{label}: old engine must be untouched"
            );
            assert_eq!(
                crate::update::cache::recorded_version(&old_lib_dir).as_deref(),
                Some("2.700.0.1"),
                "{label}: old version stamp must be untouched"
            );
            assert_no_staging_leftovers(&dest);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
