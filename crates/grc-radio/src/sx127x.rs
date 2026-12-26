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

use crate::{Bandwidth, ErrorKind, LoraPhy, Radio, RadioErrorKind, RxMeta, freq_error_raw};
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
/// The most a continuous wave may use on PA_BOOST: PA_HP runs continuously
/// up to +17 dBm, while +20 dBm is limited to 1 % duty (DS_SX1276 Rev 7
/// §5.4.2 p.83, §5.4.3 Table 35 p.84), and a carrier is 100 %.
const CW_MAX_DBM: i8 = 17;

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
    pub(super) const FEI_MSB: u8 = 0x28;
    pub(super) const FEI_MID: u8 = 0x29;
    pub(super) const FEI_LSB: u8 = 0x2A;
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

/// The LoRa frequency error in Hz from the FEI registers, by the datasheet's
/// formula `FreqError * 2^24 / Fxtal * BW / 500 kHz` with a 32 MHz crystal.
fn freq_error_hz(fei: [u8; 3], bandwidth: Bandwidth) -> i32 {
    let hz = i64::from(freq_error_raw(fei)) * (1 << 24) * i64::from(bandwidth.hz())
        / (32_000_000 * 500_000);
    i32::try_from(hz).unwrap_or(0)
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
    /// True after `start_cw` leaves LoRa mode until `configure_lora` succeeds.
    in_fsk_cw: bool,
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
            in_fsk_cw: false,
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

    /// Writes the PA registers for `dbm`. They are common to the LoRa and FSK
    /// modes (Table 41, p.90-91), so they hold across a switch between them.
    async fn set_power(&mut self, dbm: i8) -> Result<(), Error> {
        let (pa_config, pa_dac, ocp) = power_registers(dbm);
        self.write_byte(reg::PA_CONFIG, pa_config).await?;
        self.write_byte(reg::PA_DAC, pa_dac).await?;
        self.write_byte(reg::OCP, ocp).await
    }

    /// Keys the loaded frame and waits for TX done or the deadline.
    async fn transmit(&mut self) -> Result<(), Error> {
        self.set_mode(MODE_TX).await?;
        let done = select(
            self.dio0.wait_for_high(),
            self.delay.delay_ms(TX_TIMEOUT_MS),
        )
        .await;
        let flags = self.read_byte(reg::IRQ_FLAGS).await?;
        self.write_byte(reg::IRQ_FLAGS, 0xFF).await?;
        match done {
            Either::First(Ok(())) if flags & IRQ_TX_DONE != 0 => Ok(()),
            Either::First(Err(_)) => Err(Error::Pin),
            Either::First(Ok(())) | Either::Second(()) => Err(Error::Chip),
        }
    }

    /// Clears the flags (writing a one clears it) and unmasks only `wanted`.
    async fn arm_irq(&mut self, wanted: u8, dio0: u8) -> Result<(), Error> {
        self.write_byte(reg::IRQ_MASK, !wanted).await?;
        self.write_byte(reg::DIO_MAPPING1, dio0).await?;
        self.write_byte(reg::IRQ_FLAGS, 0xFF).await
    }

    fn validate_phy(phy: LoraPhy) -> Result<u8, Error> {
        let bandwidth = bandwidth_code(phy.bandwidth).ok_or(Error::Unsupported)?;
        if !(7..=12).contains(&phy.spreading_factor) {
            return Err(Error::Unsupported);
        }
        Ok(bandwidth)
    }

    async fn ensure_lora(&mut self) -> Result<(), Error> {
        if self.in_fsk_cw {
            self.configure_lora().await?;
        }
        Ok(())
    }

    /// Resets the chip and configures it for the PHY, left in standby.
    async fn reset_and_configure(&mut self) -> Result<(), Error> {
        let _bandwidth = Self::validate_phy(self.config.phy)?;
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
        let bandwidth = Self::validate_phy(phy)?;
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
        self.set_power(self.config.tx_power_dbm).await?;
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
        self.write_byte(reg::FIFO_RX_BASE, 0).await?;
        self.in_fsk_cw = false;
        Ok(())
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
        self.ensure_lora().await?;
        self.set_mode(MODE_STANDBY).await?;
        self.write_byte(reg::FIFO_ADDR_PTR, 0).await?;
        self.write(reg::FIFO, payload).await?;
        self.write_byte(reg::PAYLOAD_LENGTH, length).await?;
        self.arm_irq(IRQ_TX_DONE, DIO0_TX_DONE).await?;
        let transmitted = self.transmit().await;
        // The chip stands itself by only after TX done (p.38), so every path
        // after key-up stands it by: a failed IRQ read must not leave it keyed.
        let standby = self.set_mode(MODE_STANDBY).await;
        transmitted.and(standby)
    }

    async fn set_frequency(&mut self, hz: u32) -> Result<(), Error> {
        // Recorded first: the port bit in the mode register and the RSSI
        // offset follow it. If a write below fails the chip may or may not be
        // on it: the caller retunes.
        self.config.frequency_hz = hz;
        self.ensure_lora().await?;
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
        self.ensure_lora().await?;
        let phy = self.config.phy;
        self.set_mode(MODE_STANDBY).await?;
        self.write_byte(reg::MODEM_CONFIG2, modem_config2(phy))
            .await?;
        self.write_byte(reg::MODEM_CONFIG3, modem_config3(phy))
            .await
    }

    async fn start_rx(&mut self) -> Result<(), Error> {
        self.ensure_lora().await?;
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
        let fei = [
            self.read_byte(reg::FEI_MSB).await?,
            self.read_byte(reg::FEI_MID).await?,
            self.read_byte(reg::FEI_LSB).await?,
        ];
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
            freq_error_hz: freq_error_hz(fei, self.config.phy.bandwidth),
        }))
    }

    async fn start_cw(&mut self) -> Result<(), Error> {
        let hz = self.config.frequency_hz;
        let was_in_fsk = self.in_fsk_cw;
        self.in_fsk_cw = true;
        // Switching out of LoRa mode is only allowed from sleep.
        if !was_in_fsk {
            self.set_mode(MODE_SLEEP).await?;
        }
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
        // A carrier is 100 % duty: never above the continuous limit.
        // `configure_lora` restores the configured power.
        self.set_power(self.config.tx_power_dbm.min(CW_MAX_DBM))
            .await?;
        self.write_byte(reg::OP_MODE, fsk_op_mode_for(hz, MODE_TX))
            .await
    }

    async fn stop_cw(&mut self) -> Result<(), Error> {
        self.configure_lora().await
    }
}

#[cfg(kani)]
mod proofs;

#[cfg(test)]
mod tests;
