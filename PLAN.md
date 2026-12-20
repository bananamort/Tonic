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
   - CLI / Unix control socket: start/stop instances, inspect status, capture PNG screenshots, inject headless input, and switch/launch `minimal` vs `cpu-render` modes (optional decoupled local `tonic-ui` web binary in Phase 10; zero UI dependencies in runtime/supervisor and no built-in VNC server).

2. **Worker Runtime (C/C++)**
   - Ported AOSP Bionic linker + `glibc` shim (`cordial` / `host` / `stub` symbol routing).
   - Fake-JNI (`libjnivm`) + virtual `GameActivity` keeping window focus and lifecycle alive when headless.
   - Null `AAudio` / `OpenSL ES` sink by default (no PipeWire/PulseAudio daemon required; optional opt-in `--audio pipewire` for local desktop runs in Phase 10).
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
  - Port Mocktail's lazy `AAssetManager_open` pattern (~30 lines of Rust in `crates/tonic-runtime/src/android/asset.rs`: defer ZIP decompression until `AAsset_getBuffer` / `AAsset_openFileDescriptor` and return uncompressed ZIP length on `AAsset_getLength`).
  - Add opt-in per-thread CPU & memory telemetry (`--perf-threads`, reading `/proc/self/task/*/stat`, `comm`, and `/proc/self/status` `VmRSS`/`VmHWM`) to pinpoint the real `minimal`-mode `52–80%` vCPU and `~1.1 GiB` RSS hotspots before tuning.
  - Add and A/B-benchmark mode-aware, user-configurable headless resource levers on both `x86_64` and `arm64` with zero built-in Roblox FastFlags (`flags.json` / `TONIC_FLAGS` remain user-provided only): `LP_NUM_THREADS` via `--llvmpipe-threads` (default `1` in `minimal`, `auto` in `cpu-render`), glibc `M_ARENA_MAX` via `--malloc-arena-max` (default `2` in `minimal`, `auto` in `cpu-render`), `--skip-draws` A/B runs, and GLES3 texture/shader overhead. Mocktail's `HttpClient` spin guard is skipped because Phase 7A profiling measured ~`1.6%` startup and `0%` steady-state `HttpClient` CPU.
  - Run a longer soak/leak check (RSS drift, `malloc_trim`, FD leaks) and live-verify `tonic-supervisor` with `2+` concurrent isolated instances sharing one read-only APK.
  - Phase 7 measured results: verified 120s `minimal` runs on `309941c` report `x86_64` `vcpu=55.8% rss=1025.2MiB peak_rss=1150.9MiB` (`llvmpipe-0` steady ~`27–33%`, 1 thread) and `arm64` `vcpu=74.5% rss=983.8MiB peak_rss=1250.5MiB` (`llvmpipe-0` steady ~`47–51%`, 1 thread). `--skip-draws all` failed to join (`DID_LOG_OUT`, `last_place=0`, `llvmpipe-0=0.5%`) and the single `every-16` fallback A/B run failed preflight (`HTTP 401`), so `DrawSkip::Off` remains the default in both modes while `draw_skip_explicit` keeps mode-default transitions and explicit overrides correct. The opt-in `supervisor_multi` live harness verifies 2 isolated instances (`alpha` signed in, `beta` guest) sharing one read-only APK/`--lib-dir` across a 5-minute soak.
- **Phase 8 — Future Roblox Version Resilience:**
  - Add an offline `tonic-runtime audit-apk` subcommand (zero cookies/accounts required) that inspects any `x86_64` or `arm64-v8a` APK's `libroblox.so` for new `unprovidable`/`stub` imports, changed/missing JNI `Java_*` hooks (`GameActivity`, `MessageBus`, `NativeTextBoxInfo`, etc.), ELF `p_align`/`DT_RELR`/TLS alignment (`<= 64` on `aarch64`), and FastFlag drift.
  - Add an optional zero-cookie APK canary workflow (manual or scheduled) running `audit-apk` against latest APKPure `x86_64` and `arm64-v8a` builds to catch breaking Roblox updates early, and ensure loud, structured diagnostics on symbol/JNI mismatches.
  - Trim static build-snapshot coupling (`undefined-symbols.tsv`, `native-flag-names.txt`) where dynamic ELF/runtime discovery already covers it.
- **Phase 9 — Code Cleanup & Repo Restructuring:**
  - Prune verified-dead Cordial desktop baggage (unused mod-overlay/watcher code in `asset.rs`, desktop IME/clipboard/VR/GTK/keyring/Flatpak/AppImage/gamepad leftovers) in small PRs gated by `ci` (`x86_64` + `arm64`), `fuzz`, and dual-arch `live-join` (`minimal` + `cpu-render`).
  - Split oversized modules (`input.rs`, `game_activity.rs`, `init_params.cpp`, `asset.rs`, `game_activity.cpp`, `android_classes.cpp`) by responsibility while keeping safe parsing/ZIP/control logic in Rust and FFI/JNI/EGL/Bionic glue in C/C++.
  - Unify internal naming (`cordial_*` -> `tonic_*` FFI/env/comments) once interfaces stabilize, and run a real-display X11/Wayland smoke check for windowed `cpu-render`.
- **Phase 10 — Optional Decoupled Operator UI (`tonic-ui`) & Desktop Audio:**
  - Add an optional, strictly decoupled `tonic-ui` Rust binary talking only over `tonic-supervisor`'s admin Unix socket (zero UI dependencies in `tonic-runtime`, `tonic-supervisor`, or headless containers; zero GTK4/WebKitGTK; strictly CPU-only with no GPU paths).
  - Serve a token-protected local-only (`127.0.0.1`) web UI usable directly in a local desktop browser or remotely via `ssh -L`: fleet dashboard (`state`, PID, uptime, restarts, `place_id`, `vcpu%`, `rss`/`peak_rss`, `device_profile`, `netns`/proxy status — no secrets exposed), full instance/launch/mode controls, on-demand `cpu-render` PNG screenshot viewer + `SendKey`/`SendMouse`/`SendText` input controls, profile/FastFlag editor, redacted log tail, and offline `audit-apk` trigger.
  - Add optional opt-in PipeWire audio (`--audio null|pipewire`, default `null` with zero daemon dependency) for local non-headless desktop runs alongside native X11/Wayland `cpu-render` windows.
