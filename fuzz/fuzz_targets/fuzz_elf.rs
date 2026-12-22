#![no_main]

use libfuzzer_sys::fuzz_target;
use std::io::Cursor;

fuzz_target!(|data: &[u8]| {
    let mut reader = Cursor::new(data);
    let _ = tonic_runtime::elf::read_imports(&mut reader);
    let _ = tonic_runtime::elf::read_metadata(&mut reader);
});
