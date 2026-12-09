//! A thin driver for the SX1276 in LoRa mode (the HopeRF module on the v1).
//!
//! It follows the shape of the SX126x driver: `irq` waits for one pin (DIO0,
//! mapped to RX done or TX done) and nothing else, so the task can cancel it,
//! and a send waits for the chip against a deadline. The chip has no BUSY pin:
//! every command is a register write, so there is nothing to wait on between
//! them.
//!
//! Not run on hardware yet: the register values come from the datasheet and
//! Semtech's reference driver, and the tests pin the bytes.

use crate::{Bandwidth, ErrorKind, LoraPhy, Radio, RadioErrorKind, RxMeta};
use embassy_futures::select::{Either, select};
use embedded_hal::digital::OutputPin;
use embedded_hal::spi::Operation;
use embedded_hal_async::delay::DelayNs;
use embedded_hal_async::digital::Wait;
use embedded_hal_async::spi::SpiDevice;

/// The chip's crystal, in hertz.
const XTAL_HZ: u64 = 32_000_000;
/// The chip answers this in `RegVersion`.
const VERSION: u8 = 0x12;
/// How long a send may wait for TX done, in milliseconds: over the airtime of
/// a 255-byte frame at the slowest PHY the driver accepts (about 14 s at SF12,
/// 125 kHz, CR 4/8). The radio task's own timeout is shorter.
const TX_TIMEOUT_MS: u32 = 20_000;
/// `RegDetectOptimize` for SF7 to SF12 with automatic IF off (errata 2.3):
/// the reset value 0xC3 without bit 7.
const DETECT_OPTIMIZE_SF7_12: u8 = 0x43;
/// `RegIfFreq1` and `RegIfFreq2` for 125 and 250 kHz with automatic IF off.
const IF_FREQ: [u8; 2] = [0x40, 0x00];
/// Up to this frequency (Semtech's mid-band threshold, itself included) the
/// chip uses its low-frequency port.
const LOW_BAND_LIMIT_HZ: u32 = 525_000_000;

mod reg {
    pub(super) const FIFO: u8 = 0x00;
    pub(super) const OP_MODE: u8 = 0x01;
    pub(super) const FDEV_MSB: u8 = 0x04;
    pub(super) const FDEV_LSB: u8 = 0x05;
    pub(super) const FRF_MSB: u8 = 0x06;
    pub(super) const PA_CONFIG: u8 = 0x09;
    pub(super) const OCP: u8 = 0x0B;
    pub(super) const FIFO_ADDR_PTR: u8 = 0x0D;
    pub(super) const FIFO_TX_BASE: u8 = 0x0E;
    pub(super) const FIFO_RX_BASE: u8 = 0x0F;
    pub(super) const FIFO_RX_CURRENT: u8 = 0x10;
    pub(super) const IRQ_MASK: u8 = 0x11;
    pub(super) const IRQ_FLAGS: u8 = 0x12;
    pub(super) const RX_BYTES: u8 = 0x13;
    pub(super) const PACKET_SNR: u8 = 0x19;
    pub(super) const PACKET_RSSI: u8 = 0x1A;
    pub(super) const MODEM_CONFIG1: u8 = 0x1D;
    pub(super) const MODEM_CONFIG2: u8 = 0x1E;
    pub(super) const SYMB_TIMEOUT_LSB: u8 = 0x1F;
    pub(super) const PREAMBLE_MSB: u8 = 0x20;
    pub(super) const PAYLOAD_LENGTH: u8 = 0x22;
    pub(super) const MAX_PAYLOAD_LENGTH: u8 = 0x23;
    pub(super) const MODEM_CONFIG3: u8 = 0x26;
    pub(super) const IF_FREQ1: u8 = 0x2F;
    pub(super) const DETECT_OPTIMIZE: u8 = 0x31;
    /// Same address as `DETECT_OPTIMIZE`; selects packet vs continuous mode in FSK.
    pub(super) const PACKET_CONFIG2: u8 = 0x31;
    pub(super) const DETECTION_THRESHOLD: u8 = 0x37;
    pub(super) const SYNC_WORD: u8 = 0x39;
    pub(super) const DIO_MAPPING1: u8 = 0x40;
    pub(super) const VERSION: u8 = 0x42;
    pub(super) const PA_DAC: u8 = 0x4D;
}

/// `RegOpMode`: LoRa mode (settable only from sleep) and the low-frequency
/// port bit.
const OP_LORA: u8 = 0x80;
const OP_LOW_BAND: u8 = 0x08;
const MODE_SLEEP: u8 = 0;
const MODE_STANDBY: u8 = 1;
const MODE_TX: u8 = 3;
const MODE_RX_CONTINUOUS: u8 = 5;

const IRQ_TX_DONE: u8 = 0x08;
const IRQ_CRC_ERR: u8 = 0x20;
const IRQ_RX_DONE: u8 = 0x40;
/// DIO0 mapping: RX done, or TX done.
const DIO0_RX_DONE: u8 = 0x00;
const DIO0_TX_DONE: u8 = 0x40;

/// Why a driver call failed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// The SPI transfer failed.
    Spi,
    /// A pin failed.
    Pin,
    /// `RegVersion` did not read 0x12: no SX1276 is answering.
    NoChip,
    /// The chip reported no TX done within the deadline, or did not enter LoRa
    /// mode.
    Chip,
    /// The PHY is one the driver does not run: SF below 7 (needs implicit
    /// header) or 500 kHz (needs the band-specific errata).
    Unsupported,
}

impl ErrorKind for Error {
    fn kind(&self) -> RadioErrorKind {
        match self {
            Self::Spi => RadioErrorKind::Spi,
            Self::Pin => RadioErrorKind::Pin,
            Self::NoChip | Self::Chip => RadioErrorKind::Chip,
            Self::Unsupported => RadioErrorKind::Unsupported,
        }
    }
}

/// The bandwidth field of `RegModemConfig1`.
const fn bandwidth_code(bandwidth: Bandwidth) -> Option<u8> {
    match bandwidth {
        Bandwidth::Khz125 => Some(7),
        Bandwidth::Khz250 => Some(8),
        Bandwidth::Khz500 => None,
    }
}

/// The sync word register: the public LoRaWAN word or the private network's.
/// The SX126x's 0x1424 is the same private network.
const fn sync_word(phy: LoraPhy) -> u8 {
    if phy.public_network { 0x34 } else { 0x12 }
}

/// `RegOpMode` for FSK `mode` on the carrier `hz` (LoRa bit clear).
const fn fsk_op_mode_for(hz: u32, mode: u8) -> u8 {
    let band = if hz <= LOW_BAND_LIMIT_HZ {
        OP_LOW_BAND
    } else {
        0
    };
    band | mode
}

/// `RegOpMode` for LoRa `mode` on the carrier `hz`.
const fn op_mode_for(hz: u32, mode: u8) -> u8 {
    OP_LORA | fsk_op_mode_for(hz, mode)
}

/// The offset of the RSSI registers: the two ports differ.
const fn rssi_offset(hz: u32) -> i16 {
    if hz <= LOW_BAND_LIMIT_HZ { -164 } else { -157 }
}

/// The SNR in dB, rounded to the nearest integer as Semtech's driver (and so
/// Zephyr) does, from the register's quarter-dB steps.
fn snr_db(raw: u8) -> i8 {
    let quarters = i16::from(i8::from_be_bytes([raw]));
    i8::try_from(quarters.saturating_add(2).div_euclid(4)).unwrap_or(0)
}

/// The packet RSSI in dBm from the register, as Semtech's driver computes it:
/// the port's offset, the register and its 1/16 (the register's slope is
/// 16/15), and a negative SNR, which buries the signal under the noise floor,
/// added in.
fn rssi_dbm(raw: u8, snr_db: i8, hz: u32) -> i16 {
    let raw = i16::from(raw);
    let level = rssi_offset(hz)
        .saturating_add(raw)
        .saturating_add(raw.div_euclid(16));
    level.saturating_add(i16::from(snr_db.min(0)))
}

/// The 24-bit carrier register value for `hz`.
#[must_use]
pub fn frequency_word(hz: u32) -> u32 {
    let word = u64::from(hz).saturating_mul(1 << 19) / XTAL_HZ;
    u32::try_from(word).unwrap_or(u32::MAX).min(0x00FF_FFFF)
}

/// `RegPaConfig`, `RegPaDac` and `RegOcp` for `dbm` on the PA_BOOST pin: 2 to
/// 17 dBm on the normal PA, 18 to 20 dBm with the high-power DAC.
fn power_registers(dbm: i8) -> (u8, u8, u8) {
    let dbm = dbm.clamp(2, 20);
    if dbm > 17 {
        // OutputPower is dbm - 5 (13 to 15); the DAC and a 150 mA
        // over-current limit go with the high power.
        let power = u8::try_from(dbm.saturating_sub(5)).unwrap_or(0);
        (0x80 | power, 0x87, 0x32)
    } else {
        let power = u8::try_from(dbm.saturating_sub(2)).unwrap_or(0);
        (0x80 | power, 0x84, 0x2B)
    }
}

/// How the board wires the chip and what PHY it uses.
#[derive(Clone, Copy, Debug)]
pub struct Config {
    /// Transmit power in dBm on PA_BOOST, 2 to 20.
    pub tx_power_dbm: i8,
    /// The link's LoRa settings; the driver turns them into register codes.
    pub phy: LoraPhy,
    /// Carrier frequency in hertz.
    pub frequency_hz: u32,
}

/// The control pins of the chip.
pub struct Pins<RESET, DIO0> {
    /// Active-low reset.
    pub reset: RESET,
    /// RX done or TX done, by the DIO mapping.
    pub dio0: DIO0,
}

/// The driver.
pub struct Sx127x<SPI, RESET, DIO0, DELAY> {
    spi: SPI,
    reset: RESET,
    dio0: DIO0,
    delay: DELAY,
    config: Config,
}

impl<SPI, RESET, DIO0, DELAY> Sx127x<SPI, RESET, DIO0, DELAY>
where
    SPI: SpiDevice<u8>,
    RESET: OutputPin,
    DIO0: Wait,
    DELAY: DelayNs,
{
    /// Wraps the pins. Nothing is sent until [`Radio::init`].
    pub fn new(spi: SPI, pins: Pins<RESET, DIO0>, delay: DELAY, config: Config) -> Self {
        let Pins { reset, dio0 } = pins;
        Self {
            spi,
            reset,
            dio0,
            delay,
            config,
        }
    }

    /// `RegOpMode` for `mode`, with LoRa on and the port the carrier needs.
    fn op_mode(&self, mode: u8) -> u8 {
        op_mode_for(self.config.frequency_hz, mode)
    }

    async fn write(&mut self, address: u8, data: &[u8]) -> Result<(), Error> {
        self.spi
            .transaction(&mut [Operation::Write(&[address | 0x80]), Operation::Write(data)])
            .await
            .map_err(|_| Error::Spi)
    }

    async fn write_byte(&mut self, address: u8, value: u8) -> Result<(), Error> {
        self.write(address, &[value]).await
    }

    async fn read_byte(&mut self, address: u8) -> Result<u8, Error> {
        let mut frame = [address & 0x7F, 0];
        self.spi
            .transfer_in_place(&mut frame)
            .await
            .map_err(|_| Error::Spi)?;
        let [_, value] = frame;
        Ok(value)
    }

    async fn set_mode(&mut self, mode: u8) -> Result<(), Error> {
        let value = self.op_mode(mode);
        self.write_byte(reg::OP_MODE, value).await
    }

    async fn set_carrier(&mut self, hz: u32) -> Result<(), Error> {
        let [_, a, b, c] = frequency_word(hz).to_be_bytes();
        self.write(reg::FRF_MSB, &[a, b, c]).await
    }

    /// Clears the flags (writing a one clears it) and unmasks only `wanted`.
    async fn arm_irq(&mut self, wanted: u8, dio0: u8) -> Result<(), Error> {
        self.write_byte(reg::IRQ_MASK, !wanted).await?;
        self.write_byte(reg::DIO_MAPPING1, dio0).await?;
        self.write_byte(reg::IRQ_FLAGS, 0xFF).await
    }

    /// Resets the chip and configures it for the PHY, left in standby.
    async fn reset_and_configure(&mut self) -> Result<(), Error> {
        let phy = self.config.phy;
        if bandwidth_code(phy.bandwidth).is_none() || !(7..=12).contains(&phy.spreading_factor) {
            return Err(Error::Unsupported);
        }
        self.reset.set_low().map_err(|_| Error::Pin)?;
        self.delay.delay_ms(1).await;
        self.reset.set_high().map_err(|_| Error::Pin)?;
        self.delay.delay_ms(10).await;
        if self.read_byte(reg::VERSION).await? != VERSION {
            return Err(Error::NoChip);
        }
        self.configure_lora().await
    }

    /// Enters LoRa mode from sleep and writes the carrier, power, PHY and
    /// errata registers, leaving the chip in LoRa standby.
    async fn configure_lora(&mut self) -> Result<(), Error> {
        let phy = self.config.phy;
        let bandwidth = bandwidth_code(phy.bandwidth).ok_or(Error::Unsupported)?;
        if phy.spreading_factor < 7 || phy.spreading_factor > 12 {
            return Err(Error::Unsupported);
        }
        // LoRa mode can only be selected from sleep, and the chip comes out
        // of reset (or FSK CW) in FSK mode: sleep first, then LoRa, then read
        // it back, since a chip that stayed in FSK would take every write that
        // follows.
        self.write_byte(reg::OP_MODE, MODE_SLEEP).await?;
        self.write_byte(reg::OP_MODE, OP_LORA | MODE_SLEEP).await?;
        if self.read_byte(reg::OP_MODE).await? & OP_LORA == 0 {
            return Err(Error::Chip);
        }
        self.set_mode(MODE_STANDBY).await?;
        let hz = self.config.frequency_hz;
        self.set_carrier(hz).await?;
        let (pa_config, pa_dac, ocp) = power_registers(self.config.tx_power_dbm);
        self.write_byte(reg::PA_CONFIG, pa_config).await?;
        self.write_byte(reg::PA_DAC, pa_dac).await?;
        self.write_byte(reg::OCP, ocp).await?;
        // Explicit header.
        let modem1 = (bandwidth << 4) | (phy.coding_rate.code() << 1);
        self.write_byte(reg::MODEM_CONFIG1, modem1).await?;
        // Payload CRC on, and the top two bits of the symbol timeout (the
        // receiver runs continuously, so the timeout is never used).
        self.write_byte(reg::MODEM_CONFIG2, modem_config2(phy))
            .await?;
        self.write_byte(reg::SYMB_TIMEOUT_LSB, 0x64).await?;
        // The AGC follows the LNA.
        self.write_byte(reg::MODEM_CONFIG3, modem_config3(phy))
            .await?;
        let [hi, lo] = phy.preamble.to_be_bytes();
        self.write(reg::PREAMBLE_MSB, &[hi, lo]).await?;
        // The workaround for the spurious reception of errata 2.3: automatic
        // IF off first (while it is on, it overwrites the two registers
        // below), then the intermediate frequency written by hand. This also
        // holds the detection setting for SF7 to SF12.
        self.write_byte(reg::DETECT_OPTIMIZE, DETECT_OPTIMIZE_SF7_12)
            .await?;
        self.write(reg::IF_FREQ1, &IF_FREQ).await?;
        self.write_byte(reg::DETECTION_THRESHOLD, 0x0A).await?;
        self.write_byte(reg::SYNC_WORD, sync_word(phy)).await?;
        self.write_byte(reg::MAX_PAYLOAD_LENGTH, 0xFF).await?;
        self.write_byte(reg::FIFO_TX_BASE, 0).await?;
        self.write_byte(reg::FIFO_RX_BASE, 0).await
    }
}

/// `RegModemConfig2`: the spreading factor, and the payload CRC on with the
/// top two bits of the symbol timeout (the receiver runs continuously, so the
/// timeout is never used).
const fn modem_config2(phy: LoraPhy) -> u8 {
    (phy.spreading_factor << 4) | 0x04
}

/// `RegModemConfig3`: low data rate optimization, and the AGC following the LNA.
fn modem_config3(phy: LoraPhy) -> u8 {
    (u8::from(phy.low_data_rate_optimize()) << 3) | 0x04
}

impl<SPI, RESET, DIO0, DELAY> Radio for Sx127x<SPI, RESET, DIO0, DELAY>
where
    SPI: SpiDevice<u8>,
    RESET: OutputPin,
    DIO0: Wait,
    DELAY: DelayNs,
{
    type Error = Error;

    async fn init(&mut self) -> Result<(), Error> {
        self.reset_and_configure().await
    }

    async fn send(&mut self, payload: &[u8]) -> Result<(), Error> {
        let length = u8::try_from(payload.len()).map_err(|_| Error::Spi)?;
        self.set_mode(MODE_STANDBY).await?;
        self.write_byte(reg::FIFO_ADDR_PTR, 0).await?;
        self.write(reg::FIFO, payload).await?;
        self.write_byte(reg::PAYLOAD_LENGTH, length).await?;
        self.arm_irq(IRQ_TX_DONE, DIO0_TX_DONE).await?;
        self.set_mode(MODE_TX).await?;
        let done = select(
            self.dio0.wait_for_high(),
            self.delay.delay_ms(TX_TIMEOUT_MS),
        )
        .await;
        let flags = self.read_byte(reg::IRQ_FLAGS).await?;
        self.write_byte(reg::IRQ_FLAGS, 0xFF).await?;
        self.set_mode(MODE_STANDBY).await?;
        match done {
            Either::First(Ok(())) if flags & IRQ_TX_DONE != 0 => Ok(()),
            Either::First(Err(_)) => Err(Error::Pin),
            Either::First(Ok(())) | Either::Second(()) => Err(Error::Chip),
        }
    }

    async fn set_frequency(&mut self, hz: u32) -> Result<(), Error> {
        // Recorded first: the port bit in the mode register and the RSSI
        // offset follow it. If a write below fails the chip may or may not be
        // on it: the caller retunes.
        self.config.frequency_hz = hz;
        self.set_mode(MODE_STANDBY).await?;
        self.set_carrier(hz).await
    }

    async fn set_spreading_factor(&mut self, sf: u8) -> Result<(), Error> {
        if !(7..=12).contains(&sf) {
            return Err(Error::Unsupported);
        }
        // Recorded first: if a write below fails the chip may or may not use
        // it, and the caller sets one it knows.
        self.config.phy.spreading_factor = sf;
        let phy = self.config.phy;
        self.set_mode(MODE_STANDBY).await?;
        self.write_byte(reg::MODEM_CONFIG2, modem_config2(phy))
            .await?;
        self.write_byte(reg::MODEM_CONFIG3, modem_config3(phy))
            .await
    }

    async fn start_rx(&mut self) -> Result<(), Error> {
        self.set_mode(MODE_STANDBY).await?;
        self.write_byte(reg::FIFO_ADDR_PTR, 0).await?;
        self.arm_irq(IRQ_RX_DONE | IRQ_CRC_ERR, DIO0_RX_DONE)
            .await?;
        self.set_mode(MODE_RX_CONTINUOUS).await
    }

    async fn irq(&mut self) -> Result<(), Error> {
        self.dio0.wait_for_high().await.map_err(|_| Error::Pin)
    }

    async fn read_packet(&mut self, buf: &mut [u8]) -> Result<Option<RxMeta>, Error> {
        let flags = self.read_byte(reg::IRQ_FLAGS).await?;
        self.write_byte(reg::IRQ_FLAGS, 0xFF).await?;
        if flags & IRQ_RX_DONE == 0 || flags & IRQ_CRC_ERR != 0 {
            return Ok(None);
        }
        let len = usize::from(self.read_byte(reg::RX_BYTES).await?);
        let start = self.read_byte(reg::FIFO_RX_CURRENT).await?;
        let rssi = self.read_byte(reg::PACKET_RSSI).await?;
        let snr_db = snr_db(self.read_byte(reg::PACKET_SNR).await?);
        self.write_byte(reg::FIFO_ADDR_PTR, start).await?;
        // The packet is read straight into the caller's buffer.
        let dst = buf.get_mut(..len).ok_or(Error::Spi)?;
        self.spi
            .transaction(&mut [Operation::Write(&[reg::FIFO & 0x7F]), Operation::Read(dst)])
            .await
            .map_err(|_| Error::Spi)?;
        Ok(Some(RxMeta {
            len,
            rssi_dbm: rssi_dbm(rssi, snr_db, self.config.frequency_hz),
            snr_db,
        }))
    }

    async fn start_cw(&mut self) -> Result<(), Error> {
        let hz = self.config.frequency_hz;
        // Switching out of LoRa mode is only allowed from sleep.
        self.set_mode(MODE_SLEEP).await?;
        self.write_byte(reg::OP_MODE, fsk_op_mode_for(hz, MODE_SLEEP))
            .await?;
        self.write_byte(reg::OP_MODE, fsk_op_mode_for(hz, MODE_STANDBY))
            .await?;
        // Zero frequency deviation + continuous mode (DataMode bit 6 cleared)
        // transmits an unmodulated carrier.
        self.write_byte(reg::FDEV_MSB, 0).await?;
        self.write_byte(reg::FDEV_LSB, 0).await?;
        let packet_config2 = self.read_byte(reg::PACKET_CONFIG2).await?;
        self.write_byte(reg::PACKET_CONFIG2, packet_config2 & !0x40)
            .await?;
        self.write_byte(reg::OP_MODE, fsk_op_mode_for(hz, MODE_TX))
            .await
    }

    async fn stop_cw(&mut self) -> Result<(), Error> {
        self.configure_lora().await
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
                if address == reg::OP_MODE && bytes[1] & 7 == MODE_TX {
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
        type Error = Infallible;
    }

    impl SpiDevice<u8> for Chip {
        async fn transaction(
            &mut self,
            operations: &mut [Operation<'_, u8>],
        ) -> Result<(), Infallible> {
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
}
