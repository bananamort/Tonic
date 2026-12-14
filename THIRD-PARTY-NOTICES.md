# Third-Party Notices

Tonic is licensed under the GNU General Public License v3.0 or later (see [`LICENSE`](LICENSE)).
It incorporates or adapts work from the components below, each under its own compatible license.

---

## Cordial — GPL-3.0-or-later

Upstream architecture, linker/JNI shim design, and `patches/` overlay workflow derived from
[luohoa97/cordial](https://github.com/luohoa97/cordial).

---

## Mocktail — Apache-2.0

Offscreen Vulkan / OpenGL ES headless patterns informed by
[komaruworld/mocktail](https://github.com/komaruworld/mocktail).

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

## Android Open Source Project (bionic / core) — Apache-2.0 and BSD

Bionic linker and Android core headers carried inside `third_party/mcpelauncher-linker/`.
The Apache-2.0 `NOTICE` is preserved at `third_party/mcpelauncher-linker/core/NOTICE`, and BSD notices are preserved in the individual source files.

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
