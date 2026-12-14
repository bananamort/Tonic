//! Safe Rust wrapper around the null AAudio / OpenSL ES audio shim.

pub use tonic_linker_sys::audio_null::{AaudioSmokeReport, NullAudioReport, OpenSlSmokeReport};

pub fn available() -> bool {
    tonic_linker_sys::audio_null::available()
}

pub fn backend_name() -> String {
    tonic_linker_sys::audio_null::backend_name()
}

pub fn opensl_iid_pointers() -> [usize; 8] {
    tonic_linker_sys::audio_null::opensl_iid_pointers()
}

pub fn run_smoke() -> Result<NullAudioReport, String> {
    tonic_linker_sys::audio_null::run_smoke()
}
