use super::*;
use crate::CodingRate;
use core::convert::Infallible;
use embedded_hal::spi::{ErrorType, Operation};
use futures_executor::block_on;
use std::cell::RefCell;
use std::rc::Rc;
use std::vec::Vec;

#[derive(Clone, Debug, Eq, PartialEq)]
enum Step {
    Spi(Vec<u8>),
    TxEn(bool),
    RxEn(bool),
    Reset(bool),
}

type Trace = Rc<RefCell<Vec<Step>>>;

/// Records every write, answers reads from a script, and never blocks.
#[derive(Clone, Default)]
struct Bus {
    writes: Rc<RefCell<Vec<Vec<u8>>>>,
    trace: Option<Trace>,
    /// What a register read returns, by address.
    registers: Rc<RefCell<Vec<(u16, u8)>>>,
    irq_status: Rc<RefCell<u16>>,
    /// The payload a received packet holds, and its raw RSSI and SNR bytes.
    rx: Rc<RefCell<(Vec<u8>, u8, u8)>>,
    /// A write or read whose opcode is this one fails.
    fail_op: Option<u8>,
    /// Only the first such write or read fails.
    fail_once: bool,
}

impl Bus {
    fn fail(&mut self) -> Result<(), embedded_hal::spi::ErrorKind> {
        if self.fail_once {
            self.fail_op = None;
        }
        Err(embedded_hal::spi::ErrorKind::Other)
    }
}

impl ErrorType for Bus {
    type Error = embedded_hal::spi::ErrorKind;
}

impl SpiDevice<u8> for Bus {
    async fn transaction(
        &mut self,
        operations: &mut [Operation<'_, u8>],
    ) -> Result<(), Self::Error> {
        for operation in operations {
            match operation {
                Operation::Write(bytes) => {
                    self.writes.borrow_mut().push(bytes.to_vec());
                    if let Some(trace) = &self.trace {
                        trace.borrow_mut().push(Step::Spi(bytes.to_vec()));
                    }
                    if self.fail_op == bytes.first().copied() {
                        return self.fail();
                    }
                }
                Operation::TransferInPlace(frame) => {
                    self.writes.borrow_mut().push(frame.to_vec());
                    if self.fail_op == Some(frame[0]) {
                        return self.fail();
                    }
                    match frame[0] {
                        op::READ_REGISTER => {
                            let address = u16::from_be_bytes([frame[1], frame[2]]);
                            let value = self
                                .registers
                                .borrow()
                                .iter()
                                .find(|r| r.0 == address)
                                .map_or(0, |r| r.1);
                            frame[4] = value;
                        }
                        op::GET_RX_BUFFER_STATUS => {
                            frame[2] = u8::try_from(self.rx.borrow().0.len()).unwrap();
                            frame[3] = 0;
                        }
                        op::READ_BUFFER => {
                            let payload = self.rx.borrow().0.clone();
                            frame[3..3 + payload.len()].copy_from_slice(&payload);
                        }
                        op::GET_PACKET_STATUS => {
                            frame[2] = self.rx.borrow().1;
                            frame[3] = self.rx.borrow().2;
                        }
                        op::GET_IRQ_STATUS => {
                            let [hi, lo] = self.irq_status.borrow().to_be_bytes();
                            frame[2] = hi;
                            frame[3] = lo;
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
}

type PinTrace = (Trace, fn(bool) -> Step);
type TestRadio = Sx126x<Bus, Pin, Wait0, Wait0, Pin, Pin, NoDelay>;

#[derive(Default)]
struct Pin {
    trace: Option<PinTrace>,
}
impl Pin {
    fn traced(trace: &Trace, make: fn(bool) -> Step) -> Self {
        Self {
            trace: Some((trace.clone(), make)),
        }
    }
}
impl embedded_hal::digital::ErrorType for Pin {
    type Error = Infallible;
}
impl OutputPin for Pin {
    fn set_low(&mut self) -> Result<(), Infallible> {
        if let Some((trace, make)) = &self.trace {
            trace.borrow_mut().push(make(false));
        }
        Ok(())
    }
    fn set_high(&mut self) -> Result<(), Infallible> {
        if let Some((trace, make)) = &self.trace {
            trace.borrow_mut().push(make(true));
        }
        Ok(())
    }
}
impl embedded_hal::digital::ErrorType for Wait0 {
    type Error = Infallible;
}
/// A pin that is always ready.
#[derive(Default)]
struct Wait0;
impl Wait for Wait0 {
    async fn wait_for_high(&mut self) -> Result<(), Infallible> {
        Ok(())
    }
    async fn wait_for_low(&mut self) -> Result<(), Infallible> {
        Ok(())
    }
    async fn wait_for_rising_edge(&mut self) -> Result<(), Infallible> {
        Ok(())
    }
    async fn wait_for_falling_edge(&mut self) -> Result<(), Infallible> {
        Ok(())
    }
    async fn wait_for_any_edge(&mut self) -> Result<(), Infallible> {
        Ok(())
    }
}
struct NoDelay;
impl DelayNs for NoDelay {
    async fn delay_ns(&mut self, _ns: u32) {}
}

fn config() -> Config {
    Config {
        tcxo: Some((2, 4)),
        dcdc: true,
        rx_boosted: true,
        tx_power_dbm: 22,
        phy: LoraPhy {
            spreading_factor: 7,
            bandwidth: Bandwidth::Khz125,
            coding_rate: CodingRate::Cr4_5,
            preamble: 8,
            public_network: false,
        },
        frequency_hz: 437_400_000,
    }
}

fn pins() -> Pins<Pin, Wait0, Wait0, Pin, Pin> {
    Pins {
        reset: Pin::default(),
        busy: Wait0,
        dio1: Wait0,
        tx_enable: Pin::default(),
        rx_enable: Pin::default(),
    }
}

fn radio(bus: &Bus) -> Sx126x<Bus, Pin, Wait0, Wait0, Pin, Pin, NoDelay> {
    Sx126x::new(bus.clone(), pins(), NoDelay, config())
}

fn written(bus: &Bus) -> Vec<Vec<u8>> {
    bus.writes.borrow().clone()
}

#[test]
fn the_frequency_word_matches_the_one_lora_phy_wrote() {
    assert_eq!(frequency_word(437_400_000), 0x1B56_6666);
}

#[test]
fn the_band_picks_the_image_calibration() {
    assert_eq!(image_band(437_400_000), [0x6B, 0x6F]);
    assert_eq!(image_band(470_000_000), [0x75, 0x81]);
}

#[test]
fn init_sends_the_commands_lora_phy_sent_on_the_v2() {
    let bus = Bus::default();
    block_on(radio(&bus).init()).unwrap();
    let writes = written(&bus);
    let has = |bytes: &[u8]| writes.iter().any(|w| w == bytes);
    assert_eq!(writes[0], [0x80, 0x00], "standby RC first");
    assert!(has(&[0x96, 0x01]), "DC-DC");
    assert!(
        has(&[0x97, 0x02, 0x00, 0x01, 0x00]),
        "TCXO 1.8 V, 4 ms (256 units)"
    );
    assert!(has(&[0x89, 0x7F]), "calibrate everything");
    assert!(has(&[0x8A, 0x01]), "LoRa packet type");
    assert!(has(&[0x0D, 0x07, 0x40, 0x14, 0x24]), "private sync word");
    assert!(
        has(&[0x8B, 0x07, 0x04, 0x01, 0x00]),
        "SF7 BW125 CR4/5, no LDRO"
    );
    assert!(
        has(&[0x95, 0x04, 0x07, 0x00, 0x01]),
        "PA config for the SX126x PA"
    );
    assert!(has(&[0x8E, 0x16, 0x04]), "22 dBm");
    assert!(has(&[0x98, 0x6B, 0x6F]), "image calibration");
    assert!(has(&[0x86, 0x1B, 0x56, 0x66, 0x66]), "437.4 MHz");
    assert!(has(&[0x0D, 0x08, 0xAC, 0x96]), "rx boosted");
    assert_eq!(writes.last().unwrap(), &[0x80, 0x01], "ends in STDBY_XOSC");
}

#[test]
fn sf8_turns_on_nothing_extra_but_sf12_turns_low_data_rate_optimization_on() {
    let bus = Bus::default();
    let mut cfg = config();
    cfg.phy.spreading_factor = 12;
    block_on(Sx126x::new(bus.clone(), pins(), NoDelay, cfg).init()).unwrap();
    assert!(
        written(&bus)
            .iter()
            .any(|w| w == &[0x8B, 12, 0x04, 0x01, 0x01])
    );
}

#[test]
fn a_send_loads_the_frame_and_starts_tx_from_xosc_standby() {
    let bus = Bus::default();
    *bus.irq_status.borrow_mut() = IRQ_TX_DONE;
    let mut radio = radio(&bus);
    block_on(radio.init()).unwrap();
    bus.writes.borrow_mut().clear();
    block_on(radio.send(&[1, 2, 3])).unwrap();
    let writes = written(&bus);
    assert_eq!(writes[0], [0x80, 0x01]);
    assert!(
        writes
            .iter()
            .any(|w| w == &[0x8C, 0x00, 0x08, 0x00, 3, 0x01, 0x00]),
        "packet params"
    );
    assert!(
        writes.iter().any(|w| w == &[0x0E, 0x00, 1, 2, 3]),
        "write buffer"
    );
    assert!(
        writes.iter().any(|w| w == &[0x83, 0x00, 0x7C, 0xE2]),
        "SET_TX with the SF7 timeout"
    );
}

#[test]
fn the_tx_timeout_is_a_quarter_over_a_255_byte_packet_at_the_slowest_board_phy() {
    let phy = LoraPhy {
        spreading_factor: 8,
        ..config().phy
    };
    // (8 + 4.25 + 333) symbols x 2048 us; 56 566 steps of 15.625 us.
    assert_eq!(phy.time_on_air_us(255), 707_072);
    assert_eq!(tx_timeout(phy), 0x00_DCF6);
}

#[test]
fn the_time_on_air_counts_low_data_rate_optimization_at_sf12() {
    let phy = LoraPhy {
        spreading_factor: 12,
        ..config().phy
    };
    // 8 + 51 x 5 = 263 payload symbols in 40-bit blocks, of 32 768 us each.
    assert_eq!(phy.time_on_air_us(255), 9_019_392);
}

#[test]
fn the_tx_timeout_stops_at_the_chips_24_bit_maximum() {
    let phy = LoraPhy {
        spreading_factor: 12,
        preamble: u16::MAX,
        ..config().phy
    };
    assert_eq!(tx_timeout(phy), 0xFF_FFFF);
}

#[test]
fn the_tx_timeout_is_never_zero() {
    let phy = LoraPhy {
        spreading_factor: 0,
        bandwidth: Bandwidth::Khz500,
        preamble: 0,
        ..config().phy
    };
    assert!(tx_timeout(phy) >= 1);
}

#[test]
fn a_send_the_chip_timed_out_is_an_error_even_with_tx_done_set() {
    let bus = Bus::default();
    *bus.irq_status.borrow_mut() = IRQ_TX_DONE | IRQ_TIMEOUT;
    assert_eq!(block_on(radio(&bus).send(&[1])), Err(Error::Chip));
}

#[test]
fn a_send_the_chip_did_not_finish_is_an_error() {
    let bus = Bus::default();
    *bus.irq_status.borrow_mut() = IRQ_TIMEOUT;
    assert_eq!(block_on(radio(&bus).send(&[1])), Err(Error::Chip));
}

#[test]
fn start_rx_arms_continuous_reception() {
    let bus = Bus::default();
    let mut radio = radio(&bus);
    block_on(radio.start_rx()).unwrap();
    let writes = written(&bus);
    assert!(writes.iter().any(|w| w == &[0x9F, 0x01]));
    assert_eq!(writes.last().unwrap(), &[0x82, 0xFF, 0xFF, 0xFF]);
}

#[test]
fn start_rx_clears_the_pending_events_first() {
    let bus = Bus::default();
    block_on(radio(&bus).start_rx()).unwrap();
    // CLEAR_IRQ_STATUS for every flag.
    assert!(written(&bus).iter().any(|w| w == &[0x02, 0x03, 0xFF]));
}

#[test]
fn a_retune_moves_the_carrier_and_recalibrates_the_image() {
    let bus = Bus::default();
    block_on(radio(&bus).set_frequency(470_000_000)).unwrap();
    let writes = written(&bus);
    assert!(writes.iter().any(|w| w == &[0x98, 0x75, 0x81]));
    assert!(
        writes
            .iter()
            .any(|w| w[0] == 0x86 && w[1..] == frequency_word(470_000_000).to_be_bytes())
    );
}

#[test]
fn a_new_spreading_factor_is_sent_as_modulation_params() {
    let bus = Bus::default();
    block_on(radio(&bus).set_spreading_factor(8)).unwrap();
    // SET_MODULATION_PARAMS: SF8, BW125 (code 4), CR4/5, no LDRO.
    assert!(written(&bus).iter().any(|w| w == &[0x8B, 8, 0x04, 1, 0]));
}

#[test]
fn a_good_packet_is_read_with_its_rssi_and_snr() {
    let bus = Bus::default();
    *bus.irq_status.borrow_mut() = IRQ_RX_DONE;
    // RSSI byte 120 is -60 dBm; SNR byte 32 is 8 dB.
    *bus.rx.borrow_mut() = (vec![4, 5, 6, 7], 120, 32);
    let mut buf = [0; 255];
    let meta = block_on(radio(&bus).read_packet(&mut buf))
        .unwrap()
        .unwrap();
    assert_eq!(
        meta,
        RxMeta {
            len: 4,
            rssi_dbm: -60,
            snr_db: 8,
            freq_error_hz: 0
        }
    );
    assert_eq!(&buf[..4], &[4, 5, 6, 7]);
}

#[test]
fn a_negative_snr_reads_back_negative() {
    let bus = Bus::default();
    *bus.irq_status.borrow_mut() = IRQ_RX_DONE;
    *bus.rx.borrow_mut() = (vec![1], 200, 0xF4); // -12 / 4 = -3 dB
    let mut buf = [0; 255];
    let meta = block_on(radio(&bus).read_packet(&mut buf))
        .unwrap()
        .unwrap();
    assert_eq!((meta.rssi_dbm, meta.snr_db), (-100, -3));
}

#[test]
fn a_packet_without_rx_done_reads_as_none() {
    let bus = Bus::default();
    *bus.irq_status.borrow_mut() = IRQ_TIMEOUT;
    let mut buf = [0; 255];
    assert_eq!(block_on(radio(&bus).read_packet(&mut buf)), Ok(None));
}

#[test]
fn the_register_fixes_change_only_their_bits() {
    let bus = Bus::default();
    // Start from set bits to see them kept, and from clear bits to see them set.
    *bus.registers.borrow_mut() = vec![
        (reg::TX_MODULATION, 0x01),
        (reg::IQ_POLARITY, 0x20),
        (reg::TX_CLAMP, 0xC1),
    ];
    block_on(radio(&bus).init()).unwrap();
    let writes = written(&bus);
    assert!(
        writes.iter().any(|w| w == &[0x0D, 0x08, 0x89, 0x05]),
        "modulation bit 2 set"
    );
    assert!(
        writes.iter().any(|w| w == &[0x0D, 0x07, 0x36, 0x24]),
        "IQ polarity bit 2 set"
    );
    assert!(
        writes.iter().any(|w| w == &[0x0D, 0x08, 0xD8, 0xDF]),
        "clamp bits 1 to 4 set"
    );
}

#[test]
fn the_modulation_bit_is_cleared_for_500_khz() {
    let bus = Bus::default();
    *bus.registers.borrow_mut() = vec![(reg::TX_MODULATION, 0x05)];
    let mut cfg = config();
    cfg.phy.bandwidth = Bandwidth::Khz500;
    block_on(Sx126x::new(bus.clone(), pins(), NoDelay, cfg).init()).unwrap();
    assert!(written(&bus).iter().any(|w| w == &[0x0D, 0x08, 0x89, 0x01]));
}

#[test]
fn low_data_rate_optimization_follows_the_symbol_time() {
    // (spreading factor, bandwidth, its register code, expected flag):
    // symbol over 16 ms.
    for (sf, bw, code, ldro) in [
        (7, Bandwidth::Khz125, 4, 0),
        (11, Bandwidth::Khz125, 4, 1),
        (10, Bandwidth::Khz125, 4, 0),
        (12, Bandwidth::Khz250, 5, 1),
        (11, Bandwidth::Khz250, 5, 0),
    ] {
        let bus = Bus::default();
        let mut cfg = config();
        cfg.phy.spreading_factor = sf;
        cfg.phy.bandwidth = bw;
        block_on(Sx126x::new(bus.clone(), pins(), NoDelay, cfg).init()).unwrap();
        assert!(
            written(&bus)
                .iter()
                .any(|w| w == &[0x8B, sf, code, 0x01, ldro]),
            "SF{sf} {bw:?}"
        );
    }
}

#[test]
fn an_irq_that_is_not_a_good_packet_reads_as_none() {
    let bus = Bus::default();
    *bus.irq_status.borrow_mut() = IRQ_RX_DONE | IRQ_CRC_ERR;
    let mut buf = [0; 255];
    assert_eq!(block_on(radio(&bus).read_packet(&mut buf)), Ok(None));
}

#[test]
fn the_public_network_has_its_own_sync_word() {
    let public = LoraPhy {
        public_network: true,
        ..config().phy
    };
    assert_eq!(sync_word(public), 0x3444);
    assert_eq!(sync_word(config().phy), 0x1424);
}

#[test]
fn the_link_bandwidth_becomes_the_register_code_the_v2_ran_with() {
    assert_eq!(bandwidth_code(Bandwidth::Khz125), 4);
}

fn traced_radio() -> (Trace, TestRadio) {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let bus = Bus {
        trace: Some(trace.clone()),
        ..Bus::default()
    };
    let radio = Sx126x::new(
        bus,
        Pins {
            reset: Pin::traced(&trace, Step::Reset),
            busy: Wait0,
            dio1: Wait0,
            tx_enable: Pin::traced(&trace, Step::TxEn),
            rx_enable: Pin::traced(&trace, Step::RxEn),
        },
        NoDelay,
        config(),
    );
    (trace, radio)
}

#[test]
fn start_cw_switches_rf_to_tx_before_enabling_continuous_wave() {
    let (trace, mut radio) = traced_radio();
    block_on(radio.start_cw()).unwrap();
    assert_eq!(
        *trace.borrow(),
        [
            Step::Spi(vec![op::SET_STANDBY, STDBY_XOSC]),
            Step::TxEn(true),
            Step::RxEn(false),
            Step::Spi(vec![op::SET_TX_CONTINUOUS_WAVE]),
        ]
    );
}

#[test]
fn stop_cw_enters_standby_before_turning_off_the_rf_switch() {
    let (trace, mut radio) = traced_radio();
    block_on(radio.stop_cw()).unwrap();
    assert_eq!(
        *trace.borrow(),
        [
            Step::Spi(vec![op::SET_STANDBY, STDBY_XOSC]),
            Step::TxEn(false),
            Step::RxEn(false),
        ]
    );
}

#[test]
fn a_packet_carries_the_frequency_error_estimate() {
    let bus = Bus::default();
    *bus.irq_status.borrow_mut() = IRQ_RX_DONE;
    *bus.rx.borrow_mut() = (vec![1], 120, 32);
    // Raw -8192 at 125 kHz: -8192 * 125000 * 155 / 160 MHz = -992 Hz.
    *bus.registers.borrow_mut() = vec![(0x076B, 0x0F), (0x076C, 0xE0), (0x076D, 0x00)];
    let mut buf = [0; 255];
    let meta = block_on(radio(&bus).read_packet(&mut buf))
        .unwrap()
        .unwrap();
    assert_eq!(meta.freq_error_hz, -992);
}

#[test]
fn a_send_keys_rf_right_after_txen_goes_high_and_rxen_low() {
    let (trace, mut radio) = traced_radio();
    block_on(radio.send(&[1, 2])).unwrap_err();
    let trace = trace.borrow();
    let key_up = trace
        .iter()
        .position(|s| s == &Step::Spi(vec![op::SET_TX, 0x00, 0x7C, 0xE2]))
        .unwrap();
    assert_eq!(
        trace[key_up - 2..key_up],
        [Step::TxEn(true), Step::RxEn(false)]
    );
}

#[test]
fn a_send_that_works_ends_with_both_switch_lines_low() {
    let (trace, mut radio) = traced_radio();
    *radio.spi.irq_status.borrow_mut() = IRQ_TX_DONE;
    block_on(radio.send(&[1])).unwrap();
    let trace = trace.borrow();
    let last = |tx: bool| {
        trace
            .iter()
            .rev()
            .find_map(|s| match s {
                Step::TxEn(level) if tx => Some(*level),
                Step::RxEn(level) if !tx => Some(*level),
                _ => None,
            })
            .unwrap()
    };
    assert!(!last(true) && !last(false));
}

#[test]
fn a_tx_power_below_minus_9_dbm_is_written_as_minus_9() {
    let bus = Bus::default();
    let mut cfg = config();
    cfg.tx_power_dbm = -20;
    block_on(Sx126x::new(bus.clone(), pins(), NoDelay, cfg).init()).unwrap();
    let powers: Vec<_> = written(&bus)
        .into_iter()
        .filter(|w| w[0] == op::SET_TX_PARAMS)
        .collect();
    assert_eq!(
        powers,
        [vec![op::SET_TX_PARAMS, (-9_i8).to_be_bytes()[0], 0x04]]
    );
}

#[test]
fn a_tx_power_above_22_dbm_is_written_as_22() {
    let bus = Bus::default();
    let mut cfg = config();
    cfg.tx_power_dbm = 30;
    block_on(Sx126x::new(bus.clone(), pins(), NoDelay, cfg).init()).unwrap();
    let powers: Vec<_> = written(&bus)
        .into_iter()
        .filter(|w| w[0] == op::SET_TX_PARAMS)
        .collect();
    assert_eq!(powers, [vec![op::SET_TX_PARAMS, 22, 0x04]]);
}

#[test]
fn a_send_whose_irq_read_fails_stands_by_then_lowers_txen() {
    let (trace, mut radio) = traced_radio();
    radio.spi.fail_op = Some(op::GET_IRQ_STATUS);
    assert_eq!(block_on(radio.send(&[1])), Err(Error::Spi));
    let trace = trace.borrow();
    let tail = trace.len() - 3;
    assert_eq!(
        trace[tail..],
        [
            Step::Spi(vec![op::SET_STANDBY, STDBY_XOSC]),
            Step::TxEn(false),
            Step::RxEn(false)
        ]
    );
}

#[test]
fn stop_cw_whose_standby_fails_resets_the_chip_before_lowering_txen() {
    let (trace, mut radio) = traced_radio();
    radio.spi.fail_op = Some(op::SET_STANDBY);
    assert_eq!(block_on(radio.stop_cw()), Err(Error::Spi));
    assert_eq!(
        trace.borrow()[..5],
        [
            Step::Spi(vec![op::SET_STANDBY, STDBY_XOSC]),
            Step::Reset(false),
            Step::Reset(true),
            Step::TxEn(false),
            Step::RxEn(false),
        ]
    );
}

#[test]
fn after_a_recovery_reset_nothing_keys_rf_until_init() {
    let (trace, mut radio) = traced_radio();
    radio.spi.fail_op = Some(op::SET_STANDBY);
    radio.spi.fail_once = true;
    block_on(radio.stop_cw()).unwrap_err();
    trace.borrow_mut().clear();
    assert_eq!(block_on(radio.send(&[1])), Err(Error::Chip));
    assert_eq!(block_on(radio.start_cw()), Err(Error::Chip));
    assert_eq!(block_on(radio.start_rx()), Err(Error::Chip));
    assert!(trace.borrow().is_empty());
    block_on(radio.init()).unwrap();
    block_on(radio.start_rx()).unwrap();
}
