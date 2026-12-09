//! The data port (`if02`): TC frames from the host go to the radio, and what
//! the radio receives goes back.

use crate::bus::Bus;
use embassy_sync::channel::TrySendError;
use embassy_usb::class::cdc_acm::{Receiver, Sender};
use embassy_usb::driver::Driver;
use grc_ccsds::{Step, TcFrameDetector};
use grc_fprime::{Event, Telemetry};
use grc_stick::config::EVENT_THROTTLE;
use grc_stick::control::Report;
use grc_stick::throttle::Throttle;

const PACKET: usize = 64;

/// Overflow counter and throttle owned by the data port's receive task.
struct UplinkQueueHealth {
    overflows: u32,
    throttle: Throttle,
}

impl UplinkQueueHealth {
    const fn new() -> Self {
        Self {
            overflows: 0,
            throttle: Throttle::new(EVENT_THROTTLE),
        }
    }

    fn record_overflow(&mut self, bus: &Bus) {
        self.overflows = self.overflows.saturating_add(1);
        bus.report(Report::Telemetry(Telemetry::QueueOverflows(self.overflows)));
        if self.throttle.allow() {
            bus.report(Report::Event(Event::QueueOverflow {
                overflows: self.overflows,
            }));
        }
    }
}

/// Finds TC frames in what the host writes and queues them for the radio.
///
/// The frame pool holds 17 frames and the uplink queue holds 16. A frame that
/// finds no buffer or a full queue is dropped without blocking USB: pool
/// exhaustion raises `NoBufferAvailable`, and a full queue raises
/// `QueueOverflow` (throttled) and increments `QueueOverflows`.
pub async fn receive<D: Driver<'static>>(mut port: Receiver<'static, D>, bus: &Bus) -> ! {
    let mut detector = TcFrameDetector::new();
    let mut health = UplinkQueueHealth::new();
    let mut chunk = [0_u8; PACKET];
    loop {
        port.wait_connection().await;
        while let Ok(len) = port.read_packet(&mut chunk).await {
            let mut rest = chunk.get(..len).unwrap_or(&[]);
            while !rest.is_empty() {
                let taken = detector.feed(rest);
                rest = rest.get(taken..).unwrap_or(&[]);
                drain(&mut detector, &mut health, bus);
            }
        }
    }
}

fn drain(detector: &mut TcFrameDetector, health: &mut UplinkQueueHealth, bus: &Bus) {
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
                detector.consume(len);
                match stored {
                    Some(handle) => match bus.uplink.try_send(handle) {
                        Ok(()) => {
                            health.throttle.clear();
                            let depth = u32::try_from(bus.uplink.len()).unwrap_or(u32::MAX);
                            bus.report(Report::Telemetry(Telemetry::UplinkQueueDepth(depth)));
                        }
                        Err(TrySendError::Full(handle)) => {
                            bus.pool.lock(|pool| pool.borrow_mut().release(handle));
                            health.record_overflow(bus);
                        }
                    },
                    None => {
                        bus.report(Report::Event(Event::NoBufferAvailable));
                        if bus.uplink.is_full() {
                            health.record_overflow(bus);
                        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use grc_ccsds::{SCID, crc16};
    use grc_stick::config::{UPLINK_FRAME_BUFFERS, UPLINK_QUEUE_DEPTH};

    /// Builds a valid 8-byte TC frame (5-byte header, 1-byte payload, 2-byte CRC).
    fn tc_frame(byte: u8) -> [u8; 8] {
        let mut frame = [0_u8; 8];
        let [h0, h1] = (0x2000 | SCID).to_be_bytes();
        // VCID 1, frame length field = total_len - 1 = 7.
        let [h2, h3] = ((1_u16 << 10) | 7).to_be_bytes();
        frame[0] = h0;
        frame[1] = h1;
        frame[2] = h2;
        frame[3] = h3;
        frame[4] = 0;
        frame[5] = byte;
        let [c0, c1] = crc16(&frame[..6]).to_be_bytes();
        frame[6] = c0;
        frame[7] = c1;
        frame
    }

    fn feed_frame(
        detector: &mut TcFrameDetector,
        health: &mut UplinkQueueHealth,
        bus: &Bus,
        byte: u8,
    ) {
        let frame = tc_frame(byte);
        let taken = detector.feed(&frame);
        assert_eq!(taken, frame.len());
        drain(detector, health, bus);
    }

    #[test]
    fn queue_full_with_pool_free_releases_handle_and_throttles_overflow() {
        let bus = Bus::new();
        let mut detector = TcFrameDetector::new();
        let mut health = UplinkQueueHealth::new();

        for i in 0..UPLINK_QUEUE_DEPTH {
            feed_frame(&mut detector, &mut health, &bus, i as u8);
        }
        assert_eq!(bus.uplink.len(), UPLINK_QUEUE_DEPTH);
        assert_eq!(bus.pool.lock(|p| p.borrow().in_use()), UPLINK_QUEUE_DEPTH);
        while bus.reports.try_receive().is_ok() {}

        // 17th..19th frames: pool still has 1 free slot, but queue is full.
        for i in 0..3_u8 {
            feed_frame(&mut detector, &mut health, &bus, 0x80 + i);
        }
        assert_eq!(
            bus.pool.lock(|p| p.borrow().in_use()),
            UPLINK_QUEUE_DEPTH,
            "dropped frame handles must be released back to the pool"
        );

        let mut overflow_events = 0_u32;
        let mut max_overflows_tlm = 0_u32;
        let mut no_buffer_events = 0_u32;
        while let Ok(report) = bus.reports.try_receive() {
            match report {
                Report::Event(Event::QueueOverflow { .. }) => overflow_events += 1,
                Report::Event(Event::NoBufferAvailable) => no_buffer_events += 1,
                Report::Telemetry(Telemetry::QueueOverflows(n)) => max_overflows_tlm = n,
                _ => {}
            }
        }
        assert_eq!(no_buffer_events, 0);
        assert_eq!(overflow_events, u32::from(EVENT_THROTTLE));
        assert_eq!(max_overflows_tlm, 3);

        // Once a frame is dequeued and another enqueues, the throttle clears.
        let taken = bus.uplink.try_receive().unwrap();
        bus.pool.lock(|p| p.borrow_mut().release(taken));
        feed_frame(&mut detector, &mut health, &bus, 0xFE);
        while bus.reports.try_receive().is_ok() {}

        feed_frame(&mut detector, &mut health, &bus, 0xFF);
        let mut saw_overflow_4 = false;
        while let Ok(report) = bus.reports.try_receive() {
            if report == Report::Event(Event::QueueOverflow { overflows: 4 }) {
                saw_overflow_4 = true;
            }
        }
        assert!(saw_overflow_4);
    }

    #[test]
    fn pool_empty_with_queue_full_reports_no_buffer_and_queue_overflow() {
        let bus = Bus::new();
        let mut detector = TcFrameDetector::new();
        let mut health = UplinkQueueHealth::new();

        // Simulate 1 frame in flight on the radio.
        let in_flight = bus.pool.lock(|p| p.borrow_mut().store(&[1, 2, 3])).unwrap();
        for i in 0..UPLINK_QUEUE_DEPTH {
            feed_frame(&mut detector, &mut health, &bus, i as u8);
        }
        assert_eq!(bus.pool.lock(|p| p.borrow().in_use()), UPLINK_FRAME_BUFFERS);
        while bus.reports.try_receive().is_ok() {}

        // 18th frame hits empty pool while queue is also full.
        feed_frame(&mut detector, &mut health, &bus, 0xAA);

        let mut saw_no_buffer = false;
        let mut saw_overflow = false;
        let mut saw_tlm = false;
        while let Ok(report) = bus.reports.try_receive() {
            match report {
                Report::Event(Event::NoBufferAvailable) => saw_no_buffer = true,
                Report::Event(Event::QueueOverflow { overflows: 1 }) => saw_overflow = true,
                Report::Telemetry(Telemetry::QueueOverflows(1)) => saw_tlm = true,
                _ => {}
            }
        }
        assert!(saw_no_buffer);
        assert!(saw_overflow);
        assert!(saw_tlm);
        bus.pool.lock(|p| p.borrow_mut().release(in_flight));
    }

    #[test]
    fn pool_empty_with_queue_space_reports_only_no_buffer_available() {
        let bus = Bus::new();
        let mut detector = TcFrameDetector::new();
        let mut health = UplinkQueueHealth::new();

        for _ in 0..UPLINK_FRAME_BUFFERS {
            assert!(bus.pool.lock(|p| p.borrow_mut().store(&[0])).is_some());
        }
        assert!(!bus.uplink.is_full());

        feed_frame(&mut detector, &mut health, &bus, 0xBB);

        let mut saw_no_buffer = false;
        while let Ok(report) = bus.reports.try_receive() {
            match report {
                Report::Event(Event::NoBufferAvailable) => saw_no_buffer = true,
                Report::Event(Event::QueueOverflow { .. })
                | Report::Telemetry(Telemetry::QueueOverflows(_)) => {
                    panic!("unexpected overflow report when queue was not full");
                }
                _ => {}
            }
        }
        assert!(saw_no_buffer);
    }
}
