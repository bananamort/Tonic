#ifndef TONIC_DEVICE_PROFILE_H
#define TONIC_DEVICE_PROFILE_H

#ifdef __cplusplus
#include <string>
extern "C" {
#endif

// Mirrors `tonic_core::device_profile::DeviceProfile`. Rust owns the profile
// table and calls `tonic_set_device_profile` once, before engine init/threads.
typedef struct TonicDeviceProfile {
    const char* id;
    const char* manufacturer;
    const char* brand;
    const char* model;
    const char* device;
    const char* product;
    const char* hardware;
    const char* board_platform;
    const char* device_sku;
    const char* soc_model;
    const char* build_id;
    const char* build_type;
    const char* android_release;
    int sdk_int;
    int form_factor; // 0 = Phone, 1 = Tablet
    int default_ram_mb;
    int default_dpi;
} TonicDeviceProfile;

// Copy and validate `profile`; returns 0 on success and -1 without changing
// the active profile on failure. Intended to be called before any threads or
// engine libraries start.
int tonic_set_device_profile(const TonicDeviceProfile* profile);

// The active profile, for native layers and tests. The returned pointers stay
// valid until the next successful setter call.
const TonicDeviceProfile* tonic_get_device_profile(void);

#ifdef __cplusplus
} // extern "C"

namespace tonic {
const TonicDeviceProfile& device_profile();
const char* device_profile_form_factor();
std::string device_sdk_version();
} // namespace tonic
#endif

#endif // TONIC_DEVICE_PROFILE_H
