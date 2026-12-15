# Third-Party Notices

Tonic is licensed under the GNU General Public License v3.0 or later (see [`LICENSE`](LICENSE)).
It incorporates or adapts work from the components below, each under its own compatible license.

---

## Cordial — GPL-3.0-or-later

Upstream architecture, linker/JNI shim design, `patches/` overlay workflow, and control-plane
primitives derived from [luohoa97/cordial](https://github.com/luohoa97/cordial) under the same
GPL-3.0-or-later license. Specifically adapted here:

- `native/shim.cpp`, `native/jni_shim.cpp`, and `native/jnivm_logger/log.{h,cpp}` from
  `references/cordial/native/` (desktop/VR/guest exports removed; unresolved-symbol sink kept
  local for standalone CTest).
- `patches/0001-map-engine-text-read-only.patch` copied from Cordial.
- `native/aaudio.{h,cpp}`, `native/opensles.{h,cpp}`, and `native/audio_smoke.{h,cpp}` from
  Cordial's `native/aaudio.cpp` and `native/opensles.cpp`, converted to a silent null sink with
  PipeWire/PulseAudio/ALSA/OSS stripped.
- `crates/tonic-core/src/{deeplink,cookies,fflags}.rs` from Cordial's `deeplink.rs`, `cookies.rs`,
  `flags.rs`, and `flag_document.rs` (redacted `Jar`, `to_settable`, `host_of`, full
  `roblox-player:` translation, scalar `flags.json` validation; desktop keyring/GTK/plugin UI
  omitted).

GameActivity lifecycle/focus sequencing and the pure-CPU EGL/GLES3 adapter in `native/` are
informed by Cordial's native runtime.

---

## Mocktail — Apache-2.0

Offscreen Vulkan / OpenGL ES headless patterns informed by
[komaruworld/mocktail](https://github.com/komaruworld/mocktail), including the EGL bridge export
loading/probing pattern (`src/graphics/bionic_egl_bridge.cc`) used to shape
`crates/tonic-linker-sys/src/headless.rs` and the buffer-queue callback model
(`src/audio/opensl_simple_buffer_queue.cc`) informing the silent-null OpenSL sink.

---

## mcpelauncher-linker — MIT

Host wrapper around the AOSP bionic linker, pinned as a submodule at
[`third_party/mcpelauncher-linker/`](third_party/mcpelauncher-linker) from
[minecraft-linux/mcpelauncher-linker](https://github.com/minecraft-linux/mcpelauncher-linker).

```text
MIT License
Copyright (c) 2024 ChristopherHX and MCMrARM
```

Full license text: `third_party/mcpelauncher-linker/LICENSE`.

---

## Android Open Source Project (bionic / core / AAudio) — Apache-2.0 and BSD

Bionic linker and Android core headers carried inside `third_party/mcpelauncher-linker/`.
The Apache-2.0 `NOTICE` is preserved at `third_party/mcpelauncher-linker/core/NOTICE`, and BSD notices are preserved in the individual source files. The AAudio and OpenSL ES ABI values and prototypes in `native/aaudio.h` and `native/opensles.h` are adapted from Cordial (GPL-3.0-or-later) and transcribed from AOSP/Khronos public headers (Apache-2.0, android.googlesource.com).

```text
Android Code
Copyright 2005-2008 The Android Open Source Project
```

---

## libjnivm — MIT

Pseudo-JNI virtual machine pinned as a submodule at
[`third_party/libjnivm/`](third_party/libjnivm) from
[ChristopherHX/libjnivm](https://github.com/ChristopherHX/libjnivm).

```text
MIT License
Copyright (c) 2019 ChristopherHX
```

Full license text: `third_party/libjnivm/LICENSE`.
