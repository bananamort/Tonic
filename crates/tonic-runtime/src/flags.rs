//! Layered FastFlag overrides for the headless worker.
//!
//! Built on `tonic_core::fflags` for validation, normalization and provenance.
//! Tonic strips Cordial's plugin system, so the layers are the built-in CPU
//! headless preset and the active profile's `flags.json`. The built-in target
//! FPS follows `--fps` through [`set_fps`].

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU16, Ordering};

pub use tonic_core::fflags::{resolve, Layer, Resolved, Source};

const DEFAULT_FPS: u16 = 3;
static FPS: AtomicU16 = AtomicU16::new(DEFAULT_FPS);

pub fn set_fps(fps: u16) {
    FPS.store(fps, Ordering::Relaxed);
}

pub fn fps() -> u16 {
    FPS.load(Ordering::Relaxed)
}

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

fn builtin_layer_for(fps: u16) -> Layer {
    Layer {
        source: Source::Builtin,
        values: tonic_core::fflags::low_detail_headless_preset(fps),
    }
}

/// Every layer, in precedence order (lowest first): built-in preset, then the
/// profile's user overrides.
pub fn collect() -> Vec<Layer> {
    let mut layers = vec![builtin_layer_for(fps())];
    if let Some(layer) = read_layer(&user_path(), Source::User) {
        layers.push(layer);
    }
    layers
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

    #[test]
    fn the_headless_preset_carries_the_requested_fps() {
        let layer = builtin_layer_for(7);
        assert_eq!(
            layer
                .values
                .get("DFIntTaskSchedulerTargetFps")
                .map(String::as_str),
            Some("7")
        );
        assert_eq!(
            layer
                .values
                .get("FFlagDebugDisableTelemetryV2Stat")
                .map(String::as_str),
            Some("True")
        );
    }

    #[test]
    fn the_user_layer_wins_over_the_builtin_preset() {
        let user = Layer {
            source: Source::User,
            values: [("DFIntTaskSchedulerTargetFps".to_string(), "9".to_string())]
                .into_iter()
                .collect(),
        };
        let resolved = resolve(vec![builtin_layer_for(3), user]);
        assert_eq!(resolved["DFIntTaskSchedulerTargetFps"].value, "9");
        assert_eq!(resolved["DFIntTaskSchedulerTargetFps"].source, Source::User);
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
