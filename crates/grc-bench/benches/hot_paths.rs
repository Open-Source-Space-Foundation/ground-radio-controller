//! The functions the HIL suite exercises most: the TC frame detector, the CRC,
//! the TM frame and the command decoder.

// The criterion macros generate undocumented functions.
#![allow(missing_docs)]

use criterion::{Criterion, criterion_group, criterion_main};
use grc_ccsds::{MAX_TC_FRAME_LEN, Step, TcFrameDetector, TmFrameBuilder, crc16};
use grc_fprime::{Command, Event, Time, decode_command, encode_event};
use std::hint::black_box;

/// A max-size TC frame with a valid CRC.
fn max_frame() -> Vec<u8> {
    let mut frame = vec![0x20, 0x44, 0x04, (MAX_TC_FRAME_LEN - 1) as u8, 0];
    frame.resize(MAX_TC_FRAME_LEN - 2, 0x55);
    let crc = crc16(&frame);
    frame.extend_from_slice(&crc.to_be_bytes());
    frame
}

fn detector(c: &mut Criterion) {
    let frame = max_frame();
    c.bench_function("detector_max_size_frame", |b| {
        let mut detector = TcFrameDetector::new();
        b.iter(|| {
            detector.feed(black_box(&frame));
            if let Step::Frame(len) = detector.step() {
                detector.consume(len);
            }
        });
    });
    c.bench_function("detector_junk_byte", |b| {
        let junk = [0xFF_u8; 64];
        let mut detector = TcFrameDetector::new();
        b.iter(|| {
            detector.feed(black_box(&junk));
            black_box(detector.step())
        });
    });
}

fn crc(c: &mut Criterion) {
    let frame = max_frame();
    c.bench_function("crc16_248_bytes", |b| b.iter(|| crc16(black_box(&frame))));
}

fn tm_frame(c: &mut Criterion) {
    c.bench_function("tm_frame_finish_with_one_packet", |b| {
        let mut builder = TmFrameBuilder::new();
        b.iter(|| {
            builder.push(black_box(&[0, 2, 0xC0, 0, 0, 0, 1]));
            black_box(builder.finish().len())
        });
    });
}

fn commands(c: &mut Criterion) {
    let packet = [0, 0, 0x10, 0x01, 0x70, 0x09, 0x1A, 0x12, 0x31, 0xC0];
    c.bench_function("decode_set_freq", |b| {
        b.iter(|| {
            matches!(
                decode_command(black_box(&packet)),
                Ok(Command::SetFreq { .. })
            )
        });
    });
    c.bench_function("encode_event", |b| {
        let mut out = [0_u8; 64];
        b.iter(|| {
            encode_event(
                black_box(&Event::OpCodeCompleted { opcode: 1 }),
                Time::default(),
                &mut out,
            )
        });
    });
}

criterion_group!(benches, detector, crc, tm_frame, commands);
criterion_main!(benches);
