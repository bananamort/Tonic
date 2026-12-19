//! Runtime selection, persistence and native wiring for Android device
//! profiles.
//!
//! The profile table itself lives in [`tonic_core::device_profile`]. This
//! module persists the selected ID in `<profile>/device-profile` (owner-only),
//! latches the active profile for Rust readers, and pushes it into native code
//! through the pre-init `tonic_set_device_profile` setter instead of mutating
//! the process environment.

use crate::secret_file;
use std::ffi::{c_char, c_int, CString};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
#[cfg(test)]
use std::sync::Mutex;
pub use tonic_core::device_profile::{
    android_property, app_version_from_engine_version, default_profile, get, id_list, user_agent,
    valid_ids, validate, DeviceProfile, FormFactor, DEFAULT_ID, PROFILES,
};

const FILE: &str = "device-profile";

// Index into PROFILES. The table's first row is the default pixel-8 profile,
// so zero is both the pre-activation value and DEFAULT_ID without any lock on
// the property_get / API-level hot paths.
static ACTIVE: AtomicUsize = AtomicUsize::new(0);

#[repr(C)]
#[allow(dead_code)]
struct RawDeviceProfile {
    id: *const c_char,
    manufacturer: *const c_char,
    brand: *const c_char,
    model: *const c_char,
    device: *const c_char,
    product: *const c_char,
    hardware: *const c_char,
    board_platform: *const c_char,
    device_sku: *const c_char,
    soc_model: *const c_char,
    build_id: *const c_char,
    build_type: *const c_char,
    android_release: *const c_char,
    sdk_int: c_int,
    form_factor: c_int,
    default_ram_mb: c_int,
    default_dpi: c_int,
}

extern "C" {
    fn tonic_set_device_profile(profile: *const RawDeviceProfile) -> c_int;
    fn tonic_set_engine_version(version: *const c_char) -> c_int;
    fn cordial_build_user_agent(buf: *mut c_char, n: usize) -> usize;
}

/// The active profile. Before [`activate`] runs, this is the default
/// `pixel-8`, matching the native fallback.
pub fn active() -> &'static DeviceProfile {
    let index = ACTIVE.load(Ordering::Acquire);
    PROFILES.get(index).unwrap_or_else(|| default_profile())
}

/// Resolve the profile for `profile_dir`, persisting it owner-only, then make
/// it active in Rust and native code.
///
/// An explicit `--device-profile` validates (rejecting unknown IDs with the
/// full list) and overwrites the persisted value. Without one, the persisted
/// ID is loaded; a missing file selects and persists the default. A malformed
/// or unknown stored ID is rejected rather than silently replaced.
pub fn resolve_and_activate(
    profile_dir: &Path,
    explicit: Option<&str>,
) -> Result<&'static DeviceProfile, String> {
    let profile = if let Some(id) = explicit {
        get(id).ok_or_else(|| {
            format!(
                "unknown device profile {id:?}; known device profiles: {}",
                id_list()
            )
        })?
    } else if let Some(text) = secret_file::load(profile_dir, FILE) {
        let id = text.trim();
        if id.is_empty() {
            return Err(format!(
                "stored device profile is empty; pass --device-profile <id> (known: {})",
                id_list()
            ));
        }
        get(id).ok_or_else(|| {
            format!(
                "stored device profile {id:?} is unknown; pass --device-profile <id> (known: {})",
                id_list()
            )
        })?
    } else {
        default_profile()
    };
    validate(profile).map_err(|e| format!("invalid device profile {}: {e}", profile.id))?;
    secret_file::save(profile_dir, FILE, &format!("{}\n", profile.id))
        .map_err(|e| format!("could not persist device profile {}: {e}", profile.id))?;
    activate(profile)?;
    Ok(profile)
}

/// Make `profile` active in Rust and native code.
pub fn activate(profile: &'static DeviceProfile) -> Result<(), String> {
    let index = PROFILES
        .iter()
        .position(|candidate| candidate.id == profile.id)
        .ok_or_else(|| {
            format!(
                "unknown device profile {:?}; known device profiles: {}",
                profile.id,
                id_list()
            )
        })?;
    let canonical = &PROFILES[index];
    validate(canonical).map_err(|e| format!("invalid device profile {}: {e}", canonical.id))?;
    install_native(canonical)?;
    ACTIVE.store(index, Ordering::Release);
    Ok(())
}

/// Set the engine version used to derive the app version in the native
/// User-Agent builder, before any background threads are started.
pub fn set_engine_version(version: &str) -> Result<(), String> {
    let version =
        CString::new(version).map_err(|_| "engine version contains an embedded NUL".to_string())?;
    // SAFETY: `version` is a valid NUL-terminated string that outlives the
    // call, and the native setter copies its bytes.
    let rc = unsafe { tonic_set_engine_version(version.as_ptr()) };
    if rc == 0 {
        Ok(())
    } else {
        Err("native engine version setter rejected the version".into())
    }
}

fn install_native(profile: &DeviceProfile) -> Result<(), String> {
    let cstring = |value: &str| {
        CString::new(value).map_err(|_| format!("device profile field contains NUL: {value:?}"))
    };
    let id = cstring(profile.id)?;
    let manufacturer = cstring(profile.manufacturer)?;
    let brand = cstring(profile.brand)?;
    let model = cstring(profile.model)?;
    let device = cstring(profile.device)?;
    let product = cstring(profile.product)?;
    let hardware = cstring(profile.hardware)?;
    let board_platform = cstring(profile.board_platform)?;
    let device_sku = cstring(profile.device_sku)?;
    let soc_model = cstring(profile.soc_model)?;
    let build_id = cstring(profile.build_id)?;
    let build_type = cstring(profile.build_type)?;
    let android_release = cstring(profile.android_release)?;
    let raw = RawDeviceProfile {
        id: id.as_ptr(),
        manufacturer: manufacturer.as_ptr(),
        brand: brand.as_ptr(),
        model: model.as_ptr(),
        device: device.as_ptr(),
        product: product.as_ptr(),
        hardware: hardware.as_ptr(),
        board_platform: board_platform.as_ptr(),
        device_sku: device_sku.as_ptr(),
        soc_model: soc_model.as_ptr(),
        build_id: build_id.as_ptr(),
        build_type: build_type.as_ptr(),
        android_release: android_release.as_ptr(),
        sdk_int: c_int::try_from(profile.sdk_int)
            .map_err(|_| format!("device profile {} sdk_int overflow", profile.id))?,
        form_factor: if profile.form_factor.is_tablet() {
            1
        } else {
            0
        },
        default_ram_mb: c_int::try_from(profile.default_ram_mb)
            .map_err(|_| format!("device profile {} default_ram_mb overflow", profile.id))?,
        default_dpi: c_int::try_from(profile.default_dpi)
            .map_err(|_| format!("device profile {} default_dpi overflow", profile.id))?,
    };
    // SAFETY: `raw` and every CString it points at outlive this call, and the
    // native setter copies the values synchronously.
    let rc = unsafe { tonic_set_device_profile(&raw) };
    if rc == 0 {
        Ok(())
    } else {
        Err(format!(
            "native device profile setter rejected {}",
            profile.id
        ))
    }
}

/// The active Android User-Agent, read through the same native builder the
/// engine's `InitParams.userAgent` uses.
pub fn active_user_agent() -> String {
    // SAFETY: a null buffer with zero length asks for the needed length; the
    // second call fills a buffer of that size plus the NUL terminator.
    unsafe {
        let needed = cordial_build_user_agent(std::ptr::null_mut(), 0);
        let mut buf = vec![0u8; needed + 1];
        let written = cordial_build_user_agent(buf.as_mut_ptr().cast::<c_char>(), buf.len());
        let len = written.min(buf.len().saturating_sub(1));
        String::from_utf8_lossy(&buf[..len]).into_owned()
    }
}

/// Human-readable summary for engine startup logs.
pub fn describe(profile: &DeviceProfile) -> String {
    format!(
        "{} ({}, {}, Android {}, SDK {}, {}, {} MB, {} dpi)",
        profile.id,
        profile.manufacturer,
        profile.model,
        profile.android_release,
        profile.sdk_int,
        profile.form_factor.label(),
        profile.default_ram_mb,
        profile.default_dpi
    )
}

#[cfg(test)]
pub(crate) static TEST_LOCK: Mutex<()> = Mutex::new(());

#[cfg(test)]
fn scratch(tag: &str) -> std::path::PathBuf {
    let dir =
        std::env::temp_dir().join(format!("tonic-device-profile-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CStr;
    use std::os::unix::fs::PermissionsExt;

    extern "C" {
        fn tonic_get_device_profile() -> *const RawDeviceProfile;
    }

    fn restore_default() {
        activate(default_profile()).unwrap();
    }

    #[test]
    fn default_is_persisted_owner_only_and_restart_reuses_it() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = scratch("persist");
        let profile = resolve_and_activate(&dir, None).unwrap();
        assert_eq!(profile.id, "pixel-8");
        let path = dir.join(FILE);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "pixel-8\n");
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );

        // An explicit choice updates the persisted file and survives a restart.
        let profile = resolve_and_activate(&dir, Some("galaxy-tab-s9")).unwrap();
        assert_eq!(profile.id, "galaxy-tab-s9");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "galaxy-tab-s9\n");
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let restarted = resolve_and_activate(&dir, None).unwrap();
        assert_eq!(restarted.id, "galaxy-tab-s9");
        assert_eq!(active().id, "galaxy-tab-s9");

        restore_default();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unknown_and_corrupt_profiles_are_rejected_without_fallback() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = scratch("errors");
        let err = resolve_and_activate(&dir, Some("cordial-pc")).unwrap_err();
        assert!(err.contains("unknown device profile"), "{err}");
        assert!(err.contains("pixel-8"), "{err}");
        assert!(!dir.join(FILE).exists());

        std::fs::write(dir.join(FILE), "windows-11\n").unwrap();
        let err = resolve_and_activate(&dir, None).unwrap_err();
        assert!(err.contains("stored device profile"), "{err}");
        assert!(err.contains("pixel-8"), "{err}");

        for profile in PROFILES {
            validate(profile).unwrap_or_else(|e| panic!("{}: {e}", profile.id));
        }
        restore_default();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn every_profile_reaches_native_and_matches_the_core_user_agent() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        tonic_linker_sys::game_activity::set_display_size(1280, 720);
        let engine_version = "2.734.0.917";
        set_engine_version(engine_version).unwrap();
        let app = app_version_from_engine_version(engine_version).unwrap();
        for profile in PROFILES {
            activate(profile).unwrap();
            // SAFETY: the native getter returns a static view valid until the
            // next setter call, which cannot happen while TEST_LOCK is held.
            let raw = unsafe { &*tonic_get_device_profile() };
            // SAFETY: both pointers come from the validated active profile and
            // remain valid until the next setter call.
            let native_id = unsafe { CStr::from_ptr(raw.id) }.to_str().unwrap();
            // SAFETY: as above; the model string outlives this test step.
            let native_model = unsafe { CStr::from_ptr(raw.model) }.to_str().unwrap();
            assert_eq!(native_id, profile.id);
            assert_eq!(native_model, profile.model);
            assert_eq!(raw.sdk_int, profile.sdk_int as c_int);
            assert_eq!(raw.form_factor, i32::from(profile.form_factor.is_tablet()));

            let ua = active_user_agent();
            assert_eq!(ua, user_agent(profile, &app, 1280, 720), "{}", profile.id);
            assert!(!ua.contains("Cordial"), "{}: {ua}", profile.id);
            assert!(!ua.contains("Windows 11 PC"), "{}: {ua}", profile.id);
            assert!(
                ua.contains(&format!(
                    "ROBLOX Android App {app} {} Hybrid() GooglePlayStore RobloxApp/{app} (GlobalDist; GooglePlayStore)",
                    profile.form_factor.label()
                )),
                "{}: {ua}",
                profile.id
            );
        }
        restore_default();
    }

    #[test]
    fn active_http_user_agent_is_the_android_profile_not_tonic() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        tonic_linker_sys::game_activity::set_display_size(1280, 720);
        activate(get("oneplus-11").unwrap()).unwrap();
        let ua = active_user_agent();
        assert_eq!(ua, crate::update::http::active_user_agent());
        assert!(ua.contains("OnePlus CPH2449"), "{ua}");
        assert!(ua.contains("Android App"), "{ua}");
        assert!(!ua.contains("Tonic/"), "{ua}");
        assert!(crate::update::http::MIRROR_USER_AGENT.starts_with("Tonic/"));
        restore_default();
    }
}
