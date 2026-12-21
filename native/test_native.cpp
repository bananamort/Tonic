#include "device_profile.h"
#include "egl_headless.h"
#include "elf_probe.h"
#include "log.h"
#include "utf8.h"

#include <cassert>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <elf.h>
#include <jni.h>
#include <netdb.h>
#include <pthread.h>
#include <stdexcept>
#include <sys/socket.h>
#include <thread>
#include <type_traits>
#include <vector>

// Bionic `struct addrinfo` layout (ai_canonname before ai_addr), as
// `native/netdb_compat.cpp` produces and Roblox expects.
struct TestBionicAddrinfo {
    int ai_flags;
    int ai_family;
    int ai_socktype;
    int ai_protocol;
    socklen_t ai_addrlen;
    char* ai_canonname;
    struct sockaddr* ai_addr;
    struct TestBionicAddrinfo* ai_next;
};

static_assert(sizeof(char) == 1, "char must be one byte");
#if defined(__aarch64__)
// Measured host glibc aarch64 layouts: 48-byte mutex / 64-byte attr versus
// bionic's 40 / 56-byte objects wrapped by crates/tonic-runtime/src/bionic/pthread.rs.
static_assert(sizeof(pthread_mutex_t) == 48, "unexpected glibc aarch64 pthread_mutex_t size");
static_assert(sizeof(pthread_attr_t) == 64, "unexpected glibc aarch64 pthread_attr_t size");
// Linux/aarch64 uses unsigned char; x86_64 uses signed char. Code that
// promotes a raw byte through plain char must not assume one signedness.
static_assert(!std::is_signed_v<char>, "aarch64 Linux char must be unsigned");
static_assert(std::is_unsigned_v<char>, "aarch64 Linux char must be unsigned");
#endif

extern "C" {
void tonic_linker_init();
void* tonic_jni_create_vm();
void* tonic_jni_env();
void* tonic_jni_thread_env();
void* tonic_jni_process_env();
int tonic_jni_call_onload(void* fn, char* err, size_t err_len);
int cordial_textbox_info(void* out);
void cordial_textbox_focused(long long handle, const char* text, const void* info);
int cordial_set_init_params(void* fn, const char* assets, int width, int height, char* err,
                            size_t err_len);
size_t cordial_build_user_agent(char* buf, size_t n);
void cordial_set_display_size(int width, int height);
int tonic_set_engine_version(const char* version);
int cordial_getaddrinfo(const char* node, const char* service,
                        const TestBionicAddrinfo* hints,
                        TestBionicAddrinfo** res);
void cordial_freeaddrinfo(TestBionicAddrinfo* info);
struct hostent* cordial_gethostbyname(const char* name);
}

namespace {

struct TextBoxInfoMirror {
    float x, y, width, height, font_size;
    int multiline, x_alignment, y_alignment, text_color, font, text_input_type,
        return_key_type, manual_focus_release, text_wrapped, z14;
};

jobject construct_textbox(::JNIEnv* env, jclass box, const char* descriptor,
                          const jvalue* args, float x, float y, float width,
                          float height, float font_size, jint text_color,
                          jint return_key_type, jboolean z14) {
    jmethodID ctor = env->GetMethodID(box, "<init>", descriptor);
    assert(ctor != nullptr);
    jobject obj = env->NewObjectA(box, ctor, const_cast<jvalue*>(args));
    assert(obj != nullptr);
    assert(env->ExceptionCheck() == JNI_FALSE);
    // The constructor hook records the last spec; publish it as focused with
    // null info so the native side falls back to that last-built spec.
    cordial_textbox_focused(1, "", nullptr);
    TextBoxInfoMirror info{};
    assert(cordial_textbox_info(&info) == 1);
    assert(info.x == x);
    assert(info.y == y);
    assert(info.width == width);
    assert(info.height == height);
    assert(info.font_size == font_size);
    assert(info.text_color == text_color);
    assert(info.return_key_type == return_key_type);
    assert(info.z14 == z14);
    return obj;
}

std::vector<uint8_t> build_synthetic_elf(bool with_relr) {
    constexpr uint16_t kPhNum = 2;
    const size_t ehdr_sz = sizeof(Elf64_Ehdr);
    const size_t phdr_sz = sizeof(Elf64_Phdr) * kPhNum;
    const size_t dyn_off = ehdr_sz + phdr_sz;
    const size_t dyn_sz = sizeof(Elf64_Dyn) * 2;
    std::vector<uint8_t> buf(dyn_off + dyn_sz, 0);

    Elf64_Ehdr ehdr{};
    ehdr.e_ident[EI_MAG0] = ELFMAG0;
    ehdr.e_ident[EI_MAG1] = ELFMAG1;
    ehdr.e_ident[EI_MAG2] = ELFMAG2;
    ehdr.e_ident[EI_MAG3] = ELFMAG3;
    ehdr.e_ident[EI_CLASS] = ELFCLASS64;
    ehdr.e_ident[EI_DATA] = ELFDATA2LSB;
    ehdr.e_ident[EI_VERSION] = EV_CURRENT;
    ehdr.e_type = ET_DYN;
    ehdr.e_machine = EM_X86_64;
    ehdr.e_version = EV_CURRENT;
    ehdr.e_phoff = ehdr_sz;
    ehdr.e_ehsize = ehdr_sz;
    ehdr.e_phentsize = sizeof(Elf64_Phdr);
    ehdr.e_phnum = kPhNum;
    std::memcpy(buf.data(), &ehdr, ehdr_sz);

    Elf64_Phdr phdrs[kPhNum]{};
    phdrs[0].p_type = PT_LOAD;
    phdrs[0].p_flags = PF_R;
    phdrs[0].p_offset = 0;
    phdrs[0].p_filesz = buf.size();
    phdrs[0].p_memsz = buf.size();

    phdrs[1].p_type = PT_DYNAMIC;
    phdrs[1].p_flags = PF_R | PF_W;
    phdrs[1].p_offset = dyn_off;
    phdrs[1].p_filesz = dyn_sz;
    phdrs[1].p_memsz = dyn_sz;
    std::memcpy(buf.data() + ehdr_sz, phdrs, phdr_sz);

    Elf64_Dyn dyns[2]{};
    dyns[0].d_tag = with_relr ? 36 : DT_FLAGS;
    dyns[0].d_un.d_val = 0;
    dyns[1].d_tag = DT_NULL;
    std::memcpy(buf.data() + dyn_off, dyns, dyn_sz);
    return buf;
}

jint fake_onload(JavaVM* vm, void*) {
    assert(vm != nullptr);
    assert(vm->functions != nullptr);
    assert(vm->functions->reserved0 != nullptr);
    return JNI_VERSION_1_6;
}

jint throwing_onload(JavaVM*, void*) {
    throw std::runtime_error("boom");
}

bool g_sink_seen = false;
unsigned int g_sink_kind = 99;

void unresolved_sink(unsigned int kind, const char* detail) {
    g_sink_kind = kind;
    g_sink_seen = detail != nullptr &&
                  std::strstr(detail, "Constructed Unresolved symbol") != nullptr;
}

struct ProfileFixture {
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
    int form_factor;
    int default_ram_mb;
    int default_dpi;
};

const ProfileFixture kProfiles[] = {
    {"pixel-8", "Google", "google", "Pixel 8", "shiba", "shiba", "shiba", "zuma",
     "G9S9B", "Google Tensor G3", "AP2A.240805.005", "user", "14", 34, 0, 8192, 420},
    {"pixel-7a", "Google", "google", "Pixel 7a", "lynx", "lynx", "lynx", "gs201",
     "GHL1X", "Google Tensor G2", "AP2A.240605.024", "user", "14", 34, 0, 8192, 420},
    {"galaxy-s23", "samsung", "samsung", "SM-S911B", "dm1q", "dm1qxxx", "qcom",
     "kalama", "SM-S911B", "Snapdragon 8 Gen 2", "UP1A.231005.007", "user", "14", 34,
     0, 8192, 450},
    {"galaxy-tab-s9", "samsung", "samsung", "SM-X710", "gts9wifi", "gts9wifi",
     "qcom", "kalama", "SM-X710", "Snapdragon 8 Gen 2", "UP1A.231005.007", "user",
     "14", 34, 1, 12288, 240},
    {"oneplus-11", "OnePlus", "OnePlus", "CPH2449", "salami", "salami", "qcom",
     "kalama", "CPH2449", "Snapdragon 8 Gen 2", "TP1A.220905.001", "user", "13", 33,
     0, 16384, 560},
};

TonicDeviceProfile fixture_to_c(const ProfileFixture& p) {
    TonicDeviceProfile out{};
    out.id = p.id;
    out.manufacturer = p.manufacturer;
    out.brand = p.brand;
    out.model = p.model;
    out.device = p.device;
    out.product = p.product;
    out.hardware = p.hardware;
    out.board_platform = p.board_platform;
    out.device_sku = p.device_sku;
    out.soc_model = p.soc_model;
    out.build_id = p.build_id;
    out.build_type = p.build_type;
    out.android_release = p.android_release;
    out.sdk_int = p.sdk_int;
    out.form_factor = p.form_factor;
    out.default_ram_mb = p.default_ram_mb;
    out.default_dpi = p.default_dpi;
    return out;
}

std::string jni_string(JNIEnv* env, jobject value) {
    assert(value != nullptr);
    const char* utf = env->GetStringUTFChars(static_cast<jstring>(value), nullptr);
    assert(utf != nullptr);
    std::string out(utf);
    env->ReleaseStringUTFChars(static_cast<jstring>(value), utf);
    return out;
}

struct InitCapture {
    std::string user_agent;
    std::string build_variant;
    bool is_tablet = false;
    std::string os_version;
    std::string app_version;
    std::string app_build_variant;
    std::string device_name;
    std::string manufacturer;
    std::string device_sku;
    std::string soc_model;
    int total_memory_mb = 0;
    float dpi_scale = 0.0f;
    bool is_keyboard = false;
    bool is_mouse = false;
    bool is_touch = false;
    int viewport_width_mm = 0;
    int viewport_height_mm = 0;
    float density = 0.0f;
    float scaled_density = 0.0f;
    float xdpi = 0.0f;
    float ydpi = 0.0f;
    int density_dpi = 0;
    int width_pixels = 0;
    int height_pixels = 0;
    bool captured = false;
};

InitCapture g_capture;

void capture_init_params(JNIEnv* env, jobject /*activity*/, jobject params) {
    assert(env != nullptr && params != nullptr);
    jclass init_cls = env->GetObjectClass(params);
    auto field_id = [&](jclass cls, const char* name, const char* sig) {
        jfieldID id = env->GetFieldID(cls, name, sig);
        assert(id != nullptr);
        return id;
    };
    jobject ua = env->GetObjectField(
        params, field_id(init_cls, "userAgent", "Ljava/lang/String;"));
    g_capture.user_agent = jni_string(env, ua);
    g_capture.build_variant =
        jni_string(env, env->GetObjectField(
                            params, field_id(init_cls, "buildVariant", "Ljava/lang/String;")));
    g_capture.is_tablet =
        env->GetBooleanField(params, field_id(init_cls, "isTablet", "Z")) != JNI_FALSE;

    jobject dev = env->GetObjectField(
        params, field_id(init_cls, "deviceParams",
                         "Lcom/roblox/engine/jni/model/DeviceParams;"));
    assert(dev != nullptr);
    jclass dev_cls = env->GetObjectClass(dev);
    g_capture.os_version =
        jni_string(env, env->GetObjectField(
                            dev, field_id(dev_cls, "osVersion", "Ljava/lang/String;")));
    g_capture.app_version =
        jni_string(env, env->GetObjectField(
                            dev, field_id(dev_cls, "appVersion", "Ljava/lang/String;")));
    g_capture.app_build_variant =
        jni_string(env, env->GetObjectField(
                            dev, field_id(dev_cls, "appBuildVariant", "Ljava/lang/String;")));
    g_capture.device_name =
        jni_string(env, env->GetObjectField(
                            dev, field_id(dev_cls, "deviceName", "Ljava/lang/String;")));
    g_capture.manufacturer =
        jni_string(env, env->GetObjectField(
                            dev, field_id(dev_cls, "manufacturer", "Ljava/lang/String;")));
    g_capture.device_sku =
        jni_string(env, env->GetObjectField(
                            dev, field_id(dev_cls, "deviceSku", "Ljava/lang/String;")));
    g_capture.soc_model =
        jni_string(env, env->GetObjectField(
                            dev, field_id(dev_cls, "socModel", "Ljava/lang/String;")));
    g_capture.total_memory_mb = env->GetIntField(
        dev, field_id(dev_cls, "deviceTotalMemoryMB", "I"));

    jobject platform = env->GetObjectField(
        params, field_id(init_cls, "platformParams",
                         "Lcom/roblox/engine/jni/model/PlatformParams;"));
    assert(platform != nullptr);
    jclass platform_cls = env->GetObjectClass(platform);
    g_capture.dpi_scale =
        env->GetFloatField(platform, field_id(platform_cls, "dpiScale", "F"));
    g_capture.is_keyboard =
        env->GetBooleanField(platform, field_id(platform_cls, "isKeyboardDevice", "Z")) !=
        JNI_FALSE;
    g_capture.is_mouse =
        env->GetBooleanField(platform, field_id(platform_cls, "isMouseDevice", "Z")) !=
        JNI_FALSE;
    g_capture.is_touch =
        env->GetBooleanField(platform, field_id(platform_cls, "isTouchDevice", "Z")) !=
        JNI_FALSE;
    g_capture.viewport_width_mm =
        env->GetIntField(platform, field_id(platform_cls, "viewportWidthMm", "I"));
    g_capture.viewport_height_mm =
        env->GetIntField(platform, field_id(platform_cls, "viewportHeightMm", "I"));

    auto read_display_metrics = [&](jobject metrics) {
        assert(metrics != nullptr);
        jclass metrics_cls = env->GetObjectClass(metrics);
        g_capture.density =
            env->GetFloatField(metrics, field_id(metrics_cls, "density", "F"));
        g_capture.scaled_density =
            env->GetFloatField(metrics, field_id(metrics_cls, "scaledDensity", "F"));
        g_capture.xdpi =
            env->GetFloatField(metrics, field_id(metrics_cls, "xdpi", "F"));
        g_capture.ydpi =
            env->GetFloatField(metrics, field_id(metrics_cls, "ydpi", "F"));
        g_capture.density_dpi =
            env->GetIntField(metrics, field_id(metrics_cls, "densityDpi", "I"));
        g_capture.width_pixels =
            env->GetIntField(metrics, field_id(metrics_cls, "widthPixels", "I"));
        g_capture.height_pixels =
            env->GetIntField(metrics, field_id(metrics_cls, "heightPixels", "I"));
    };

    jobject activity = env->GetObjectField(
        params, field_id(init_cls, "vrContext", "Landroid/app/Activity;"));
    assert(activity != nullptr);
    jclass activity_cls = env->GetObjectClass(activity);
    jmethodID get_display_metrics = env->GetMethodID(
        activity_cls, "getDisplayMetrics", "()Landroid/util/DisplayMetrics;");
    assert(get_display_metrics != nullptr);
    read_display_metrics(env->CallObjectMethod(activity, get_display_metrics));

    jmethodID get_resources = env->GetMethodID(
        activity_cls, "getResources", "()Landroid/content/res/Resources;");
    assert(get_resources != nullptr);
    jobject resources = env->CallObjectMethod(activity, get_resources);
    assert(resources != nullptr);
    jclass resources_cls = env->GetObjectClass(resources);
    jmethodID resources_display_metrics = env->GetMethodID(
        resources_cls, "getDisplayMetrics", "()Landroid/util/DisplayMetrics;");
    assert(resources_display_metrics != nullptr);
    read_display_metrics(env->CallObjectMethod(resources, resources_display_metrics));
    g_capture.captured = true;
}

std::string method_string(JNIEnv* env, jclass cls, const char* name) {
    jmethodID method = env->GetStaticMethodID(cls, name, "()Ljava/lang/String;");
    assert(method != nullptr);
    jobject value = env->CallStaticObjectMethod(cls, method);
    assert(env->ExceptionCheck() == JNI_FALSE);
    return jni_string(env, value);
}

std::string current_ua() {
    size_t needed = cordial_build_user_agent(nullptr, 0);
    std::vector<char> buf(needed + 1, '\0');
    size_t written = cordial_build_user_agent(buf.data(), buf.size());
    assert(written == needed);
    return std::string(buf.data(), written);
}

}  // namespace

int main() {
    tonic_linker_init();

    void* vm = tonic_jni_create_vm();
    assert(vm != nullptr);
    assert(tonic_jni_create_vm() == vm);

    auto* env = static_cast<JNIEnv*>(tonic_jni_thread_env());
    assert(env != nullptr);
    assert(env->GetVersion() == JNI_VERSION_1_6);
    assert(env->functions != nullptr);
    assert(env->functions->reserved0 != nullptr);
    assert(tonic_jni_env() != nullptr);
    assert(tonic_jni_process_env() != nullptr);

    // Device profiles: the C++ fallback matches Rust's default pixel-8, and
    // every profile set through the pre-init FFI setter drives all native
    // device surfaces consistently.
    (void)unsetenv("CORDIAL_DPI_SCALE");
    (void)unsetenv("CORDIAL_ENGINE_VERSION");
    cordial_set_display_size(1280, 720);
    {
        const TonicDeviceProfile* initial = tonic_get_device_profile();
        assert(initial != nullptr);
        assert(std::strcmp(initial->id, "pixel-8") == 0);
        assert(std::strcmp(initial->model, "Pixel 8") == 0);
        assert(initial->sdk_int == 34);
        assert(initial->form_factor == 0);
        const std::string initial_ua = current_ua();
        assert(initial_ua.find("Google Pixel 8; 14") != std::string::npos);
        assert(initial_ua.find("ROBLOX Android App 0.0.0 Phone Hybrid()") !=
               std::string::npos);
        assert(initial_ua.find("Cordial") == std::string::npos);
        assert(initial_ua.find("Windows 11 PC") == std::string::npos);

        // Standalone native code still honors CORDIAL_ENGINE_VERSION until the
        // runtime pushes the version explicitly through the FFI setter.
        assert(setenv("CORDIAL_ENGINE_VERSION", "2.734.0.917", 1) == 0);
        const std::string env_ua = current_ua();
        assert(env_ua.find("ROBLOX Android App 2.734.917 Phone Hybrid()") !=
               std::string::npos);
        assert(tonic_set_engine_version("2.735.0.1000") == 0);
        const std::string ffi_ua = current_ua();
        assert(ffi_ua.find("ROBLOX Android App 2.735.1000 Phone Hybrid()") !=
               std::string::npos);
        assert(tonic_set_engine_version("") == 0);
        assert(current_ua().find("ROBLOX Android App 0.0.0 Phone Hybrid()") !=
               std::string::npos);
        (void)unsetenv("CORDIAL_ENGINE_VERSION");
        assert(tonic_set_engine_version("2.734.0.917") == 0);

        TonicDeviceProfile bad = fixture_to_c(kProfiles[0]);
        bad.android_release = "13";
        bad.sdk_int = 34;
        assert(tonic_set_device_profile(&bad) == -1);
        bad.android_release = "14";
        bad.sdk_int = 33;
        assert(tonic_set_device_profile(&bad) == -1);
        assert(std::strcmp(tonic_get_device_profile()->id, "pixel-8") == 0);

        bad = fixture_to_c(kProfiles[0]);
        bad.sdk_int = 15;
        assert(tonic_set_device_profile(&bad) == -1);
        assert(std::strcmp(tonic_get_device_profile()->id, "pixel-8") == 0);
    }

    const int desktop_width_mm = static_cast<int>(1280 * 25.4 / 96.0);
    const int desktop_height_mm = static_cast<int>(720 * 25.4 / 96.0);
    for (const ProfileFixture& fixture : kProfiles) {
        const TonicDeviceProfile profile = fixture_to_c(fixture);
        assert(tonic_set_device_profile(&profile) == 0);
        assert(std::strcmp(tonic_get_device_profile()->id, fixture.id) == 0);
        assert(std::strcmp(tonic_get_device_profile()->model, fixture.model) == 0);

        g_capture = InitCapture{};
        char err[256] = {};
        assert(cordial_set_init_params(reinterpret_cast<void*>(&capture_init_params),
                                       "/tmp/tonic-assets", 1280, 720, err,
                                       sizeof(err)) == 0);
        assert(g_capture.captured);

        const std::string sdk = std::to_string(fixture.sdk_int);
        const std::string form = fixture.form_factor == 1 ? "Tablet" : "Phone";
        const std::string app = "2.734.917";
        const std::string ua = current_ua();
        assert(ua == g_capture.user_agent);
        assert(ua.find(std::string(fixture.manufacturer) + " " + fixture.model + "; " +
                       fixture.android_release) != std::string::npos);
        assert(ua.find("ROBLOX Android App " + app + " " + form +
                       " Hybrid() GooglePlayStore RobloxApp/" + app +
                       " (GlobalDist; GooglePlayStore)") != std::string::npos);
        assert(ua.find("Cordial") == std::string::npos);
        assert(ua.find("Windows 11 PC") == std::string::npos);
        const std::string resolution =
            "1280x720; " + std::to_string(fixture.default_dpi) + "x" +
            std::to_string(fixture.default_dpi) + "; 1280x720";
        assert(ua.find(resolution) != std::string::npos);
        assert(g_capture.is_tablet == (fixture.form_factor == 1));

        // DeviceParams.
        assert(g_capture.os_version == sdk);
        assert(g_capture.app_version == app);
        assert(g_capture.app_build_variant == "googleProdRelease");
        assert(g_capture.build_variant == "googleProdRelease");
        assert(g_capture.device_name == fixture.model);
        assert(g_capture.manufacturer == fixture.manufacturer);
        assert(g_capture.device_sku == fixture.device_sku);
        assert(g_capture.soc_model == fixture.soc_model);
        assert(g_capture.total_memory_mb == fixture.default_ram_mb);

        // PlatformParams (Android): desktop 1.0 density / 160 dpi; the
        // profile's default_dpi stays UA metadata and must not scale the UI.
        assert(std::fabs(g_capture.dpi_scale - 1.0f) < 0.001f);
        assert(g_capture.is_keyboard);
        assert(g_capture.is_mouse);
        assert(g_capture.viewport_width_mm == desktop_width_mm);
        assert(g_capture.viewport_height_mm == desktop_height_mm);

        // DisplayMetrics agrees with PlatformParams and AConfiguration:
        // 1.0 density / 160 dpiDpi, 96 dpi physical, 1280x720 pixels == dp.
        assert(std::fabs(g_capture.density - 1.0f) < 0.001f);
        assert(std::fabs(g_capture.scaled_density - 1.0f) < 0.001f);
        assert(std::fabs(g_capture.xdpi - 96.0f) < 0.001f);
        assert(std::fabs(g_capture.ydpi - 96.0f) < 0.001f);
        assert(g_capture.density_dpi == 160);
        assert(g_capture.width_pixels == 1280);
        assert(g_capture.height_pixels == 720);

        // DeviceStaticParams via NativeGLJavaInterface.
        jclass gl = env->FindClass("com/roblox/engine/jni/NativeGLJavaInterface");
        assert(gl != nullptr);
        jmethodID get_static =
            env->GetStaticMethodID(gl, "getDeviceStaticParams",
                                   "()Lcom/roblox/engine/jni/model/DeviceStaticParams;");
        assert(get_static != nullptr);
        jobject dsp = env->CallStaticObjectMethod(gl, get_static);
        assert(dsp != nullptr && env->ExceptionCheck() == JNI_FALSE);
        jclass dsp_cls = env->GetObjectClass(dsp);
        auto dsp_string = [&](const char* name) {
            jfieldID id = env->GetFieldID(dsp_cls, name, "Ljava/lang/String;");
            assert(id != nullptr);
            return jni_string(env, env->GetObjectField(dsp, id));
        };
        assert(dsp_string("osVersion") == sdk);
        assert(dsp_string("appVersion") == app);
        assert(dsp_string("appBuildVariant") == "googleProdRelease");
        assert(dsp_string("deviceName") == fixture.model);
        assert(dsp_string("manufacturer") == fixture.manufacturer);
        assert(dsp_string("deviceSku") == fixture.device_sku);
        assert(dsp_string("socModel") == fixture.soc_model);

        // Build.VERSION.SDK_INT.
        jclass build_version = env->FindClass("android/os/Build$VERSION");
        assert(build_version != nullptr);
        jfieldID sdk_field = env->GetStaticFieldID(build_version, "SDK_INT", "I");
        assert(sdk_field != nullptr);
        assert(env->GetStaticIntField(build_version, sdk_field) == fixture.sdk_int);

        // WebRTC BuildInfo (Build.*).
        jclass build_info = env->FindClass("org/webrtc/voiceengine/BuildInfo");
        assert(build_info != nullptr);
        assert(method_string(env, build_info, "getBrand") == fixture.brand);
        assert(method_string(env, build_info, "getDeviceManufacturer") ==
               fixture.manufacturer);
        assert(method_string(env, build_info, "getDeviceModel") == fixture.model);
        assert(method_string(env, build_info, "getDevice") == fixture.device);
        assert(method_string(env, build_info, "getDeviceProduct") == fixture.product);
        assert(method_string(env, build_info, "getAndroidBuildId") == fixture.build_id);
        assert(method_string(env, build_info, "getBuildType") == fixture.build_type);
        assert(method_string(env, build_info, "getBuildRelease") ==
               fixture.android_release);
        assert(method_string(env, build_info, "getSdkVersion") == sdk);

        // getPlatformName stays Android for every profile.
        jclass user_iface =
            env->FindClass("com/roblox/engine/jni/user/NativeUserJavaInterface");
        assert(user_iface != nullptr);
        assert(method_string(env, user_iface, "getPlatformName") == "Android");

        env->DeleteLocalRef(dsp);
        env->DeleteLocalRef(gl);
        env->DeleteLocalRef(build_version);
        env->DeleteLocalRef(build_info);
        env->DeleteLocalRef(user_iface);
    }
    const TonicDeviceProfile reset_profile = fixture_to_c(kProfiles[0]);
    assert(tonic_set_device_profile(&reset_profile) == 0);
    assert(tonic_set_engine_version("") == 0);

    {
        // CORDIAL_DPI_SCALE remains an explicit PlatformParams.dpiScale
        // override without changing the desktop DisplayMetrics density.
        assert(setenv("CORDIAL_DPI_SCALE", "1.5", 1) == 0);
        g_capture = InitCapture{};
        char err[256] = {};
        assert(cordial_set_init_params(reinterpret_cast<void*>(&capture_init_params),
                                       "/tmp/tonic-assets", 1280, 720, err,
                                       sizeof(err)) == 0);
        assert(g_capture.captured);
        assert(std::fabs(g_capture.dpi_scale - 1.5f) < 0.001f);
        assert(std::fabs(g_capture.density - 1.0f) < 0.001f);
        assert(g_capture.density_dpi == 160);
        assert(g_capture.viewport_width_mm == desktop_width_mm);
        assert(g_capture.viewport_height_mm == desktop_height_mm);
        (void)unsetenv("CORDIAL_DPI_SCALE");
    }

    // The adapted Cordial framework layer registers org.fmod.FMOD; its
    // supportsAAudio() predicate is backed by Tonic's silent-null AAudio sink.
    jclass fmod = env->FindClass("org/fmod/FMOD");
    assert(fmod != nullptr);
    assert(env->ExceptionCheck() == JNI_FALSE);
    jmethodID check_init = env->GetStaticMethodID(fmod, "checkInit", "()Z");
    assert(check_init != nullptr);
    assert(env->CallStaticBooleanMethod(fmod, check_init) == JNI_TRUE);
    jmethodID supports_aaudio =
        env->GetStaticMethodID(fmod, "supportsAAudio", "()Z");
    assert(supports_aaudio != nullptr);
    assert(env->CallStaticBooleanMethod(fmod, supports_aaudio) == JNI_TRUE);

    // All three NativeTextBoxInfo constructor arities hook and populate the
    // spec: the current fifteen arguments, the padded nineteen newer builds
    // ask for (padding ignored), and the legacy fourteen.
    jclass textbox =
        env->FindClass("com/roblox/engine/jni/model/NativeTextBoxInfo");
    assert(textbox != nullptr);
    {
        jvalue args[19] = {};
        for (int i = 0; i < 5; ++i) args[i].f = 10.0f + static_cast<float>(i);
        args[5].z = JNI_TRUE;  // multiline
        args[6].i = 1;         // x_alignment
        args[7].i = 2;         // y_alignment
        args[8].i = 0x123456;  // text_color
        args[9].i = 3;         // font
        args[10].i = 4;        // text_input_type
        args[11].i = 5;        // return_key_type
        args[12].z = JNI_TRUE; // manual_focus_release
        args[13].z = JNI_FALSE; // text_wrapped
        args[14].z = JNI_TRUE; // z14
        jobject current = construct_textbox(
            env, textbox, "(FFFFFZIIIIIIZZZ)V", args, 10.0f, 11.0f, 12.0f,
            13.0f, 14.0f, 0x123456, 5, JNI_TRUE);
        env->DeleteLocalRef(current);
        for (int i = 0; i < 4; ++i)
            args[15 + i].f = 7.0f + static_cast<float>(i);
        jobject padded = construct_textbox(
            env, textbox, "(FFFFFZIIIIIIZZZFFFF)V", args, 10.0f, 11.0f, 12.0f,
            13.0f, 14.0f, 0x123456, 5, JNI_TRUE);
        env->DeleteLocalRef(padded);
        jobject legacy = construct_textbox(
            env, textbox, "(FFFFFZIIIIIIZZ)V", args, 10.0f, 11.0f, 12.0f,
            13.0f, 14.0f, 0x123456, 5, JNI_FALSE);
        env->DeleteLocalRef(legacy);
    }

    bool worker_ok = false;
    std::thread worker([&] {
        auto* thread_env = static_cast<JNIEnv*>(tonic_jni_thread_env());
        worker_ok = thread_env != nullptr && thread_env->GetVersion() == JNI_VERSION_1_6;
    });
    worker.join();
    assert(worker_ok);

    char err[128] = {};
    assert(tonic_jni_call_onload(reinterpret_cast<void*>(&fake_onload), err,
                                 sizeof(err)) == JNI_VERSION_1_6);
    assert(tonic_jni_call_onload(reinterpret_cast<void*>(&throwing_onload), err,
                                 sizeof(err)) == -2);
    assert(std::strstr(err, "boom") != nullptr);
    assert(tonic_jni_call_onload(nullptr, err, sizeof(err)) == -1);

    tonic_jni_set_unresolved_sink(unresolved_sink);
    Log::debug("JNIVM", "Constructed Unresolved symbol, Class=`x`, Method=`y`");
    assert(g_sink_seen && g_sink_kind == 0);
    g_sink_seen = false;
    Log::debug("JNIVM", "ordinary line");
    assert(!g_sink_seen);
    tonic_jni_set_unresolved_sink(nullptr);

    TonicElfInfo info{};
    const uint8_t bad[4] = {0, 1, 2, 3};
    assert(tonic_elf_probe(bad, sizeof(bad), &info) == -1);

    const auto elf_relr = build_synthetic_elf(true);
    assert(tonic_elf_probe(elf_relr.data(), elf_relr.size(), &info) == 0);
    assert(info.machine == EM_X86_64);
    assert(info.type == ET_DYN);
    assert(info.load_segments == 1);
    assert(info.has_dynamic == 1);
    assert(info.has_relr == 1);
    assert(info.has_textrel == 0);

    struct TonicNativeSymbol {
        const char* name;
        void* address;
    };
    size_t egl_symbol_count = 0;
    const auto* egl_symbols = static_cast<const TonicNativeSymbol*>(
        tonic_egl_headless_symbols(&egl_symbol_count));
    assert(egl_symbols != nullptr && egl_symbol_count > 0);
    auto has_egl_symbol = [&](const char* name) {
        for (size_t i = 0; i < egl_symbol_count; ++i) {
            if (egl_symbols[i].name != nullptr &&
                std::strcmp(egl_symbols[i].name, name) == 0 &&
                egl_symbols[i].address != nullptr) {
                return true;
            }
        }
        return false;
    };
    for (const char* name : {"eglGetDisplay",
                             "eglSwapBuffers",
                             "glDrawArrays",
                             "glDrawElements",
                             "glDrawArraysInstanced",
                             "glDrawElementsInstanced",
                             "glDrawRangeElements",
                             "glViewport",
                             "glScissor"}) {
        assert(has_egl_symbol(name));
    }
    assert(tonic_headless_egl_configure(
               TONIC_GRAPHICS_MODE_MINIMAL, 1280, 720, 64, 64,
               1, TONIC_DRAW_SKIP_OFF, 1, 5) == 0);
    assert(tonic_headless_egl_configure(
               TONIC_GRAPHICS_MODE_MINIMAL, 1280, 720, 0, 64,
               1, TONIC_DRAW_SKIP_OFF, 1, 5) < 0);

#if defined(__aarch64__)
    // Host glibc keeps its stack canary in a global (not TP+40), so slot 5 is
    // only guaranteed to hold bionic's canary once the patched Tonic linker
    // runtime mirrors it; that end-to-end check lives in phase5_arm64.rs.
    uintptr_t tp = 0;
    __asm__ volatile("mrs %0, tpidr_el0" : "=r"(tp));
    assert(tp != 0);
#endif

    // Crash/backtrace upload hosts are refused before resolution, with
    // bionic's EAI_NONAME (8) for getaddrinfo and HOST_NOT_FOUND for
    // gethostbyname; matching is case-insensitive and covers subdomains and
    // trailing dots.
    for (const char* host : {
             "crashes.rbxinfra.com",
             "CRASHES.RBXINFRA.COM",
             "upload.crashes.rbxinfra.com",
             "crashes.rbxinfra.com.",
             "backtrace.rbx.com",
             "foo.backtrace.rbx.com.",
             "backtrace.io",
             "BACKTRACE.IO.",
         }) {
        TestBionicAddrinfo* results =
            reinterpret_cast<TestBionicAddrinfo*>(static_cast<uintptr_t>(1));
        assert(cordial_getaddrinfo(host, "443", nullptr, &results) == 8);
        assert(results == nullptr);
        h_errno = 0;
        assert(cordial_gethostbyname(host) == nullptr);
        assert(h_errno == HOST_NOT_FOUND);
    }

    // UTF-8 input decoding (used for Wayland and X11 key events) must mask
    // high-bit bytes as unsigned. On aarch64 char is already unsigned, while
    // x86_64 is signed; the unsigned cast in utf8.h keeps both identical.
    assert(tonic_window::first_utf8_codepoint("A", 1) == 0x41);
    const char e_acute[] = "\xC3\xA9";
    assert(tonic_window::first_utf8_codepoint(e_acute, 2) == 0xE9);
    assert(tonic_window::first_utf8_codepoint(e_acute, 1) == 0);
    const char euro[] = "\xE2\x82\xAC";
    assert(tonic_window::first_utf8_codepoint(euro, 3) == 0x20AC);
    const char emoji[] = "\xF0\x9F\x98\x80";
    assert(tonic_window::first_utf8_codepoint(emoji, 4) == 0x1F600);
    assert(tonic_window::first_utf8_codepoint(nullptr, 1) == 0);

    std::printf("tonic_native_test: ok\n");
    return 0;
}
