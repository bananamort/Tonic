#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(s) = std::str::from_utf8(data) {
        if let Ok(url) = tonic_core::deeplink::validate(s) {
            let _ = url.describe();
            let _ = format!("{url:?}");
            let _ = tonic_core::deeplink::translate(&url);
        }
    }
});
