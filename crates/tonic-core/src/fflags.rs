//! FastFlag validation and layered override resolution adapted from
//! `references/cordial/crates/cordial-runtime/src/flags.rs` and
//! `references/cordial/crates/cordial-plugins/src/flag_document.rs`
//! (GPL-3.0-or-later).
//!
//! Desktop profile/plugin discovery, settings UI and Roblox client-settings
//! application are intentionally omitted. This module keeps the scalar
//! `flags.json` validation, per-flag type normalization, and layered provenance
//! resolution.

use serde_json::Value;
use std::collections::BTreeMap;
use thiserror::Error;

/// Maximum `fflags.json` payload size accepted by the control plane.
pub const MAX_FFLAGS_BYTES: usize = 256 * 1024;
const MAX_FFLAGS_KEYS: usize = 4096;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum FflagError {
    #[error("fflags.json exceeds {MAX_FFLAGS_BYTES} bytes")]
    TooLarge,
    #[error("invalid JSON: {0}")]
    InvalidJson(String),
    #[error("fflags.json root must be a JSON object")]
    NotAnObject,
    #[error("too many flags (max {MAX_FFLAGS_KEYS})")]
    TooManyKeys,
    #[error("invalid flag key: {0}")]
    InvalidKey(String),
    #[error("invalid value for flag {0}: {1}")]
    InvalidValue(String, String),
}

/// Where an effective flag value came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    User,
    Plugin(String),
    Builtin,
    Performance,
    FrameRateLimit,
}

impl Source {
    pub fn describe(&self) -> String {
        match self {
            Source::User => "user".into(),
            Source::Plugin(id) => format!("plugin:{id}"),
            Source::Builtin => "built-in".into(),
            Source::Performance => "performance mode".into(),
            Source::FrameRateLimit => "frame rate limit".into(),
        }
    }
}

/// One resolved override: the value that will be applied, and who asked for it.
#[derive(Debug, Clone)]
pub struct Resolved {
    pub value: String,
    pub source: Source,
    pub overridden: Vec<(Source, String)>,
}

/// A set of overrides read from one layer.
pub struct Layer {
    pub source: Source,
    pub values: BTreeMap<String, String>,
}

/// Resolve layers into one set of effective values. `layers` is in precedence
/// order, lowest first; losing values are retained on the winner as `overridden`.
pub fn resolve(layers: Vec<Layer>) -> BTreeMap<String, Resolved> {
    let mut out: BTreeMap<String, Resolved> = BTreeMap::new();
    for layer in layers {
        for (key, value) in layer.values {
            match out.get_mut(&key) {
                Some(existing) => {
                    let previous = std::mem::replace(&mut existing.value, value);
                    let previous_source =
                        std::mem::replace(&mut existing.source, layer.source.clone());
                    existing.overridden.push((previous_source, previous));
                }
                None => {
                    out.insert(
                        key,
                        Resolved {
                            value,
                            source: layer.source.clone(),
                            overridden: Vec::new(),
                        },
                    );
                }
            }
        }
    }
    out
}

/// What a flag's name says its value is. Roblox carries the type in the prefix:
/// `FFlag` a boolean, `FInt` an integer, `FLog` a log channel, `FString` text.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Kind {
    Bool,
    Int,
    /// Not a number: a log channel may be `"7"`, `"Info"` or `"Warning,6"`.
    Log,
    Text,
    Unknown,
}

pub fn kind_of(name: &str) -> Kind {
    let bare = name
        .strip_prefix('D')
        .or_else(|| name.strip_prefix('S'))
        .unwrap_or(name);
    if bare.starts_with("FFlag") {
        Kind::Bool
    } else if bare.starts_with("FInt") {
        Kind::Int
    } else if bare.starts_with("FLog") {
        Kind::Log
    } else if bare.starts_with("FString") {
        Kind::Text
    } else {
        Kind::Unknown
    }
}

/// The value to store for `raw` under `name`, or why it cannot be.
pub fn check(name: &str, raw: &str) -> Result<String, String> {
    reason_to_refuse(name, raw).map_or_else(
        || Ok(normalise(name, raw)),
        |why| Err(format!("{name}: {why}")),
    )
}

fn reason_to_refuse(name: &str, raw: &str) -> Option<String> {
    if name.trim().is_empty() {
        return Some("a flag needs a name".to_string());
    }
    if name.chars().any(char::is_whitespace) {
        return Some("a flag name has no spaces in it".to_string());
    }
    let value = raw.trim();
    match kind_of(name) {
        Kind::Bool if !matches!(value.to_ascii_lowercase().as_str(), "true" | "false") => Some(
            format!("a boolean flag, so it takes True or False, not {value:?}"),
        ),
        Kind::Int if whole_number(value).is_none() => Some(format!(
            "a number flag, so it takes a whole number, not {value:?}"
        )),
        _ => None,
    }
}

fn normalise(name: &str, raw: &str) -> String {
    let value = raw.trim();
    match kind_of(name) {
        Kind::Bool => {
            if value.eq_ignore_ascii_case("true") {
                "True".to_string()
            } else {
                "False".to_string()
            }
        }
        Kind::Int => whole_number(value).unwrap_or_else(|| value.to_string()),
        Kind::Log | Kind::Text | Kind::Unknown => raw.to_string(),
    }
}

fn whole_number(value: &str) -> Option<String> {
    let digits = value.strip_prefix('-').unwrap_or(value);
    if !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) {
        return value.parse::<i64>().ok().map(|n| n.to_string());
    }
    let (whole, fraction) = value.split_once('.')?;
    let whole_digits = whole.strip_prefix('-').unwrap_or(whole);
    let ok = !whole_digits.is_empty()
        && whole_digits.chars().all(|c| c.is_ascii_digit())
        && !fraction.is_empty()
        && fraction.chars().all(|c| c == '0');
    ok.then(|| whole.parse::<i64>().ok())
        .flatten()
        .map(|n| n.to_string())
}

fn value_text(key: &str, value: &Value) -> Result<String, FflagError> {
    match value {
        Value::String(s) => Ok(s.clone()),
        Value::Bool(_) | Value::Number(_) => Ok(value.to_string()),
        Value::Null => Err(FflagError::InvalidValue(
            key.to_string(),
            "null is not a value".to_string(),
        )),
        Value::Array(_) | Value::Object(_) => Err(FflagError::InvalidValue(
            key.to_string(),
            "a flag value must be text, a number or true/false".to_string(),
        )),
    }
}

/// Parses and validates an `fflags.json` string. Only scalar JSON values are
/// accepted; booleans and numbers are converted to the string form Roblox stores,
/// and boolean/integer flags are checked and normalized per Cordial's rules.
/// An empty or whitespace-only document is an empty map.
pub fn parse_and_validate(raw: &str) -> Result<BTreeMap<String, String>, FflagError> {
    if raw.len() > MAX_FFLAGS_BYTES {
        return Err(FflagError::TooLarge);
    }
    if raw.trim().is_empty() {
        return Ok(BTreeMap::new());
    }
    let parsed: Value =
        serde_json::from_str(raw).map_err(|e| FflagError::InvalidJson(e.to_string()))?;
    let obj = parsed.as_object().ok_or(FflagError::NotAnObject)?;
    if obj.len() > MAX_FFLAGS_KEYS {
        return Err(FflagError::TooManyKeys);
    }

    let mut out = BTreeMap::new();
    for (key, value) in obj {
        if key.trim().is_empty() {
            return Err(FflagError::InvalidKey(key.clone()));
        }
        let text = value_text(key, value)?;
        let checked = check(key, &text).map_err(|e| {
            let reason = e
                .strip_prefix(&format!("{key}: "))
                .unwrap_or(e.as_str())
                .to_string();
            FflagError::InvalidValue(key.clone(), reason)
        })?;
        out.insert(key.clone(), checked);
    }
    Ok(out)
}

/// Read a flat JSON object of flags from `path`. Missing or malformed files are
/// ignored rather than stopping startup.
pub fn read_layer(path: &std::path::Path, source: Source) -> Option<Layer> {
    let text = std::fs::read_to_string(path).ok()?;
    let values = parse_and_validate(&text).ok()?;
    Some(Layer { source, values })
}

/// Selectable built-in FastFlag preset for the headless worker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FlagsPreset {
    /// Telemetry-off plus the low-detail render/memory flags.
    #[default]
    LowDetail,
    /// No low-detail preset; `--fps` still feeds the scheduler target.
    None,
}

impl FlagsPreset {
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "low-detail" | "low_detail" | "lowdetail" => Some(Self::LowDetail),
            "none" => Some(Self::None),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::LowDetail => "low-detail",
            Self::None => "none",
        }
    }
}

/// The headless baseline that is always present: the engine scheduler target
/// follows `--fps`, and a user layer can still override it.
pub fn baseline_headless_preset(target_fps: u16) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    map.insert(
        "DFIntTaskSchedulerTargetFps".to_string(),
        target_fps.to_string(),
    );
    map
}

/// Starter CPU-minimal preset for headless instances.
///
/// The scheduler target tracks `--fps`; `FFlagDebugDisableTelemetryV2Stat` is
/// Tonic's existing safe headless default. The render/memory entries below are
/// adapted from `references/mocktail/src/runtime/performance_policy.cc`
/// (rendering settings table; Apache-2.0) and
/// `references/mocktail/src/runtime/frame_rate_policy.cc` (Apache-2.0).
///
/// **INFERRED:** their individual effects on Roblox 2.749 under Tonic's
/// llvmpipe headless path have not been measured here. They are a selectable
/// preset (`--flags-preset low-detail`, default on) and every value can be
/// overridden by the user's `flags.json` / `TONIC_FLAGS` layer, so a preset
/// experiment costs only the person who leaves it on rather than changing what
/// the engine requires for sign-in or joining.
pub fn low_detail_headless_preset(target_fps: u16) -> BTreeMap<String, String> {
    let mut map = baseline_headless_preset(target_fps);
    for (key, value) in [
        // Adapted from Mocktail frame_rate_policy.cc's fixed-rate policy.
        ("FFlagGameBasicSettingsFramerateCap5", "True"),
        ("FFlagDebugDisableTelemetryV2Stat", "True"),
        // Adapted from Mocktail performance_policy.cc's low-end render settings.
        ("FIntRenderTextureMipBias", "2"),
        ("FFlagRenderEnableLowEndLOD", "True"),
        ("FIntTerrainArraySliceSize", "4"),
        ("FFlagRenderFixParticlesCulling", "True"),
        ("FFlagMeshLOD", "True"),
        ("FFlagSupportMeshLOD", "True"),
        ("FIntDefaultMeshCacheSizeMB", "64"),
        ("FIntRenderMeshOrphanBudgetMB", "8"),
        ("FIntRenderTextureTotalBudgetMB", "128"),
        ("FIntRenderTextureOrphanBudgetMB", "8"),
        ("FIntRenderTextureCompositorBudget", "32"),
        ("FIntTextureCompositorLowResFactor", "2"),
        ("FIntAvatarMeshMemoryMax", "33554432"),
        ("FIntAvatarTextureMemoryMax", "33554432"),
        ("FIntMaxAudibleSoundChannels", "32"),
    ] {
        map.insert(key.to_string(), value.to_string());
    }
    map
}

/// Built-in preset values for the selected `--flags-preset`.
pub fn preset_flags(preset: FlagsPreset, target_fps: u16) -> BTreeMap<String, String> {
    match preset {
        FlagsPreset::LowDetail => low_detail_headless_preset(target_fps),
        FlagsPreset::None => baseline_headless_preset(target_fps),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layer(source: Source, pairs: &[(&str, &str)]) -> Layer {
        Layer {
            source,
            values: pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        }
    }

    #[test]
    fn parses_scalar_flags_and_rejects_nested_values() {
        let ok = parse_and_validate(
            r#"{"DFIntTaskSchedulerTargetFps": 4, "FFlagTest": true, "FLogAudio": "Info"}"#,
        )
        .unwrap();
        assert_eq!(
            ok.get("DFIntTaskSchedulerTargetFps"),
            Some(&"4".to_string())
        );
        assert_eq!(ok.get("FFlagTest"), Some(&"True".to_string()));
        assert_eq!(ok.get("FLogAudio"), Some(&"Info".to_string()));

        assert_eq!(
            parse_and_validate(r#"{"BadKey": {"nested": 1}}"#),
            Err(FflagError::InvalidValue(
                "BadKey".to_string(),
                "a flag value must be text, a number or true/false".to_string()
            ))
        );
        assert_eq!(parse_and_validate("[1, 2]"), Err(FflagError::NotAnObject));
        assert!(parse_and_validate("{oops").is_err());
        assert_eq!(
            parse_and_validate(r#"{"Nulled": null}"#),
            Err(FflagError::InvalidValue(
                "Nulled".to_string(),
                "null is not a value".to_string()
            ))
        );
    }

    #[test]
    fn an_empty_document_is_an_empty_map() {
        assert!(parse_and_validate("").unwrap().is_empty());
        assert!(parse_and_validate("   \n  ").unwrap().is_empty());
        assert!(parse_and_validate("{}").unwrap().is_empty());
    }

    #[test]
    fn log_channels_take_severity_names_as_well_as_numbers() {
        assert_eq!(kind_of("FLogAudio"), Kind::Log);
        assert_eq!(kind_of("DFLogWebSocketTraceError"), Kind::Log);
        assert_eq!(check("FLogAudio", "Info").unwrap(), "Info");
        assert_eq!(
            check("DFLogWebSocketTraceError", "Warning,6").unwrap(),
            "Warning,6"
        );
        assert_eq!(check("FLogNetwork", "7").unwrap(), "7");
    }

    #[test]
    fn the_prefix_decides_the_type_with_or_without_d_and_s() {
        assert_eq!(kind_of("FFlagDebugDisplayFPS"), Kind::Bool);
        assert_eq!(kind_of("DFFlagX"), Kind::Bool);
        assert_eq!(kind_of("SFFlagX"), Kind::Bool);
        assert_eq!(kind_of("DFIntTaskSchedulerTargetFps"), Kind::Int);
        assert_eq!(
            kind_of("FStringGraphicsTextureManager2DenyPattern2"),
            Kind::Text
        );
        assert_eq!(kind_of("TonicSomething"), Kind::Unknown);
        assert_eq!(kind_of("Dx"), Kind::Unknown);
    }

    #[test]
    fn booleans_are_normalised_to_the_spelling_roblox_uses() {
        assert_eq!(check("FFlagA", "true").unwrap(), "True");
        assert_eq!(check("FFlagA", "FALSE").unwrap(), "False");
        assert_eq!(check("DFFlagA", " True ").unwrap(), "True");
        assert!(check("FFlagA", "yes").is_err());
        assert!(check("FFlagA", "1").is_err());
    }

    #[test]
    fn numbers_must_be_whole_numbers() {
        assert_eq!(check("DFIntX", "144").unwrap(), "144");
        assert_eq!(check("FIntX", "-1").unwrap(), "-1");
        assert_eq!(check("FIntX", "144.0").unwrap(), "144");
        for bad in [
            "",
            "-",
            "1.5",
            "fast",
            "1e3",
            "99999999999999999999",
            "144.",
            ".5",
            "true",
        ] {
            assert!(check("FIntX", bad).is_err(), "{bad:?} must be refused");
        }
    }

    #[test]
    fn text_and_unknown_flags_take_anything_and_a_bad_name_is_refused() {
        assert_eq!(check("FStringX", ".*").unwrap(), ".*");
        assert_eq!(
            check("TonicX", "anything at all").unwrap(),
            "anything at all"
        );
        assert!(check("", "1").is_err());
        assert!(check("FFlag A", "True").is_err());
    }

    #[test]
    fn the_user_beats_a_plugin() {
        let r = resolve(vec![
            layer(Source::Plugin("fps".into()), &[("DFFlagX", "false")]),
            layer(Source::User, &[("DFFlagX", "true")]),
        ]);
        assert_eq!(r["DFFlagX"].value, "true");
        assert_eq!(r["DFFlagX"].source, Source::User);
    }

    #[test]
    fn a_losing_value_is_kept_so_the_conflict_can_be_explained() {
        let r = resolve(vec![
            layer(Source::Plugin("fps".into()), &[("DFFlagX", "false")]),
            layer(Source::User, &[("DFFlagX", "true")]),
        ]);
        assert_eq!(
            r["DFFlagX"].overridden,
            vec![(Source::Plugin("fps".into()), "false".to_string())]
        );
    }

    #[test]
    fn two_plugins_disagreeing_is_recorded_not_hidden() {
        let r = resolve(vec![
            layer(Source::Plugin("a".into()), &[("FIntQ", "1")]),
            layer(Source::Plugin("b".into()), &[("FIntQ", "2")]),
        ]);
        assert_eq!(r["FIntQ"].value, "2");
        assert_eq!(r["FIntQ"].overridden.len(), 1);
        assert_eq!(r["FIntQ"].overridden[0].0, Source::Plugin("a".into()));
    }

    #[test]
    fn untouched_flags_carry_no_conflict() {
        let r = resolve(vec![layer(Source::User, &[("FFlagY", "true")])]);
        assert!(r["FFlagY"].overridden.is_empty());
        assert_eq!(r["FFlagY"].source, Source::User);
    }

    #[test]
    fn builds_minimal_preset() {
        let preset = low_detail_headless_preset(3);
        assert_eq!(
            preset.get("DFIntTaskSchedulerTargetFps"),
            Some(&"3".to_string())
        );
        assert_eq!(
            preset.get("FFlagDebugDisableTelemetryV2Stat"),
            Some(&"True".to_string())
        );
        assert_eq!(
            preset.get("FFlagRenderEnableLowEndLOD"),
            Some(&"True".to_string())
        );
        assert_eq!(
            preset.get("FIntRenderTextureMipBias"),
            Some(&"2".to_string())
        );
        assert_eq!(
            preset.get("FIntRenderTextureTotalBudgetMB"),
            Some(&"128".to_string())
        );
    }

    #[test]
    fn preset_selection_keeps_the_fps_baseline_and_can_omit_low_detail() {
        assert_eq!(
            FlagsPreset::parse("low-detail"),
            Some(FlagsPreset::LowDetail)
        );
        assert_eq!(
            FlagsPreset::parse("LOW_DETAIL"),
            Some(FlagsPreset::LowDetail)
        );
        assert_eq!(FlagsPreset::parse("none"), Some(FlagsPreset::None));
        assert_eq!(FlagsPreset::parse("off"), None);
        assert_eq!(FlagsPreset::default(), FlagsPreset::LowDetail);

        let low = preset_flags(FlagsPreset::LowDetail, 5);
        assert_eq!(low["DFIntTaskSchedulerTargetFps"], "5");
        assert!(low.contains_key("FFlagDebugDisableTelemetryV2Stat"));
        assert!(low.contains_key("FFlagRenderEnableLowEndLOD"));

        let none = preset_flags(FlagsPreset::None, 7);
        assert_eq!(none.len(), 1, "only the --fps baseline remains");
        assert_eq!(none["DFIntTaskSchedulerTargetFps"], "7");
    }

    #[test]
    fn every_preset_value_passes_validation() {
        for (name, value) in low_detail_headless_preset(5) {
            assert_eq!(check(&name, &value).unwrap(), value, "{name}");
        }
    }
}
