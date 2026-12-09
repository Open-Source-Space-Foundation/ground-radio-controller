//! The TM downlink: packs events and telemetry into 1024-byte TM frames.
//!
//! Events go out in order. Telemetry is sent on change: the latest value of
//! each channel is kept and the changed ones are written when the frame is
//! taken, so a busy channel costs one packet per frame, not one per change.
//! The task takes a frame when the builder is full or when [`Downlink::due`]
//! says the first packet has waited 10 ms.

use crate::config::TM_FLUSH_MS;
use grc_ccsds::{SpacePacketHeader, TM_FRAME_LEN, TmFrameBuilder};
use grc_fprime::{
    APID_EVENT, APID_TELEMETRY, Event, Telemetry, Time, encode_event, encode_telemetry,
};

/// Space packet sequence counts wrap at 14 bits.
const SEQUENCE_MASK: u16 = 0x3FFF;
/// Room for the largest report packet's data (`BootVersion`: 17-byte header +
/// two 2-byte length-prefixed 64-byte strings = 149 bytes).
const DATA_LEN: usize = 160;
/// The space packet primary header.
const HEADER_LEN: usize = 6;
/// How many telemetry channels the stick keeps.
const CHANNELS: usize = 11;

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
        Telemetry::TransmitState(_) => 7,
        Telemetry::QueueOverflows(_) => 8,
        Telemetry::ContinuousWaveActive(_) => 9,
        Telemetry::FirmwareVersion(_) => 10,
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

    /// Notes a telemetry value. It is written when the next frame is taken, if
    /// it differs from the last value written. `FirmwareVersion` is always
    /// written when recorded so a `VERSION` command after boot reports it to a
    /// GDS that connected late.
    pub fn record_telemetry(&mut self, value: Telemetry, now_ms: u64) {
        let index = slot(&value);
        if !matches!(value, Telemetry::FirmwareVersion(_))
            && self.latest.get(index).copied().flatten() == Some(value)
        {
            return;
        }
        if let (Some(latest), Some(changed)) =
            (self.latest.get_mut(index), self.changed.get_mut(index))
        {
            *latest = Some(value);
            *changed = true;
            self.waiting_since_ms.get_or_insert(now_ms);
        }
    }

    /// Whether the frame should be taken now: something has waited 10 ms.
    #[must_use]
    pub fn due(&self, now_ms: u64) -> bool {
        self.waiting_since_ms
            .is_some_and(|since| now_ms.saturating_sub(since) >= TM_FLUSH_MS)
    }

    /// When the frame is due, or `None` when nothing is waiting.
    #[must_use]
    pub fn deadline_ms(&self) -> Option<u64> {
        self.waiting_since_ms
            .map(|since| since.saturating_add(TM_FLUSH_MS))
    }

    /// Finishes the frame: the changed telemetry is written first, then the
    /// frame is returned, or `None` if there is nothing to send. The frame is
    /// valid until the next call.
    pub fn take_frame(&mut self, now_ms: u64) -> Option<&[u8; TM_FRAME_LEN]> {
        self.write_changed_telemetry(now_ms);
        // Telemetry that did not fit keeps the clock running for the next frame.
        self.waiting_since_ms = self.changed.iter().any(|c| *c).then_some(now_ms);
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
        downlink.record_telemetry(Telemetry::BytesSent(1), 0);
        downlink.record_telemetry(Telemetry::BytesReceived(2), 0);
        downlink.record_telemetry(Telemetry::SendFailures(3), 0);
        downlink.record_telemetry(Telemetry::LastRssi(-4), 0);
        downlink.record_telemetry(Telemetry::LastSnr(5), 0);
        downlink.record_telemetry(Telemetry::UplinkQueueDepth(6), 0);
        downlink.record_telemetry(Telemetry::CommandsDispatched(7), 0);
        downlink.record_telemetry(
            Telemetry::TransmitState(grc_fprime::TransmitState::Enabled),
            0,
        );
        downlink.record_telemetry(Telemetry::QueueOverflows(8), 0);
        downlink.record_telemetry(
            Telemetry::ContinuousWaveActive(grc_fprime::ContinuousWaveState::On),
            0,
        );
        downlink.record_telemetry(Telemetry::FirmwareVersion("deadbeef"), 0);
        let frame = *downlink.take_frame(10).unwrap();
        assert_eq!(packets(&frame).len(), 11);
    }

    #[test]
    fn dirty_version_telemetry_and_boot_event_fit_in_a_frame() {
        let board = "proves_flight_control_board_v5e";
        let hash = "0123456789abcdef0123456789abcdef01234567-dirty";
        assert_eq!(hash.len(), 46);

        let mut downlink = Downlink::new();
        downlink
            .record_event(
                &Event::BootVersion {
                    board,
                    version: hash,
                },
                0,
            )
            .unwrap();
        downlink.record_telemetry(Telemetry::FirmwareVersion(hash), 0);
        let frame = *downlink.take_frame(10).unwrap();
        let found = packets(&frame);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].0, APID_EVENT);
        assert!(found[0].2.ends_with(hash.as_bytes()));
        assert_eq!(found[1].0, APID_TELEMETRY);
        assert!(found[1].2.ends_with(hash.as_bytes()));

        // Re-reporting FirmwareVersion on a later VERSION command still sends it.
        downlink.record_telemetry(Telemetry::FirmwareVersion(hash), 20);
        let second = *downlink.take_frame(30).unwrap();
        let second_found = packets(&second);
        assert_eq!(second_found.len(), 1);
        assert_eq!(second_found[0].0, APID_TELEMETRY);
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
    fn telemetry_is_written_on_change_only() {
        let mut downlink = Downlink::new();
        downlink.record_telemetry(Telemetry::CommandsDispatched(1), 0);
        let frame = *downlink.take_frame(10).unwrap();
        assert_eq!(packets(&frame).len(), 1);
        downlink.record_telemetry(Telemetry::CommandsDispatched(1), 20);
        assert!(
            downlink.take_frame(30).is_none(),
            "an unchanged value is not sent again"
        );
        downlink.record_telemetry(Telemetry::CommandsDispatched(2), 40);
        assert_eq!(packets(&downlink.take_frame(50).unwrap().clone()).len(), 1);
    }

    #[test]
    fn a_busy_channel_costs_one_packet_per_frame() {
        let mut downlink = Downlink::new();
        for n in 0..100 {
            downlink.record_telemetry(Telemetry::BytesSent(n), 0);
        }
        let frame = *downlink.take_frame(10).unwrap();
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
