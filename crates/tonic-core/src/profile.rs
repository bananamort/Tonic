//! Shared profile-name rules.
//!
//! The runtime owns profile directories and their exclusive `flock`; the
//! supervisor enforces the same path-component rules for instance directories
//! before spawning workers. Keeping the name check here avoids the two
//! control-plane crates drifting apart on what a safe name is.

/// Default profile name used when `--profile` is omitted.
pub const DEFAULT_NAME: &str = "default";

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_names_are_single_safe_path_components() {
        for bad in [
            "",
            ".",
            "..",
            "../etc",
            "a/b",
            "/absolute",
            "with space",
            "semi;colon",
            &"a".repeat(65),
        ] {
            assert!(!is_valid_name(bad), "{bad:?} must be refused");
        }
        for good in ["default", "alt_account-2", &"a".repeat(64)] {
            assert!(is_valid_name(good), "{good:?} must be accepted");
        }
    }
}
