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
    apk::extract(carrier, apk::LIBRARY_IN_APK, &staged_lib_dir)?;

    // An incompatible APK must be refused here, before any rename touches the
    // working install already at dest.
    let report = crate::audit::audit_lib_dir(&staged_lib_dir);
    if !report.ok() {
        return Err(Failed::Preflight {
            detail: report.summary(),
        });
    }
    let version = report
        .libraries
        .first()
        .and_then(|library| library.version.clone())
        .ok_or_else(|| Failed::Preflight {
            detail: "audit passed without a readable engine version".into(),
        })?;

    let final_base = dest.join(BASE_APK);
    let final_lib_dir = dest.join("lib").join(apk::HOST_ABI);
    cache::record_version(&staged_lib_dir, &version).map_err(|e| io(&staged_lib_dir, e))?;
    write_stamp_for(&staged_lib_dir, &staged_base, &final_base)?;
    write_signer_for(&staged_lib_dir, certificate, &staged_base, &final_base)?;

    let has_split = staged_split.is_some();
    commit_staged(dest, staging, has_split)?;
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

enum Committed {
    Exchanged {
        staged: PathBuf,
        final_path: PathBuf,
    },
    Added {
        staged: PathBuf,
        final_path: PathBuf,
    },
    Replaced {
        staged: PathBuf,
        backup: PathBuf,
        final_path: PathBuf,
    },
    Removed {
        final_path: PathBuf,
        backup: PathBuf,
    },
}

fn backup_path(staging: &Path, label: &str, suffix: &str) -> PathBuf {
    staging.join(format!(".old-{label}-{suffix}"))
}

/// Put one staged artifact in place, using `RENAME_EXCHANGE` when both sides
/// exist on Linux and falling back to backup + rename elsewhere.
fn place_artifact(staged: &Path, final_path: &Path, backup: &Path) -> Result<Committed, Failed> {
    if final_path.exists() {
        if exchange_paths(final_path, staged) {
            return Ok(Committed::Exchanged {
                staged: staged.to_path_buf(),
                final_path: final_path.to_path_buf(),
            });
        }
        std::fs::rename(final_path, backup).map_err(|e| io(final_path, e))?;
        if let Err(e) = std::fs::rename(staged, final_path) {
            let _ = std::fs::rename(backup, final_path);
            return Err(io(final_path, e));
        }
        Ok(Committed::Replaced {
            staged: staged.to_path_buf(),
            backup: backup.to_path_buf(),
            final_path: final_path.to_path_buf(),
        })
    } else {
        std::fs::rename(staged, final_path).map_err(|e| io(final_path, e))?;
        Ok(Committed::Added {
            staged: staged.to_path_buf(),
            final_path: final_path.to_path_buf(),
        })
    }
}

/// Move a stale artifact owned by Tonic into staging so rollback can restore it.
fn remove_stale(final_path: &Path, backup: &Path) -> Result<Option<Committed>, Failed> {
    if !final_path.exists() {
        return Ok(None);
    }
    std::fs::rename(final_path, backup).map_err(|e| io(final_path, e))?;
    Ok(Some(Committed::Removed {
        final_path: final_path.to_path_buf(),
        backup: backup.to_path_buf(),
    }))
}

fn remove_any(path: &Path) -> std::io::Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(path),
        Ok(_) => std::fs::remove_file(path),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

fn rollback(committed: &mut Vec<Committed>) {
    while let Some(op) = committed.pop() {
        match op {
            Committed::Exchanged { staged, final_path } => {
                let _ = exchange_paths(&final_path, &staged);
            }
            Committed::Added { staged, final_path } => {
                let _ = std::fs::rename(&final_path, &staged);
            }
            Committed::Replaced {
                staged,
                backup,
                final_path,
            } => {
                if std::fs::rename(&final_path, &staged).is_err() {
                    let _ = remove_any(&final_path);
                }
                let _ = std::fs::rename(&backup, &final_path);
            }
            Committed::Removed { final_path, backup } => {
                let _ = std::fs::rename(&backup, &final_path);
            }
        }
    }
}

fn place_committed(
    dest: &Path,
    staging: &Path,
    has_split: bool,
    suffix: &str,
    committed: &mut Vec<Committed>,
) -> Result<(), Failed> {
    let staged_lib = staging.join("lib").join(apk::HOST_ABI);
    let final_lib = dest.join("lib").join(apk::HOST_ABI);
    let backup_lib = backup_path(staging, "lib", suffix);
    committed.push(place_artifact(&staged_lib, &final_lib, &backup_lib)?);

    let staged_base = staging.join(BASE_APK);
    let final_base = dest.join(BASE_APK);
    let backup_base = backup_path(staging, "base", suffix);
    committed.push(place_artifact(&staged_base, &final_base, &backup_base)?);

    let final_split = dest.join(SPLIT_APK);
    let backup_split = backup_path(staging, "split", suffix);
    if has_split {
        let staged_split = staging.join(SPLIT_APK);
        committed.push(place_artifact(&staged_split, &final_split, &backup_split)?);
    } else if let Some(op) = remove_stale(&final_split, &backup_split)? {
        committed.push(op);
    }
    Ok(())
}

/// Swap only Tonic-owned artifacts inside `dest` (`lib/<HOST_ABI>`, `base.apk`
/// and the host split APK), rolling back prior swaps on failure, then delete
/// only `staging`. Unrelated files under `dest` are never touched.
fn commit_staged(dest: &Path, staging: &Path, has_split: bool) -> Result<(), Failed> {
    let lib_root = dest.join("lib");
    std::fs::create_dir_all(&lib_root).map_err(|e| io(&lib_root, e))?;
    let suffix = unique_suffix();
    let mut committed = Vec::new();
    if let Err(e) = place_committed(dest, staging, has_split, &suffix, &mut committed) {
        rollback(&mut committed);
        return Err(e);
    }
    let _ = std::fs::remove_dir_all(staging);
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
        let keep = dest.join("keep.txt");
        let other_abi_keep = dest.join("lib").join("other-abi").join("keep.so");
        std::fs::create_dir_all(other_abi_keep.parent().unwrap()).unwrap();
        std::fs::write(&keep, b"keep me").unwrap();
        std::fs::write(&other_abi_keep, b"other abi keep").unwrap();
        std::fs::write(dest.join(SPLIT_APK), b"stale split").unwrap();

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
        assert_eq!(std::fs::read(&keep).unwrap(), b"keep me".as_slice());
        assert_eq!(
            std::fs::read(&other_abi_keep).unwrap(),
            b"other abi keep".as_slice()
        );
        assert!(
            !dest.join(SPLIT_APK).exists(),
            "a universal install must remove the stale host split APK"
        );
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
