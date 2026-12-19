use std::path::PathBuf;

include!("../../patches/apply.rs");

fn main() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("workspace root");
    let native = root.join("native");

    if !root
        .join("third_party/mcpelauncher-linker/bionic/linker/linker.cpp")
        .exists()
    {
        panic!(
            "third_party/mcpelauncher-linker is not checked out.\n\
             Run: git submodule update --init --recursive"
        );
    }
    if !root.join("third_party/libjnivm/include/jnivm.h").exists() {
        panic!(
            "third_party/libjnivm is not checked out.\n\
             Run: git submodule update --init --recursive"
        );
    }

    let linker =
        PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR")).join("mcpelauncher-linker");
    patched_overlay(
        &root.join("third_party/mcpelauncher-linker"),
        "bionic",
        &linker,
        &root.join("patches"),
        &[
            "0001-map-engine-text-read-only",
            "0005-parse-relr-dynamic-tags",
            "0006-host-tls-aarch64",
        ],
    );

    let host_wants_u128 = cfg!(target_arch = "aarch64")
        && [
            "/usr/include/asm/sigcontext.h",
            "/usr/include/aarch64-linux-gnu/asm/sigcontext.h",
        ]
        .iter()
        .any(|f| std::fs::read_to_string(f).is_ok_and(|t| t.contains("__u128")));

    let mut config = cmake::Config::new(&native);
    config.generator("Ninja");
    if host_wants_u128 {
        config
            .cflag("-D__u128=__uint128_t")
            .cxxflag("-D__u128=__uint128_t");
    }

    let dst = config
        .define("CMAKE_C_COMPILER", "clang")
        .define("CMAKE_CXX_COMPILER", "clang++")
        .define("CMAKE_BUILD_TYPE", "Release")
        .define("TONIC_LINKER_DIR", &linker)
        .define("TONIC_BUILD_NATIVE_TESTS", "OFF")
        .define(
            "TONIC_JNI_TRACE",
            if std::env::var_os("TONIC_JNI_TRACE").is_some() {
                "ON"
            } else {
                "OFF"
            },
        )
        .build();

    println!("cargo:rustc-link-search=native={}/lib", dst.display());
    println!("cargo:rustc-link-lib=static=tonic_linker_shim");
    println!("cargo:rustc-link-lib=static=linker");
    println!("cargo:rustc-link-lib=static=tonic_jni_shim");
    println!("cargo:rustc-link-lib=static=jnivm");
    println!("cargo:rustc-link-lib=static=logger");
    println!("cargo:rustc-link-lib=static=tonic_liblog");
    println!("cargo:rustc-link-lib=static=tonic_elf_probe");
    println!("cargo:rustc-link-lib=static=tonic_egl_headless");
    println!("cargo:rustc-link-lib=static=tonic_audio_smoke");
    println!("cargo:rustc-link-lib=static=tonic_aaudio");
    println!("cargo:rustc-link-lib=static=tonic_opensl");
    let target_arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_arch == "aarch64" && target_os == "linux" {
        // Host glibc's aarch64 TLS layout places small startup TLS blocks
        // (libstdc++'s std::call_once pair, libgcc_s's word) in the gap
        // between the TCB and Tonic's 64-byte-aligned guest TLS reserve.
        // Slot 5 (TP+40) must stay free for bionic's stack canary, so link
        // libstdc++ statically here; its TLS variables then live inside the
        // main executable's aligned TLS block instead of occupying TP+40.
        let mut archive_dir = None;
        for compiler in ["g++", "c++", "clang++"] {
            let Ok(output) = std::process::Command::new(compiler)
                .arg("-print-file-name=libstdc++.a")
                .output()
            else {
                continue;
            };
            if !output.status.success() {
                continue;
            }
            let path = PathBuf::from(String::from_utf8_lossy(&output.stdout).trim());
            if path.is_absolute() && path.is_file() {
                archive_dir = path.parent().map(PathBuf::from);
                break;
            }
        }
        let archive_dir =
            archive_dir.expect("aarch64 Linux needs static libstdc++.a (install g++)");
        println!("cargo:rustc-link-search=native={}", archive_dir.display());
        println!("cargo:rustc-link-lib=static=stdc++");
        println!("cargo:rustc-link-lib=dylib=gcc_s");
        println!("cargo:rustc-link-lib=dylib=m");
    } else {
        println!("cargo:rustc-link-lib=dylib=stdc++");
    }
    println!("cargo:rustc-link-lib=dylib=z");
    println!("cargo:rustc-link-lib=dylib=dl");
    println!("cargo:rustc-link-lib=dylib=pthread");

    println!("cargo:rerun-if-env-changed=TONIC_JNI_TRACE");
    println!("cargo:rerun-if-changed={}", native.display());
}
