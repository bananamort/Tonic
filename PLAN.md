# CPU-Only Headless Roblox Runtime Plan

Fork combining **Cordial's** Rust + C/C++ architecture (AOSP Bionic linker, `libjnivm`, strict `cordial`/`host`/`stub` symbol routing, multi-instance isolation) with **Mocktail's** offscreen Vulkan + OpenGL ES patterns. Built for cheap, GPU-less Linux VPSs.

## Core Requirements

- **Pure CPU:** No hardware GPU (`/dev/dri`) or nested KVM virtualization required.
- **Headless by default, CPU window when opted in:** Runs without a display server or audio daemon by default, or uses Mesa CPU (`llvmpipe`) rendering in a standard Linux window (`DISPLAY` / `WAYLAND_DISPLAY`, local monitor or OS tunnel) when the user opts into visible CPU rendering.
- **Scalable:** One isolated Linux process per instance, managed by a single supervisor with separate state, cache, logs, and control sockets.
- **Dual-arch (`x86_64` + `arm64`):** Native-on-native APK matching host CPU (`x86_64` APK on `x86_64`; `arm64-v8a` APK on `arm64`).

## Architecture

1. **Control Plane (Rust)**
   - Process supervisor: spawn/stop, healthchecks, crash restarts, per-instance FPS/CPU budgets.
   - APK manager: fetch/verify official APKs, check signature + ABI, extract into versioned `(arch, version)` cache.
   - Isolation: per-instance workspace, `fflags.json`, logs, Unix socket, and optional egress proxy supporting TCP + UDP (e.g., SOCKS5 UDP or WireGuard, for datacenter IP mitigation).
   - CLI / Unix control socket: start/stop instances, inspect status, capture PNG screenshots, inject headless input, and switch/launch `minimal` vs `cpu-render` modes (optional decoupled local `tonic-ui` web binary in Phase 11; zero UI dependencies in runtime/supervisor and no built-in VNC server).

2. **Worker Runtime (C/C++)**
   - Ported AOSP Bionic linker + `glibc` shim (`cordial` / `host` / `stub` symbol routing).
   - Fake-JNI (`libjnivm`) + virtual `GameActivity` keeping window focus and lifecycle alive when headless.
   - Null `AAudio` / `OpenSL ES` sink by default (no PipeWire/PulseAudio daemon required; optional opt-in `--audio pipewire` for local desktop runs in Phase 11).
   - **CPU Graphics Adapter (`llvmpipe` GLES / offscreen or windowed, 2 runtime modes with user-configurable overrides):**
     1. `minimal` (default): valid offscreen context with configurable defaults (`64x64` render target, skipped `eglSwapBuffers`/draws, `5` FPS pacing, `1280x720` virtual `ViewportSize`) and zero display server dependency.
     2. `cpu-render`: full CPU rendering via Mesa `llvmpipe` (default `1280x720` target, configurable render size/downscale, virtual viewport, and frame pacing) — opens an X11/Wayland window with normal input when `DISPLAY` or `WAYLAND_DISPLAY` is available (physical screen or SSH/remote-desktop tunnel into the OS), or renders offscreen with RGBA readback for CLI screenshots when headless.

## Host Baseline

- **OS:** `glibc` Linux (**Ubuntu 24.04 LTS** or **Debian 12/13**), kernel **6.1+ LTS**, recent Mesa (24.x+), packaged as a reproducible OCI/Docker image.
- **ARM64 constraint:** Kernel must use **4 KB pages** (standard Ubuntu/Debian ARM64, AWS Graviton).

## CI & Testing (Public Repo)

- **Runners:** GitHub Actions free CPU-only Linux runners (`ubuntu-24.04` for `x86_64`; `ubuntu-24.04-arm` for `arm64` in Phase 5), running inside the Ubuntu 24.04 container.
- **Partially offline PR CI:** `ci.yml` and `fuzz.yml` run build, `cargo fmt --check`, `cargo clippy`, `cargo test --workspace`, native Clang tests, Mesa CPU driver checks, and time-boxed `cargo-fuzz` / Clang `libFuzzer` runs inside the Ubuntu 24.04 container with zero secrets, APKs, or live accounts—no local macOS testing required. Never commit APKs, tokens, or secrets; never upload session state as public artifacts or expose secrets to fork pull requests or `pull_request_target`.
- **Live-join tests (`workflow_dispatch` + same-repo `pull_request`):** `live-join.yml` runs manually and automatically on same-repository pull requests touching `crates/**`, `native/**`, `Dockerfile`, or the workflow, using a throwaway test account's pre-authenticated **cookie secret** (masked GitHub Secret). Fork PRs are gated out with zero secret access, and `pull_request_target` is never used. `workflow_dispatch` inputs override repository-variable defaults (`LIVE_JOIN_PLACE_ID`, `LIVE_JOIN_RUN_SECONDS`) for the target place/join URL and run time. If datacenter IP blocking occurs, route outbound TCP + UDP test traffic through a **paid residential proxy** (SOCKS5 UDP or WireGuard).

## Build Phases

- **Phase 0 — Baseline & Container (done):** Scaffold workspace + licenses, build a GPU-less/display-less Ubuntu 24.04 test container, and wire GitHub Actions CI + fuzzing (`ubuntu-24.04`).
- **Phase 1 — Single `x86_64` Headless Boot (done):** Add null audio sink, virtual `GameActivity` focus, and offscreen `Lavapipe` / `llvmpipe` / `SwiftShader` graphics; verify joining and staying past the kick window via manual `workflow_dispatch` using cookie auth first (falling back to a paid residential proxy if IP-blocked).
- **Phase 2 — Cheap-VPS CPU Tuning (done):** Expose all tuning levers as user-configurable CLI/profile settings with sensible defaults: user-provided FastFlags (`flags.json` / `TONIC_FLAGS`, with no built-in preset), configurable frame pacing (`--fps` driving native pacing), configurable render target size / internal downscaling, virtual viewport, and draw/swap skipping, plus configurable/reported per-instance vCPU % and RSS telemetry.
- **Phase 3 — Multi-Instance Orchestrator (done):** Add Rust supervisor, isolated per-instance dirs, Unix control sockets, restart policies, and per-instance proxy support; verify `N` concurrent instances without collisions.
- **Phase 4 — Windowed CPU Display Mode (done):** Implement windowed CPU rendering (`cpu-render` presenting onto a standard X11/Wayland display with input forwarding when `DISPLAY`/`WAYLAND_DISPLAY` is set, plus CLI PNG screenshot readback) alongside headless `minimal` mode — no browser UI or built-in VNC.
- **Phase 5 — `arm64` Parity (done):** Complete/verify Bionic TLS (`TPIDR_EL0`) and `R_AARCH64_*` relocations + `arm64-v8a` APK pipeline on `ubuntu-24.04-arm` (4 KB-page ARM64 Linux).

## First Steps in New Workspace

1. Map the forked codebase: Bionic linker, `libjnivm`/pseudo-JVM, graphics init, audio init, and entrypoints.
2. List every startup assumption requiring a display server, `/dev/dri`, or PipeWire/PulseAudio.
3. Complete Phase 1 inside a GPU-less Linux container before working on scaling or UI.

## Post-Phase-5 Roadmap (Strictly CPU-Only)

- **Phase 6 — Realistic Android Device Profiles, Control Plane Completeness & Lint Hardening (done):**
  - Replace hardcoded `"Cordial"` / `"Windows 11 PC"` client identity leaks (`native/init_params.cpp`, `native/android_classes.cpp`, `crates/tonic-runtime/src/bionic/mod.rs`, Roblox-facing `ureq` calls) with a single source of truth of selectable realistic Android device profiles (e.g., Pixel 8, Pixel 7a, Galaxy S23, Galaxy Tab S9, OnePlus 11 — selectable via `--device-profile` and per-instance supervisor config, persisted per profile across restarts).
  - Complete the local control plane (worker + supervisor Unix sockets and `--json` CLI): expose `set-mode`, per-instance `start`/`restart`, and hot `add`/`remove` on `tonic-supervisor`; wire server-targeted & private-server `Launch` (`job_id`, `access_code`, `link_code`); add headless input RPCs (`SendKey`, `SendMouse`, `SendText`) and reliable direct text typing in windowed `cpu-render`.
  - Tighten CI lints: run `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`, add clippy coverage for `fuzz/`, enable stricter `[workspace.lints.clippy]` rules, and tighten Clang warnings on `native/`.
- **Phase 7 — Profiling & VPS Density Optimization (done):**
  - 7A: lazy assets (`76–77%` opens skipped decompression) + `--perf-threads`.
  - 7B: zero built-in FastFlags; `--llvmpipe-threads` (`1` minimal / `auto` cpu-render), `--malloc-arena-max` (`2` minimal / `auto` cpu-render).
  - 7C: boot-deferred `DrawSkip::All` default in `minimal` (`cpu-render` stays `Off`, engages when the single boot reaches its interactive home): single-instance `minimal` `50720366837` `x86_64` `17.9%` / `arm64` `18.3%`; `cpu-render` screenshot `50721363730` non-blank `1280×720` (`79518` / `67821` colors); `7a5ee0d` single-instance `50731358397` `x86_64` `21.9%` / `arm64` `26.1%`; `last_place=1818` verified on both.
  - 5-min Mocktail `supervisor_multi` soak (`50734543807`): `x86_64` `alpha` `14.6%` CPU (`9.2–12.1%` steady), `963.4 MiB`, FDs `79→37`, `beta` `10.5%` / `774.0 MiB`; `arm64` `alpha` `14.4%` CPU (`9.7–11.1%` steady), `979.6 MiB`, FDs `39→40`, `beta` `13.8%` / `783.7 MiB`; `0` `Forcing finalize` on both; `restarts=0`, isolation/redaction clean, `code=0 signal=none`.
  - Mocktail V2 single-boot startup replaced Cordial's two-boot handshake (removing `Forcing finalize` and `post_gate`); the former `#92` freeze-restart workaround was removed.
  - Ops note: `ROBLOX_COOKIE` for `live-join` must be minted over the same `WG_CONF` exit IP (Account Session Protection); passive `Set-Cookie` capture enabled.
- **Phase 8 — Cordial vs Mocktail Audit & Targeted Ports (done):**
  - Read-only Cordial-vs-Mocktail audit completed at `7b4fa27` (skipping Mocktail's 14 guessed `InitParams` fields, `HttpClient` spin guard already measured at `0%` steady CPU, `#92` freeze watchdog already retired, and desktop/GPU/FFlag items). Implement verified wins in order:
  - **Batch 1 — Real Bugs & Real-Android Fidelity:**
    - Call `cookies::erase` on logout (`identity.rs` + `cookies.rs`) so explicit sign-out removes `.ROBLOSECURITY` from disk and does not re-inject it on the next launch; add regression tests.
    - Populate real APK `appVersion` (instead of `""`) and `"googleProdRelease"` (instead of `"release"`) on `DeviceParams` (`native/init_params.cpp`, `native/android_classes.cpp`, wired from `engine.rs`).
    - Wire `NativeSettingsInterface.nativeSetBaseUrl("https://www.roblox.com/", "https://api.roblox.com/")` (Mocktail's two-arg call; verify on live-join that sign-in stays intact and `https://apis/` / `https:///experience-signals-ingest/...` errors disappear; revert only `nativeSetBaseUrl` if sign-in regresses).
    - Fix `native/aaudio.cpp` contract bugs: export `AAudioStream_waitForStateChange` in `kTonicAaudioSymbols`, honor requested `buffer_capacity` (e.g., FMOD's `9216`), implement `AAudioStream_setBufferSizeInFrames`, and add assertions in `native/audio_smoke.cpp`; check live-join logs for FMOD error 28 before adding any Java audio fallback.
  - **Batch 2 — Session Stability & DNS Privacy:**
    - Tighten `crates/tonic-runtime/src/game_launch.rs` + `game_log.rs`: cap/dedupe pending launch queue, make leave/session/surface cleanup idempotent so `request_leave` + `leaveUGCGameInternal` cannot double-fire, and keep transient `Client:Disconnect` separate from explicit leaves with clean rejoin state transitions; add unit tests.
    - Add Mocktail's crash/backtrace upload host blocklist (`crashes.rbxinfra.com`, `backtrace.rbx.com`, `backtrace.io`) and `gethostbyname` parity in `native/netdb_compat.cpp` + `crates/tonic-runtime/src/bionic/mod.rs` with unit tests.
  - **Batch 3 — Text Input Correctness:**
    - Fix UTF-16 code-unit caret/selection and grapheme-cluster deletion in `crates/tonic-runtime/src/android/input.rs` (for `SendText` and windowed `cpu-render`), with unit tests for emoji, surrogate pairs, combining marks, and delete-surrounding.
  - **Verified live-join (`50904830830` on `fbc3c51`):** `x86_64` and `arm64` both `flags_failed=0`, `fmod_err=0`, `bad_url_err=0`, `last_place=1818`; `x86_64` `20.0%` CPU / `985.1 MiB`, `arm64` `23.1%` CPU / `1036.4 MiB`. Includes upfront `aarch64` Bionic->glibc `pthread_attr_setstacksize` translation for Tonic's 256 KiB guest-TLS reserve, fixing FMOD init without a Java fallback.
- **Phase 9 — Future Roblox Version Resilience, Maintainable ABI Structure & Self-Checking CI:**
  - **Batch 1 — Single-Source ABI Contract, ELF/`audit-apk` Preflight & Dynamic Symbol Cleanup:**
    - Consolidate scattered `Java_com_roblox_*` / `Java_com_google_androidgamesdk_*` lookups (`engine.rs`, `deeplink.rs`, `game_launch.rs`, `android/input.rs`, `android/display.rs`, etc.) into one typed engine ABI contract module (`crates/tonic-runtime/src/roblox_abi.rs`) marking each hook `Required` vs `Optional` (with alias/version-bump support so future Roblox renames are a one-line edit) and failing loudly with structured `[abi]` diagnostics on missing required hooks.
    - Extend `crates/tonic-runtime/src/elf.rs` (with `fuzz/` coverage in `fuzz.yml`) to parse program headers (`PT_LOAD` `p_align`, `PT_TLS` `p_memsz`/`p_align`) and `PT_DYNAMIC` (`DT_RELR`, `DT_NEEDED`).
    - Add an offline `tonic-runtime audit-apk <path> [--json]` subcommand (zero cookies/accounts) backed by `roblox_abi.rs`, `symtab::build`, and `elf.rs`: checks `x86_64` and `arm64-v8a` `libroblox.so` for new strong `unprovidable` imports, missing `Required`/`Optional` JNI exports, `PT_LOAD` `p_align`, `DT_RELR`, `aarch64` `PT_TLS` alignment (`<= 64`) and size headroom against `guest_tls_reserve_size()`, and readable engine version; wire this preflight into `update/install.rs` so incompatible APKs are rejected before replacing a working install.
    - Trim static `undefined-symbols.tsv` coupling in `symtab.rs` so symbol registration is driven by actual ELF imports + Tonic overrides rather than frozen TSV snapshots, and add automated synthetic-ELF & override-consistency self-checks to `ci.yml` (`x86_64` + `arm64`).
  - **Batch 2 — Automated Self-Checking GitHub Actions Canary & Redacted Support-Bundle:**
    - Add a daily scheduled (`0 7 * * *` UTC) + `workflow_dispatch` zero-cookie, zero-secret `.github/workflows/apk-canary.yml` workflow running on both `x86_64` and `arm64` inside the GPU-less Ubuntu 24.04 container: runs `fetch-apk` (pinned Roblox signing cert) -> archive check -> install preflight -> `tonic-runtime audit-apk --json`, publishes a structured `$GITHUB_STEP_SUMMARY`, and on scheduled failure opens/updates one deduplicated `apk-canary` GitHub Issue (auto-closing on recovery) so breakages self-report with zero local runs.
    - Add a redacted diagnostics/support-bundle command (allowlisted runtime/supervisor/engine logs + redacted config summary + `audit-apk` JSON, strictly zero secrets) with CI tests proving `.ROBLOSECURITY`, `WG_CONF`, and proxy credentials never leak.
- **Phase 10 — Code Cleanup & Repo Restructuring:**
  - Prune verified-dead Cordial desktop baggage (unused mod-overlay/watcher code in `asset.rs`, desktop IME/clipboard/VR/GTK/keyring/Flatpak/AppImage/gamepad leftovers) in small PRs gated by `ci` (`x86_64` + `arm64`), `fuzz`, and dual-arch `live-join` (`minimal` + `cpu-render`).
  - Split oversized modules (`input.rs`, `game_activity.rs`, `init_params.cpp`, `asset.rs`, `game_activity.cpp`, `android_classes.cpp`) by responsibility while keeping safe parsing/ZIP/control logic in Rust and FFI/JNI/EGL/Bionic glue in C/C++.
  - Unify internal naming (`cordial_*` -> `tonic_*` FFI/env/comments) once interfaces stabilize, and run a real-display X11/Wayland smoke check for windowed `cpu-render`.
- **Phase 11 — Optional Decoupled Operator UI (`tonic-ui`) & Desktop Audio:**
  - Add an optional, strictly decoupled `tonic-ui` Rust binary talking only over `tonic-supervisor`'s admin Unix socket (zero UI dependencies in `tonic-runtime`, `tonic-supervisor`, or headless containers; zero GTK4/WebKitGTK; strictly CPU-only with no GPU paths).
  - Serve a token-protected local-only (`127.0.0.1`) web UI usable directly in a local desktop browser or remotely via `ssh -L`: fleet dashboard (`state`, PID, uptime, restarts, `place_id`, `vcpu%`, `rss`/`peak_rss`, `device_profile`, `netns`/proxy status — no secrets exposed), full instance/launch/mode controls, on-demand `cpu-render` PNG screenshot viewer + `SendKey`/`SendMouse`/`SendText` input controls, profile/FastFlag editor, redacted log tail, and offline `audit-apk` trigger.
  - Add optional opt-in PipeWire audio (`--audio null|pipewire`, default `null` with zero daemon dependency) for local non-headless desktop runs alongside native X11/Wayland `cpu-render` windows.
