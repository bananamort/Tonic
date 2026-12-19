fn main() {
    // PNG screenshots share the container's zlib (zlib1g-dev) instead of
    // pulling in a third-party image encoder crate.
    println!("cargo:rustc-link-lib=dylib=z");
}
