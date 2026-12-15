//! Minimal safe smoke bindings for the silent-null AAudio/OpenSL sink.
//! The ABI and object model live in `native/aaudio.cpp` and
//! `native/opensles.cpp`; Rust only calls the tiny smoke entry point.

use std::ffi::{c_char, CStr};

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
struct RawAudioSmokeReport {
    sample_rate: i32,
    channels: i32,
    format: i32,
    frames_per_burst: i32,
    buffer_capacity: i32,
    input_read_frames: i32,
    input_all_zero: i32,
    aaudio_streams_opened: u64,
    aaudio_streams_closed: u64,
    engine_realized: i32,
    output_mix_created: i32,
    audio_player_created: i32,
    play_interface_present: i32,
    buffer_queue_supported: i32,
    opensl_engines_created: u64,
}

extern "C" {
    fn tonic_audio_available() -> i32;
    fn tonic_audio_backend_name() -> *const c_char;
    fn tonic_audio_run_smoke(out: *mut RawAudioSmokeReport) -> i32;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AaudioSmokeReport {
    pub sample_rate: i32,
    pub channels: i32,
    pub format: i32,
    pub frames_per_burst: i32,
    pub buffer_capacity: i32,
    pub input_read_frames: i32,
    pub input_all_zero: bool,
    pub streams_opened: u64,
    pub streams_closed: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenSlSmokeReport {
    pub engine_realized: bool,
    pub output_mix_created: bool,
    pub audio_player_created: bool,
    pub play_interface_present: bool,
    pub buffer_queue_supported: bool,
    pub engines_created: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NullAudioReport {
    pub aaudio: AaudioSmokeReport,
    pub opensl: OpenSlSmokeReport,
}

pub fn available() -> bool {
    // SAFETY: availability query takes no arguments and reads a constant.
    unsafe { tonic_audio_available() != 0 }
}

pub fn backend_name() -> String {
    // SAFETY: the C shim returns a pointer to a static NUL-terminated string.
    let raw = unsafe { tonic_audio_backend_name() };
    if raw.is_null() {
        return String::new();
    }
    // SAFETY: non-null pointer is NUL-terminated by the C API contract.
    unsafe { CStr::from_ptr(raw) }
        .to_string_lossy()
        .into_owned()
}

pub fn run_smoke() -> Result<NullAudioReport, String> {
    let mut raw = RawAudioSmokeReport::default();
    // SAFETY: `raw` is a valid out-pointer to a repr(C) struct matching the C definition.
    let rc = unsafe { tonic_audio_run_smoke(&mut raw) };
    if rc != 0 {
        return Err(format!("silent audio smoke failed ({rc})"));
    }
    Ok(NullAudioReport {
        aaudio: AaudioSmokeReport {
            sample_rate: raw.sample_rate,
            channels: raw.channels,
            format: raw.format,
            frames_per_burst: raw.frames_per_burst,
            buffer_capacity: raw.buffer_capacity,
            input_read_frames: raw.input_read_frames,
            input_all_zero: raw.input_all_zero != 0,
            streams_opened: raw.aaudio_streams_opened,
            streams_closed: raw.aaudio_streams_closed,
        },
        opensl: OpenSlSmokeReport {
            engine_realized: raw.engine_realized != 0,
            output_mix_created: raw.output_mix_created != 0,
            audio_player_created: raw.audio_player_created != 0,
            play_interface_present: raw.play_interface_present != 0,
            buffer_queue_supported: raw.buffer_queue_supported != 0,
            engines_created: raw.opensl_engines_created,
        },
    })
}
