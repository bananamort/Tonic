#![no_main]

use libfuzzer_sys::fuzz_target;
use tonic_runtime::apk::{inspect_bytes, validate_entry_mode, validate_entry_path, Limits};

fuzz_target!(|data: &[u8]| {
    let limits = Limits {
        max_entries: 1024,
        max_total_bytes: 1024 * 1024,
    };
    let _ = inspect_bytes(data, limits);
    if let Ok(s) = std::str::from_utf8(data) {
        let _ = validate_entry_path(s);
        let _ = validate_entry_mode(s, None);
        let _ = validate_entry_mode(s, Some((data.len() as u32) << 16 | 0o644));
    }
});
