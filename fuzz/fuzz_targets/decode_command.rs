//! Any bytes handed to the command decoder yield a command or a rejection,
//! never a panic.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = grc_fprime::decode_command(data);
});
