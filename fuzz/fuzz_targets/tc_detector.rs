//! Any byte stream, fed in any chunk size, never panics the detector, and a
//! reported frame always fits the limit and carries a valid CRC.
#![no_main]

use grc_ccsds::{MAX_TC_FRAME_LEN, Step, TcFrameDetector, crc16};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: (u8, &[u8])| {
    let (chunk, bytes) = input;
    let chunk = usize::from(chunk).max(1);
    let mut detector = TcFrameDetector::new();
    for piece in bytes.chunks(chunk) {
        let mut rest = piece;
        while !rest.is_empty() {
            let taken = detector.feed(rest);
            rest = rest.get(taken..).unwrap_or(&[]);
            loop {
                match detector.step() {
                    Step::Frame(len) => {
                        assert!(len <= MAX_TC_FRAME_LEN);
                        let frame = detector.frame(len);
                        let (body, fecf) = frame.split_at(len - 2);
                        assert_eq!(crc16(body).to_be_bytes(), [fecf[0], fecf[1]]);
                        detector.consume(len);
                    }
                    Step::Oversize(_) => {}
                    Step::NeedMore => break,
                }
            }
            if taken == 0 {
                break;
            }
        }
    }
});
