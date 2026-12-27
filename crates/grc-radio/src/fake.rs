//! A radio that does nothing on a host: it records what is sent and hands out
//! packets the test queues. It is the second adapter behind the `Radio` trait.

use crate::{ErrorKind, Radio, RadioErrorKind, RxMeta};

/// The power the fake boots with: the E22's.
pub const BOOT_TX_POWER_DBM: i8 = crate::e22_400m30s::BOOT_TX_POWER_DBM;

/// Sent packets and queued received ones kept at most.
const SLOTS: usize = 32;
const PACKET: usize = 256;

/// What the fake was asked to do, in order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Call {
    /// `init`.
    Init,
    /// `send` with a payload of this length.
    Send(usize),
    /// `set_frequency`.
    SetFrequency(u32),
    /// `set_spreading_factor`.
    SetSpreadingFactor(u8),
    /// `set_tx_power`.
    SetTxPower(i8),
    /// `start_rx`.
    StartRx,
    /// `start_cw`.
    StartCw,
    /// `stop_cw`.
    StopCw,
}

/// A command the fake was told to fail.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Failure(pub RadioErrorKind);

impl ErrorKind for Failure {
    fn kind(&self) -> RadioErrorKind {
        self.0
    }
}

/// The fake radio.
#[derive(Debug)]
pub struct FakeRadio {
    /// Every call, oldest first, up to `SLOTS`.
    pub calls: [Option<Call>; SLOTS],
    calls_len: usize,
    /// Payloads of the sends, oldest first.
    pub sent: [[u8; PACKET]; SLOTS],
    sent_len: [usize; SLOTS],
    sent_count: usize,
    queued: [([u8; PACKET], usize); SLOTS],
    queued_count: usize,
    /// Fail the next `start_rx` this many times.
    pub fail_start_rx: u8,
    /// Fail the next `send` with a specific [`RadioErrorKind`].
    pub fail_send_kind: Option<RadioErrorKind>,
    /// Never finish the next `send`, so the caller's timeout fires.
    pub hang_send: bool,
    /// Fail the next `init` this many times.
    pub fail_init: u8,
    /// Fail the next `read_packet`.
    pub fail_read: bool,
    /// Fail the next `set_frequency` to this carrier, once.
    pub fail_set_frequency_to: Option<u32>,
    /// Fail the next `set_spreading_factor` to this one, once.
    pub fail_set_spreading_factor_to: Option<u8>,
    /// Fail the next `set_tx_power` to this one, once.
    pub fail_set_tx_power_to: Option<i8>,
    /// The power `set_tx_power` last recorded, the boot one at first.
    pub tx_power_dbm: i8,
    /// Fail the next `start_cw`.
    pub fail_start_cw: bool,
    /// Fail the next `stop_cw`.
    pub fail_stop_cw: bool,
}

impl Default for FakeRadio {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeRadio {
    /// A fake with nothing queued.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            calls: [None; SLOTS],
            calls_len: 0,
            sent: [[0; PACKET]; SLOTS],
            sent_len: [0; SLOTS],
            sent_count: 0,
            queued: [([0; PACKET], 0); SLOTS],
            queued_count: 0,
            fail_start_rx: 0,
            fail_send_kind: None,
            hang_send: false,
            fail_init: 0,
            fail_read: false,
            fail_set_frequency_to: None,
            fail_set_spreading_factor_to: None,
            fail_set_tx_power_to: None,
            tx_power_dbm: BOOT_TX_POWER_DBM,
            fail_start_cw: false,
            fail_stop_cw: false,
        }
    }

    /// Queues a packet for `read_packet`.
    pub fn inject(&mut self, packet: &[u8]) {
        if let Some((buf, len)) = self.queued.get_mut(self.queued_count)
            && let Some(dst) = buf.get_mut(..packet.len())
        {
            dst.copy_from_slice(packet);
            *len = packet.len();
            self.queued_count = self.queued_count.saturating_add(1);
        }
    }

    /// How many injected packets `read_packet` has not handed out yet.
    #[must_use]
    pub const fn queued(&self) -> usize {
        self.queued_count
    }

    /// How many sends were made.
    #[must_use]
    pub const fn sent_count(&self) -> usize {
        self.sent_count
    }

    /// The payload of send number `index`.
    #[must_use]
    pub fn payload(&self, index: usize) -> &[u8] {
        let len = self.sent_len.get(index).copied().unwrap_or(0);
        self.sent
            .get(index)
            .and_then(|p| p.get(..len))
            .unwrap_or(&[])
    }

    fn note(&mut self, call: Call) {
        if let Some(slot) = self.calls.get_mut(self.calls_len) {
            *slot = Some(call);
            self.calls_len = self.calls_len.saturating_add(1);
        }
    }
}

impl Radio for FakeRadio {
    type Error = Failure;

    async fn init(&mut self) -> Result<(), Failure> {
        self.note(Call::Init);
        if self.fail_init > 0 {
            self.fail_init = self.fail_init.saturating_sub(1);
            return Err(Failure(RadioErrorKind::Chip));
        }
        Ok(())
    }

    async fn send(&mut self, payload: &[u8]) -> Result<(), Failure> {
        self.note(Call::Send(payload.len()));
        if core::mem::take(&mut self.hang_send) {
            core::future::pending::<()>().await;
        }
        if let Some(kind) = self.fail_send_kind.take() {
            return Err(Failure(kind));
        }
        if let (Some(dst), Some(len)) = (
            self.sent.get_mut(self.sent_count),
            self.sent_len.get_mut(self.sent_count),
        ) && let Some(slot) = dst.get_mut(..payload.len())
        {
            slot.copy_from_slice(payload);
            *len = payload.len();
            self.sent_count = self.sent_count.saturating_add(1);
        }
        Ok(())
    }

    async fn set_frequency(&mut self, hz: u32) -> Result<(), Failure> {
        self.note(Call::SetFrequency(hz));
        if self.fail_set_frequency_to == Some(hz) {
            self.fail_set_frequency_to = None;
            return Err(Failure(RadioErrorKind::Chip));
        }
        Ok(())
    }

    async fn set_spreading_factor(&mut self, sf: u8) -> Result<(), Failure> {
        self.note(Call::SetSpreadingFactor(sf));
        if self.fail_set_spreading_factor_to == Some(sf) {
            self.fail_set_spreading_factor_to = None;
            return Err(Failure(RadioErrorKind::Chip));
        }
        Ok(())
    }

    fn tx_power_dbm(&self) -> i8 {
        self.tx_power_dbm
    }

    async fn set_tx_power(&mut self, dbm: i8) -> Result<(), Failure> {
        self.note(Call::SetTxPower(dbm));
        self.tx_power_dbm = dbm;
        if self.fail_set_tx_power_to == Some(dbm) {
            self.fail_set_tx_power_to = None;
            return Err(Failure(RadioErrorKind::Chip));
        }
        Ok(())
    }

    async fn start_rx(&mut self) -> Result<(), Failure> {
        self.note(Call::StartRx);
        if self.fail_start_rx > 0 {
            self.fail_start_rx = self.fail_start_rx.saturating_sub(1);
            return Err(Failure(RadioErrorKind::Chip));
        }
        Ok(())
    }

    async fn irq(&mut self) -> Result<(), Failure> {
        // The chip signals once a packet is queued, and never otherwise: a host
        // test queues its packets first.
        if self.queued_count == 0 {
            core::future::pending::<()>().await;
        }
        Ok(())
    }

    async fn read_packet(&mut self, buf: &mut [u8]) -> Result<Option<RxMeta>, Failure> {
        if core::mem::take(&mut self.fail_read) {
            return Err(Failure(RadioErrorKind::Chip));
        }
        let Some(front) = self
            .queued
            .first()
            .copied()
            .filter(|_| self.queued_count > 0)
        else {
            return Ok(None);
        };
        self.queued.copy_within(1.., 0);
        self.queued_count = self.queued_count.saturating_sub(1);
        let (packet, len) = front;
        let Some(src) = packet.get(..len) else {
            return Ok(None);
        };
        let Some(dst) = buf.get_mut(..len) else {
            return Ok(None);
        };
        dst.copy_from_slice(src);
        Ok(Some(RxMeta {
            len,
            rssi_dbm: -60,
            snr_db: 8,
            freq_error_hz: 0,
        }))
    }

    async fn start_cw(&mut self) -> Result<(), Failure> {
        self.note(Call::StartCw);
        if core::mem::take(&mut self.fail_start_cw) {
            return Err(Failure(RadioErrorKind::Chip));
        }
        Ok(())
    }

    async fn stop_cw(&mut self) -> Result<(), Failure> {
        self.note(Call::StopCw);
        if core::mem::take(&mut self.fail_stop_cw) {
            return Err(Failure(RadioErrorKind::Chip));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_executor::block_on;

    #[test]
    fn it_keeps_the_power_it_was_set_to_and_fails_once_when_told() {
        let mut radio = FakeRadio::new();
        assert_eq!(radio.tx_power_dbm(), BOOT_TX_POWER_DBM);
        radio.fail_set_tx_power_to = Some(-9);
        assert!(block_on(radio.set_tx_power(-9)).is_err());
        assert_eq!(block_on(radio.set_tx_power(-9)), Ok(()));
        assert_eq!(block_on(radio.set_tx_power(5)), Ok(()));
        assert_eq!(radio.tx_power_dbm(), 5);
    }

    #[test]
    fn it_records_sends_and_hands_back_queued_packets() {
        let mut radio = FakeRadio::new();
        block_on(radio.send(&[1, 2, 3])).ok();
        assert_eq!(radio.payload(0), &[1, 2, 3]);
        radio.inject(&[9, 8]);
        let mut buf = [0; 16];
        let meta = block_on(radio.read_packet(&mut buf)).ok().flatten();
        assert_eq!(meta.map(|m| m.len), Some(2));
        assert_eq!(buf.get(..2), Some(&[9, 8][..]));
        assert_eq!(block_on(radio.read_packet(&mut buf)), Ok(None));
    }
}
