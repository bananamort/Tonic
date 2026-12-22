//! The single source of truth for Roblox's JNI hook contract.
//!
//! Roblox's engine (`libroblox.so`) exports `Java_com_roblox_*` and
//! `Java_com_google_androidgamesdk_*` functions that Tonic calls directly.
//! Keeping their names in one typed registry means runtime binding,
//! `audit-apk`, and APK install preflight cannot drift: a rename or future
//! alias is a one-line edit here.
//!
//! Each hook declares a [`Requirement`] and a [`Subsystem`]. Missing required
//! hooks fail startup loudly with structured `[abi]` lines; missing optional
//! hooks are reported once and never stop boot.

use std::collections::BTreeSet;
use std::ffi::c_void;
use tonic_linker_sys::Library;

/// Whether Tonic can boot without this hook.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Requirement {
    Required,
    Optional,
}

/// Which part of the engine/runtime contract a hook belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Subsystem {
    Activity,
    Settings,
    Storage,
    Cookies,
    Graphics,
    AppBridge,
    MessageBus,
    Input,
    Deeplink,
    Linking,
    Permissions,
    GameLaunch,
}

impl Subsystem {
    pub fn label(self) -> &'static str {
        match self {
            Subsystem::Activity => "activity",
            Subsystem::Settings => "settings",
            Subsystem::Storage => "storage",
            Subsystem::Cookies => "cookies",
            Subsystem::Graphics => "graphics",
            Subsystem::AppBridge => "appbridge",
            Subsystem::MessageBus => "messagebus",
            Subsystem::Input => "input",
            Subsystem::Deeplink => "deeplink",
            Subsystem::Linking => "linking",
            Subsystem::Permissions => "permissions",
            Subsystem::GameLaunch => "gamelaunch",
        }
    }
}

/// Typed identity of every JNI native Tonic resolves from `libroblox.so`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum HookId {
    // GameActivity / startup.
    InitializeNativeCode,
    NativeAppBridgeV2InitWithParams,
    NativeAppBridgeV2StartAppWithParams,
    NativeAppBridgeV2StartGameWithParam,
    NativeAppBridgeV2UpdateSurfaceAppWithPlatformParams,
    NativeAppBridgeV2UpdateSurfaceGameWithPlatformParams,
    NativeAppBridgeV2LeaveGame,
    NativeAppBridgeStartLuaAppDM,
    NativeAppBridgeSetInitParams,
    NativeGameGlobalInit,
    NativeUpdateAdapterInit,
    NativeInitClientSettings,
    NativePostClientSettingsLoadedInitialization3,
    SetTaskSchedulerBackgroundMode,
    NativeUpdateScreenOrientation,
    NativePassCurrentDisplayRefreshRate,
    NativePassSupportedRefreshRates,
    // Settings, identity, cookies, storage.
    NativeSetFilesDirectory,
    NativeSetCacheDirectory,
    NativeSetExternalDirectory,
    NativeSetBaseDataDirectories,
    NativeSetBaseUrl,
    NativeSetDeviceInfo,
    NativeSetDefaultAppPolicyFile,
    NativeSetPreferencesFile,
    NativeSetRobloxVersion,
    NativeOverrideChannelPlatformName,
    NativeSetRobloxChannel,
    NativeSetAssetPath,
    NativeSetUserId,
    NativeSetMultipleCookies,
    NativeGetCookiesForDomain,
    UpdateOnSetCookieHandler,
    InitStorageManagerNativeV3,
    JniAssetManagerSetupInitNative,
    LocalStorageSetPlatformImpl,
    // Lifecycle.
    NativeOnExperienceSessionResume,
    NativeOnFragmentStart,
    NativeOnExperienceSessionPause,
    NativeOnFragmentStop,
    // MessageBus.
    MessageBusPublishRaw,
    MessageBusGetLastRaw,
    MessageBusDoSubscribeRaw,
    MessageBusSetRequestHandlerRaw,
    MessageBusSetRequestHandlerAsyncRaw,
    MessageBusCallResponseHandlerRaw,
    MessageBusPublishProtocolMethodResponseRaw,
    // Deep links.
    JniBaseUrlProtocolInit,
    JniBaseUrlProtocolMaybeHandleColdStartProtocolLaunch,
    JniWebLoginProtocolInit,
    JniWebLoginProtocolMaybeHandleColdStartProtocolLaunch,
    IsColdStartDeeplinkToGame,
    JniLinkingGetProtocolName,
    JniLinkingGetOpenUrlId,
    JniLinkingGetOpenUrlRequestId,
    JniLinkingGetOpenUrlResponseId,
    JniLinkingGetDetectUrlId,
    JniLinkingGetPendingUrlId,
    JniLinkingGetRegisterUrlId,
    JniLinkingGetIsUrlRegisteredId,
    JniLinkingGetIsUrlRegisteredRequestId,
    JniLinkingGetIsUrlRegisteredResponseId,
    JniLinkingGetHandleEngineUrlId,
    JniLinkingGetHandleLuaUrlId,
    JniLinkingGetHandlePlatformUrlId,
    JniLinkingGetUrlKey,
    JniLinkingGetMatchedUrlKey,
    JniLinkingGetAttributionUrlKey,
    JniLinkingGetIsRegisteredKey,
    JniLinkingGetSuccessKey,
    // Input.
    NativePassMouseMove,
    NativePassMouseButton,
    NativePassMouseWheel,
    NativePassKeyEvent,
    NativePassText,
    SyncTextboxTextAndCursorPosition2,
    UpdateKeyboardSize,
    NativePassInput,
    NativeGetTextBoxInfo,
    NativeReturnPressedFromOnScreenKeyboard,
    NativeGetMainWindowIsMouseLockedCenter,
    NativeGamepadConnectEventWithGamepadType,
    NativeGamepadDisconnectEvent,
    NativeGamepadButtonEvent,
    NativeGamepadAxisEvent,
    NativeSetGamepadSupportedKeyWithGamepadType,
    NativeSetGamepadSupportedMotionWithGamepadType,
}

/// One registry entry: a hook's primary export, optional rename aliases,
/// requirement, and owning subsystem.
#[derive(Debug, Clone, Copy)]
pub struct HookSpec {
    pub id: HookId,
    pub primary: &'static str,
    /// Older/newer spellings tried in order after `primary`.
    pub aliases: &'static [&'static str],
    pub requirement: Requirement,
    pub subsystem: Subsystem,
}

impl HookSpec {
    /// `primary` followed by every fallback alias.
    pub fn symbols(&self) -> impl Iterator<Item = &'static str> + '_ {
        std::iter::once(self.primary).chain(self.aliases.iter().copied())
    }

    /// Short hook name without its JNI class prefix, for structured logs.
    pub fn short_name(&self) -> &'static str {
        self.primary.rsplit('_').next().unwrap_or(self.primary)
    }

    /// The first spelling (`primary` or an alias) present in `exports`.
    pub fn exported_as(&self, exports: &BTreeSet<String>) -> Option<&'static str> {
        self.symbols().find(|name| exports.contains(*name))
    }
}

impl HookId {
    pub fn spec(self) -> &'static HookSpec {
        HOOKS
            .iter()
            .find(|spec| spec.id == self)
            .expect("every HookId has a HookSpec")
    }

    pub fn primary(self) -> &'static str {
        self.spec().primary
    }
}

const fn hook(
    id: HookId,
    primary: &'static str,
    aliases: &'static [&'static str],
    requirement: Requirement,
    subsystem: Subsystem,
) -> HookSpec {
    HookSpec {
        id,
        primary,
        aliases,
        requirement,
        subsystem,
    }
}

/// Every Roblox/AGDK JNI symbol Tonic knows, with no string literals scattered
/// through the runtime.
pub const HOOKS: &[HookSpec] = &[
    hook(
        HookId::InitializeNativeCode,
        "Java_com_google_androidgamesdk_GameActivity_initializeNativeCode",
        &[],
        Requirement::Required,
        Subsystem::Activity,
    ),
    hook(
        HookId::NativeAppBridgeV2InitWithParams,
        "Java_com_roblox_engine_jni_NativeGLInterface_nativeAppBridgeV2InitWithParams",
        &[],
        Requirement::Required,
        Subsystem::AppBridge,
    ),
    hook(
        HookId::NativeAppBridgeV2StartAppWithParams,
        "Java_com_roblox_engine_jni_NativeGLInterface_nativeAppBridgeV2StartAppWithParams",
        &[],
        Requirement::Required,
        Subsystem::AppBridge,
    ),
    hook(
        HookId::NativeAppBridgeV2StartGameWithParam,
        "Java_com_roblox_engine_jni_NativeGLInterface_nativeAppBridgeV2StartGameWithParam",
        &[],
        Requirement::Required,
        Subsystem::GameLaunch,
    ),
    hook(
        HookId::NativeAppBridgeV2UpdateSurfaceAppWithPlatformParams,
        "Java_com_roblox_engine_jni_NativeGLInterface_nativeAppBridgeV2UpdateSurfaceAppWithPlatformParams",
        &[],
        Requirement::Required,
        Subsystem::AppBridge,
    ),
    hook(
        HookId::NativeAppBridgeV2UpdateSurfaceGameWithPlatformParams,
        "Java_com_roblox_engine_jni_NativeGLInterface_nativeAppBridgeV2UpdateSurfaceGameWithPlatformParams",
        &[],
        Requirement::Required,
        Subsystem::AppBridge,
    ),
    hook(
        HookId::NativeAppBridgeV2LeaveGame,
        "Java_com_roblox_engine_jni_NativeGLInterface_nativeAppBridgeV2LeaveGame",
        &[],
        Requirement::Required,
        Subsystem::GameLaunch,
    ),
    hook(
        HookId::NativeAppBridgeStartLuaAppDM,
        "Java_com_roblox_engine_jni_NativeGLInterface_nativeAppBridgeStartLuaAppDM",
        &[],
        Requirement::Required,
        Subsystem::AppBridge,
    ),
    hook(
        HookId::NativeAppBridgeSetInitParams,
        "Java_com_roblox_client_startup_MainGameActivity_nativeAppBridgeSetInitParams",
        &[],
        Requirement::Optional,
        Subsystem::AppBridge,
    ),
    hook(
        HookId::NativeGameGlobalInit,
        "Java_com_roblox_engine_jni_NativeGLInterface_nativeGameGlobalInit",
        &[],
        Requirement::Optional,
        Subsystem::AppBridge,
    ),
    hook(
        HookId::NativeUpdateAdapterInit,
        "Java_com_roblox_engine_jni_NativeGLInterface_nativeUpdateAdapterInit",
        &[],
        Requirement::Optional,
        Subsystem::AppBridge,
    ),
    hook(
        HookId::NativeInitClientSettings,
        "Java_com_roblox_engine_jni_NativeGLInterface_nativeInitClientSettings",
        &[],
        Requirement::Required,
        Subsystem::Settings,
    ),
    hook(
        HookId::NativePostClientSettingsLoadedInitialization3,
        "Java_com_roblox_engine_jni_NativeGLInterface_nativePostClientSettingsLoadedInitialization3",
        &[],
        Requirement::Required,
        Subsystem::Settings,
    ),
    hook(
        HookId::SetTaskSchedulerBackgroundMode,
        "Java_com_roblox_engine_jni_NativeGLInterface_setTaskSchedulerBackgroundMode",
        &[],
        Requirement::Required,
        Subsystem::AppBridge,
    ),
    hook(
        HookId::NativeUpdateScreenOrientation,
        "Java_com_roblox_engine_jni_NativeInputInterface_nativeUpdateScreenOrientation",
        &[],
        Requirement::Optional,
        Subsystem::Activity,
    ),
    hook(
        HookId::NativePassCurrentDisplayRefreshRate,
        "Java_com_roblox_engine_jni_NativeGLInterface_nativePassCurrentDisplayRefreshRate",
        &[],
        Requirement::Optional,
        Subsystem::Graphics,
    ),
    hook(
        HookId::NativePassSupportedRefreshRates,
        "Java_com_roblox_engine_jni_NativeGLInterface_nativePassSupportedRefreshRates",
        &[],
        Requirement::Optional,
        Subsystem::Graphics,
    ),
    hook(
        HookId::NativeSetFilesDirectory,
        "Java_com_roblox_engine_jni_NativeSettingsInterface_nativeSetFilesDirectory",
        &[],
        Requirement::Required,
        Subsystem::Settings,
    ),
    hook(
        HookId::NativeSetCacheDirectory,
        "Java_com_roblox_engine_jni_NativeSettingsInterface_nativeSetCacheDirectory",
        &[],
        Requirement::Required,
        Subsystem::Settings,
    ),
    hook(
        HookId::NativeSetExternalDirectory,
        "Java_com_roblox_engine_jni_NativeSettingsInterface_nativeSetExternalDirectory",
        &[],
        Requirement::Optional,
        Subsystem::Settings,
    ),
    hook(
        HookId::NativeSetBaseDataDirectories,
        "Java_com_roblox_engine_jni_NativeSettingsInterface_nativeSetBaseDataDirectories",
        &[],
        Requirement::Optional,
        Subsystem::Settings,
    ),
    hook(
        HookId::NativeSetBaseUrl,
        "Java_com_roblox_engine_jni_NativeSettingsInterface_nativeSetBaseUrl",
        &[],
        Requirement::Required,
        Subsystem::Settings,
    ),
    hook(
        HookId::NativeSetDeviceInfo,
        "Java_com_roblox_engine_jni_NativeSettingsInterface_nativeSetDeviceInfo",
        &[],
        Requirement::Optional,
        Subsystem::Settings,
    ),
    hook(
        HookId::NativeSetDefaultAppPolicyFile,
        "Java_com_roblox_engine_jni_NativeSettingsInterface_nativeSetDefaultAppPolicyFile",
        &[],
        Requirement::Optional,
        Subsystem::Settings,
    ),
    hook(
        HookId::NativeSetPreferencesFile,
        "Java_com_roblox_engine_jni_NativeSettingsInterface_nativeSetPreferencesFile",
        &[],
        Requirement::Optional,
        Subsystem::Settings,
    ),
    hook(
        HookId::NativeSetRobloxVersion,
        "Java_com_roblox_engine_jni_NativeSettingsInterface_nativeSetRobloxVersion",
        &[],
        Requirement::Optional,
        Subsystem::Settings,
    ),
    hook(
        HookId::NativeOverrideChannelPlatformName,
        "Java_com_roblox_engine_jni_NativeSettingsInterface_nativeOverrideChannelPlatformName",
        &[],
        Requirement::Optional,
        Subsystem::Settings,
    ),
    hook(
        HookId::NativeSetRobloxChannel,
        "Java_com_roblox_engine_jni_NativeSettingsInterface_nativeSetRobloxChannel",
        &[],
        Requirement::Optional,
        Subsystem::Settings,
    ),
    hook(
        HookId::NativeSetAssetPath,
        "Java_com_roblox_client_startup_MainGameActivity_nativeSetAssetPath",
        &[],
        Requirement::Optional,
        Subsystem::Settings,
    ),
    hook(
        HookId::NativeSetUserId,
        "Java_com_roblox_engine_jni_NativeSettingsInterface_nativeSetUserId",
        &[],
        Requirement::Optional,
        Subsystem::Settings,
    ),
    hook(
        HookId::NativeSetMultipleCookies,
        "Java_com_roblox_engine_jni_NativeSettingsInterface_nativeSetMultipleCookies",
        &[],
        Requirement::Required,
        Subsystem::Cookies,
    ),
    hook(
        HookId::NativeGetCookiesForDomain,
        "Java_com_roblox_engine_jni_NativeSettingsInterface_nativeGetCookiesForDomain",
        &[],
        Requirement::Required,
        Subsystem::Cookies,
    ),
    hook(
        HookId::UpdateOnSetCookieHandler,
        "Java_com_roblox_universalapp_cookie_JNICookieProtocol_updateOnSetCookieHandler",
        &[],
        Requirement::Optional,
        Subsystem::Cookies,
    ),
    hook(
        HookId::InitStorageManagerNativeV3,
        "Java_com_roblox_client_LocalStorageManager_initStorageManagerNativeV3",
        &[],
        Requirement::Optional,
        Subsystem::Storage,
    ),
    hook(
        HookId::JniAssetManagerSetupInitNative,
        "Java_com_roblox_client_JNIAAssetManagerSetup_initNative",
        &[],
        Requirement::Required,
        Subsystem::Storage,
    ),
    hook(
        HookId::LocalStorageSetPlatformImpl,
        "Java_com_roblox_protocols_localstorageplatforminterface_generated_ILocalStorageHandlerCore_setPlatformImpl",
        &[],
        Requirement::Optional,
        Subsystem::Storage,
    ),
    hook(
        HookId::NativeOnExperienceSessionResume,
        "Java_com_roblox_engine_jni_NativeGLInterface_nativeOnExperienceSessionResume",
        &[],
        Requirement::Optional,
        Subsystem::GameLaunch,
    ),
    hook(
        HookId::NativeOnFragmentStart,
        "Java_com_roblox_engine_jni_NativeGLInterface_nativeOnFragmentStart",
        &[],
        Requirement::Optional,
        Subsystem::GameLaunch,
    ),
    hook(
        HookId::NativeOnExperienceSessionPause,
        "Java_com_roblox_engine_jni_NativeGLInterface_nativeOnExperienceSessionPause",
        &[],
        Requirement::Optional,
        Subsystem::GameLaunch,
    ),
    hook(
        HookId::NativeOnFragmentStop,
        "Java_com_roblox_engine_jni_NativeGLInterface_nativeOnFragmentStop",
        &[],
        Requirement::Optional,
        Subsystem::GameLaunch,
    ),
    hook(
        HookId::MessageBusPublishRaw,
        "Java_com_roblox_universalapp_messagebus_MessageBus_publishRaw",
        &[],
        Requirement::Required,
        Subsystem::MessageBus,
    ),
    hook(
        HookId::MessageBusGetLastRaw,
        "Java_com_roblox_universalapp_messagebus_MessageBus_getLastRaw",
        &[],
        Requirement::Optional,
        Subsystem::MessageBus,
    ),
    hook(
        HookId::MessageBusDoSubscribeRaw,
        "Java_com_roblox_universalapp_messagebus_MessageBus_doSubscribeRaw",
        &[],
        Requirement::Required,
        Subsystem::MessageBus,
    ),
    hook(
        HookId::MessageBusSetRequestHandlerRaw,
        "Java_com_roblox_universalapp_messagebus_MessageBus_setRequestHandlerRaw",
        &[],
        Requirement::Optional,
        Subsystem::MessageBus,
    ),
    hook(
        HookId::MessageBusSetRequestHandlerAsyncRaw,
        "Java_com_roblox_universalapp_messagebus_MessageBus_setRequestHandlerAsyncRaw",
        &[],
        Requirement::Optional,
        Subsystem::MessageBus,
    ),
    hook(
        HookId::MessageBusCallResponseHandlerRaw,
        "Java_com_roblox_universalapp_messagebus_MessageBus_callResponseHandlerRaw",
        &[],
        Requirement::Optional,
        Subsystem::MessageBus,
    ),
    hook(
        HookId::MessageBusPublishProtocolMethodResponseRaw,
        "Java_com_roblox_universalapp_messagebus_MessageBus_publishProtocolMethodResponseRaw",
        &[],
        Requirement::Optional,
        Subsystem::MessageBus,
    ),
    hook(
        HookId::JniBaseUrlProtocolInit,
        "Java_com_roblox_universalapp_linking_JNIBaseUrlProtocol_init",
        &[],
        Requirement::Optional,
        Subsystem::Deeplink,
    ),
    hook(
        HookId::JniBaseUrlProtocolMaybeHandleColdStartProtocolLaunch,
        "Java_com_roblox_universalapp_linking_JNIBaseUrlProtocol_maybeHandleColdStartProtocolLaunch",
        &[],
        Requirement::Optional,
        Subsystem::Deeplink,
    ),
    hook(
        HookId::JniWebLoginProtocolInit,
        "Java_com_roblox_universalapp_linking_JNIWebLoginProtocol_init",
        &[],
        Requirement::Optional,
        Subsystem::Deeplink,
    ),
    hook(
        HookId::JniWebLoginProtocolMaybeHandleColdStartProtocolLaunch,
        "Java_com_roblox_universalapp_linking_JNIWebLoginProtocol_maybeHandleColdStartProtocolLaunch",
        &[],
        Requirement::Optional,
        Subsystem::Deeplink,
    ),
    hook(
        HookId::IsColdStartDeeplinkToGame,
        "Java_com_roblox_engine_jni_NativeGLInterface_isColdStartDeeplinkToGame",
        &[],
        Requirement::Optional,
        Subsystem::Deeplink,
    ),
    hook(
        HookId::JniLinkingGetProtocolName,
        "Java_com_roblox_universalapp_linking_JNILinkingProtocol_getProtocolName",
        &[],
        Requirement::Optional,
        Subsystem::Deeplink,
    ),
    hook(
        HookId::JniLinkingGetOpenUrlId,
        "Java_com_roblox_universalapp_linking_JNILinkingProtocol_getOpenURLId",
        &[],
        Requirement::Optional,
        Subsystem::Deeplink,
    ),
    hook(
        HookId::JniLinkingGetOpenUrlRequestId,
        "Java_com_roblox_universalapp_linking_JNILinkingProtocol_getOpenURLRequestId",
        &[],
        Requirement::Optional,
        Subsystem::Deeplink,
    ),
    hook(
        HookId::JniLinkingGetOpenUrlResponseId,
        "Java_com_roblox_universalapp_linking_JNILinkingProtocol_getOpenURLResponseId",
        &[],
        Requirement::Optional,
        Subsystem::Deeplink,
    ),
    hook(
        HookId::JniLinkingGetDetectUrlId,
        "Java_com_roblox_universalapp_linking_JNILinkingProtocol_getDetectURLId",
        &[],
        Requirement::Optional,
        Subsystem::Deeplink,
    ),
    hook(
        HookId::JniLinkingGetPendingUrlId,
        "Java_com_roblox_universalapp_linking_JNILinkingProtocol_getPendingURLId",
        &[],
        Requirement::Optional,
        Subsystem::Deeplink,
    ),
    hook(
        HookId::JniLinkingGetRegisterUrlId,
        "Java_com_roblox_universalapp_linking_JNILinkingProtocol_getRegisterURLId",
        &[],
        Requirement::Optional,
        Subsystem::Deeplink,
    ),
    hook(
        HookId::JniLinkingGetIsUrlRegisteredId,
        "Java_com_roblox_universalapp_linking_JNILinkingProtocol_getIsURLRegisteredId",
        &[],
        Requirement::Optional,
        Subsystem::Deeplink,
    ),
    hook(
        HookId::JniLinkingGetIsUrlRegisteredRequestId,
        "Java_com_roblox_universalapp_linking_JNILinkingProtocol_getIsURLRegisteredRequestId",
        &[],
        Requirement::Optional,
        Subsystem::Deeplink,
    ),
    hook(
        HookId::JniLinkingGetIsUrlRegisteredResponseId,
        "Java_com_roblox_universalapp_linking_JNILinkingProtocol_getIsURLRegisteredResponseId",
        &[],
        Requirement::Optional,
        Subsystem::Deeplink,
    ),
    hook(
        HookId::JniLinkingGetHandleEngineUrlId,
        "Java_com_roblox_universalapp_linking_JNILinkingProtocol_getHandleEngineURLId",
        &[],
        Requirement::Optional,
        Subsystem::Deeplink,
    ),
    hook(
        HookId::JniLinkingGetHandleLuaUrlId,
        "Java_com_roblox_universalapp_linking_JNILinkingProtocol_getHandleLuaURLId",
        &[],
        Requirement::Optional,
        Subsystem::Deeplink,
    ),
    hook(
        HookId::JniLinkingGetHandlePlatformUrlId,
        "Java_com_roblox_universalapp_linking_JNILinkingProtocol_getHandlePlatformURLId",
        &[],
        Requirement::Optional,
        Subsystem::Deeplink,
    ),
    hook(
        HookId::JniLinkingGetUrlKey,
        "Java_com_roblox_universalapp_linking_JNILinkingProtocol_getUrlKey",
        &[],
        Requirement::Optional,
        Subsystem::Deeplink,
    ),
    hook(
        HookId::JniLinkingGetMatchedUrlKey,
        "Java_com_roblox_universalapp_linking_JNILinkingProtocol_getMatchedUrlKey",
        &[],
        Requirement::Optional,
        Subsystem::Deeplink,
    ),
    hook(
        HookId::JniLinkingGetAttributionUrlKey,
        "Java_com_roblox_universalapp_linking_JNILinkingProtocol_getAttributionUrlKey",
        &[],
        Requirement::Optional,
        Subsystem::Deeplink,
    ),
    hook(
        HookId::JniLinkingGetIsRegisteredKey,
        "Java_com_roblox_universalapp_linking_JNILinkingProtocol_getIsRegisteredKey",
        &[],
        Requirement::Optional,
        Subsystem::Deeplink,
    ),
    hook(
        HookId::JniLinkingGetSuccessKey,
        "Java_com_roblox_universalapp_linking_JNILinkingProtocol_getSuccessKey",
        &[],
        Requirement::Optional,
        Subsystem::Deeplink,
    ),
    hook(
        HookId::NativePassMouseMove,
        "Java_com_roblox_engine_jni_NativeInputInterface_nativePassMouseMove",
        &[],
        Requirement::Optional,
        Subsystem::Input,
    ),
    hook(
        HookId::NativePassMouseButton,
        "Java_com_roblox_engine_jni_NativeInputInterface_nativePassMouseButton",
        &[],
        Requirement::Optional,
        Subsystem::Input,
    ),
    hook(
        HookId::NativePassMouseWheel,
        "Java_com_roblox_engine_jni_NativeInputInterface_nativePassMouseWheel",
        &[],
        Requirement::Optional,
        Subsystem::Input,
    ),
    hook(
        HookId::NativePassKeyEvent,
        "Java_com_roblox_engine_jni_NativeGLInterface_nativePassKeyEvent",
        &[],
        Requirement::Optional,
        Subsystem::Input,
    ),
    hook(
        HookId::NativePassText,
        "Java_com_roblox_engine_jni_NativeGLInterface_nativePassText",
        &[],
        Requirement::Optional,
        Subsystem::Input,
    ),
    hook(
        HookId::SyncTextboxTextAndCursorPosition2,
        "Java_com_roblox_engine_jni_NativeGLInterface_syncTextboxTextAndCursorPosition2",
        &[],
        Requirement::Optional,
        Subsystem::Input,
    ),
    hook(
        HookId::UpdateKeyboardSize,
        "Java_com_roblox_engine_jni_NativeGLInterface_updateKeyboardSize",
        &[],
        Requirement::Optional,
        Subsystem::Input,
    ),
    hook(
        HookId::NativePassInput,
        "Java_com_roblox_engine_jni_NativeInputInterface_nativePassInput",
        &[],
        Requirement::Optional,
        Subsystem::Input,
    ),
    hook(
        HookId::NativeGetTextBoxInfo,
        "Java_com_roblox_engine_jni_NativeGLInterface_nativeGetTextBoxInfo",
        &[],
        Requirement::Optional,
        Subsystem::Input,
    ),
    hook(
        HookId::NativeReturnPressedFromOnScreenKeyboard,
        "Java_com_roblox_engine_jni_NativeGLInterface_nativeReturnPressedFromOnScreenKeyboard",
        &[],
        Requirement::Optional,
        Subsystem::Input,
    ),
    hook(
        HookId::NativeGetMainWindowIsMouseLockedCenter,
        "Java_com_roblox_engine_jni_NativeInputInterface_nativeGetMainWindowIsMouseLockedCenter",
        &[],
        Requirement::Optional,
        Subsystem::Input,
    ),
    hook(
        HookId::NativeGamepadConnectEventWithGamepadType,
        "Java_com_roblox_engine_jni_NativeInputInterface_nativeGamepadConnectEventWithGamepadType",
        &[],
        Requirement::Optional,
        Subsystem::Input,
    ),
    hook(
        HookId::NativeGamepadDisconnectEvent,
        "Java_com_roblox_engine_jni_NativeInputInterface_nativeGamepadDisconnectEvent",
        &[],
        Requirement::Optional,
        Subsystem::Input,
    ),
    hook(
        HookId::NativeGamepadButtonEvent,
        "Java_com_roblox_engine_jni_NativeInputInterface_nativeGamepadButtonEvent",
        &[],
        Requirement::Optional,
        Subsystem::Input,
    ),
    hook(
        HookId::NativeGamepadAxisEvent,
        "Java_com_roblox_engine_jni_NativeInputInterface_nativeGamepadAxisEvent",
        &[],
        Requirement::Optional,
        Subsystem::Input,
    ),
    hook(
        HookId::NativeSetGamepadSupportedKeyWithGamepadType,
        "Java_com_roblox_engine_jni_NativeInputInterface_nativeSetGamepadSupportedKeyWithGamepadType",
        &[],
        Requirement::Optional,
        Subsystem::Input,
    ),
    hook(
        HookId::NativeSetGamepadSupportedMotionWithGamepadType,
        "Java_com_roblox_engine_jni_NativeInputInterface_nativeSetGamepadSupportedMotionWithGamepadType",
        &[],
        Requirement::Optional,
        Subsystem::Input,
    ),
];

/// Resolve one hook through the shared bionic linker handle, trying its
/// primary export before any rename aliases.
pub fn resolve(lib: &Library, hook: HookId) -> Option<*mut c_void> {
    hook.spec().symbols().find_map(|name| lib.symbol(name))
}

/// Whether `exports` provides a hook, and under which spelling.
pub fn resolve_in_exports(exports: &BTreeSet<String>, hook: HookId) -> Option<&'static str> {
    hook.spec().exported_as(exports)
}

/// Result of checking an export set against the whole registry.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Preflight {
    pub missing_required: Vec<HookId>,
    pub missing_optional: Vec<HookId>,
    pub exported: usize,
    pub total: usize,
}

impl Preflight {
    pub fn ok(&self) -> bool {
        self.missing_required.is_empty()
    }

    /// Print one structured `[abi]` report. Optional gaps are a single line so
    /// they are logged once and cleanly; required gaps name each hook.
    pub fn report(&self) {
        if self.ok() && self.missing_optional.is_empty() {
            println!(
                "[abi] preflight ok: {}/{} hooks exported",
                self.exported, self.total
            );
            return;
        }
        for id in &self.missing_required {
            let spec = id.spec();
            let tried: Vec<&str> = spec.symbols().collect();
            println!(
                "[abi] required missing: subsystem={} hook={} tried={}",
                spec.subsystem.label(),
                spec.primary,
                tried.join(",")
            );
        }
        if !self.missing_optional.is_empty() {
            let missing: Vec<String> = self
                .missing_optional
                .iter()
                .map(|id| {
                    let spec = id.spec();
                    format!("{}.{}", spec.subsystem.label(), spec.short_name())
                })
                .collect();
            println!(
                "[abi] optional missing ({}): {}",
                missing.len(),
                missing.join(", ")
            );
        }
        println!(
            "[abi] preflight {}: {} required missing, {} optional missing, {}/{} exported",
            if self.ok() { "ok" } else { "failed" },
            self.missing_required.len(),
            self.missing_optional.len(),
            self.exported,
            self.total
        );
    }
}

/// Compare an ELF's exported symbol set with the required and optional hooks.
pub fn preflight_exports(exports: &BTreeSet<String>) -> Preflight {
    let mut report = Preflight {
        total: HOOKS.len(),
        ..Preflight::default()
    };
    for spec in HOOKS {
        if spec.exported_as(exports).is_some() {
            report.exported += 1;
        } else {
            match spec.requirement {
                Requirement::Required => report.missing_required.push(spec.id),
                Requirement::Optional => report.missing_optional.push(spec.id),
            }
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_hook_id_has_exactly_one_spec_and_unique_primary() {
        let mut ids: BTreeSet<HookId> = BTreeSet::new();
        let mut primaries: BTreeSet<&str> = BTreeSet::new();
        for spec in HOOKS {
            assert!(ids.insert(spec.id), "duplicate HookId {:?}", spec.id);
            assert!(
                primaries.insert(spec.primary),
                "duplicate primary symbol {}",
                spec.primary
            );
            assert_eq!(spec.id.spec().primary, spec.primary);
            assert!(
                spec.primary.starts_with("Java_com_roblox_")
                    || spec.primary.starts_with("Java_com_google_androidgamesdk_")
            );
            for alias in spec.aliases {
                assert!(primaries.insert(alias), "alias {alias} is also a primary");
            }
        }
        assert_eq!(HOOKS.len(), 87, "registry changed; update this count");
    }

    #[test]
    fn required_hooks_are_the_verified_core_exports() {
        let required: Vec<HookId> = HOOKS
            .iter()
            .filter(|spec| spec.requirement == Requirement::Required)
            .map(|spec| spec.id)
            .collect();
        assert_eq!(
            required,
            vec![
                HookId::InitializeNativeCode,
                HookId::NativeAppBridgeV2InitWithParams,
                HookId::NativeAppBridgeV2StartAppWithParams,
                HookId::NativeAppBridgeV2StartGameWithParam,
                HookId::NativeAppBridgeV2UpdateSurfaceAppWithPlatformParams,
                HookId::NativeAppBridgeV2UpdateSurfaceGameWithPlatformParams,
                HookId::NativeAppBridgeV2LeaveGame,
                HookId::NativeAppBridgeStartLuaAppDM,
                HookId::NativeInitClientSettings,
                HookId::NativePostClientSettingsLoadedInitialization3,
                HookId::SetTaskSchedulerBackgroundMode,
                HookId::NativeSetFilesDirectory,
                HookId::NativeSetCacheDirectory,
                HookId::NativeSetBaseUrl,
                HookId::NativeSetMultipleCookies,
                HookId::NativeGetCookiesForDomain,
                HookId::JniAssetManagerSetupInitNative,
                HookId::MessageBusPublishRaw,
                HookId::MessageBusDoSubscribeRaw,
            ]
        );
    }

    #[test]
    fn preflight_names_missing_required_and_lists_optional_once() {
        let mut exports = BTreeSet::new();
        for spec in HOOKS {
            match spec.requirement {
                Requirement::Optional if spec.id == HookId::NativePassText => {}
                Requirement::Required
                    if matches!(
                        spec.id,
                        HookId::InitializeNativeCode | HookId::NativeAppBridgeV2StartAppWithParams
                    ) => {}
                _ => {
                    exports.insert(spec.primary.to_string());
                }
            }
        }
        let report = preflight_exports(&exports);
        assert!(!report.ok());
        assert_eq!(
            report.missing_required,
            vec![
                HookId::InitializeNativeCode,
                HookId::NativeAppBridgeV2StartAppWithParams
            ]
        );
        assert_eq!(report.missing_optional, vec![HookId::NativePassText]);
        assert_eq!(resolve_in_exports(&exports, HookId::NativePassText), None);
    }

    #[test]
    fn a_fallback_alias_resolves_a_renamed_hook() {
        let spec = HookSpec {
            id: HookId::NativeInitClientSettings,
            primary: "Java_com_roblox_engine_jni_NativeGLInterface_nativeInitClientSettings",
            aliases: &["Java_com_roblox_engine_jni_NativeGLInterface_nativeInitClientSettingsV2"],
            requirement: Requirement::Required,
            subsystem: Subsystem::Settings,
        };
        let mut renamed = BTreeSet::new();
        renamed.insert(
            "Java_com_roblox_engine_jni_NativeGLInterface_nativeInitClientSettingsV2".to_string(),
        );
        assert_eq!(
            spec.exported_as(&renamed),
            Some("Java_com_roblox_engine_jni_NativeGLInterface_nativeInitClientSettingsV2")
        );
    }
}
