//! Safe Rust wrapper around the silent-null AAudio / OpenSL ES sink.

pub use tonic_linker_sys::audio::{AaudioSmokeReport, NullAudioReport, OpenSlSmokeReport};

pub fn available() -> bool {
    tonic_linker_sys::audio::available()
}

pub fn backend_name() -> String {
    tonic_linker_sys::audio::backend_name()
}

pub fn run_smoke() -> Result<NullAudioReport, String> {
    tonic_linker_sys::audio::run_smoke()
}
