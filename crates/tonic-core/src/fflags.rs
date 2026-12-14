use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use thiserror::Error;

/// Maximum `fflags.json` payload size accepted by the control plane.
pub const MAX_FFLAGS_BYTES: usize = 256 * 1024;
const MAX_FFLAGS_KEYS: usize = 4096;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum FlagValue {
    Bool(bool),
    Int(i64),
    Float(f64),
    String(String),
}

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
    #[error("unsupported or non-scalar flag value for key {0}")]
    InvalidValue(String),
}

/// Parses and validates an `fflags.json` string, allowing only scalar JSON values
/// and clean ASCII flag identifiers.
pub fn parse_and_validate(raw: &str) -> Result<BTreeMap<String, FlagValue>, FflagError> {
    if raw.len() > MAX_FFLAGS_BYTES {
        return Err(FflagError::TooLarge);
    }
    let value: serde_json::Value =
        serde_json::from_str(raw).map_err(|e| FflagError::InvalidJson(e.to_string()))?;
    let obj = value.as_object().ok_or(FflagError::NotAnObject)?;
    if obj.len() > MAX_FFLAGS_KEYS {
        return Err(FflagError::TooManyKeys);
    }

    let mut out = BTreeMap::new();
    for (k, v) in obj {
        if !is_valid_flag_key(k) {
            return Err(FflagError::InvalidKey(k.clone()));
        }
        let parsed = match v {
            serde_json::Value::Bool(b) => FlagValue::Bool(*b),
            serde_json::Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    FlagValue::Int(i)
                } else if let Some(f) = n.as_f64().filter(|f| f.is_finite()) {
                    FlagValue::Float(f)
                } else {
                    return Err(FflagError::InvalidValue(k.clone()));
                }
            }
            serde_json::Value::String(s) => {
                if s.len() > 4096 || s.bytes().any(|b| b == 0) {
                    return Err(FflagError::InvalidValue(k.clone()));
                }
                FlagValue::String(s.clone())
            }
            _ => return Err(FflagError::InvalidValue(k.clone())),
        };
        out.insert(k.clone(), parsed);
    }
    Ok(out)
}

/// Starter CPU-minimal preset for headless instances.
pub fn low_detail_headless_preset(target_fps: u16) -> BTreeMap<String, FlagValue> {
    let mut map = BTreeMap::new();
    map.insert(
        "DFIntTaskSchedulerTargetFps".to_string(),
        FlagValue::Int(i64::from(target_fps)),
    );
    map.insert(
        "FFlagDebugDisableTelemetryV2Stat".to_string(),
        FlagValue::Bool(true),
    );
    map
}

fn is_valid_flag_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 256
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_fflags_and_rejects_nested_objects() {
        let ok =
            parse_and_validate(r#"{"DFIntTaskSchedulerTargetFps": 4, "FFlagTest": true}"#).unwrap();
        assert_eq!(
            ok.get("DFIntTaskSchedulerTargetFps"),
            Some(&FlagValue::Int(4))
        );

        assert_eq!(
            parse_and_validate(r#"{"BadKey": {"nested": 1}}"#),
            Err(FflagError::InvalidValue("BadKey".to_string()))
        );
        assert_eq!(parse_and_validate("[1, 2]"), Err(FflagError::NotAnObject));
    }

    #[test]
    fn builds_minimal_preset() {
        let preset = low_detail_headless_preset(3);
        assert_eq!(
            preset.get("DFIntTaskSchedulerTargetFps"),
            Some(&FlagValue::Int(3))
        );
    }
}
