#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(s) = std::str::from_utf8(data) {
        let _ = tonic_core::cookies::host_of(s);
        let _ = tonic_core::cookies::to_settable(s);
    }
});
