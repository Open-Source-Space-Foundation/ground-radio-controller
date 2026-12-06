//! Cycles per call of the stick's hot paths, read from the Cortex-M33 cycle
//! counter (DWT). A separate binary, so the shipped image stays unchanged and
//! reproducible. Run it with `probe-rs run` and read the RTT lines.
#![no_std]
#![no_main]

#[path = "../fault.rs"]
mod fault;

use core::hint::black_box;
use cortex_m::peripheral::DWT;
use defmt::info;
use defmt_rtt as _;
use embassy_executor::Spawner;
use embassy_rp::block::ImageDef;
use grc_ccsds::{MAX_TC_FRAME_LEN, Step, TcFrameDetector, TmFrameBuilder, crc16};
use grc_fprime::{Command, Event, Time, decode_command, encode_event};

/// The boot ROM reads this block to accept the image.
#[unsafe(link_section = ".start_block")]
#[used]
pub static IMAGE_DEF: ImageDef = ImageDef::secure_exe();

/// Calls per measurement; the result is the total cycles over this many.
const RUNS: u32 = 1_000;

/// Cycles per call of `work`, averaged over `RUNS` calls.
fn cycles(mut work: impl FnMut()) -> u32 {
    let start = DWT::cycle_count();
    for _ in 0..RUNS {
        work();
    }
    DWT::cycle_count().wrapping_sub(start) / RUNS
}

/// A max-size TC frame with a valid CRC.
fn max_frame() -> [u8; MAX_TC_FRAME_LEN] {
    let mut frame = [0x55_u8; MAX_TC_FRAME_LEN];
    frame[..5].copy_from_slice(&[0x20, 0x44, 0x04, 0xF7, 0x00]);
    let crc = crc16(&frame[..MAX_TC_FRAME_LEN - 2]).to_be_bytes();
    frame[MAX_TC_FRAME_LEN - 2..].copy_from_slice(&crc);
    frame
}

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    fault::set_stack_limit();
    let mut core =
        cortex_m::Peripherals::take().unwrap_or_else(|| panic!("core peripherals taken"));
    core.DCB.enable_trace();
    core.DWT.enable_cycle_counter();
    let _p = embassy_rp::init(Default::default());

    let frame = max_frame();
    info!(
        "crc16_248_bytes {=u32}",
        cycles(|| {
            black_box(crc16(black_box(&frame)));
        })
    );

    let mut detector = TcFrameDetector::new();
    info!(
        "detector_max_size_frame {=u32}",
        cycles(|| {
            detector.feed(black_box(&frame));
            if let Step::Frame(len) = detector.step() {
                detector.consume(len);
            }
        })
    );

    let junk = [0xFF_u8; 64];
    let mut detector = TcFrameDetector::new();
    info!(
        "detector_junk_64_bytes {=u32}",
        cycles(|| {
            detector.feed(black_box(&junk));
            black_box(detector.step());
        })
    );

    let mut builder = TmFrameBuilder::new();
    info!(
        "tm_frame_finish_with_one_packet {=u32}",
        cycles(|| {
            builder.push(black_box(&[0, 2, 0xC0, 0, 0, 0, 1]));
            black_box(builder.finish().len());
        })
    );

    let packet = [0, 0, 0x10, 0x01, 0x70, 0x09, 0x1A, 0x12, 0x31, 0xC0];
    info!(
        "decode_set_freq {=u32}",
        cycles(|| {
            black_box(matches!(
                decode_command(black_box(&packet)),
                Ok(Command::SetFreq { .. })
            ));
        })
    );

    let mut out = [0_u8; 64];
    info!(
        "encode_event {=u32}",
        cycles(|| {
            black_box(encode_event(
                black_box(&Event::OpCodeCompleted { opcode: 1 }),
                Time::default(),
                &mut out,
            ));
        })
    );

    info!("bench-cycles done");
    loop {
        embassy_time::Timer::after_secs(1).await;
    }
}
