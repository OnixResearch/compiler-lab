#![no_main]

use compiler_lab_fuzz::check;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
    if let Err(mismatch) = check(bytes, cfg!(feature = "wrong-result-control")) {
        panic!("{mismatch}");
    }
});
