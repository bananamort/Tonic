// Active Android device profile shared by every native layer.
//
// The canonical profile table lives in `crates/tonic-core/src/device_profile.rs`.
// Rust copies the selected row into this module before engine init via
// `tonic_set_device_profile`, so bionic properties, `Build`/`DeviceParams`/
// `PlatformParams`, `DeviceStaticParams`, WebRTC `BuildInfo` and the User-Agent
// all read the same values without touching process environment variables.

#include "device_profile.h"

#include <cstdlib>
#include <cstring>
#include <string>
#include <utility>

namespace {

struct OwnedProfile {
    std::string id;
    std::string manufacturer;
    std::string brand;
    std::string model;
    std::string device;
    std::string product;
    std::string hardware;
    std::string board_platform;
    std::string device_sku;
    std::string soc_model;
    std::string build_id;
    std::string build_type;
    std::string android_release;
    int sdk_int;
    int form_factor;
    int default_ram_mb;
    int default_dpi;
};

struct State {
    OwnedProfile owned;
    TonicDeviceProfile view;
    bool engine_version_set = false;
    std::string engine_version;

    State()
        : owned{
              "pixel-8",
              "Google",
              "google",
              "Pixel 8",
              "shiba",
              "shiba",
              "shiba",
              "zuma",
              "G9S9B",
              "Google Tensor G3",
              "AP2A.240805.005",
              "user",
              "14",
              34,
              0,
              8192,
              420,
          } {
        refresh();
    }

    void refresh() {
        view.id = owned.id.c_str();
        view.manufacturer = owned.manufacturer.c_str();
        view.brand = owned.brand.c_str();
        view.model = owned.model.c_str();
        view.device = owned.device.c_str();
        view.product = owned.product.c_str();
        view.hardware = owned.hardware.c_str();
        view.board_platform = owned.board_platform.c_str();
        view.device_sku = owned.device_sku.c_str();
        view.soc_model = owned.soc_model.c_str();
        view.build_id = owned.build_id.c_str();
        view.build_type = owned.build_type.c_str();
        view.android_release = owned.android_release.c_str();
        view.sdk_int = owned.sdk_int;
        view.form_factor = owned.form_factor;
        view.default_ram_mb = owned.default_ram_mb;
        view.default_dpi = owned.default_dpi;
    }
};

State& state() {
    static State value;
    return value;
}

bool non_empty(const char* value) {
    return value != nullptr && value[0] != '\0';
}

} // namespace

// Defined in android_classes.cpp; weak so native tests or archives that do not
// pull in that object still link this setter.
extern "C" void cordial_refresh_build_version(void) __attribute__((weak));

extern "C" int tonic_set_device_profile(const TonicDeviceProfile* profile) {
    if (!profile) {
        return -1;
    }
    for (const char* field : {
             profile->id,
             profile->manufacturer,
             profile->brand,
             profile->model,
             profile->device,
             profile->product,
             profile->hardware,
             profile->board_platform,
             profile->device_sku,
             profile->soc_model,
             profile->build_id,
             profile->build_type,
             profile->android_release,
         }) {
        if (!non_empty(field)) {
            return -1;
        }
    }
    const int expected_sdk =
        std::strcmp(profile->android_release, "13") == 0
            ? 33
            : (std::strcmp(profile->android_release, "14") == 0 ? 34 : -1);
    if (expected_sdk < 0 || profile->sdk_int != expected_sdk ||
        (profile->form_factor != 0 && profile->form_factor != 1) ||
        profile->default_ram_mb <= 0 || profile->default_dpi <= 0 ||
        std::strcmp(profile->build_type, "user") != 0) {
        return -1;
    }

    OwnedProfile next{
        profile->id,
        profile->manufacturer,
        profile->brand,
        profile->model,
        profile->device,
        profile->product,
        profile->hardware,
        profile->board_platform,
        profile->device_sku,
        profile->soc_model,
        profile->build_id,
        profile->build_type,
        profile->android_release,
        profile->sdk_int,
        profile->form_factor,
        profile->default_ram_mb,
        profile->default_dpi,
    };
    State& current = state();
    current.owned = std::move(next);
    current.refresh();
    if (cordial_refresh_build_version != nullptr) {
        cordial_refresh_build_version();
    }
    return 0;
}

extern "C" const TonicDeviceProfile* tonic_get_device_profile(void) {
    return &state().view;
}

extern "C" int tonic_set_engine_version(const char* version) {
    if (!version) {
        return -1;
    }
    State& current = state();
    current.engine_version = version;
    current.engine_version_set = true;
    return 0;
}

namespace tonic {

const TonicDeviceProfile& device_profile() {
    return *tonic_get_device_profile();
}

const char* device_profile_form_factor() {
    return device_profile().form_factor == 1 ? "Tablet" : "Phone";
}

std::string device_sdk_version() {
    return std::to_string(device_profile().sdk_int);
}

std::string engine_version() {
    const State& current = state();
    if (current.engine_version_set) {
        return current.engine_version;
    }
    if (const char* v = std::getenv("CORDIAL_ENGINE_VERSION")) {
        return v;
    }
    return {};
}

/// The three-part app version Roblox puts in its User-Agent and device
/// parameters, derived from the four-part engine version
/// (`2.734.0.917` -> `2.734.917`). Falls back to "0.0.0" when the version is
/// missing or not four-part, matching the User-Agent fallback.
std::string app_version() {
    const std::string ver = engine_version();
    const size_t first = ver.find('.');
    if (first == std::string::npos || first == 0) {
        return "0.0.0";
    }
    const size_t second = ver.find('.', first + 1);
    if (second == std::string::npos || second == first + 1) {
        return "0.0.0";
    }
    const size_t third = ver.find('.', second + 1);
    if (third == std::string::npos || third == second + 1 ||
        third + 1 >= ver.size() || ver.find('.', third + 1) != std::string::npos) {
        return "0.0.0";
    }
    return ver.substr(0, second) + "." + ver.substr(third + 1);
}

} // namespace tonic
