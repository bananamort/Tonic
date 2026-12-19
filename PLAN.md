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
   - CLI / Unix control socket: start/stop instances, inspect status, capture PNG screenshots, and switch/launch `minimal` vs `cpu-render` modes (no custom web UI or built-in VNC server).

2. **Worker Runtime (C/C++)**
   - Ported AOSP Bionic linker + `glibc` shim (`cordial` / `host` / `stub` symbol routing).
   - Fake-JNI (`libjnivm`) + virtual `GameActivity` keeping window focus and lifecycle alive when headless.
   - Null `AAudio` / `OpenSL ES` sink (no PipeWire/PulseAudio daemon required).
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
- **Phase 2 — Cheap-VPS CPU Tuning (done):** Expose all tuning levers as user-configurable CLI/profile settings with sensible defaults: selectable/overridable low-detail FastFlags preset (`--flags-preset` + `flags.json` / `TONIC_FLAGS`), configurable frame pacing (`--fps` driving scheduler + native pacing), configurable render target size / internal downscaling, virtual viewport, and draw/swap skipping, plus configurable/reported per-instance vCPU % and RSS telemetry.
- **Phase 3 — Multi-Instance Orchestrator (done):** Add Rust supervisor, isolated per-instance dirs, Unix control sockets, restart policies, and per-instance proxy support; verify `N` concurrent instances without collisions.
- **Phase 4 — Windowed CPU Display Mode (done):** Implement windowed CPU rendering (`cpu-render` presenting onto a standard X11/Wayland display with input forwarding when `DISPLAY`/`WAYLAND_DISPLAY` is set, plus CLI PNG screenshot readback) alongside headless `minimal` mode — no browser UI or built-in VNC.
- **Phase 5 — `arm64` Parity (done):** Complete/verify Bionic TLS (`TPIDR_EL0`) and `R_AARCH64_*` relocations + `arm64-v8a` APK pipeline on `ubuntu-24.04-arm` (4 KB-page ARM64 Linux).

## First Steps in New Workspace

1. Map the forked codebase: Bionic linker, `libjnivm`/pseudo-JVM, graphics init, audio init, and entrypoints.
2. List every startup assumption requiring a display server, `/dev/dri`, or PipeWire/PulseAudio.
3. Complete Phase 1 inside a GPU-less Linux container before working on scaling or UI.
