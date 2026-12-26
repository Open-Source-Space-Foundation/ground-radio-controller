use super::*;
use crate::CodingRate;
use core::convert::Infallible;
use embedded_hal::spi::ErrorType;
use futures_executor::block_on;
use std::cell::RefCell;
use std::rc::Rc;
use std::vec::Vec;

/// An address and the bytes written to it.
type Write = (u8, Vec<u8>);

/// A register file: writes land in it (and in the log), reads come out of
/// it, and a write to the FIFO address appends to the FIFO.
#[derive(Clone)]
struct Chip {
    regs: Rc<RefCell<[u8; 128]>>,
    log: Rc<RefCell<Vec<Write>>>,
    /// What a FIFO read returns.
    rx: Rc<RefCell<Vec<u8>>>,
    /// The chip ignores the LoRa bit and stays in FSK.
    fsk_only: Rc<std::cell::Cell<bool>>,
    /// A read of this register fails.
    failing_read: Rc<std::cell::Cell<Option<u8>>>,
    /// Transmitting never sets TX done.
    no_tx_done: Rc<std::cell::Cell<bool>>,
}

impl Default for Chip {
    fn default() -> Self {
        let mut regs = [0_u8; 128];
        regs[usize::from(reg::VERSION)] = VERSION;
        Self {
            regs: Rc::new(RefCell::new(regs)),
            log: Rc::default(),
            rx: Rc::default(),
            fsk_only: Rc::default(),
            failing_read: Rc::default(),
            no_tx_done: Rc::default(),
        }
    }
}

impl Chip {
    fn set(&self, address: u8, value: u8) {
        self.regs.borrow_mut()[usize::from(address)] = value;
    }
    fn get(&self, address: u8) -> u8 {
        self.regs.borrow()[usize::from(address)]
    }
    /// The last bytes written to `address`.
    fn last_write(&self, address: u8) -> Option<Vec<u8>> {
        self.log
            .borrow()
            .iter()
            .rev()
            .find(|w| w.0 == address)
            .map(|w| w.1.clone())
    }
}

impl Chip {
    fn apply_write(&self, bytes: &[u8]) {
        assert_ne!(bytes[0] & 0x80, 0, "a write sets the top bit");
        let address = bytes[0] & 0x7F;
        self.log.borrow_mut().push((address, bytes[1..].to_vec()));
        // Writing a one clears an IRQ flag.
        if address == reg::IRQ_FLAGS {
            let flags = self.get(address) & !bytes[1];
            self.set(address, flags);
        } else {
            // Transmitting finishes at once.
            if address == reg::OP_MODE && bytes[1] & 7 == MODE_TX && !self.no_tx_done.get() {
                self.set(reg::IRQ_FLAGS, IRQ_TX_DONE);
            }
            for (offset, byte) in bytes[1..].iter().enumerate() {
                let byte = if address == reg::OP_MODE && self.fsk_only.get() {
                    byte & !OP_LORA
                } else {
                    *byte
                };
                if address != reg::FIFO {
                    self.set(address + offset as u8, byte);
                }
            }
        }
    }
}

impl ErrorType for Chip {
    type Error = embedded_hal::spi::ErrorKind;
}

impl SpiDevice<u8> for Chip {
    async fn transaction(
        &mut self,
        operations: &mut [Operation<'_, u8>],
    ) -> Result<(), Self::Error> {
        // A write is the address byte and the data as two operations.
        if let [Operation::Write(address), Operation::Write(data)] = operations {
            let bytes = [*address, *data].concat();
            self.apply_write(&bytes);
            return Ok(());
        }
        // The FIFO read: the address byte, then the payload read straight
        // into the caller's buffer.
        if let [Operation::Write(address), Operation::Read(dst)] = operations {
            assert_eq!(**address, [reg::FIFO], "a read clears the top bit");
            let rx = self.rx.borrow();
            dst.copy_from_slice(&rx[..dst.len()]);
            return Ok(());
        }
        for operation in operations {
            match operation {
                Operation::Write(bytes) => self.apply_write(bytes),
                Operation::TransferInPlace(frame) => {
                    let address = frame[0];
                    assert_eq!(address & 0x80, 0, "a read clears the top bit");
                    if self.failing_read.get() == Some(address) {
                        return Err(embedded_hal::spi::ErrorKind::Other);
                    }
                    if address == reg::FIFO {
                        let rx = self.rx.borrow();
                        let n = frame.len() - 1;
                        frame[1..].copy_from_slice(&rx[..n]);
                    } else {
                        frame[1] = self.get(address);
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
}

#[derive(Default)]
struct Pin;
impl embedded_hal::digital::ErrorType for Pin {
    type Error = Infallible;
}
impl OutputPin for Pin {
    fn set_low(&mut self) -> Result<(), Infallible> {
        Ok(())
    }
    fn set_high(&mut self) -> Result<(), Infallible> {
        Ok(())
    }
}

/// DIO0, ready at once or never.
struct Dio0 {
    fires: bool,
}
impl embedded_hal::digital::ErrorType for Dio0 {
    type Error = Infallible;
}
impl Wait for Dio0 {
    async fn wait_for_high(&mut self) -> Result<(), Infallible> {
        if self.fires {
            Ok(())
        } else {
            core::future::pending().await
        }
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

/// Every delay ends at once, so a deadline passes as soon as the pin is
/// the only thing left to wait on.
struct NoDelay;
impl DelayNs for NoDelay {
    async fn delay_ns(&mut self, _ns: u32) {}
}

fn phy(sf: u8) -> LoraPhy {
    LoraPhy {
        spreading_factor: sf,
        bandwidth: Bandwidth::Khz125,
        coding_rate: CodingRate::Cr4_5,
        preamble: 8,
        public_network: false,
    }
}

fn config(sf: u8) -> Config {
    Config {
        tx_power_dbm: 17,
        phy: phy(sf),
        frequency_hz: 437_400_000,
    }
}

fn radio(chip: &Chip, fires: bool, cfg: Config) -> Sx127x<Chip, Pin, Dio0, NoDelay> {
    Sx127x::new(
        chip.clone(),
        Pins {
            reset: Pin,
            dio0: Dio0 { fires },
        },
        NoDelay,
        cfg,
    )
}

#[test]
fn the_frequency_word_for_437_4_mhz() {
    assert_eq!(frequency_word(437_400_000), 0x6D_5999);
}

/// A chip after `init` at SF8.
fn initialised() -> Chip {
    let chip = Chip::default();
    block_on(radio(&chip, true, config(8)).init()).unwrap();
    chip
}

#[test]
fn init_writes_the_carrier_word() {
    let chip = initialised();
    let word = [
        chip.get(reg::FRF_MSB),
        chip.get(reg::FRF_MSB + 1),
        chip.get(reg::FRF_MSB + 2),
    ];
    assert_eq!(word, [0x6D, 0x59, 0x99]);
}

#[test]
fn init_selects_125_khz_cr_4_5_and_the_explicit_header() {
    assert_eq!(initialised().get(reg::MODEM_CONFIG1), 0x72);
}

#[test]
fn init_selects_the_spreading_factor_and_the_payload_crc() {
    assert_eq!(initialised().get(reg::MODEM_CONFIG2), 0x84);
}

#[test]
fn init_writes_the_private_sync_word() {
    assert_eq!(initialised().get(reg::SYNC_WORD), 0x12);
}

#[test]
fn init_writes_the_preamble_length() {
    let chip = initialised();
    assert_eq!(
        [chip.get(reg::PREAMBLE_MSB), chip.get(reg::PREAMBLE_MSB + 1)],
        [0, 8]
    );
}

#[test]
fn init_leaves_the_chip_in_lora_low_band_standby() {
    assert_eq!(initialised().get(reg::OP_MODE), 0x89);
}

#[test]
fn init_turns_automatic_if_off_in_the_detection_register() {
    assert_eq!(initialised().get(reg::DETECT_OPTIMIZE), 0x43);
}

#[test]
fn automatic_if_is_turned_off_before_the_intermediate_frequency_is_written() {
    let chip = initialised();
    let log = chip.log.borrow();
    let position = |address| log.iter().position(|w| w.0 == address).unwrap();
    assert!(position(reg::DETECT_OPTIMIZE) < position(reg::IF_FREQ1));
}

#[test]
fn init_writes_the_intermediate_frequency_by_hand() {
    let chip = initialised();
    assert_eq!(
        [chip.get(reg::IF_FREQ1), chip.get(reg::IF_FREQ1 + 1)],
        [0x40, 0x00]
    );
}

#[test]
fn exactly_525_mhz_is_still_the_low_band() {
    assert_eq!(op_mode_for(525_000_000, MODE_STANDBY), 0x89);
}

#[test]
fn above_525_mhz_the_high_band_offset_applies() {
    assert_eq!(rssi_offset(525_000_001), -157);
}

#[test]
fn at_525_mhz_the_low_band_offset_applies() {
    assert_eq!(rssi_offset(525_000_000), -164);
}

#[test]
fn sf12_turns_low_data_rate_optimization_on() {
    let chip = Chip::default();
    block_on(radio(&chip, true, config(12)).init()).unwrap();
    assert_eq!(chip.get(reg::MODEM_CONFIG3), 0x0C);
}

#[test]
fn a_carrier_above_the_low_band_leaves_the_low_band_bit_off() {
    let chip = Chip::default();
    let mut cfg = config(7);
    cfg.frequency_hz = 868_000_000;
    block_on(radio(&chip, true, cfg).init()).unwrap();
    assert_eq!(chip.get(reg::OP_MODE), 0x81);
}

#[test]
fn up_to_17_dbm_uses_the_normal_pa() {
    assert_eq!(power_registers(17), (0x8F, 0x84, 0x2B));
}

#[test]
fn the_lowest_power_is_2_dbm() {
    assert_eq!(power_registers(2), (0x80, 0x84, 0x2B));
}

#[test]
fn above_17_dbm_the_dac_and_a_higher_over_current_limit_are_on() {
    assert_eq!(power_registers(20), (0x8F, 0x87, 0x32));
}

#[test]
fn a_power_above_20_dbm_is_clamped_to_20() {
    assert_eq!(power_registers(30), power_registers(20));
}

#[test]
fn a_chip_that_does_not_report_its_version_fails_init() {
    let chip = Chip::default();
    chip.set(reg::VERSION, 0);
    assert_eq!(
        block_on(radio(&chip, true, config(7)).init()),
        Err(Error::NoChip)
    );
}

#[test]
fn a_chip_that_stays_in_fsk_fails_init() {
    let chip = Chip::default();
    chip.fsk_only.set(true);
    assert_eq!(
        block_on(radio(&chip, true, config(7)).init()),
        Err(Error::Chip)
    );
}

#[test]
fn init_enters_sleep_before_it_selects_lora() {
    let chip = initialised();
    let modes: Vec<Vec<u8>> = chip
        .log
        .borrow()
        .iter()
        .filter(|write| write.0 == reg::OP_MODE)
        .map(|write| write.1.clone())
        .collect();
    assert_eq!(modes[..2], [[MODE_SLEEP], [OP_LORA | MODE_SLEEP]]);
}

#[test]
fn sf6_is_refused_before_the_chip_is_touched() {
    let chip = Chip::default();
    assert_eq!(
        block_on(radio(&chip, true, config(6)).init()),
        Err(Error::Unsupported)
    );
    assert!(chip.log.borrow().is_empty());
}

#[test]
fn a_500_khz_bandwidth_is_refused_before_the_chip_is_touched() {
    let chip = Chip::default();
    let mut cfg = config(7);
    cfg.phy.bandwidth = Bandwidth::Khz500;
    assert_eq!(
        block_on(radio(&chip, true, cfg).init()),
        Err(Error::Unsupported)
    );
    assert!(chip.log.borrow().is_empty());
}

/// A chip that has sent `[1, 2, 3]`.
fn after_a_send() -> Chip {
    let chip = Chip::default();
    let mut radio = radio(&chip, true, config(7));
    block_on(radio.init()).unwrap();
    block_on(radio.send(&[1, 2, 3])).unwrap();
    chip
}

#[test]
fn a_send_loads_the_payload_into_the_fifo() {
    assert_eq!(after_a_send().last_write(reg::FIFO).unwrap(), [1, 2, 3]);
}

#[test]
fn a_send_sets_the_payload_length() {
    assert_eq!(after_a_send().get(reg::PAYLOAD_LENGTH), 3);
}

#[test]
fn a_send_maps_dio0_to_tx_done() {
    assert_eq!(after_a_send().get(reg::DIO_MAPPING1), DIO0_TX_DONE);
}

#[test]
fn a_send_unmasks_only_tx_done() {
    assert_eq!(after_a_send().get(reg::IRQ_MASK), !IRQ_TX_DONE);
}

#[test]
fn a_send_goes_standby_then_tx_then_standby() {
    let modes: Vec<u8> = after_a_send()
        .log
        .borrow()
        .iter()
        .filter(|w| w.0 == reg::OP_MODE)
        .map(|w| w.1[0])
        .collect();
    assert_eq!(&modes[modes.len() - 3..], [0x89, 0x8B, 0x89]);
}

#[test]
fn a_send_the_chip_never_finishes_fails_instead_of_waiting_forever() {
    let chip = Chip::default();
    let mut radio = radio(&chip, false, config(7));
    block_on(radio.init()).unwrap();
    assert_eq!(block_on(radio.send(&[1])), Err(Error::Chip));
    assert_eq!(chip.get(reg::OP_MODE), 0x89, "back in standby");
}

#[test]
fn a_send_dio0_signals_without_tx_done_fails() {
    let chip = Chip::default();
    let mut radio = radio(&chip, true, config(7));
    block_on(radio.init()).unwrap();
    chip.no_tx_done.set(true);
    assert_eq!(block_on(radio.send(&[1])), Err(Error::Chip));
}

#[test]
fn a_send_whose_irq_read_fails_still_stands_the_chip_by() {
    let chip = Chip::default();
    let mut radio = radio(&chip, true, config(7));
    block_on(radio.init()).unwrap();
    chip.failing_read.set(Some(reg::IRQ_FLAGS));
    assert_eq!(block_on(radio.send(&[1])), Err(Error::Spi));
    assert_eq!(chip.get(reg::OP_MODE), 0x89, "back in standby");
}

/// A chip that has started receiving.
fn receiving() -> Chip {
    let chip = Chip::default();
    let mut radio = radio(&chip, true, config(7));
    block_on(radio.init()).unwrap();
    block_on(radio.start_rx()).unwrap();
    chip
}

#[test]
fn start_rx_unmasks_rx_done_and_crc_error() {
    assert_eq!(receiving().get(reg::IRQ_MASK), !(IRQ_RX_DONE | IRQ_CRC_ERR));
}

#[test]
fn start_rx_maps_dio0_to_rx_done() {
    assert_eq!(receiving().get(reg::DIO_MAPPING1), DIO0_RX_DONE);
}

#[test]
fn start_rx_goes_continuous() {
    assert_eq!(receiving().get(reg::OP_MODE), 0x8D);
}

/// A chip holding one packet of `[9, 8, 7]`, read back at `snr` (the raw
/// register).
fn received(snr: u8) -> (RxMeta, [u8; 8]) {
    let chip = Chip::default();
    let mut radio = radio(&chip, true, config(7));
    block_on(radio.init()).unwrap();
    chip.set(reg::IRQ_FLAGS, IRQ_RX_DONE);
    chip.set(reg::RX_BYTES, 3);
    chip.set(reg::PACKET_RSSI, 100);
    chip.set(reg::PACKET_SNR, snr);
    *chip.rx.borrow_mut() = std::vec![9, 8, 7];
    let mut buf = [0_u8; 8];
    let meta = block_on(radio.read_packet(&mut buf)).unwrap().unwrap();
    (meta, buf)
}

#[test]
fn a_received_packet_comes_back_with_its_payload() {
    let (meta, buf) = received(20);
    assert_eq!(&buf[..meta.len], [9, 8, 7]);
}

#[test]
fn a_received_packet_flags_are_cleared() {
    let chip = Chip::default();
    let mut radio = radio(&chip, true, config(7));
    block_on(radio.init()).unwrap();
    chip.set(reg::IRQ_FLAGS, IRQ_RX_DONE);
    let mut buf = [0_u8; 8];
    block_on(radio.read_packet(&mut buf)).unwrap();
    assert_eq!(chip.get(reg::IRQ_FLAGS), 0);
}

#[test]
fn the_rssi_adds_a_sixteenth_of_the_register_to_the_offset() {
    // -164 + 100 + 6, and a positive SNR changes nothing.
    assert_eq!(received(20).0.rssi_dbm, -58);
}

#[test]
fn a_negative_snr_is_added_to_the_rssi() {
    // Raw -20 is -5 dB: -164 + 100 + 6 - 5.
    assert_eq!(received(0xEC).0.rssi_dbm, -63);
}

#[test]
fn the_snr_is_rounded_to_the_nearest_db() {
    // 6 quarters is 1.5 dB, and rounds up; -6 is -1.5 dB, and rounds up
    // to -1, as Semtech's driver does.
    assert_eq!((snr_db(6), snr_db(0xFA)), (2, -1));
}

#[test]
fn a_crc_error_is_not_a_packet() {
    let chip = Chip::default();
    let mut radio = radio(&chip, true, config(7));
    block_on(radio.init()).unwrap();
    chip.set(reg::IRQ_FLAGS, IRQ_RX_DONE | IRQ_CRC_ERR);
    let mut buf = [0_u8; 8];
    assert_eq!(block_on(radio.read_packet(&mut buf)), Ok(None));
}

#[test]
fn a_new_spreading_factor_is_written_to_modem_config_2() {
    let chip = initialised();
    let mut radio = radio(&chip, true, config(8));
    block_on(radio.set_spreading_factor(7)).unwrap();
    assert_eq!(chip.get(reg::MODEM_CONFIG2), 0x74);
}

#[test]
fn a_spreading_factor_the_chip_cannot_do_is_refused_and_writes_nothing() {
    let chip = initialised();
    let mut radio = radio(&chip, true, config(8));
    assert_eq!(
        block_on(radio.set_spreading_factor(6)),
        Err(Error::Unsupported)
    );
    assert_eq!(chip.get(reg::MODEM_CONFIG2), 0x84);
}

#[test]
fn a_retune_writes_the_new_carrier() {
    let chip = Chip::default();
    let mut radio = radio(&chip, true, config(7));
    block_on(radio.init()).unwrap();
    block_on(radio.set_frequency(440_000_000)).unwrap();
    let want = frequency_word(440_000_000).to_be_bytes();
    assert_eq!(chip.last_write(reg::FRF_MSB).unwrap(), want[1..]);
}

#[test]
fn start_cw_enters_fsk_continuous_tx_with_zero_deviation() {
    let chip = Chip::default();
    let mut radio = radio(&chip, true, config(8));
    block_on(radio.init()).unwrap();
    chip.set(reg::FDEV_MSB, 0x12);
    chip.set(reg::FDEV_LSB, 0x34);
    chip.set(reg::PACKET_CONFIG2, 0x45);
    chip.log.borrow_mut().clear();

    block_on(radio.start_cw()).unwrap();

    let modes: Vec<u8> = chip
        .log
        .borrow()
        .iter()
        .filter(|w| w.0 == reg::OP_MODE)
        .map(|w| w.1[0])
        .collect();
    assert_eq!(modes, [0x88, 0x08, 0x09, 0x0B]);
    assert_eq!(chip.get(reg::FDEV_MSB), 0);
    assert_eq!(chip.get(reg::FDEV_LSB), 0);
    assert_eq!(chip.get(reg::PACKET_CONFIG2), 0x05);
}

#[test]
fn start_cw_above_low_band_leaves_low_band_bit_clear() {
    let chip = Chip::default();
    let mut cfg = config(8);
    cfg.frequency_hz = 868_000_000;
    let mut radio = radio(&chip, true, cfg);
    block_on(radio.init()).unwrap();
    block_on(radio.start_cw()).unwrap();
    assert_eq!(chip.get(reg::OP_MODE), MODE_TX);
}

/// The PA registers after a continuous wave on the v1 module (20 dBm).
fn after_a_v1_cw() -> (Chip, Sx127x<Chip, Pin, Dio0, NoDelay>) {
    let chip = Chip::default();
    let mut radio = radio(&chip, true, crate::hope_rf::config(phy(8), 437_400_000));
    block_on(radio.init()).unwrap();
    block_on(radio.start_cw()).unwrap();
    (chip, radio)
}

fn pa_registers(chip: &Chip) -> (u8, u8, u8) {
    (
        chip.get(reg::PA_CONFIG),
        chip.get(reg::PA_DAC),
        chip.get(reg::OCP),
    )
}

#[test]
fn a_continuous_wave_on_the_v1_runs_at_17_dbm() {
    let (chip, _radio) = after_a_v1_cw();
    assert_eq!(pa_registers(&chip), power_registers(17));
}

#[test]
fn stop_cw_restores_the_configured_20_dbm() {
    let (chip, mut radio) = after_a_v1_cw();
    block_on(radio.stop_cw()).unwrap();
    assert_eq!(pa_registers(&chip), power_registers(20));
}

#[test]
fn stop_cw_restores_lora_mode_and_current_link_settings() {
    let chip = Chip::default();
    let mut radio = radio(&chip, true, config(8));
    block_on(radio.init()).unwrap();
    block_on(radio.set_frequency(440_000_000)).unwrap();
    block_on(radio.set_spreading_factor(7)).unwrap();
    block_on(radio.start_cw()).unwrap();
    chip.log.borrow_mut().clear();

    block_on(radio.stop_cw()).unwrap();

    assert_eq!(chip.get(reg::OP_MODE), 0x89);
    assert_eq!(chip.get(reg::DETECT_OPTIMIZE), DETECT_OPTIMIZE_SF7_12);
    assert_eq!(
        [chip.get(reg::IF_FREQ1), chip.get(reg::IF_FREQ1 + 1)],
        IF_FREQ
    );
    let want = frequency_word(440_000_000).to_be_bytes();
    assert_eq!(
        [
            chip.get(reg::FRF_MSB),
            chip.get(reg::FRF_MSB + 1),
            chip.get(reg::FRF_MSB + 2)
        ],
        want[1..]
    );
    assert_eq!(chip.get(reg::MODEM_CONFIG2), 0x74);
    let log = chip.log.borrow();
    let pos = |address| log.iter().position(|w| w.0 == address).unwrap();
    assert!(pos(reg::DETECT_OPTIMIZE) < pos(reg::IF_FREQ1));
}

#[test]
fn start_rx_and_send_restore_lora_mode_after_fsk_cw_without_stop_cw() {
    let chip = Chip::default();
    let mut radio = radio(&chip, true, config(8));
    block_on(radio.init()).unwrap();
    block_on(radio.start_cw()).unwrap();
    assert_eq!(chip.get(reg::OP_MODE) & OP_LORA, 0);
    chip.log.borrow_mut().clear();

    block_on(radio.start_rx()).unwrap();

    let modes: Vec<u8> = chip
        .log
        .borrow()
        .iter()
        .filter(|w| w.0 == reg::OP_MODE)
        .map(|w| w.1[0])
        .collect();
    assert_eq!(modes[..3], [MODE_SLEEP, OP_LORA | MODE_SLEEP, 0x89]);
    assert_eq!(chip.get(reg::OP_MODE), 0x8D);

    // Repeat with send() directly recovering from FSK CW.
    block_on(radio.start_cw()).unwrap();
    assert_eq!(chip.get(reg::OP_MODE) & OP_LORA, 0);
    chip.set(reg::IRQ_FLAGS, IRQ_TX_DONE);
    chip.log.borrow_mut().clear();

    block_on(radio.send(&[1, 2, 3])).unwrap();

    let modes: Vec<u8> = chip
        .log
        .borrow()
        .iter()
        .filter(|w| w.0 == reg::OP_MODE)
        .map(|w| w.1[0])
        .collect();
    assert_eq!(modes[..3], [MODE_SLEEP, OP_LORA | MODE_SLEEP, 0x89]);
    assert_eq!(chip.get(reg::OP_MODE) & OP_LORA, OP_LORA);
}

#[test]
fn a_packet_carries_the_frequency_error_estimate() {
    let chip = Chip::default();
    let mut radio = radio(&chip, true, config(7));
    block_on(radio.init()).unwrap();
    chip.set(reg::IRQ_FLAGS, IRQ_RX_DONE);
    chip.set(reg::RX_BYTES, 1);
    // Raw -7630 at 125 kHz: -7630 * 2^24 / 32 MHz * 125 / 500 = -1000 Hz.
    chip.set(reg::FEI_MSB, 0x0F);
    chip.set(reg::FEI_MID, 0xE2);
    chip.set(reg::FEI_LSB, 0x32);
    *chip.rx.borrow_mut() = std::vec![9];
    let mut buf = [0_u8; 8];
    let meta = block_on(radio.read_packet(&mut buf)).unwrap().unwrap();
    assert_eq!(meta.freq_error_hz, -1000);
}
