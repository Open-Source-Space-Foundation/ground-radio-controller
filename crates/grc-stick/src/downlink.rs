//! The TM downlink: packs events and telemetry into 1024-byte TM frames.
//!
//! Events go out in order. Telemetry is sent on change: the latest value of
//! each channel is kept and the changed ones are written when the frame is
//! taken, so a busy channel costs one packet per frame, not one per change.
//! The task takes a frame when the builder is full or when [`Downlink::due`]
//! says the first packet has waited 10 ms.

use crate::config::{TELEMETRY_PERIOD_MS, TM_FLUSH_MS};
use grc_ccsds::{SpacePacketHeader, TM_FRAME_LEN, TmFrameBuilder};
use grc_fprime::{
    APID_EVENT, APID_TELEMETRY, Event, Telemetry, Time, encode_event, encode_telemetry,
};

/// Space packet sequence counts wrap at 14 bits.
const SEQUENCE_MASK: u16 = 0x3FFF;
/// Room for the largest report packet's data.
const DATA_LEN: usize = 64;
/// The space packet primary header.
const HEADER_LEN: usize = 6;
/// How many telemetry channels the stick keeps.
const CHANNELS: usize = 7;

/// The frame being built has no room for the packet. Take the frame with
/// [`Downlink::take_frame`] and record the packet again.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Full;

/// Builds TM frames from reports.
#[derive(Debug)]
pub struct Downlink {
    builder: TmFrameBuilder,
    event_sequence: u16,
    telemetry_sequence: u16,
    latest: [Option<Telemetry>; CHANNELS],
    changed: [bool; CHANNELS],
    waiting_since_ms: Option<u64>,
    last_telemetry_ms: u64,
}

impl Default for Downlink {
    fn default() -> Self {
        Self::new()
    }
}

const fn slot(value: &Telemetry) -> usize {
    match value {
        Telemetry::CommandsDispatched(_) => 0,
        Telemetry::UplinkQueueDepth(_) => 1,
        Telemetry::BytesReceived(_) => 2,
        Telemetry::BytesSent(_) => 3,
        Telemetry::SendFailures(_) => 4,
        Telemetry::LastRssi(_) => 5,
        Telemetry::LastSnr(_) => 6,
    }
}

fn time_of(now_ms: u64) -> Time {
    let seconds = u32::try_from(now_ms / 1000).unwrap_or(u32::MAX);
    let useconds = u32::try_from((now_ms % 1000).saturating_mul(1000)).unwrap_or(0);
    Time { seconds, useconds }
}

impl Downlink {
    /// An empty downlink.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            builder: TmFrameBuilder::new(),
            event_sequence: 0,
            telemetry_sequence: 0,
            latest: [None; CHANNELS],
            changed: [false; CHANNELS],
            waiting_since_ms: None,
            last_telemetry_ms: 0,
        }
    }

    /// Records an event.
    ///
    /// # Errors
    ///
    /// [`Full`] when the frame being built has no room. Nothing was recorded
    /// and the sequence count did not move.
    pub fn record_event(&mut self, event: &Event, now_ms: u64) -> Result<(), Full> {
        let mut data = [0_u8; DATA_LEN];
        let len = encode_event(event, time_of(now_ms), &mut data).ok_or(Full)?;
        let packet = data.get(..len).ok_or(Full)?;
        if self.push(APID_EVENT, self.event_sequence, packet) {
            self.event_sequence = self.event_sequence.wrapping_add(1) & SEQUENCE_MASK;
            self.waiting_since_ms.get_or_insert(now_ms);
            Ok(())
        } else {
            Err(Full)
        }
    }

    /// Notes a telemetry value. It is written when a frame is taken after the
    /// telemetry period, if it differs from the last value written.
    pub fn record_telemetry(&mut self, value: Telemetry) {
        let index = slot(&value);
        if self.latest.get(index).copied().flatten() == Some(value) {
            return;
        }
        if let (Some(latest), Some(changed)) =
            (self.latest.get_mut(index), self.changed.get_mut(index))
        {
            *latest = Some(value);
            *changed = true;
        }
    }

    fn telemetry_due_ms(&self) -> Option<u64> {
        self.changed
            .iter()
            .any(|c| *c)
            .then(|| self.last_telemetry_ms.saturating_add(TELEMETRY_PERIOD_MS))
    }

    /// Whether the frame should be taken now: an event has waited 10 ms, or
    /// changed telemetry has waited out its period.
    #[must_use]
    pub fn due(&self, now_ms: u64) -> bool {
        self.deadline_ms()
            .is_some_and(|deadline| now_ms >= deadline)
    }

    /// When the frame is due, or `None` when nothing is waiting.
    #[must_use]
    pub fn deadline_ms(&self) -> Option<u64> {
        let events = self
            .waiting_since_ms
            .map(|since| since.saturating_add(TM_FLUSH_MS));
        match (events, self.telemetry_due_ms()) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// Finishes the frame and returns it, or `None` if there is nothing to
    /// send. Changed telemetry is written first when its period has passed.
    /// The frame is valid until the next call.
    pub fn take_frame(&mut self, now_ms: u64) -> Option<&[u8; TM_FRAME_LEN]> {
        if self.telemetry_due_ms().is_some_and(|due| now_ms >= due) {
            self.write_changed_telemetry(now_ms);
            self.last_telemetry_ms = now_ms;
        }
        self.waiting_since_ms = None;
        if self.builder.is_empty() {
            None
        } else {
            Some(self.builder.finish())
        }
    }

    fn write_changed_telemetry(&mut self, now_ms: u64) {
        for index in 0..CHANNELS {
            let (Some(true), Some(Some(value))) = (
                self.changed.get(index).copied(),
                self.latest.get(index).copied(),
            ) else {
                continue;
            };
            let mut data = [0_u8; DATA_LEN];
            let Some(len) = encode_telemetry(&value, time_of(now_ms), &mut data) else {
                continue;
            };
            let Some(packet) = data.get(..len) else {
                continue;
            };
            if self.push(APID_TELEMETRY, self.telemetry_sequence, packet) {
                self.telemetry_sequence = self.telemetry_sequence.wrapping_add(1) & SEQUENCE_MASK;
                if let Some(changed) = self.changed.get_mut(index) {
                    *changed = false;
                }
            }
        }
    }

    fn push(&mut self, apid: u16, sequence: u16, data: &[u8]) -> bool {
        let Some(head) = (SpacePacketHeader {
            apid,
            sequence,
            data_len: data.len(),
        })
        .tm_bytes() else {
            return false;
        };
        let mut packet = [0_u8; HEADER_LEN + DATA_LEN];
        let end = HEADER_LEN.saturating_add(data.len());
        let Some((header, body)) = packet
            .get_mut(..end)
            .and_then(|p| p.split_at_mut_checked(HEADER_LEN))
        else {
            return false;
        };
        header.copy_from_slice(&head);
        body.copy_from_slice(data);
        packet.get(..end).is_some_and(|p| self.builder.push(p))
    }
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)] // tests may panic
mod tests {
    use super::*;
    use grc_ccsds::crc16;

    fn completed() -> Event {
        Event::OpCodeCompleted { opcode: 0x100_0000 }
    }

    fn packets(frame: &[u8; TM_FRAME_LEN]) -> Vec<(u16, u16, Vec<u8>)> {
        let field = &frame[6..TM_FRAME_LEN - 2];
        let mut out = Vec::new();
        let mut at = 0;
        while at + 6 <= field.len() {
            let apid = u16::from_be_bytes([field[at] & 7, field[at + 1]]);
            let sequence = u16::from_be_bytes([field[at + 2] & 0x3F, field[at + 3]]);
            let len = usize::from(u16::from_be_bytes([field[at + 4], field[at + 5]])) + 1;
            if apid != 0x7FF {
                out.push((apid, sequence, field[at + 6..at + 6 + len].to_vec()));
            }
            at += 6 + len;
        }
        out
    }

    #[test]
    fn the_time_tag_is_the_uptime_in_seconds_and_microseconds() {
        let mut downlink = Downlink::new();
        downlink.record_event(&Event::NoOpReceived, 3_007).unwrap();
        let frame = *downlink.take_frame(3_020).unwrap();
        let data = &packets(&frame)[0].2;
        // descriptor 2, id 4, base 2, context 1, then seconds and microseconds
        assert_eq!(&data[9..13], &3_u32.to_be_bytes());
        assert_eq!(&data[13..17], &7_000_u32.to_be_bytes());
    }

    #[test]
    fn each_telemetry_channel_has_its_own_packet() {
        let mut downlink = Downlink::new();
        downlink.record_telemetry(Telemetry::BytesSent(1));
        downlink.record_telemetry(Telemetry::BytesReceived(2));
        downlink.record_telemetry(Telemetry::SendFailures(3));
        downlink.record_telemetry(Telemetry::LastRssi(-4));
        downlink.record_telemetry(Telemetry::LastSnr(5));
        downlink.record_telemetry(Telemetry::UplinkQueueDepth(6));
        downlink.record_telemetry(Telemetry::CommandsDispatched(7));
        let frame = *downlink.take_frame(1_000).unwrap();
        assert_eq!(packets(&frame).len(), 7);
    }

    #[test]
    fn nothing_is_due_when_nothing_was_recorded() {
        let mut downlink = Downlink::new();
        assert!(!downlink.due(1_000));
        assert!(downlink.take_frame(1_000).is_none());
        assert_eq!(downlink.deadline_ms(), None);
    }

    #[test]
    fn a_frame_is_due_ten_ms_after_the_first_packet() {
        let mut downlink = Downlink::new();
        downlink.record_event(&completed(), 100).unwrap();
        assert_eq!(downlink.deadline_ms(), Some(110));
        assert!(!downlink.due(109));
        assert!(downlink.due(110));
    }

    #[test]
    fn a_frame_holds_events_in_order_with_counting_sequence_numbers() {
        let mut downlink = Downlink::new();
        downlink.record_event(&completed(), 0).unwrap();
        downlink.record_event(&Event::NoOpReceived, 1).unwrap();
        let frame = *downlink.take_frame(10).unwrap();
        let found = packets(&frame);
        assert_eq!(
            found.iter().map(|p| (p.0, p.1)).collect::<Vec<_>>(),
            [(2, 0), (2, 1)]
        );
        assert_eq!(
            crc16(&frame[..TM_FRAME_LEN - 2]).to_be_bytes(),
            [frame[TM_FRAME_LEN - 2], frame[TM_FRAME_LEN - 1]]
        );
    }

    #[test]
    fn telemetry_waits_out_its_period_and_never_rides_with_the_event_that_changed_it() {
        let mut downlink = Downlink::new();
        downlink.record_event(&completed(), 100).unwrap();
        downlink.record_telemetry(Telemetry::CommandsDispatched(1));
        assert_eq!(
            downlink.deadline_ms(),
            Some(110),
            "the event goes out in 10 ms"
        );
        let frame = *downlink.take_frame(110).unwrap();
        assert_eq!(packets(&frame).iter().map(|p| p.0).collect::<Vec<_>>(), [2]);
        assert_eq!(
            downlink.deadline_ms(),
            Some(1_000),
            "the telemetry follows a second after boot"
        );
        let frame = *downlink.take_frame(1_000).unwrap();
        assert_eq!(packets(&frame).iter().map(|p| p.0).collect::<Vec<_>>(), [1]);
    }

    #[test]
    fn telemetry_is_written_on_change_only() {
        let mut downlink = Downlink::new();
        downlink.record_telemetry(Telemetry::CommandsDispatched(1));
        let frame = *downlink.take_frame(1_000).unwrap();
        assert_eq!(packets(&frame).len(), 1);
        downlink.record_telemetry(Telemetry::CommandsDispatched(1));
        assert!(
            downlink.take_frame(2_000).is_none(),
            "an unchanged value is not sent again"
        );
        downlink.record_telemetry(Telemetry::CommandsDispatched(2));
        assert_eq!(
            packets(&downlink.take_frame(3_000).unwrap().clone()).len(),
            1
        );
    }

    #[test]
    fn a_busy_channel_costs_one_packet_per_frame() {
        let mut downlink = Downlink::new();
        for n in 0..100 {
            downlink.record_telemetry(Telemetry::BytesSent(n));
        }
        let frame = *downlink.take_frame(1_000).unwrap();
        let found = packets(&frame);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].2.last(), Some(&99));
    }

    #[test]
    fn a_full_frame_refuses_the_packet_and_the_caller_takes_it() {
        let mut downlink = Downlink::new();
        let mut recorded = 0;
        while downlink.record_event(&completed(), 0).is_ok() {
            recorded += 1;
        }
        assert!(recorded > 20);
        assert!(downlink.take_frame(0).is_some());
        assert!(downlink.record_event(&completed(), 0).is_ok());
    }

    #[test]
    fn a_refused_event_does_not_use_a_sequence_number() {
        let mut downlink = Downlink::new();
        let mut recorded = 0_u16;
        while downlink.record_event(&completed(), 0).is_ok() {
            recorded += 1;
        }
        downlink.take_frame(0);
        downlink.record_event(&completed(), 0).unwrap();
        let frame = *downlink.take_frame(10).unwrap();
        assert_eq!(packets(&frame)[0].1, recorded);
    }
}
