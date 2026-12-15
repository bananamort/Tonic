//! Per-profile directories and an exclusive `flock` claim.
//!
//! Adapted from Cordial's `profile.rs` (GPL-3.0-or-later). Cordial kept the
//! lock in its GTK shell; Tonic has no shell, so the lock lives with the
//! profile path here. A second process pointed at the same profile is refused
//! rather than allowed to write over the first process's engine storage or
//! cookie jar.

use std::fs::{File, OpenOptions};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub const DEFAULT_NAME: &str = "default";

/// Root holding per-profile directories.
///
/// `TONIC_PROFILE_ROOT` is an explicit override for tests and CI jobs;
/// otherwise the XDG data directory is used, falling back the same way the rest
/// of the tree does.
pub fn root() -> PathBuf {
    if let Some(root) = std::env::var_os("TONIC_PROFILE_ROOT") {
        return PathBuf::from(root);
    }
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .unwrap_or_else(std::env::temp_dir)
        .join("tonic/profiles")
}

/// A profile name is one path component, never a path.
pub fn is_valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name != "."
        && name != ".."
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

pub fn dir(name: &str) -> Result<PathBuf, String> {
    if !is_valid_name(name) {
        return Err(format!("profile name {name:?} is not a valid profile name"));
    }
    Ok(root().join(name))
}

static ACTIVE: OnceLock<PathBuf> = OnceLock::new();

/// Record the profile this process runs against. Decided once.
pub fn set_active(dir: PathBuf) -> Result<(), String> {
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("could not create profile directory {}: {e}", dir.display()))?;
    restrict_to_owner(&dir);
    match ACTIVE.set(dir.clone()) {
        Ok(()) => Ok(()),
        Err(_) if ACTIVE.get() == Some(&dir) => Ok(()),
        Err(_) => Err(format!(
            "this process already runs profile {}; it cannot switch to {}",
            ACTIVE
                .get()
                .expect("set failed, so the active profile is set")
                .display(),
            dir.display()
        )),
    }
}

pub fn active() -> PathBuf {
    ACTIVE
        .get()
        .cloned()
        .unwrap_or_else(|| root().join(DEFAULT_NAME))
}

/// The engine storage root for this profile. A phone build's data lives under
/// `<profile>/data`; the profile directory itself still holds the account
/// session, identity, flags and lock.
pub fn engine_root() -> PathBuf {
    active()
}

pub fn engine_data() -> PathBuf {
    std::env::var_os("TONIC_FILES_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| engine_root().join("data"))
}

/// An exclusive, non-blocking `flock` on the profile directory.
///
/// The lock belongs to the open file description, so keeping the returned
/// `Claim` alive is what holds the profile. Dropping it — or the process
/// exiting, cleanly or otherwise — releases the lock.
#[derive(Debug)]
pub struct Claim {
    _file: File,
    path: PathBuf,
}

impl Claim {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

pub fn claim(dir: &Path) -> Result<Claim, String> {
    std::fs::create_dir_all(dir)
        .map_err(|e| format!("could not create profile directory {}: {e}", dir.display()))?;
    restrict_to_owner(dir);
    let path = dir.join(".lock");
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(&path)
        .map_err(|e| format!("could not open profile lock {}: {e}", path.display()))?;
    // SAFETY: `file` is an open file descriptor for the duration of the call;
    // `flock` only reads the descriptor number and sets the advisory lock.
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc != 0 {
        let err = std::io::Error::last_os_error();
        return Err(format!(
            "profile {} is already in use ({err})",
            dir.display()
        ));
    }
    Ok(Claim { _file: file, path })
}

/// Resolve, latch and claim a profile by name.
pub fn claim_profile(name: &str) -> Result<Claim, String> {
    let dir = dir(name)?;
    set_active(dir.clone())?;
    claim(&dir)
}

fn restrict_to_owner(path: &Path) {
    if let Ok(meta) = std::fs::metadata(path) {
        let mut perms = meta.permissions();
        if perms.mode() & 0o077 != 0 {
            perms.set_mode(0o700);
            let _ = std::fs::set_permissions(path, perms);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("tonic-profile-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_profile_name_cannot_escape_the_profile_root() {
        for bad in ["", ".", "..", "../etc", "a/b", "/absolute"] {
            assert!(!is_valid_name(bad), "{bad:?} must be refused");
        }
        for good in ["default", "alt_account-2"] {
            assert!(is_valid_name(good), "{good:?} must be accepted");
        }
        assert!(dir("../../etc").is_err());
    }

    #[test]
    fn a_second_claim_on_the_same_profile_is_refused_until_the_first_drops() {
        let dir = scratch("lock");
        let first = claim(&dir).expect("first claim succeeds");
        let err = claim(&dir).expect_err("second claim must be refused");
        assert!(err.contains("already in use"), "{err}");
        drop(first);
        let _second = claim(&dir).expect("claim succeeds after release");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn claim_directory_is_owner_only() {
        let dir = scratch("perms");
        let _claim = claim(&dir).unwrap();
        let mode = std::fs::metadata(&dir).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0);
        let lock_mode = std::fs::metadata(dir.join(".lock"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(lock_mode & 0o177, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
