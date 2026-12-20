//! Layered FastFlag overrides for the headless worker.
//!
//! Built on `tonic_core::fflags` for validation, normalization and provenance.
//! Tonic injects no built-in FastFlags: the only layer read here is the user's
//! `flags.json` (or the file named by `TONIC_FLAGS`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub use tonic_core::fflags::{resolve, Layer, Resolved, Source};

/// The user's overrides file for a profile. `TONIC_FLAGS` names a file
/// outright for one-off experiments.
pub fn user_path_in(profile_dir: &Path) -> PathBuf {
    std::env::var_os("TONIC_FLAGS")
        .map(PathBuf::from)
        .unwrap_or_else(|| profile_dir.join("flags.json"))
}

pub fn user_path() -> PathBuf {
    user_path_in(&crate::profile::active())
}

pub fn parse_user_text(text: &str) -> Result<BTreeMap<String, String>, String> {
    tonic_core::fflags::parse_and_validate(text).map_err(|e| e.to_string())
}

pub fn read_layer(path: &Path, source: Source) -> Option<Layer> {
    tonic_core::fflags::read_layer(path, source)
}

pub fn write_user_layer(
    profile_dir: &Path,
    values: &BTreeMap<String, String>,
) -> Result<(), String> {
    let path = user_path_in(profile_dir);
    let text = serde_json::to_string_pretty(values).map_err(|e| e.to_string())?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let tmp = path.with_extension("json.new");
    std::fs::write(&tmp, text).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("{}: {e}", path.display()))
}

/// Every layer, in precedence order (lowest first). Tonic has no built-in
/// FastFlag layer: the result is the profile's user overrides, or empty when
/// no user file exists.
pub fn collect() -> Vec<Layer> {
    read_layer(&user_path(), Source::User).into_iter().collect()
}

pub fn report(resolved: &BTreeMap<String, Resolved>) {
    if resolved.is_empty() {
        return;
    }
    println!("[flags] {} override(s) applied", resolved.len());
    for (key, r) in resolved.iter().filter(|(_, r)| !r.overridden.is_empty()) {
        let losers = r
            .overridden
            .iter()
            .map(|(s, v)| format!("{}={v}", s.describe()))
            .collect::<Vec<_>>()
            .join(", ");
        println!(
            "[flags] {key} = {} from {} (overrides {losers})",
            r.value,
            r.source.describe()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    struct EnvGuard {
        key: &'static str,
        previous: Option<std::ffi::OsString>,
    }

    impl EnvGuard {
        fn set(key: &'static str, value: &std::path::Path) -> Self {
            let previous = std::env::var_os(key);
            std::env::set_var(key, value);
            Self { key, previous }
        }
    }

    impl Drop for EnvGuard {
        fn drop(&mut self) {
            match &self.previous {
                Some(value) => std::env::set_var(self.key, value),
                None => std::env::remove_var(self.key),
            }
        }
    }

    #[test]
    fn default_collect_is_empty_and_injects_no_builtin_flags() {
        let _env_lock = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("tonic-flags-empty-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let missing = dir.join("missing-flags.json");
        let _guard = EnvGuard::set("TONIC_FLAGS", &missing);

        assert!(
            collect().is_empty(),
            "no user flags file must yield zero layers, not built-in defaults"
        );
        assert!(resolve(collect()).is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn collect_returns_only_the_user_layer() {
        let _env_lock = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("tonic-flags-user-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("flags.json");
        std::fs::write(&path, r#"{"DFIntTaskSchedulerTargetFps": 9}"#).unwrap();
        let _guard = EnvGuard::set("TONIC_FLAGS", &path);

        let layers = collect();
        assert_eq!(layers.len(), 1);
        assert_eq!(layers[0].source, Source::User);
        let resolved = resolve(layers);
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved["DFIntTaskSchedulerTargetFps"].value, "9");
        assert_eq!(resolved["DFIntTaskSchedulerTargetFps"].source, Source::User);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parsing_uses_the_shared_validator() {
        let values = parse_user_text(r#"{"FFlagTest": true, "DFIntN": 12}"#).unwrap();
        assert_eq!(values["FFlagTest"], "True");
        assert_eq!(values["DFIntN"], "12");
        assert!(parse_user_text(r#"{"FFlagTest": "maybe"}"#).is_err());
    }

    #[test]
    fn writing_and_reading_a_user_layer_round_trips() {
        let dir = std::env::temp_dir().join(format!("tonic-flags-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let values = parse_user_text(r#"{"FFlagTest": "True"}"#).unwrap();
        // Bypass TONIC_FLAGS so the test never reads a developer override.
        let path = dir.join("flags.json");
        std::fs::write(&path, serde_json::to_string_pretty(&values).unwrap()).unwrap();
        let read = read_layer(&path, Source::User).expect("layer reads");
        assert_eq!(read.values, values);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
