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

extern "C" {
    fn tonic_aaudio_streams_opened() -> u64;
    fn tonic_aaudio_streams_closed() -> u64;
    fn tonic_fmod_supports_aaudio_calls() -> u64;
    fn tonic_opensl_engines_created() -> u64;
}

/// Concise live-join diagnostic summary printed at engine shutdown.
pub fn report_diagnostics() {
    // SAFETY: each getter only loads a process-wide counter.
    let (opened, closed, supports, opensles_engines) = unsafe {
        (
            tonic_aaudio_streams_opened(),
            tonic_aaudio_streams_closed(),
            tonic_fmod_supports_aaudio_calls(),
            tonic_opensl_engines_created(),
        )
    };
    println!(
        "[audio] aaudio opened={opened} closed={closed} supports_aaudio_calls={supports} opensles_engines={opensles_engines}"
    );
}
