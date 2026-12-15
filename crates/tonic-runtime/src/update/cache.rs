//! Cache stamps and signing-certificate records for extracted APKs.
//!
//! Reuses Tonic's `apk::cache` for the `.from` / `.version` stamp pair and
//! adds the signer record adapted from Cordial's `cache.rs` (GPL-3.0-or-later).

pub use crate::apk::cache::{
    clear_stamp, is_current, record_version, recorded_version, stamp_for, stamp_of, write_stamp,
    STAMP, VERSION,
};

/// The signing certificate the APK was verified against, beside the engine.
pub const SIGNER: &str = ".signer";

/// The certificate `apk` was verified against, if it was, and only while `apk`
/// still has the size, mtime and path the record was written for.
pub fn recorded_signer(cache_dir: &std::path::Path, apk: &std::path::Path) -> Option<String> {
    let text = std::fs::read_to_string(cache_dir.join(SIGNER)).ok()?;
    let mut lines = text.lines();
    let fingerprint = lines.next()?.trim();
    let vouched_for = lines.next()?;
    let matches = stamp_for(apk).is_some_and(|now| now == vouched_for);
    (matches && !fingerprint.is_empty()).then(|| fingerprint.to_string())
}

pub fn record_signer(
    cache_dir: &std::path::Path,
    fingerprint: &str,
    apk: &std::path::Path,
) -> std::io::Result<()> {
    let stamp = stamp_for(apk).ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("cannot stat {} to record who signed it", apk.display()),
        )
    })?;
    record_signer_stamped(cache_dir, fingerprint, &stamp)
}

pub fn record_signer_stamped(
    cache_dir: &std::path::Path,
    fingerprint: &str,
    stamp: &str,
) -> std::io::Result<()> {
    std::fs::create_dir_all(cache_dir)?;
    std::fs::write(
        cache_dir.join(SIGNER),
        format!("{}\n{stamp}\n", fingerprint.trim().to_ascii_lowercase()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn scratch(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("tonic-update-cache-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_recorded_signer_vouches_only_for_the_archive_it_was_recorded_for() {
        let dir = scratch("signer");
        let apk = dir.join("base.apk");
        std::fs::write(&apk, b"the archive that was checked").unwrap();
        record_signer(&dir, "ABCDEF", &apk).unwrap();
        assert_eq!(recorded_signer(&dir, &apk).as_deref(), Some("abcdef"));

        let other = dir.join("other.apk");
        std::fs::write(&other, b"the archive that was checked").unwrap();
        assert_eq!(recorded_signer(&dir, &other), None);

        std::fs::write(&apk, b"a replacement of a different length").unwrap();
        assert_eq!(recorded_signer(&dir, &apk), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_stamped_cache_is_current_until_the_apk_changes() {
        let dir = scratch("changed");
        let apk = dir.join("base.apk");
        std::fs::write(&apk, b"the old build").unwrap();
        let cache = dir.join("cache");
        write_stamp(&cache, &apk).unwrap();
        assert!(is_current(&cache, &apk));
        std::fs::write(&apk, b"a different build, and a different length").unwrap();
        assert!(!is_current(&cache, &apk));
        record_version(&cache, "2.734.0.917\n").unwrap();
        assert_eq!(recorded_version(&cache).as_deref(), Some("2.734.0.917"));
        clear_stamp(&cache);
        assert!(!is_current(&cache, &apk));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
