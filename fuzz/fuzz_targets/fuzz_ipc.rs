#![no_main]

use libfuzzer_sys::fuzz_target;
use std::io::Cursor;
use tonic_core::ipc::{
    decode_frame, encode_frame, read_frame, write_frame, ControlRequest, ControlResponse,
};

fn roundtrip_request(req: &ControlRequest) {
    let _ = encode_frame(req);
    let mut encoded = Vec::new();
    if write_frame(&mut encoded, req).is_ok() {
        let mut cursor = Cursor::new(&encoded);
        let _ = read_frame::<_, ControlRequest>(&mut cursor);
    }
}

fn roundtrip_response(resp: &ControlResponse) {
    let _ = encode_frame(resp);
    let mut encoded = Vec::new();
    if write_frame(&mut encoded, resp).is_ok() {
        let mut cursor = Cursor::new(&encoded);
        let _ = read_frame::<_, ControlResponse>(&mut cursor);
    }
}

fn check_request(data: &[u8]) {
    let Ok(Some((req, consumed))) = decode_frame::<ControlRequest>(data) else {
        return;
    };
    if consumed == data.len() {
        roundtrip_request(&req);
    }
}

fn check_response(data: &[u8]) {
    let Ok(Some((resp, consumed))) = decode_frame::<ControlResponse>(data) else {
        return;
    };
    if consumed == data.len() {
        roundtrip_response(&resp);
    }
}

fuzz_target!(|data: &[u8]| {
    let _ = decode_frame::<ControlRequest>(data);
    let _ = decode_frame::<ControlResponse>(data);

    let mut request_cursor = Cursor::new(data);
    let _ = read_frame::<_, ControlRequest>(&mut request_cursor);
    let mut response_cursor = Cursor::new(data);
    let _ = read_frame::<_, ControlResponse>(&mut response_cursor);

    check_request(data);
    check_response(data);
});
