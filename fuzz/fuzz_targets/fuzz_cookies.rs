#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(s) = std::str::from_utf8(data) else {
        return;
    };
    let _ = tonic_core::cookies::host_of(s);
    let jar = tonic_core::cookies::Jar::from_stored(s.to_string());
    let _ = tonic_core::cookies::to_settable(&jar);
    let _ = format!("{jar:?}");
});
