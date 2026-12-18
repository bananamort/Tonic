//! Layered FastFlag overrides for the headless worker.
//!
//! Built on `tonic_core::fflags` for validation, normalization and provenance.
//! Tonic strips Cordial's plugin system, so the layers are the built-in CPU
//! headless preset and the active profile's `flags.json`. The built-in target
//! FPS follows `--fps` through [`set_fps`].

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU16, AtomicU8, Ordering};

pub use tonic_core::fflags::{resolve, FlagsPreset, Layer, Resolved, Source};

const DEFAULT_FPS: u16 = 5;
static FPS: AtomicU16 = AtomicU16::new(DEFAULT_FPS);
static PRESET: AtomicU8 = AtomicU8::new(0);

pub fn set_fps(fps: u16) {
    FPS.store(fps, Ordering::Relaxed);
}

pub fn fps() -> u16 {
    FPS.load(Ordering::Relaxed)
}

pub fn set_preset(preset: FlagsPreset) {
    PRESET.store(
        match preset {
            FlagsPreset::LowDetail => 0,
            FlagsPreset::None => 1,
        },
        Ordering::Relaxed,
    );
}

pub fn preset() -> FlagsPreset {
    match PRESET.load(Ordering::Relaxed) {
        1 => FlagsPreset::None,
        _ => FlagsPreset::LowDetail,
    }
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

const MIB: u64 = 1024 * 1024;
const MIN_HOST_MEMORY_BYTES: u64 = 4096 * MIB;
const MIN_TEXTURE_BUDGET_BYTES: u64 = 256 * MIB;
const MAX_TEXTURE_BUDGET_BYTES: u64 = 1536 * MIB;

/// Parse `/proc/meminfo`'s `MemTotal:` line into bytes.
pub fn parse_meminfo_total_bytes(text: &str) -> Option<u64> {
    for line in text.lines() {
        let mut fields = line.split_whitespace();
        if fields.next() != Some("MemTotal:") {
            continue;
        }
        let kib: u64 = fields.next()?.parse().ok()?;
        if fields.next()? != "kB" {
            return None;
        }
        return kib.checked_mul(1024);
    }
    None
}

/// Host-memory-aware texture budget adapted from
/// `references/mocktail/src/runtime/texture_memory_policy.cc` (Apache-2.0).
/// Below 4 GiB the guest default is already a reasonable share of the host, so
/// no override is added. Zero means "do not set the flag".
pub fn texture_budget_bytes(host_memory_bytes: u64) -> u64 {
    if host_memory_bytes < MIN_HOST_MEMORY_BYTES {
        return 0;
    }
    (host_memory_bytes / 8).clamp(MIN_TEXTURE_BUDGET_BYTES, MAX_TEXTURE_BUDGET_BYTES)
}

fn detect_host_memory_bytes() -> Option<u64> {
    std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|text| parse_meminfo_total_bytes(&text))
}

/// Built-in values for a preset, with the optional host texture-memory budget
/// folded in for the low-detail preset. Pure so tests need no host memory.
pub fn builtin_values(
    preset: FlagsPreset,
    fps: u16,
    host_memory_bytes: Option<u64>,
) -> BTreeMap<String, String> {
    let mut values = tonic_core::fflags::preset_flags(preset, fps);
    let budget = if preset == FlagsPreset::LowDetail {
        host_memory_bytes.map_or(0, texture_budget_bytes)
    } else {
        0
    };
    if budget != 0 {
        values.insert(
            "FIntRenderForceVideoMemorySize".to_string(),
            budget.to_string(),
        );
    }
    values
}

fn builtin_layer_for(preset: FlagsPreset, fps: u16) -> Layer {
    Layer {
        source: Source::Builtin,
        values: builtin_values(preset, fps, detect_host_memory_bytes()),
    }
}

/// Every layer, in precedence order (lowest first): the built-in preset
/// selected by `--flags-preset` (whose scheduler target follows `--fps`), then
/// the profile's user overrides.
pub fn collect() -> Vec<Layer> {
    let mut layers = vec![builtin_layer_for(preset(), fps())];
    if let Some(layer) = read_layer(&user_path(), Source::User) {
        layers.push(layer);
    }
    layers
}

/// Startup summary of the selected built-in preset.
pub fn report_preset() {
    let preset = preset();
    let fps = fps();
    let count = builtin_values(preset, fps, detect_host_memory_bytes()).len();
    println!(
        "[flags] preset: {} ({} built-in flag(s), scheduler fps={fps})",
        preset.label(),
        count
    );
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
        let values = builtin_values(FlagsPreset::LowDetail, 7, None);
        assert_eq!(
            values
                .get("DFIntTaskSchedulerTargetFps")
                .map(String::as_str),
            Some("7")
        );
        assert_eq!(
            values
                .get("FFlagDebugDisableTelemetryV2Stat")
                .map(String::as_str),
            Some("True")
        );
        assert_eq!(
            values.get("FFlagRenderEnableLowEndLOD").map(String::as_str),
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
        let builtin = Layer {
            source: Source::Builtin,
            values: builtin_values(FlagsPreset::LowDetail, 3, None),
        };
        let resolved = resolve(vec![builtin, user]);
        assert_eq!(resolved["DFIntTaskSchedulerTargetFps"].value, "9");
        assert_eq!(resolved["DFIntTaskSchedulerTargetFps"].source, Source::User);
        assert_eq!(
            resolved["FFlagRenderEnableLowEndLOD"].source,
            Source::Builtin
        );
    }

    #[test]
    fn none_preset_keeps_only_the_fps_baseline() {
        let values = builtin_values(FlagsPreset::None, 12, Some(8 * 1024 * MIB));
        assert_eq!(values.len(), 1);
        assert_eq!(values["DFIntTaskSchedulerTargetFps"], "12");
    }

    #[test]
    fn texture_budget_follows_the_mocktail_policy_and_parses_meminfo() {
        assert_eq!(texture_budget_bytes(2 * 1024 * MIB), 0);
        assert_eq!(texture_budget_bytes(4 * 1024 * MIB), 512 * MIB);
        assert_eq!(texture_budget_bytes(64 * 1024 * MIB), 1536 * MIB);
        assert_eq!(
            parse_meminfo_total_bytes("MemTotal:       16384000 kB\nMemFree: 1 kB\n"),
            Some(16384000 * 1024)
        );
        assert_eq!(parse_meminfo_total_bytes("MemFree: 1 kB\n"), None);
        assert_eq!(parse_meminfo_total_bytes("MemTotal: nope kB\n"), None);

        let values = builtin_values(FlagsPreset::LowDetail, 5, Some(8 * 1024 * MIB));
        assert_eq!(
            values
                .get("FIntRenderForceVideoMemorySize")
                .map(String::as_str),
            Some("1073741824")
        );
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
