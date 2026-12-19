//! Realistic Android device profiles used by every Tonic layer.
//!
//! This module is the single source of truth for the device identity Tonic
//! presents to Roblox: bionic system properties, Java `Build`/`DeviceParams`/
//! `PlatformParams` mirrors, the engine User-Agent and the Roblox-facing Rust
//! HTTP client all read the same selected profile. The runtime persists the
//! chosen profile ID per profile directory and pushes it into native code
//! before engine initialisation.

/// A form factor as Android reports it in the User-Agent and `InitParams`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormFactor {
    Phone,
    Tablet,
}

impl FormFactor {
    /// The spelling used in Roblox's Android User-Agent.
    pub const fn label(self) -> &'static str {
        match self {
            FormFactor::Phone => "Phone",
            FormFactor::Tablet => "Tablet",
        }
    }

    /// Whether `InitParams.isTablet` and tablet layouts should be selected.
    pub const fn is_tablet(self) -> bool {
        match self {
            FormFactor::Phone => false,
            FormFactor::Tablet => true,
        }
    }
}

/// One selectable real Android device identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceProfile {
    pub id: &'static str,
    pub manufacturer: &'static str,
    pub brand: &'static str,
    pub model: &'static str,
    pub device: &'static str,
    pub product: &'static str,
    pub hardware: &'static str,
    pub board_platform: &'static str,
    pub device_sku: &'static str,
    pub soc_model: &'static str,
    pub build_id: &'static str,
    pub build_type: &'static str,
    pub android_release: &'static str,
    pub sdk_int: u32,
    pub form_factor: FormFactor,
    pub default_ram_mb: u32,
    pub default_dpi: u32,
}

/// The profile used when none is configured or persisted yet.
pub const DEFAULT_ID: &str = "pixel-8";

/// Every supported profile, in the order shown by CLI help and errors.
pub const PROFILES: &[DeviceProfile] = &[
    DeviceProfile {
        id: "pixel-8",
        manufacturer: "Google",
        brand: "google",
        model: "Pixel 8",
        device: "shiba",
        product: "shiba",
        hardware: "shiba",
        board_platform: "zuma",
        device_sku: "G9S9B",
        soc_model: "Google Tensor G3",
        build_id: "AP2A.240805.005",
        build_type: "user",
        android_release: "14",
        sdk_int: 34,
        form_factor: FormFactor::Phone,
        default_ram_mb: 8192,
        default_dpi: 420,
    },
    DeviceProfile {
        id: "pixel-7a",
        manufacturer: "Google",
        brand: "google",
        model: "Pixel 7a",
        device: "lynx",
        product: "lynx",
        hardware: "lynx",
        board_platform: "gs201",
        device_sku: "GHL1X",
        soc_model: "Google Tensor G2",
        build_id: "AP2A.240605.024",
        build_type: "user",
        android_release: "14",
        sdk_int: 34,
        form_factor: FormFactor::Phone,
        default_ram_mb: 8192,
        default_dpi: 420,
    },
    DeviceProfile {
        id: "galaxy-s23",
        manufacturer: "samsung",
        brand: "samsung",
        model: "SM-S911B",
        device: "dm1q",
        product: "dm1qxxx",
        hardware: "qcom",
        board_platform: "kalama",
        device_sku: "SM-S911B",
        soc_model: "Snapdragon 8 Gen 2",
        build_id: "UP1A.231005.007",
        build_type: "user",
        android_release: "14",
        sdk_int: 34,
        form_factor: FormFactor::Phone,
        default_ram_mb: 8192,
        default_dpi: 450,
    },
    DeviceProfile {
        id: "galaxy-tab-s9",
        manufacturer: "samsung",
        brand: "samsung",
        model: "SM-X710",
        device: "gts9wifi",
        product: "gts9wifi",
        hardware: "qcom",
        board_platform: "kalama",
        device_sku: "SM-X710",
        soc_model: "Snapdragon 8 Gen 2",
        build_id: "UP1A.231005.007",
        build_type: "user",
        android_release: "14",
        sdk_int: 34,
        form_factor: FormFactor::Tablet,
        default_ram_mb: 12288,
        default_dpi: 240,
    },
    DeviceProfile {
        id: "oneplus-11",
        manufacturer: "OnePlus",
        brand: "OnePlus",
        model: "CPH2449",
        device: "salami",
        product: "salami",
        hardware: "qcom",
        board_platform: "kalama",
        device_sku: "CPH2449",
        soc_model: "Snapdragon 8 Gen 2",
        build_id: "TP1A.220905.001",
        build_type: "user",
        android_release: "13",
        sdk_int: 33,
        form_factor: FormFactor::Phone,
        default_ram_mb: 16384,
        default_dpi: 560,
    },
];

/// Look up a profile by its CLI/persistence ID.
pub fn get(id: &str) -> Option<&'static DeviceProfile> {
    PROFILES.iter().find(|profile| profile.id == id)
}

/// The default `pixel-8` profile.
pub fn default_profile() -> &'static DeviceProfile {
    get(DEFAULT_ID).expect("default device profile is present in PROFILES")
}

/// All valid profile IDs in display order.
pub fn valid_ids() -> Vec<&'static str> {
    PROFILES.iter().map(|profile| profile.id).collect()
}

/// `pixel-8, pixel-7a, ...` for CLI help and error messages.
pub fn id_list() -> String {
    valid_ids().join(", ")
}

/// Validate every field of an arbitrary profile row.
///
/// The built-in table is checked by a unit test with this function, so a typo
/// in a future profile cannot silently reach the engine.
pub fn validate(profile: &DeviceProfile) -> Result<(), String> {
    if profile.id.is_empty() {
        return Err("device profile id must not be empty".into());
    }
    if !profile
        .id
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err(format!(
            "device profile id {:?} must use lowercase letters, digits or '-'",
            profile.id
        ));
    }
    for (name, value) in [
        ("manufacturer", profile.manufacturer),
        ("brand", profile.brand),
        ("model", profile.model),
        ("device", profile.device),
        ("product", profile.product),
        ("hardware", profile.hardware),
        ("board_platform", profile.board_platform),
        ("device_sku", profile.device_sku),
        ("soc_model", profile.soc_model),
        ("build_id", profile.build_id),
        ("build_type", profile.build_type),
        ("android_release", profile.android_release),
    ] {
        if value.trim().is_empty() {
            return Err(format!("{} {name} must not be empty", profile.id));
        }
        if value.contains('\0') || value.contains('\n') || value.contains('\r') {
            return Err(format!(
                "{} {name} contains a control character",
                profile.id
            ));
        }
    }
    if profile.build_type != "user" {
        return Err(format!(
            "{} build_type must be \"user\", got {:?}",
            profile.id, profile.build_type
        ));
    }
    let expected_sdk = match profile.android_release {
        "13" => 33,
        "14" => 34,
        other => {
            return Err(format!(
                "{} android_release must be \"13\" or \"14\", got {other:?}",
                profile.id
            ));
        }
    };
    if profile.sdk_int != expected_sdk {
        return Err(format!(
            "{} android_release {:?} requires sdk_int {}, got {}",
            profile.id, profile.android_release, expected_sdk, profile.sdk_int
        ));
    }
    if profile.default_ram_mb == 0 {
        return Err(format!("{} default_ram_mb must be > 0", profile.id));
    }
    if profile.default_dpi == 0 {
        return Err(format!("{} default_dpi must be > 0", profile.id));
    }
    Ok(())
}

/// The Android value for a `__system_property_get` name under `profile`.
pub fn android_property(profile: &DeviceProfile, key: &str) -> Option<String> {
    let value = match key {
        "ro.build.version.sdk" => profile.sdk_int.to_string(),
        "ro.build.version.release" => profile.android_release.to_string(),
        "ro.build.id" => profile.build_id.to_string(),
        "ro.build.type" => profile.build_type.to_string(),
        "ro.product.model" => profile.model.to_string(),
        "ro.product.manufacturer" => profile.manufacturer.to_string(),
        "ro.product.brand" => profile.brand.to_string(),
        "ro.product.device" => profile.device.to_string(),
        "ro.product.name" => profile.product.to_string(),
        "ro.product.board" => profile.board_platform.to_string(),
        "ro.hardware" => profile.hardware.to_string(),
        "ro.board.platform" => profile.board_platform.to_string(),
        "ro.soc.model" => profile.soc_model.to_string(),
        "ro.debuggable" => "0".to_string(),
        "ro.secure" => "1".to_string(),
        _ => return None,
    };
    Some(value)
}

/// The Roblox Android User-Agent for `profile` and `app_version`.
///
/// Matches `build_user_agent()` in `native/init_params.cpp` byte for byte; the
/// runtime calls the native function directly over FFI so the engine and Rust
/// HTTP requests cannot drift apart.
pub fn user_agent(profile: &DeviceProfile, app_version: &str, width: u32, height: u32) -> String {
    format!(
        "Mozilla/5.0 ({}MB; {}x{}; {}x{}; {}x{}; {} {}; {}) \
         AppleWebKit/537.36 (KHTML, like Gecko) ROBLOX Android App {} {} Hybrid() \
         GooglePlayStore RobloxApp/{} (GlobalDist; GooglePlayStore)",
        profile.default_ram_mb,
        width,
        height,
        profile.default_dpi,
        profile.default_dpi,
        width,
        height,
        profile.manufacturer,
        profile.model,
        profile.android_release,
        app_version,
        profile.form_factor.label(),
        app_version,
    )
}

/// Derive the three-part app version Roblox puts in its Android User-Agent
/// from the four-part engine version (`2.734.0.917` -> `2.734.917`).
pub fn app_version_from_engine_version(version: &str) -> Option<String> {
    let parts: Vec<&str> = version.split('.').collect();
    if parts.len() != 4 || parts.iter().any(|part| part.is_empty()) {
        return None;
    }
    Some(format!("{}.{}.{}", parts[0], parts[1], parts[3]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_built_in_profile_validates_and_ids_are_unique() {
        assert!(PROFILES.len() >= 5);
        let mut seen = std::collections::BTreeSet::new();
        for profile in PROFILES {
            validate(profile).unwrap_or_else(|e| panic!("{}: {e}", profile.id));
            assert!(
                seen.insert(profile.id),
                "duplicate profile id {}",
                profile.id
            );
        }
        assert_eq!(default_profile().id, "pixel-8");
        assert!(valid_ids().contains(&"pixel-8"));
        assert!(valid_ids().contains(&"galaxy-tab-s9"));
        assert!(id_list().contains("oneplus-11"));
    }

    #[test]
    fn profiles_cover_phones_a_tablet_android_13_and_14() {
        assert!(PROFILES.iter().any(|p| p.form_factor == FormFactor::Phone));
        assert!(PROFILES.iter().any(|p| p.form_factor == FormFactor::Tablet));
        assert!(PROFILES.iter().any(|p| p.android_release == "13"));
        assert!(PROFILES.iter().any(|p| p.android_release == "14"));
        for profile in PROFILES {
            let expected_sdk = match profile.android_release {
                "13" => 33,
                "14" => 34,
                other => panic!("unexpected release {other}"),
            };
            assert_eq!(profile.sdk_int, expected_sdk);
            assert_eq!(profile.build_type, "user");
        }
    }

    #[test]
    fn android_release_and_sdk_int_must_be_paired() {
        for (release, sdk) in [("13", 34), ("14", 33), ("12", 32), ("15", 35)] {
            let mut bad = *default_profile();
            bad.android_release = release;
            bad.sdk_int = sdk;
            let err = validate(&bad).unwrap_err();
            assert!(
                err.contains("android_release") || err.contains("sdk_int"),
                "{release}/{sdk}: {err}"
            );
        }

        let mut marshmallow = *default_profile();
        marshmallow.android_release = "13";
        marshmallow.sdk_int = 33;
        validate(&marshmallow).unwrap();
    }

    #[test]
    fn profile_identity_never_claims_cordial_or_windows() {
        for profile in PROFILES {
            let rendered = format!(
                "{} {} {} {} {} {} {} {} {} {} {} {}",
                profile.id,
                profile.manufacturer,
                profile.brand,
                profile.model,
                profile.device,
                profile.product,
                profile.hardware,
                profile.board_platform,
                profile.device_sku,
                profile.soc_model,
                profile.build_id,
                profile.android_release
            );
            assert!(!rendered.contains("Cordial"), "{rendered}");
            assert!(!rendered.contains("Windows"), "{rendered}");
            let ua = user_agent(profile, "2.749.1427", 1280, 720);
            assert!(!ua.contains("Cordial"), "{ua}");
            assert!(!ua.contains("Windows 11 PC"), "{ua}");
            assert!(ua.contains(&format!(
                "ROBLOX Android App 2.749.1427 {} Hybrid() GooglePlayStore RobloxApp/2.749.1427 (GlobalDist; GooglePlayStore)",
                profile.form_factor.label()
            )));
        }
    }

    #[test]
    fn properties_follow_the_selected_profile() {
        let pixel = get("pixel-8").unwrap();
        assert_eq!(
            android_property(pixel, "ro.build.version.sdk").as_deref(),
            Some("34")
        );
        assert_eq!(
            android_property(pixel, "ro.build.version.release").as_deref(),
            Some("14")
        );
        assert_eq!(
            android_property(pixel, "ro.product.model").as_deref(),
            Some("Pixel 8")
        );
        assert_eq!(
            android_property(pixel, "ro.product.name").as_deref(),
            Some("shiba")
        );
        assert_eq!(
            android_property(pixel, "ro.hardware").as_deref(),
            Some("shiba")
        );
        assert_eq!(
            android_property(pixel, "ro.board.platform").as_deref(),
            Some("zuma")
        );
        let tab = get("galaxy-tab-s9").unwrap();
        assert_eq!(
            android_property(tab, "ro.product.model").as_deref(),
            Some("SM-X710")
        );
        assert_eq!(android_property(pixel, "no.such.property"), None);
    }

    #[test]
    fn engine_version_maps_to_the_three_part_store_version() {
        assert_eq!(
            app_version_from_engine_version("2.734.0.917").as_deref(),
            Some("2.734.917")
        );
        assert_eq!(app_version_from_engine_version("2.734.917"), None);
        assert_eq!(app_version_from_engine_version(""), None);
    }
}
