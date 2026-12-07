//! Links `decode_command` so the linker can prove it never panics. Build it
//! with `make rust-no-panic`; it needs a release build.
#![allow(missing_docs)]

use std::hint::black_box;

fn main() {
    // The length comes from the command line, so the optimizer cannot fold it.
    let input = black_box([0_u8; 32]);
    let len = std::env::args().count().min(input.len());
    let bytes = input.get(..len).unwrap_or(&[]);
    black_box(grc_fprime::decode_command(bytes).is_ok());
}
