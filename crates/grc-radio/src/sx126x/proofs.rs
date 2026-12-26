//! Kani proofs of the driver's RF switch and power: `cargo kani -p grc-radio`.
//!
//! The fake hardware keeps one record of the switch lines and what the chip
//! was told. Every SPI transfer, pin write and wait may fail, so each proof
//! covers the error paths too. BUSY never stays high: a deadline that expires
//! fails the wait as a failed pin does, so the driver takes the same path. A
//! command whose transfer fails may still have reached the chip, so a key-up
//! counts either way, while a standby counts only when its transfer worked. A pin write that fails
//! leaves the line at either level. Payloads are at most 4 bytes: the driver
//! copies them whole, so a longer one takes no other path.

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
    /// RF was keyed at some point.
    ever_keyed: bool,
    /// RF was keyed while TXEN was low or RXEN high.
    keyed_off_tx_path: bool,
    /// RXEN may have gone high while the chip was keyed.
    lna_on_while_keyed: bool,
    /// TXEN may have gone low while the chip was keyed.
    tx_off_while_keyed: bool,
    /// A standby failed while the chip was keyed.
    standby_failed_while_keyed: bool,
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
            ever_keyed: false,
            keyed_off_tx_path: false,
            lna_on_while_keyed: false,
            tx_off_while_keyed: false,
            standby_failed_while_keyed: false,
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
            Some(op::SET_TX | op::SET_TX_CONTINUOUS_WAVE) => {
                rf.keyed_off_tx_path |= !rf.txen || rf.rxen;
                rf.keyed = true;
                rf.ever_keyed = true;
            }
            Some(op::SET_STANDBY) if ok => rf.keyed = false,
            Some(op::SET_STANDBY) => rf.standby_failed_while_keyed |= rf.keyed,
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
                rf.tx_off_while_keyed |= !level && rf.keyed;
                rf.txen = level;
            }
            Line::Rx => {
                rf.lna_on_while_keyed |= level && rf.keyed;
                rf.rxen = level;
            }
            Line::Reset => {}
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

/// BUSY: low or failed.
struct Busy;

/// DIO1: high or failed.
struct Dio1;

impl embedded_hal::digital::ErrorType for Busy {
    type Error = embedded_hal::digital::ErrorKind;
}

impl embedded_hal::digital::ErrorType for Dio1 {
    type Error = embedded_hal::digital::ErrorKind;
}

impl Wait for Busy {
    async fn wait_for_high(&mut self) -> Result<(), Self::Error> {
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

impl Wait for Dio1 {
    async fn wait_for_high(&mut self) -> Result<(), Self::Error> {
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

type Fake<'a> = Sx126x<Bus<'a>, Pin<'a>, Busy, Dio1, Pin<'a>, Pin<'a>, NoDelay>;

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
    Sx126x::new(
        Bus(rf),
        Pins {
            reset: Pin {
                rf,
                line: Line::Reset,
            },
            busy: Busy,
            dio1: Dio1,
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

/// A send lowers TXEN only once the chip stands by, unless that standby
/// failed.
///
/// Source: Semtech DS_SX1268 Rev 1.2, §13.1.4 SetTx, p.73; §13.1.2 SetStandby, p.72; Ebyte
/// E22-400M30S User Manual V1.3, §3 pin table, pins 6-7 RXEN/TXEN (RF switch, active high), p.7;
/// standby before TXEN low: project policy (no datasheet rule on order).
#[kani::proof]
fn a_send_stands_by_before_it_switches_the_pa_path_off() {
    let rf = Rf::new(kani::any(), kani::any(), false);
    let bytes: [u8; 4] = kani::any();
    let _ = block_on(radio(&rf).send(any_payload(&bytes)));
    let rf = rf.get();
    assert!(!rf.tx_off_while_keyed || rf.standby_failed_while_keyed);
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
