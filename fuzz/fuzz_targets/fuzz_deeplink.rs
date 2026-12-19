#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(s) = std::str::from_utf8(data) else {
        return;
    };
    let Ok(url) = tonic_core::deeplink::validate(s) else {
        return;
    };
    let _ = url.describe();
    let _ = format!("{url:?}");
    let _ = tonic_core::deeplink::translate(&url);
});
