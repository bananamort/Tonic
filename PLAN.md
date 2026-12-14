# CPU-Only Headless Roblox Runtime Plan

Fork combining **Cordial's** Rust + C/C++ architecture (AOSP Bionic linker, `libjnivm`, strict `cordial`/`host`/`stub` symbol routing, multi-instance isolation) with **Mocktail's** graphics/windowing flexibility (SDL3 offscreen/windowed, Vulkan + OpenGL ES). Built for cheap, GPU-less Linux VPSs.

## Core Requirements

- **Pure CPU:** No hardware GPU (`/dev/dri`) or nested KVM virtualization required.
- **Headless by default, optional view:** Runs without a display server or audio daemon; renders or opens/streams a view only on demand.
- **Scalable:** One isolated Linux process per instance, managed by a single supervisor with separate state, cache, logs, and control sockets.
- **Dual-arch (`x86_64` + `arm64`):** Native-on-native APK matching host CPU (`x86_64` APK on `x86_64`; `arm64-v8a` APK on `arm64`).

## Architecture

1. **Control Plane (Rust)**
   - Process supervisor: spawn/stop, healthchecks, crash restarts, per-instance FPS/CPU budgets.
   - APK manager: fetch/verify official APKs, check signature + ABI, extract into versioned `(arch, version)` cache.
   - Isolation: per-instance workspace, `fflags.json`, logs, Unix socket, and optional egress proxy supporting TCP + UDP (e.g., SOCKS5 UDP or WireGuard, for datacenter IP mitigation).
   - API / optional browser UI: start/stop instances and toggle live viewing from any browser.

2. **Worker Runtime (C/C++)**
   - Ported AOSP Bionic linker + `glibc` shim (`cordial` / `host` / `stub` symbol routing).
   - Fake-JNI (`libjnivm`) + virtual `GameActivity` keeping window focus and lifecycle alive when headless.
   - Null `AAudio` / `OpenSL ES` sink by default (no PipeWire/PulseAudio needed on servers); optional PipeWire when interactive.
   - **3-Mode Graphics Adapter:**
     1. `minimal` (default headless): valid GLES 3.x / Vulkan context, tiny offscreen target or skipped draw/present work, throttled FPS (`2-5 FPS`), normal virtual `ViewportSize`.
     2. `cpu-render`: Mesa `Lavapipe` (Vulkan) or `llvmpipe` / `SwiftShader` (GLES) offscreen for screenshots or frame streaming.
     3. `window`: SDL3 / Wayland / X11 interactive window (CPU software driver or host GPU if available).

## Host Baseline

- **OS:** `glibc` Linux (**Ubuntu 24.04 LTS** or **Debian 12/13**), kernel **6.1+ LTS**, recent Mesa (24.x+), packaged as a reproducible OCI/Docker image.
- **ARM64 constraint:** Kernel must use **4 KB pages** (standard Ubuntu/Debian ARM64, AWS Graviton).

## CI & Testing (Public Repo)

- **Runners:** GitHub Actions free CPU-only Linux runners (`ubuntu-24.04` for `x86_64`; `ubuntu-24.04-arm` for `arm64` in Phase 5), running inside the Ubuntu 24.04 container.
- **PR CI (offline):** Build, unit tests, linker/JNI/`GameActivity`/Mesa/null-audio smoke tests, and local mock-server tests. Never commit APKs, tokens, or secrets; never upload session state as public artifacts or expose secrets to `pull_request` / `pull_request_target`.
- **Live-join tests (manual `workflow_dispatch`):** Test with a pre-authenticated **cookie first** (masked GitHub Secret). If datacenter IP blocking occurs, route outbound TCP + UDP test traffic through a **paid residential proxy** (SOCKS5 UDP or WireGuard).

## Build Phases

- **Phase 0 — Baseline & Container:** Fork base repo, build a GPU-less/display-less Ubuntu 24.04 test container, and wire GitHub Actions CI (`ubuntu-24.04`).
- **Phase 1 — Single `x86_64` Headless Boot:** Add null audio sink, virtual `GameActivity` focus, and offscreen `Lavapipe` / `llvmpipe` / `SwiftShader` graphics; verify joining and staying past the kick window via manual `workflow_dispatch` using cookie auth first (falling back to a paid residential proxy if IP-blocked).
- **Phase 2 — Cheap-VPS CPU Tuning:** Add low-detail `fflags.json` preset, configurable frame pacing, and internal downscaling / draw-skipping; measure vCPU % and RSS per instance.
- **Phase 3 — Multi-Instance Orchestrator:** Add Rust supervisor, isolated per-instance dirs, Unix control sockets, restart policies, and per-instance proxy support; verify `N` concurrent instances without collisions.
- **Phase 4 — On-Demand Viewing & Browser Control:** Build lightweight web UI to control instances and switch a single instance between `minimal` and `cpu-render` streamed over WebSocket/WebRTC with input forwarding.
- **Phase 5 — `arm64` Parity:** Complete/verify Bionic TLS (`TPIDR_EL0`) and `R_AARCH64_*` relocations + `arm64-v8a` APK pipeline on `ubuntu-24.04-arm` (4 KB-page ARM64 Linux).

## First Steps in New Workspace

1. Map the forked codebase: Bionic linker, `libjnivm`/pseudo-JVM, graphics init, audio init, and entrypoints.
2. List every startup assumption requiring a display server, `/dev/dri`, or PipeWire/PulseAudio.
3. Complete Phase 1 inside a GPU-less Linux container before working on scaling or UI.
