#![no_main]

use libfuzzer_sys::fuzz_target;
use std::io::Cursor;
use tonic_core::ipc::{
    decode_frame, encode_frame, read_frame, write_frame, ControlRequest, ControlResponse,
};

fuzz_target!(|data: &[u8]| {
    let _ = decode_frame::<ControlRequest>(data);
    let _ = decode_frame::<ControlResponse>(data);

    let mut request_cursor = Cursor::new(data);
    let parsed = read_frame::<_, ControlRequest>(&mut request_cursor);
    let mut response_cursor = Cursor::new(data);
    let _ = read_frame::<_, ControlResponse>(&mut response_cursor);

    if let Ok(Some((req, consumed))) = decode_frame::<ControlRequest>(data) {
        if consumed == data.len() {
            let _ = encode_frame(&req);
            let mut encoded = Vec::new();
            if write_frame(&mut encoded, &req).is_ok() {
                let mut roundtrip = Cursor::new(&encoded);
                let _ = read_frame::<_, ControlRequest>(&mut roundtrip);
            }
        }
    }
    let _ = parsed;
    if let Ok(Some((resp, consumed))) = decode_frame::<ControlResponse>(data) {
        if consumed == data.len() {
            let _ = encode_frame(&resp);
            let mut encoded = Vec::new();
            if write_frame(&mut encoded, &resp).is_ok() {
                let mut roundtrip = Cursor::new(&encoded);
                let _ = read_frame::<_, ControlResponse>(&mut roundtrip);
            }
        }
    }
});
