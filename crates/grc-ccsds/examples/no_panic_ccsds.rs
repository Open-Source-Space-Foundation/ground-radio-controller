//! Links the functions marked `#[no_panic]` so the linker can prove none of
//! them panics. Build it with `make rust-no-panic`; it needs a release build.
#![allow(missing_docs)]

use grc_ccsds::{TcFrameDetector, crc16};
use std::hint::black_box;

fn main() {
    // The length comes from the command line, so the optimizer cannot fold it.
    let input = black_box([0_u8; 64]);
    let len = std::env::args().count().min(input.len());
    let bytes = input.get(..len).unwrap_or(&[]);
    let mut detector = TcFrameDetector::new();
    let taken = detector.feed(bytes);
    black_box(detector.step());
    black_box(crc16(bytes.get(..taken).unwrap_or(&[])));
}
