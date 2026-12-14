#![no_main]

use libfuzzer_sys::fuzz_target;
use tonic_core::ipc::{decode_frame, ControlRequest, ControlResponse};

fuzz_target!(|data: &[u8]| {
    let _ = decode_frame::<ControlRequest>(data);
    let _ = decode_frame::<ControlResponse>(data);
});
