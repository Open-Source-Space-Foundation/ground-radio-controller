//! Kani proofs of the driver's RF switch and power: `cargo kani -p grc-radio`.
//!
//! The fake hardware keeps one record of the switch lines and what the chip
//! was told. Every SPI transfer, pin write and wait may fail, so each proof
//! covers the error paths too. BUSY never stays high: a deadline that expires
//! fails the wait as a failed pin does, so the driver takes the same path. A
//! command whose transfer fails may still have reached the chip, so a key-up
//! counts either way, while a standby counts only when its transfer worked and
//! BUSY then fell. NRESET held low ends any transmission. DIO1 may never rise,
//! for a proof that drops a send mid-wait as the radio task's timeout does. A
//! pin write that fails leaves the line at either level. Payloads are at most
//! 4 bytes: the driver copies them whole, so a longer one takes no other path.

use super::*;
use core::cell::Cell;
use core::future::Future;
use core::task::Poll;
use embassy_futures::poll_once;
use embedded_hal::spi::{ErrorType, Operation};

#[derive(Clone, Copy)]
struct Rf {
    txen: bool,
    rxen: bool,
    /// The chip was told to transmit and not yet to stand by.
    keyed: bool,
    /// The last key-up was a `SET_TX` with a nonzero timeout, so the chip ends
    /// it and returns to STDBY_RC by itself (DS_SX1268 Table 13-7).
    ends_by_itself: bool,
    /// A `SET_STANDBY` transfer worked; it counts once BUSY falls.
    standby_pending: bool,
    /// The status the last `GET_IRQ_STATUS` read.
    irq_status: Option<u16>,
    /// RF was keyed at some point.
    ever_keyed: bool,
    /// The driver drove TXEN high at some point.
    txen_driven_high: bool,
    /// RF was keyed while TXEN was low or RXEN high.
    keyed_off_tx_path: bool,
    /// RXEN may have gone high while the chip was keyed.
    lna_on_while_keyed: bool,
    /// TXEN may have gone low while the chip was keyed.
    tx_off_while_keyed: bool,
    /// Receive was started with TXEN high or RXEN low.
    rx_off_rx_path: bool,
    /// A pin write failed.
    pin_failed: bool,
    /// The power byte the last `SET_TX_PARAMS` wrote.
    power: Option<i8>,
    /// A `SET_TX_PARAMS` wrote a power outside -9 to 22 dBm.
    power_out_of_range: bool,
    /// The bytes the last `SET_PA_CONFIG` wrote: paDutyCycle, hpMax,
    /// deviceSel, paLut.
    pa_config: Option<[u8; 4]>,
    /// A `SET_PA_CONFIG` wrote paDutyCycle above 0x04, hpMax above 0x07,
    /// deviceSel other than 0x00 (SX1262/8 PA) or paLut other than 0x01.
    pa_config_out_of_envelope: bool,
}

impl Rf {
    fn new(txen: bool, rxen: bool, keyed: bool) -> Cell<Self> {
        Cell::new(Self {
            txen,
            rxen,
            keyed,
            ends_by_itself: false,
            standby_pending: false,
            irq_status: None,
            ever_keyed: false,
            txen_driven_high: false,
            keyed_off_tx_path: false,
            lna_on_while_keyed: false,
            tx_off_while_keyed: false,
            rx_off_rx_path: false,
            pin_failed: false,
            power: None,
            power_out_of_range: false,
            pa_config: None,
            pa_config_out_of_envelope: false,
        })
    }
}

/// Runs a driver call to its end. No fake ever waits, so one poll finishes
/// it, and the assertion checks that.
fn block_on<F: Future>(call: F) -> F::Output {
    match poll_once(call) {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("a fake waited"),
    }
}

struct Bus<'a>(&'a Cell<Rf>);

impl Bus<'_> {
    fn sent(&self, bytes: &[u8], ok: bool) {
        let mut rf = self.0.get();
        match bytes.first().copied() {
            Some(op @ (op::SET_TX | op::SET_TX_CONTINUOUS_WAVE)) => {
                rf.keyed_off_tx_path |= !rf.txen || rf.rxen;
                rf.keyed = true;
                rf.ever_keyed = true;
                rf.ends_by_itself =
                    op == op::SET_TX && bytes.get(1..4).is_some_and(|t| t != [0, 0, 0]);
            }
            Some(op::SET_STANDBY) => rf.standby_pending = ok,
            Some(op::SET_RX) => rf.rx_off_rx_path |= rf.txen || !rf.rxen,
            Some(op::SET_TX_PARAMS) => {
                rf.power = bytes.get(1).map(|b| i8::from_be_bytes([*b]));
                rf.power_out_of_range |= rf.power.is_none_or(|p| !(-9..=22).contains(&p));
            }
            Some(op::SET_PA_CONFIG) => {
                rf.pa_config = bytes.get(1..5).and_then(|b| b.try_into().ok());
                rf.pa_config_out_of_envelope |=
                    rf.pa_config.is_none_or(|[duty, hp_max, device, lut]| {
                        duty > 0x04 || hp_max > 0x07 || device != 0x00 || lut != 0x01
                    });
            }
            _ => {}
        }
        self.0.set(rf);
    }
}

impl ErrorType for Bus<'_> {
    type Error = embedded_hal::spi::ErrorKind;
}

impl SpiDevice<u8> for Bus<'_> {
    async fn transaction(
        &mut self,
        operations: &mut [Operation<'_, u8>],
    ) -> Result<(), Self::Error> {
        // The driver sends one write or one transfer per transaction.
        match operations.first_mut() {
            Some(Operation::Write(bytes)) => self.write(bytes).await,
            Some(Operation::TransferInPlace(frame)) => self.transfer_in_place(frame).await,
            _ => Ok(()),
        }
    }

    async fn write(&mut self, bytes: &[u8]) -> Result<(), Self::Error> {
        let ok: bool = kani::any();
        self.sent(bytes, ok);
        spi_result(ok)
    }

    async fn transfer_in_place(&mut self, frame: &mut [u8]) -> Result<(), Self::Error> {
        // Only the bytes the driver reads back: status, length, start and
        // register value.
        if let Some(b) = frame.get_mut(2) {
            *b = kani::any();
        }
        if let Some(b) = frame.get_mut(3) {
            *b = kani::any();
        }
        if let [op::GET_IRQ_STATUS, _, hi, lo, ..] = *frame {
            let mut rf = self.0.get();
            rf.irq_status = Some(u16::from_be_bytes([hi, lo]));
            self.0.set(rf);
        }
        if let Some(b) = frame.get_mut(4) {
            *b = kani::any();
        }
        spi_result(kani::any())
    }
}

fn spi_result(ok: bool) -> Result<(), embedded_hal::spi::ErrorKind> {
    if ok {
        Ok(())
    } else {
        Err(embedded_hal::spi::ErrorKind::Other)
    }
}

#[derive(Clone, Copy)]
enum Line {
    Tx,
    Rx,
    Reset,
}

struct Pin<'a> {
    rf: &'a Cell<Rf>,
    line: Line,
}

impl Pin<'_> {
    fn set(&mut self, high: bool) -> Result<(), embedded_hal::digital::ErrorKind> {
        let ok: bool = kani::any();
        let level = if ok { high } else { kani::any() };
        let mut rf = self.rf.get();
        rf.pin_failed |= !ok;
        match self.line {
            Line::Tx => {
                rf.txen_driven_high |= high;
                rf.tx_off_while_keyed |= !level && rf.keyed;
                rf.txen = level;
            }
            Line::Rx => {
                rf.lna_on_while_keyed |= level && rf.keyed;
                rf.rxen = level;
            }
            Line::Reset => rf.keyed &= level,
        }
        self.rf.set(rf);
        if ok {
            Ok(())
        } else {
            Err(embedded_hal::digital::ErrorKind::Other)
        }
    }
}

impl embedded_hal::digital::ErrorType for Pin<'_> {
    type Error = embedded_hal::digital::ErrorKind;
}

impl OutputPin for Pin<'_> {
    fn set_low(&mut self) -> Result<(), Self::Error> {
        self.set(false)
    }
    fn set_high(&mut self) -> Result<(), Self::Error> {
        self.set(true)
    }
}

fn any_wait() -> Result<(), embedded_hal::digital::ErrorKind> {
    if kani::any() {
        Ok(())
    } else {
        Err(embedded_hal::digital::ErrorKind::Other)
    }
}

/// BUSY: low or failed. A standby takes effect only once it falls.
struct Busy<'a>(&'a Cell<Rf>);

/// DIO1: high or failed, or, if it may hang, never.
struct Dio1 {
    may_hang: bool,
}

impl embedded_hal::digital::ErrorType for Busy<'_> {
    type Error = embedded_hal::digital::ErrorKind;
}

impl embedded_hal::digital::ErrorType for Dio1 {
    type Error = embedded_hal::digital::ErrorKind;
}

impl Wait for Busy<'_> {
    async fn wait_for_high(&mut self) -> Result<(), Self::Error> {
        any_wait()
    }
    async fn wait_for_low(&mut self) -> Result<(), Self::Error> {
        let fell = any_wait();
        let mut rf = self.0.get();
        rf.keyed &= !(rf.standby_pending && fell.is_ok());
        rf.standby_pending = false;
        self.0.set(rf);
        fell
    }
    async fn wait_for_rising_edge(&mut self) -> Result<(), Self::Error> {
        any_wait()
    }
    async fn wait_for_falling_edge(&mut self) -> Result<(), Self::Error> {
        any_wait()
    }
    async fn wait_for_any_edge(&mut self) -> Result<(), Self::Error> {
        any_wait()
    }
}

impl Wait for Dio1 {
    async fn wait_for_high(&mut self) -> Result<(), Self::Error> {
        if self.may_hang && kani::any() {
            core::future::pending::<()>().await;
        }
        any_wait()
    }
    async fn wait_for_low(&mut self) -> Result<(), Self::Error> {
        any_wait()
    }
    async fn wait_for_rising_edge(&mut self) -> Result<(), Self::Error> {
        any_wait()
    }
    async fn wait_for_falling_edge(&mut self) -> Result<(), Self::Error> {
        any_wait()
    }
    async fn wait_for_any_edge(&mut self) -> Result<(), Self::Error> {
        any_wait()
    }
}

struct NoDelay;

impl DelayNs for NoDelay {
    async fn delay_ns(&mut self, _ns: u32) {}
    async fn delay_us(&mut self, _us: u32) {}
    async fn delay_ms(&mut self, _ms: u32) {}
}

type Fake<'a> = Sx126x<Bus<'a>, Pin<'a>, Busy<'a>, Dio1, Pin<'a>, Pin<'a>, NoDelay>;

fn any_config() -> Config {
    Config {
        tcxo: if kani::any() {
            Some((kani::any(), kani::any()))
        } else {
            None
        },
        dcdc: kani::any(),
        rx_boosted: kani::any(),
        tx_power_dbm: kani::any(),
        phy: LoraPhy {
            spreading_factor: kani::any(),
            bandwidth: match kani::any::<u8>() % 3 {
                0 => Bandwidth::Khz125,
                1 => Bandwidth::Khz250,
                _ => Bandwidth::Khz500,
            },
            coding_rate: match kani::any::<u8>() % 4 {
                0 => crate::CodingRate::Cr4_5,
                1 => crate::CodingRate::Cr4_6,
                2 => crate::CodingRate::Cr4_7,
                _ => crate::CodingRate::Cr4_8,
            },
            preamble: kani::any(),
            public_network: kani::any(),
        },
        frequency_hz: kani::any(),
    }
}

fn radio(rf: &Cell<Rf>) -> Fake<'_> {
    radio_whose_dio1(rf, false)
}

fn radio_whose_dio1(rf: &Cell<Rf>, may_hang: bool) -> Fake<'_> {
    Sx126x::new(
        Bus(rf),
        Pins {
            reset: Pin {
                rf,
                line: Line::Reset,
            },
            busy: Busy(rf),
            dio1: Dio1 { may_hang },
            tx_enable: Pin { rf, line: Line::Tx },
            rx_enable: Pin { rf, line: Line::Rx },
        },
        NoDelay,
        any_config(),
    )
}

fn any_payload(bytes: &[u8; 4]) -> &[u8] {
    let len: usize = kani::any();
    kani::assume(len <= bytes.len());
    bytes.get(..len).unwrap_or_default()
}

/// A send keys RF only while TXEN is high and RXEN is low.
///
/// Source: Semtech DS_SX1268 Rev 1.2, §13.1.4 SetTx, p.73 (SetTx switches the PA on); Ebyte
/// E22-400M30S User Manual V1.3, §3 pin table, pins 6-7 RXEN/TXEN (RF switch, active high), p.7;
/// RXEN low while keyed: project policy (the E22 manual gives no rule).
#[kani::proof]
fn a_send_keys_rf_only_on_the_tx_path() {
    let rf = Rf::new(kani::any(), kani::any(), false);
    let bytes: [u8; 4] = kani::any();
    let _ = block_on(radio(&rf).send(any_payload(&bytes)));
    kani::cover!(rf.get().ever_keyed);
    assert!(!rf.get().keyed_off_tx_path);
}

/// A continuous wave keys RF only while TXEN is high and RXEN is low.
///
/// Source: Semtech DS_SX1268 Rev 1.2, §13.1.9 SetTxContinuousWave, p.78; Ebyte E22-400M30S User
/// Manual V1.3, §3 pin table, pins 6-7 RXEN/TXEN (RF switch, active high), p.7; RXEN low while
/// keyed: project policy (the E22 manual gives no rule).
#[kani::proof]
fn start_cw_keys_rf_only_on_the_tx_path() {
    let rf = Rf::new(kani::any(), kani::any(), false);
    let _ = block_on(radio(&rf).start_cw());
    kani::cover!(rf.get().ever_keyed);
    assert!(!rf.get().keyed_off_tx_path);
}

/// Starting receive never keys RF, raises RXEN only once the chip stands by,
/// and starts receive only with TXEN low and RXEN high.
///
/// Source: Semtech DS_SX1268 Rev 1.2, §13.1.5 SetRx, p.74; §13.1.2 SetStandby, p.72; Ebyte
/// E22-400M30S User Manual V1.3, §3 pin table, pins 6-7 RXEN/TXEN (RF switch, active high), p.7;
/// RXEN only after standby: project policy.
#[kani::proof]
fn start_rx_opens_only_the_rx_path() {
    let rf = Rf::new(kani::any(), kani::any(), kani::any());
    let result = block_on(radio(&rf).start_rx());
    kani::cover!(result.is_ok());
    let rf = rf.get();
    assert!(!rf.ever_keyed);
    assert!(!rf.lna_on_while_keyed);
    assert!(!rf.rx_off_rx_path);
}

/// Init never keys RF.
///
/// Source: Semtech DS_SX1268 Rev 1.2, §11.1 Table 11-1, p.65 (only SetTx, SetTxContinuousWave and
/// SetTxInfinitePreamble put the chip in TX).
#[kani::proof]
fn init_never_keys_rf() {
    let rf = Rf::new(kani::any(), kani::any(), false);
    let _ = block_on(radio(&rf).init());
    assert!(!rf.get().ever_keyed);
}

/// A retune never keys RF.
///
/// Source: Semtech DS_SX1268 Rev 1.2, §13.4.1 SetRfFrequency, p.87; Semtech DS_SX1268 Rev 1.2,
/// §11.1 Table 11-1, p.65 (only SetTx, SetTxContinuousWave and SetTxInfinitePreamble put the chip
/// in TX).
#[kani::proof]
fn a_retune_never_keys_rf() {
    let rf = Rf::new(kani::any(), kani::any(), false);
    let _ = block_on(radio(&rf).set_frequency(kani::any()));
    assert!(!rf.get().ever_keyed);
}

/// A new spreading factor never keys RF.
///
/// Source: Semtech DS_SX1268 Rev 1.2, §13.4.5 SetModulationParams, p.89; Semtech DS_SX1268 Rev 1.2,
/// §11.1 Table 11-1, p.65 (only SetTx, SetTxContinuousWave and SetTxInfinitePreamble put the chip
/// in TX).
#[kani::proof]
fn a_spreading_factor_change_never_keys_rf() {
    let rf = Rf::new(kani::any(), kani::any(), false);
    let _ = block_on(radio(&rf).set_spreading_factor(kani::any()));
    assert!(!rf.get().ever_keyed);
}

/// A packet read never keys RF.
///
/// Source: Semtech DS_SX1268 Rev 1.2, §13.2.4 ReadBuffer, p.83; §13.5.2 GetRxBufferStatus, p.100;
/// Semtech DS_SX1268 Rev 1.2, §11.1 Table 11-1, p.65 (only SetTx, SetTxContinuousWave and
/// SetTxInfinitePreamble put the chip in TX).
#[kani::proof]
fn a_packet_read_never_keys_rf() {
    let rf = Rf::new(kani::any(), kani::any(), false);
    let mut buf = [0_u8; 4];
    let _ = block_on(radio(&rf).read_packet(&mut buf));
    assert!(!rf.get().ever_keyed);
}

/// A send that returns `Ok` leaves the chip in standby with TXEN and RXEN low.
///
/// Source: Semtech DS_SX1268 Rev 1.2, §13.1.4 SetTx, p.73 (back to STDBY_RC after TX_DONE); §13.1.2
/// SetStandby, p.72; Ebyte E22-400M30S User Manual V1.3, §3 pin table, pins 6-7 RXEN/TXEN (RF
/// switch, active high), p.7.
#[kani::proof]
fn a_send_that_works_ends_with_the_pa_path_off() {
    let rf = Rf::new(kani::any(), kani::any(), false);
    let bytes: [u8; 4] = kani::any();
    let result = block_on(radio(&rf).send(any_payload(&bytes)));
    kani::cover!(result.is_ok());
    if result.is_ok() {
        let rf = rf.get();
        assert!(!rf.keyed && !rf.txen && !rf.rxen);
    }
}

/// A send that keyed RF ends with TXEN and RXEN low whatever failed after
/// key-up (a failed IRQ read, say), once the pin writes work.
///
/// Source: Semtech DS_SX1268 Rev 1.2, §13.1.4 SetTx, p.73; §13.1.2 SetStandby, p.72; Ebyte
/// E22-400M30S User Manual V1.3, §3 pin table, pins 6-7 RXEN/TXEN (RF switch, active high), p.7.
#[kani::proof]
fn a_send_that_keyed_ends_with_the_pa_path_off() {
    let rf = Rf::new(kani::any(), kani::any(), false);
    let bytes: [u8; 4] = kani::any();
    let result = block_on(radio(&rf).send(any_payload(&bytes)));
    kani::cover!(result.is_err() && rf.get().ever_keyed && !rf.get().pin_failed);
    let rf = rf.get();
    if rf.ever_keyed && !rf.pin_failed {
        assert!(!rf.txen && !rf.rxen);
    }
}

/// A send lowers TXEN only once the chip stands by or, if the standby
/// failed, once NRESET has stopped it, unless a pin write failed.
///
/// Source: Semtech DS_SX1268 Rev 1.2, §13.1.2 SetStandby, p.72; §8.1 Reset, p.52 (NRESET, any
/// previous context lost); §13.3.5 SetDIO2AsRfSwitchCtrl, p.85 (the chip's own switch line drops
/// "after the ramp-down of the PA"; the MCU-driven TXEN copies that order as project policy);
/// Ebyte E22-400M30S User Manual V1.3, §3 pin table, pins 6-7 RXEN/TXEN, p.7.
#[kani::proof]
fn a_send_stands_by_before_it_switches_the_pa_path_off() {
    let rf = Rf::new(kani::any(), kani::any(), false);
    let bytes: [u8; 4] = kani::any();
    let _ = block_on(radio(&rf).send(any_payload(&bytes)));
    let rf = rf.get();
    assert!(!rf.tx_off_while_keyed || rf.pin_failed);
}

/// A send, finished or dropped while it waits for DIO1, leaves the chip
/// either standing by or keyed by a `SET_TX` with a timeout, which ends the
/// packet and returns the chip to STDBY_RC without the MCU.
///
/// Source: Semtech DS_SX1268 Rev 1.2, §13.1.4 SetTx, Table 13-7 SetTx Timeout Duration, p.73.
#[kani::proof]
fn a_send_keys_the_chip_only_with_a_tx_timeout() {
    let rf = Rf::new(kani::any(), kani::any(), false);
    let bytes: [u8; 4] = kani::any();
    let mut radio = radio_whose_dio1(&rf, true);
    let polled = poll_once(radio.send(any_payload(&bytes)));
    kani::cover!(polled.is_pending() && rf.get().keyed);
    let rf = rf.get();
    assert!(!rf.keyed || rf.ends_by_itself);
}

/// A send whose IRQ status shows the chip's TX timeout fails, even with
/// TxDone set too.
///
/// Source: Semtech DS_SX1268 Rev 1.2, §13.1.4 SetTx, p.73 (a TIMEOUT IRQ when TX_DONE is not
/// generated within the timeout); §8.5 IRQ Handling, Table 8-4, bit 9 Timeout, p.57.
#[kani::proof]
fn a_send_the_chip_timed_out_fails() {
    let rf = Rf::new(kani::any(), kani::any(), false);
    let bytes: [u8; 4] = kani::any();
    let result = block_on(radio(&rf).send(any_payload(&bytes)));
    let timed_out = rf.get().irq_status.is_some_and(|s| s & IRQ_TIMEOUT != 0);
    kani::cover!(timed_out);
    assert!(!timed_out || result.is_err());
}

/// Stopping a continuous wave ends it whatever fails: the chip stands by or,
/// if the standby fails, NRESET stops it, and only then do TXEN and RXEN drop,
/// unless a pin write failed. The chip has no timeout of its own for a
/// continuous wave.
///
/// Source: Semtech DS_SX1268 Rev 1.2, §13.1.9 SetTxContinuousWave, p.78 (TX until a mode
/// command); §8.1 Reset, p.52; §13.1.2 SetStandby, p.72 (STDBY_RC after NRESET); TXEN after the
/// PA: §13.3.5 SetDIO2AsRfSwitchCtrl, p.85, copied as project policy.
#[kani::proof]
fn stop_cw_ends_the_carrier_before_the_pa_path_goes_off_whatever_fails() {
    let rf = Rf::new(true, false, true);
    let _ = block_on(radio(&rf).stop_cw());
    let rf = rf.get();
    kani::cover!(!rf.keyed && !rf.pin_failed);
    assert!(!rf.keyed || rf.pin_failed);
    assert!(!rf.tx_off_while_keyed || rf.pin_failed);
    assert!(rf.pin_failed || (!rf.txen && !rf.rxen));
}

/// A send that the radio task's timeout drops while it waits for DIO1,
/// followed by the task's `stop_cw`, ends the carrier with TXEN and RXEN low,
/// unless a pin write failed.
///
/// Source: project policy, crates/grc-board/src/radio_task.rs (`TX_TIMEOUT`, then `stop_cw`);
/// Semtech DS_SX1268 Rev 1.2, §8.1 Reset, p.52 and §13.1.2 SetStandby, p.72 for the recovery.
#[kani::proof]
fn a_send_dropped_mid_wait_then_stop_cw_ends_the_carrier() {
    let rf = Rf::new(kani::any(), kani::any(), false);
    let bytes: [u8; 4] = kani::any();
    let mut radio = radio_whose_dio1(&rf, true);
    let polled = poll_once(radio.send(any_payload(&bytes)));
    kani::cover!(polled.is_pending() && rf.get().keyed);
    let _ = block_on(radio.stop_cw());
    let rf = rf.get();
    assert!(!rf.keyed || rf.pin_failed);
    assert!(rf.pin_failed || (!rf.txen && !rf.rxen));
}

/// Stopping a continuous wave that returns `Ok` leaves the chip in standby
/// with TXEN and RXEN low.
///
/// Source: Semtech DS_SX1268 Rev 1.2, §13.1.9 SetTxContinuousWave, p.78 (TX until a mode command);
/// §13.1.2 SetStandby, p.72; Ebyte E22-400M30S User Manual V1.3, §3 pin table, pins 6-7 RXEN/TXEN
/// (RF switch, active high), p.7.
#[kani::proof]
fn stop_cw_that_works_ends_with_the_pa_path_off() {
    let rf = Rf::new(true, false, true);
    let result = block_on(radio(&rf).stop_cw());
    kani::cover!(result.is_ok());
    if result.is_ok() {
        let rf = rf.get();
        assert!(!rf.keyed && !rf.txen && !rf.rxen);
    }
}

/// Every PA config and TX power written stays in the SX1268 envelope:
/// paDutyCycle at most 0x04 (above it the PA can be damaged), hpMax at most
/// 0x07 (above it the chip can age early), deviceSel 0x00, paLut 0x01, and a
/// power of -9 to 22 dBm, whatever the configured power. `configure` is the
/// only writer of both; `init` runs it.
///
/// Source: Semtech DS_SX1268 Rev 1.2, §13.1.14 SetPaConfig, Table 13-20, p.80 (hpMax, deviceSel,
/// paLut); §13.1.14.1 Caution, p.81 (paDutyCycle at most 0x04); §13.4.4 SetTxParams, Table 13-40,
/// p.88.
#[kani::proof]
fn the_pa_config_and_power_stay_in_the_sx1268_envelope() {
    let rf = Rf::new(kani::any(), kani::any(), false);
    let _ = block_on(radio(&rf).configure());
    let rf = rf.get();
    kani::cover!(rf.pa_config.is_some() && rf.power.is_some());
    assert!(!rf.pa_config_out_of_envelope);
    assert!(!rf.power_out_of_range);
}

/// A chip whose settings a recovery reset wiped is never keyed, and TXEN is
/// never driven high, whatever call comes before `init`: it would run on the
/// power-on defaults.
///
/// Source: project policy (refuse until `init`); Semtech DS_SX1268 Rev 1.2, §8.1 Reset, p.52 (after
/// NRESET "any previous context is lost").
#[kani::proof]
fn after_a_recovery_reset_nothing_keys_rf_until_init() {
    let rf = Rf::new(false, kani::any(), false);
    let mut radio = radio(&rf);
    radio.lost_config = true;
    let bytes: [u8; 4] = kani::any();
    let _ = match kani::any::<u8>() % 6 {
        0 => block_on(radio.send(any_payload(&bytes))),
        1 => block_on(radio.start_cw()),
        2 => block_on(radio.start_rx()),
        3 => block_on(radio.set_frequency(kani::any())),
        4 => block_on(radio.set_spreading_factor(kani::any())),
        _ => block_on(radio.stop_cw()),
    };
    let rf = rf.get();
    assert!(!rf.ever_keyed && !rf.txen_driven_high);
}
