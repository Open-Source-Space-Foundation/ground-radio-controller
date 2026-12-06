//! The data port (`if02`): TC frames from the host go to the radio, and what
//! the radio receives goes back.

use crate::bus::{BUFFER_FREED, DELIVERED, DOWNLINK, POOL, UPLINK, report};
use embassy_rp::peripherals::USB;
use embassy_rp::usb::Driver;
use embassy_usb::class::cdc_acm::{Receiver, Sender};
use grc_ccsds::{Step, TcFrameDetector};
use grc_fprime::Event;
use grc_stick::control::Report;

const PACKET: usize = 64;

/// Finds TC frames in what the host writes and queues them for the radio.
///
/// The frame pool holds 17 frames. When the 18th arrives it raises
/// `NoBufferAvailable` once and leaves the frame in the detector. The task
/// then stops reading the endpoint, so the host sees USB backpressure, until
/// a buffer goes back to the pool.
#[embassy_executor::task]
pub(crate) async fn receive(mut port: Receiver<'static, Driver<'static, USB>>) -> ! {
    let mut detector = TcFrameDetector::new();
    let mut chunk = [0_u8; PACKET];
    loop {
        port.wait_connection().await;
        while let Ok(len) = port.read_packet(&mut chunk).await {
            let mut rest = chunk.get(..len).unwrap_or(&[]);
            while !rest.is_empty() {
                let taken = detector.feed(rest);
                rest = rest.get(taken..).unwrap_or(&[]);
                drain(&mut detector).await;
            }
        }
    }
}

async fn drain(detector: &mut TcFrameDetector) {
    let mut reported_stall = false;
    loop {
        match detector.step() {
            Step::NeedMore => return,
            Step::Oversize(size) => report(Report::Event(Event::FrameDetectionSizeError {
                size: size as u64,
            })),
            Step::Frame(len) => {
                let stored = POOL.lock(|pool| pool.borrow_mut().store(detector.frame(len)));
                match stored {
                    Some(handle) => {
                        detector.consume(len);
                        reported_stall = false;
                        // The pool has 17 buffers and the channel holds 16, so this has room.
                        UPLINK.send(handle).await;
                    }
                    None => {
                        if !reported_stall {
                            report(Report::Event(Event::NoBufferAvailable));
                            reported_stall = true;
                        }
                        BUFFER_FREED.wait().await;
                    }
                }
            }
        }
    }
}

/// Writes received packets to the host.
#[embassy_executor::task]
pub(crate) async fn transmit(mut port: Sender<'static, Driver<'static, USB>>) -> ! {
    port.wait_connection().await;
    loop {
        let packet = DOWNLINK.receive().await;
        let bytes = packet.bytes.get(..packet.len).unwrap_or(&[]);
        let mut written = true;
        for chunk in bytes.chunks(PACKET) {
            if port.write_packet(chunk).await.is_err() {
                written = false;
                break;
            }
        }
        if written {
            DELIVERED.signal(());
        }
    }
}
