#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = tonic_runtime::client_settings::fuzz_parse(data);
});
