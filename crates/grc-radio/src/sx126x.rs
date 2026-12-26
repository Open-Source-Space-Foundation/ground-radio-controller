//! A thin driver for the SX126x family (the E22-400M30S is an SX1268).
//!
//! It sends the same commands, in the same order, as `lora-phy` and Zephyr's
//! driver do on the v2 (the tests pin the bytes), with three differences the
//! spike needs: the chip idles in `STDBY_XOSC`, so the TCXO stays running
//! between a send and the next receive; `irq` waits for DIO1 and nothing else,
//! so the task can cancel it; and every wait on BUSY has a deadline.

use crate::{Bandwidth, ErrorKind, LoraPhy, Radio, RadioErrorKind, RxMeta, freq_error_raw};
use embassy_futures::select::{Either, select};
use embedded_hal::digital::OutputPin;
use embedded_hal_async::delay::DelayNs;
use embedded_hal_async::digital::Wait;
use embedded_hal_async::spi::SpiDevice;

/// How long BUSY may stay high after a command, in milliseconds. The slowest
/// command (calibrate) takes about 3.5 ms.
const BUSY_TIMEOUT_MS: u32 = 50;
/// The chip's crystal, in hertz.
const XTAL_HZ: u64 = 32_000_000;

mod op {
    pub(super) const SET_STANDBY: u8 = 0x80;
    pub(super) const SET_TX: u8 = 0x83;
    pub(super) const SET_RX: u8 = 0x82;
    pub(super) const SET_PACKET_TYPE: u8 = 0x8A;
    pub(super) const SET_RF_FREQUENCY: u8 = 0x86;
    pub(super) const SET_PA_CONFIG: u8 = 0x95;
    pub(super) const SET_TX_PARAMS: u8 = 0x8E;
    pub(super) const SET_MODULATION_PARAMS: u8 = 0x8B;
    pub(super) const SET_PACKET_PARAMS: u8 = 0x8C;
    pub(super) const SET_BUFFER_BASE: u8 = 0x8F;
    pub(super) const SET_REGULATOR_MODE: u8 = 0x96;
    pub(super) const SET_TCXO_MODE: u8 = 0x97;
    pub(super) const CALIBRATE: u8 = 0x89;
    pub(super) const CALIBRATE_IMAGE: u8 = 0x98;
    pub(super) const CLEAR_DEVICE_ERRORS: u8 = 0x07;
    pub(super) const SET_DIO_IRQ_PARAMS: u8 = 0x08;
    pub(super) const GET_IRQ_STATUS: u8 = 0x12;
    pub(super) const CLEAR_IRQ_STATUS: u8 = 0x02;
    pub(super) const WRITE_BUFFER: u8 = 0x0E;
    pub(super) const READ_BUFFER: u8 = 0x1E;
    pub(super) const GET_RX_BUFFER_STATUS: u8 = 0x13;
    pub(super) const GET_PACKET_STATUS: u8 = 0x14;
    pub(super) const STOP_TIMER_ON_PREAMBLE: u8 = 0x9F;
    pub(super) const SET_LORA_SYMB_TIMEOUT: u8 = 0xA0;
    pub(super) const SET_TX_CONTINUOUS_WAVE: u8 = 0xD1;
    pub(super) const WRITE_REGISTER: u8 = 0x0D;
    pub(super) const READ_REGISTER: u8 = 0x1D;
}

mod reg {
    pub(super) const LORA_SYNC_WORD: u16 = 0x0740;
    pub(super) const IQ_POLARITY: u16 = 0x0736;
    pub(super) const TX_MODULATION: u16 = 0x0889;
    pub(super) const TX_CLAMP: u16 = 0x08D8;
    pub(super) const RX_GAIN: u16 = 0x08AC;
}

const STDBY_RC: u8 = 0;
const STDBY_XOSC: u8 = 1;
const PACKET_TYPE_LORA: u8 = 1;
const IRQ_TX_DONE: u16 = 0x0001;
const IRQ_RX_DONE: u16 = 0x0002;
const IRQ_CRC_ERR: u16 = 0x0040;
const IRQ_TIMEOUT: u16 = 0x0200;
const IRQ_ALL: u16 = 0x03FF;

/// Why a driver call failed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// The SPI transfer failed.
    Spi,
    /// A pin failed.
    Pin,
    /// BUSY stayed high past its deadline: the chip is not answering.
    Busy,
    /// The chip reported a timeout or no TX done.
    Chip,
}

impl ErrorKind for Error {
    fn kind(&self) -> RadioErrorKind {
        match self {
            Self::Spi => RadioErrorKind::Spi,
            Self::Pin => RadioErrorKind::Pin,
            Self::Busy => RadioErrorKind::Busy,
            Self::Chip => RadioErrorKind::Chip,
        }
    }
}

/// The LoRa frequency error estimate of the last packet. Semtech does not
/// document it; RadioLib's `SX126x::getFrequencyError` reads it here.
const FREQ_ERROR: u16 = 0x076B;

/// The frequency error in Hz from the raw estimate, scaled as RadioLib does:
/// `raw * BW * 1.55 / 1.6 MHz`.
fn freq_error_hz(efe: [u8; 3], bandwidth: Bandwidth) -> i32 {
    let hz = i64::from(freq_error_raw(efe)) * i64::from(bandwidth.hz()) * 155 / 160_000_000;
    i32::try_from(hz).unwrap_or(0)
}

/// The chip's bandwidth register code.
const fn bandwidth_code(bandwidth: Bandwidth) -> u8 {
    match bandwidth {
        Bandwidth::Khz125 => 4,
        Bandwidth::Khz250 => 5,
        Bandwidth::Khz500 => 6,
    }
}

/// The chip's sync word: the public LoRaWAN one or the private network's.
const fn sync_word(phy: LoraPhy) -> u16 {
    if phy.public_network { 0x3444 } else { 0x1424 }
}

/// How the board wires the chip and what PHY it uses.
#[derive(Clone, Copy, Debug)]
pub struct Config {
    /// DIO3 supplies the TCXO at this voltage code (2 is 1.8 V), with this
    /// start-up delay in milliseconds. `None` for a crystal.
    pub tcxo: Option<(u8, u32)>,
    /// Use the DC-DC regulator.
    pub dcdc: bool,
    /// Receive with boosted gain.
    pub rx_boosted: bool,
    /// Transmit power in dBm; the high-power PA takes -9 to 22.
    pub tx_power_dbm: i8,
    /// The link's LoRa settings; the driver turns them into register codes.
    pub phy: LoraPhy,
    /// Carrier frequency in hertz.
    pub frequency_hz: u32,
}

/// The control pins of the chip.
pub struct Pins<RESET, BUSY, DIO1, TXEN, RXEN> {
    /// Active-low reset.
    pub reset: RESET,
    /// High while the chip processes a command.
    pub busy: BUSY,
    /// The interrupt line.
    pub dio1: DIO1,
    /// RF switch: transmit path.
    pub tx_enable: TXEN,
    /// RF switch: receive path.
    pub rx_enable: RXEN,
}

/// The driver.
pub struct Sx126x<SPI, RESET, BUSY, DIO1, TXEN, RXEN, DELAY> {
    spi: SPI,
    reset: RESET,
    busy: BUSY,
    dio1: DIO1,
    tx_enable: TXEN,
    rx_enable: RXEN,
    delay: DELAY,
    config: Config,
    /// NRESET wiped the chip's settings since `init` last wrote them, so
    /// nothing keys RF until `init` runs again.
    lost_config: bool,
}

/// The registers of the frequency word for `hz`.
#[must_use]
pub fn frequency_word(hz: u32) -> u32 {
    let word = u64::from(hz).saturating_mul(1 << 25) / XTAL_HZ;
    u32::try_from(word).unwrap_or(u32::MAX)
}

/// The image calibration bytes for a frequency band.
#[must_use]
pub const fn image_band(hz: u32) -> [u8; 2] {
    if hz <= 446_000_000 {
        [0x6B, 0x6F]
    } else {
        [0x75, 0x81]
    }
}

impl<SPI, RESET, BUSY, DIO1, TXEN, RXEN, DELAY> Sx126x<SPI, RESET, BUSY, DIO1, TXEN, RXEN, DELAY>
where
    SPI: SpiDevice<u8>,
    RESET: OutputPin,
    BUSY: Wait,
    DIO1: Wait,
    TXEN: OutputPin,
    RXEN: OutputPin,
    DELAY: DelayNs,
{
    /// Wraps the pins. Nothing is sent until [`Radio::init`].
    pub fn new(
        spi: SPI,
        pins: Pins<RESET, BUSY, DIO1, TXEN, RXEN>,
        delay: DELAY,
        config: Config,
    ) -> Self {
        let Pins {
            reset,
            busy,
            dio1,
            tx_enable,
            rx_enable,
        } = pins;
        Self {
            spi,
            reset,
            busy,
            dio1,
            tx_enable,
            rx_enable,
            delay,
            config,
            lost_config: false,
        }
    }

    /// Resets the chip and configures it for the PHY, left in `STDBY_XOSC`.
    /// [`Radio::init`] calls it.
    ///
    /// # Errors
    ///
    /// [`Error::Busy`] if the chip does not answer, [`Error::Spi`] or
    /// [`Error::Pin`] on a bus fault.
    async fn reset_and_configure(&mut self) -> Result<(), Error> {
        // NRESET first, so TXEN drops only once the PA is off, even when a
        // stuck chip was keyed.
        self.pulse_reset().await?;
        self.rf_switch(false, false)?;
        self.delay.delay_ms(10).await;
        self.wait_busy().await?;
        self.command(&[op::SET_STANDBY, STDBY_RC]).await?;
        if self.config.dcdc {
            self.command(&[op::SET_REGULATOR_MODE, 1]).await?;
        }
        if let Some((voltage, delay_ms)) = self.config.tcxo {
            // The chip raises a start-up error at power-on when a TCXO is
            // fitted; clear it once it has been told about the TCXO.
            self.command(&[op::CLEAR_DEVICE_ERRORS, 0, 0]).await?;
            let units = delay_ms.saturating_mul(64); // 15.625 us each
            let [_, a, b, c] = units.to_be_bytes();
            self.command(&[op::SET_TCXO_MODE, voltage & 7, a, b, c])
                .await?;
            self.command(&[op::CALIBRATE, 0x7F]).await?;
        }
        self.command(&[op::SET_PACKET_TYPE, PACKET_TYPE_LORA])
            .await?;
        let [hi, lo] = sync_word(self.config.phy).to_be_bytes();
        self.write_register(reg::LORA_SYNC_WORD, &[hi, lo]).await?;
        self.command(&[op::SET_BUFFER_BASE, 0, 0]).await?;
        self.configure().await?;
        self.command(&[op::SET_STANDBY, STDBY_XOSC]).await?;
        self.lost_config = false;
        Ok(())
    }

    /// Holds NRESET low: a factory reset that stops the PA whatever the chip
    /// was doing and loses every setting (DS_SX1268 §8.1, p.52); the chip
    /// restarts in STDBY_RC (§13.1.2, p.72).
    async fn pulse_reset(&mut self) -> Result<(), Error> {
        self.lost_config = true;
        self.reset.set_low().map_err(|_| Error::Pin)?;
        self.delay.delay_ms(10).await;
        self.reset.set_high().map_err(|_| Error::Pin)
    }

    /// Refuses a call that would key RF or listen on a chip whose settings a
    /// reset wiped (DS_SX1268 §8.1: "any previous context is lost"): it would
    /// run on the power-on defaults. The caller runs `init` again.
    const fn configured(&self) -> Result<(), Error> {
        if self.lost_config {
            Err(Error::Chip)
        } else {
            Ok(())
        }
    }

    /// Sets the spreading factor, bandwidth, coding rate and low data rate
    /// optimization from the PHY.
    async fn modulation_params(&mut self) -> Result<(), Error> {
        let phy = self.config.phy;
        let ldro = u8::from(phy.low_data_rate_optimize());
        self.command(&[
            op::SET_MODULATION_PARAMS,
            phy.spreading_factor,
            bandwidth_code(phy.bandwidth),
            phy.coding_rate.code(),
            ldro,
        ])
        .await
    }

    /// Sets the modulation, the carrier, the power and the register fixes. It
    /// runs at start-up; a retune then only sets the carrier, and a send or a
    /// receive only what changes per packet.
    async fn configure(&mut self) -> Result<(), Error> {
        let c = self.config;
        self.modulation_params().await?;
        // Modulation quality: the bit is set for every bandwidth but 500 kHz.
        self.update_register(reg::TX_MODULATION, |v| {
            if c.phy.bandwidth == Bandwidth::Khz500 {
                v & !0x04
            } else {
                v | 0x04
            }
        })
        .await?;
        // The IQ polarity fix for standard (not inverted) IQ.
        self.update_register(reg::IQ_POLARITY, |v| v | 0x04).await?;
        // Better resistance of the PA to antenna mismatch.
        self.update_register(reg::TX_CLAMP, |v| v | 0x1E).await?;
        self.command(&[op::SET_PA_CONFIG, 0x04, 0x07, 0x00, 0x01])
            .await?;
        let power = u8::from_be_bytes(c.tx_power_dbm.clamp(-9, 22).to_be_bytes());
        self.command(&[op::SET_TX_PARAMS, power, 0x04]).await?;
        if c.rx_boosted {
            self.write_register(reg::RX_GAIN, &[0x96]).await?;
        }
        self.set_carrier(c.frequency_hz).await
    }

    async fn set_carrier(&mut self, hz: u32) -> Result<(), Error> {
        let [a, b] = image_band(hz);
        self.command(&[op::CALIBRATE_IMAGE, a, b]).await?;
        let [w0, w1, w2, w3] = frequency_word(hz).to_be_bytes();
        self.command(&[op::SET_RF_FREQUENCY, w0, w1, w2, w3]).await
    }

    fn rf_switch(&mut self, tx: bool, rx: bool) -> Result<(), Error> {
        set_pin(&mut self.tx_enable, tx)?;
        set_pin(&mut self.rx_enable, rx)
    }

    async fn wait_busy(&mut self) -> Result<(), Error> {
        match select(
            self.busy.wait_for_low(),
            self.delay.delay_ms(BUSY_TIMEOUT_MS),
        )
        .await
        {
            Either::First(Ok(())) => Ok(()),
            Either::First(Err(_)) => Err(Error::Pin),
            Either::Second(()) => Err(Error::Busy),
        }
    }

    async fn command(&mut self, bytes: &[u8]) -> Result<(), Error> {
        self.spi.write(bytes).await.map_err(|_| Error::Spi)?;
        self.wait_busy().await
    }

    async fn write_register(&mut self, address: u16, data: &[u8]) -> Result<(), Error> {
        let [hi, lo] = address.to_be_bytes();
        let mut frame = [0_u8; 8];
        let (head, body) = frame.split_at_mut(3);
        head.copy_from_slice(&[op::WRITE_REGISTER, hi, lo]);
        let dst = body.get_mut(..data.len()).ok_or(Error::Spi)?;
        dst.copy_from_slice(data);
        let end = 3_usize.saturating_add(data.len());
        self.command(frame.get(..end).ok_or(Error::Spi)?).await
    }

    async fn read_register(&mut self, address: u16) -> Result<u8, Error> {
        let [hi, lo] = address.to_be_bytes();
        let mut frame = [op::READ_REGISTER, hi, lo, 0, 0];
        self.spi
            .transfer_in_place(&mut frame)
            .await
            .map_err(|_| Error::Spi)?;
        self.wait_busy().await?;
        Ok(frame[4])
    }

    async fn update_register(
        &mut self,
        address: u16,
        change: impl FnOnce(u8) -> u8,
    ) -> Result<(), Error> {
        let value = self.read_register(address).await?;
        self.write_register(address, &[change(value)]).await
    }

    /// Keys the loaded frame and waits for the chip to end it; returns the
    /// IRQ status.
    async fn transmit(&mut self) -> Result<u16, Error> {
        let [_, a, b, c] = tx_timeout(self.config.phy).to_be_bytes();
        self.command(&[op::SET_TX, a, b, c]).await?;
        self.dio1.wait_for_high().await.map_err(|_| Error::Pin)?;
        let status = self.irq_status().await?;
        self.clear_irq(IRQ_ALL).await?;
        Ok(status)
    }

    /// Ends any transmission, then switches the PA path off: the one failure
    /// policy of `send` and `stop_cw`. A standby that fails, or whose BUSY
    /// never falls, may leave the chip keyed, so NRESET stops it, and
    /// `configured` refuses to key RF until `init` runs again. TXEN drops only
    /// after the standby or the reset, as DIO2 would (DS_SX1268 §13.3.5,
    /// p.85). Returns the standby's error.
    async fn stand_by(&mut self) -> Result<(), Error> {
        let standby = self.command(&[op::SET_STANDBY, STDBY_XOSC]).await;
        if standby.is_err() {
            // The standby's error is the one to report; the task treats either
            // as a failed call.
            let _reset = self.pulse_reset().await;
        }
        self.rf_switch(false, false)?;
        standby
    }

    async fn irq_status(&mut self) -> Result<u16, Error> {
        let mut frame = [op::GET_IRQ_STATUS, 0, 0, 0];
        self.spi
            .transfer_in_place(&mut frame)
            .await
            .map_err(|_| Error::Spi)?;
        self.wait_busy().await?;
        let [_, _, hi, lo] = frame;
        Ok(u16::from_be_bytes([hi, lo]))
    }

    async fn clear_irq(&mut self, mask: u16) -> Result<(), Error> {
        let [hi, lo] = mask.to_be_bytes();
        self.command(&[op::CLEAR_IRQ_STATUS, hi, lo]).await
    }

    async fn irq_params(&mut self, mask: u16) -> Result<(), Error> {
        let [hi, lo] = mask.to_be_bytes();
        self.command(&[op::SET_DIO_IRQ_PARAMS, hi, lo, hi, lo, 0, 0, 0, 0])
            .await
    }

    async fn packet_params(&mut self, length: u8) -> Result<(), Error> {
        let [hi, lo] = self.config.phy.preamble.to_be_bytes();
        // Explicit header, payload CRC on, standard IQ.
        self.command(&[op::SET_PACKET_PARAMS, hi, lo, 0, length, 1, 0])
            .await
    }
}

/// The `SetTx` timeout, in 15.625 µs steps (DS_SX1268 §13.1.4, Table 13-7,
/// p.73): the longest packet the chip takes (255 bytes) on `phy`, plus a
/// quarter. Nonzero, so the chip ends the carrier and returns to STDBY_RC by
/// itself even if the MCU never stands it by.
///
/// 1.25 x 64 steps/ms / 1000 µs/ms is 2/25 of a step per µs. On the boards'
/// slowest PHY (SF8, 125 kHz, 4/5, 8 preamble symbols; SF7 is the other one
/// `SPREADING_FACTORS` allows) the packet is 333 payload symbols of 2048 µs:
/// (8 + 4.25 + 333) x 2048 µs = 707 072 µs, so the timeout is
/// ceil(707 072 x 2 / 25) = 56 566 steps = 883.8 ms (0x00DCF6). That is still
/// under the radio task's 4 s `TX_TIMEOUT`, so the chip ends a stuck send
/// first.
fn tx_timeout(phy: LoraPhy) -> u32 {
    const MAX: u32 = 0xFF_FFFF;
    // 32-bit maths: past u32 the timeout is past MAX anyway.
    u32::try_from(phy.time_on_air_us(u8::MAX))
        .map_or(MAX, |us| us.saturating_mul(2).div_ceil(25))
        .clamp(1, MAX)
}

fn set_pin<P: OutputPin>(pin: &mut P, high: bool) -> Result<(), Error> {
    if high { pin.set_high() } else { pin.set_low() }.map_err(|_| Error::Pin)
}

impl<SPI, RESET, BUSY, DIO1, TXEN, RXEN, DELAY> Radio
    for Sx126x<SPI, RESET, BUSY, DIO1, TXEN, RXEN, DELAY>
where
    SPI: SpiDevice<u8>,
    RESET: OutputPin,
    BUSY: Wait,
    DIO1: Wait,
    TXEN: OutputPin,
    RXEN: OutputPin,
    DELAY: DelayNs,
{
    type Error = Error;

    async fn init(&mut self) -> Result<(), Error> {
        self.reset_and_configure().await
    }

    async fn send(&mut self, payload: &[u8]) -> Result<(), Error> {
        self.configured()?;
        let length = u8::try_from(payload.len()).map_err(|_| Error::Spi)?;
        self.command(&[op::SET_STANDBY, STDBY_XOSC]).await?;
        self.packet_params(length).await?;
        let mut frame = [0_u8; 2 + 255];
        let (head, body) = frame.split_at_mut(2);
        head.copy_from_slice(&[op::WRITE_BUFFER, 0]);
        body.get_mut(..payload.len())
            .ok_or(Error::Spi)?
            .copy_from_slice(payload);
        let end = 2_usize.saturating_add(payload.len());
        self.command(frame.get(..end).ok_or(Error::Spi)?).await?;
        self.irq_params(IRQ_TX_DONE | IRQ_TIMEOUT).await?;
        self.rf_switch(true, false)?;
        let transmitted = self.transmit().await;
        // A send that failed after SET_TX may have left the chip keyed.
        let stood_by = self.stand_by().await;
        let status = transmitted?;
        stood_by?;
        // A TIMEOUT IRQ means the chip's own TX timeout cut the packet short
        // (DS_SX1268 §13.1.4), whatever else the status says.
        if status & IRQ_TX_DONE != 0 && status & IRQ_TIMEOUT == 0 {
            Ok(())
        } else {
            Err(Error::Chip)
        }
    }

    async fn set_frequency(&mut self, hz: u32) -> Result<(), Error> {
        // The carrier a send or a receive after this one is for. If a step
        // below fails the chip may or may not be on it: the caller retunes.
        self.config.frequency_hz = hz;
        self.command(&[op::SET_STANDBY, STDBY_XOSC]).await?;
        self.rf_switch(false, false)?;
        self.set_carrier(hz).await
    }

    async fn set_spreading_factor(&mut self, sf: u8) -> Result<(), Error> {
        // Recorded first: if a step below fails the chip may or may not use
        // it, and the caller sets one it knows.
        self.config.phy.spreading_factor = sf;
        self.command(&[op::SET_STANDBY, STDBY_XOSC]).await?;
        self.modulation_params().await
    }

    async fn start_rx(&mut self) -> Result<(), Error> {
        self.configured()?;
        self.command(&[op::SET_STANDBY, STDBY_XOSC]).await?;
        self.packet_params(255).await?;
        self.irq_params(IRQ_RX_DONE | IRQ_CRC_ERR | IRQ_TIMEOUT)
            .await?;
        // A pending event from before (a packet that could not be read) would
        // hold DIO1 high and wake the task again at once.
        self.clear_irq(IRQ_ALL).await?;
        self.command(&[op::STOP_TIMER_ON_PREAMBLE, 1]).await?;
        self.command(&[op::SET_LORA_SYMB_TIMEOUT, 0]).await?;
        self.rf_switch(false, true)?;
        // Continuous reception: the 24-bit timeout 0xFFFFFF.
        self.command(&[op::SET_RX, 0xFF, 0xFF, 0xFF]).await
    }

    async fn irq(&mut self) -> Result<(), Error> {
        self.dio1.wait_for_high().await.map_err(|_| Error::Pin)
    }

    async fn read_packet(&mut self, buf: &mut [u8]) -> Result<Option<RxMeta>, Error> {
        let status = self.irq_status().await?;
        self.clear_irq(IRQ_ALL).await?;
        if status & IRQ_RX_DONE == 0 || status & IRQ_CRC_ERR != 0 {
            return Ok(None);
        }
        let mut buffer_status = [op::GET_RX_BUFFER_STATUS, 0, 0, 0];
        self.spi
            .transfer_in_place(&mut buffer_status)
            .await
            .map_err(|_| Error::Spi)?;
        self.wait_busy().await?;
        let [_, _, len, start] = buffer_status;
        let len = usize::from(len);
        let mut read = [0_u8; 3 + 255];
        read.get_mut(..3)
            .ok_or(Error::Spi)?
            .copy_from_slice(&[op::READ_BUFFER, start, 0]);
        let end = 3_usize.saturating_add(len);
        self.spi
            .transfer_in_place(read.get_mut(..end).ok_or(Error::Spi)?)
            .await
            .map_err(|_| Error::Spi)?;
        self.wait_busy().await?;
        let mut packet = [op::GET_PACKET_STATUS, 0, 0, 0, 0];
        self.spi
            .transfer_in_place(&mut packet)
            .await
            .map_err(|_| Error::Spi)?;
        self.wait_busy().await?;
        let [_, _, rssi, snr, _] = packet;
        let efe = [
            self.read_register(FREQ_ERROR).await?,
            self.read_register(FREQ_ERROR + 1).await?,
            self.read_register(FREQ_ERROR + 2).await?,
        ];
        let dst = buf.get_mut(..len).ok_or(Error::Spi)?;
        dst.copy_from_slice(read.get(3..end).ok_or(Error::Spi)?);
        Ok(Some(RxMeta {
            len,
            rssi_dbm: i16::from(rssi) / -2,
            snr_db: i8::from_be_bytes([snr]) / 4,
            freq_error_hz: freq_error_hz(efe, self.config.phy.bandwidth),
        }))
    }

    async fn start_cw(&mut self) -> Result<(), Error> {
        self.configured()?;
        self.command(&[op::SET_STANDBY, STDBY_XOSC]).await?;
        self.rf_switch(true, false)?;
        self.command(&[op::SET_TX_CONTINUOUS_WAVE]).await
    }

    async fn stop_cw(&mut self) -> Result<(), Error> {
        // The chip has no timeout for a continuous wave (DS_SX1268 §13.1.9):
        // only a standby or a reset ends it.
        self.stand_by().await
    }
}

#[cfg(kani)]
mod proofs;

#[cfg(test)]
mod tests;
