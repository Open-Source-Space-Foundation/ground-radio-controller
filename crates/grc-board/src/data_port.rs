//! The data port (`if02`): TC frames from the host go to the radio, and what
//! the radio receives goes back.

use crate::bus::Bus;
use embassy_usb::class::cdc_acm::{Receiver, Sender};
use embassy_usb::driver::Driver;
use grc_ccsds::{Step, TcFrameDetector};
use grc_fprime::Event;
use grc_stick::control::Report;

const PACKET: usize = 64;

/// Finds TC frames in what the host writes and queues them for the radio.
///
/// The frame pool holds 17 frames. A frame that finds none is dropped and
/// raises `NoBufferAvailable`, as today's firmware does
/// (`test_link_recovers_after_frame_buffer_exhaustion` expects the drop).
pub async fn receive<D: Driver<'static>>(mut port: Receiver<'static, D>, bus: &Bus) -> ! {
    let mut detector = TcFrameDetector::new();
    let mut chunk = [0_u8; PACKET];
    loop {
        port.wait_connection().await;
        while let Ok(len) = port.read_packet(&mut chunk).await {
            let mut rest = chunk.get(..len).unwrap_or(&[]);
            while !rest.is_empty() {
                let taken = detector.feed(rest);
                rest = rest.get(taken..).unwrap_or(&[]);
                drain(&mut detector, bus).await;
            }
        }
    }
}

async fn drain(detector: &mut TcFrameDetector, bus: &Bus) {
    loop {
        match detector.step() {
            Step::NeedMore => return,
            Step::Oversize(size) => bus.report(Report::Event(Event::FrameDetectionSizeError {
                size: size as u64,
            })),
            Step::Frame(len) => {
                let stored = bus
                    .pool
                    .lock(|pool| pool.borrow_mut().store(detector.frame(len)));
                match stored {
                    Some(handle) => {
                        detector.consume(len);
                        // The pool has 17 buffers and the channel holds 16, so this has room.
                        bus.uplink.send(handle).await;
                    }
                    None => {
                        detector.consume(len);
                        bus.report(Report::Event(Event::NoBufferAvailable));
                    }
                }
            }
        }
    }
}

/// Writes received packets to the host.
pub async fn transmit<D: Driver<'static>>(mut port: Sender<'static, D>, bus: &Bus) -> ! {
    port.wait_connection().await;
    loop {
        let packet = bus.downlink.receive().await;
        let bytes = packet.bytes.get(..packet.len).unwrap_or(&[]);
        let mut written = true;
        for chunk in bytes.chunks(PACKET) {
            if port.write_packet(chunk).await.is_err() {
                written = false;
                break;
            }
        }
        if written {
            bus.delivered.signal(());
        }
    }
}
