//! A thin driver for the SX126x family (the E22-400M30S is an SX1268).
//!
//! It sends the same commands, in the same order, as `lora-phy` and Zephyr's
//! driver do on the v2 (the tests pin the bytes), with three differences the
//! spike needs: the chip idles in `STDBY_XOSC`, so the TCXO stays running
//! between a send and the next receive; `irq` waits for DIO1 and nothing else,
//! so the task can cancel it; and every wait on BUSY has a deadline.

use crate::{Bandwidth, ErrorKind, LoraPhy, Radio, RadioErrorKind, RxMeta};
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
    /// Transmit power in dBm (the SX126x PA, up to 22).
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
        self.rf_switch(false, false)?;
        self.delay.delay_ms(10).await;
        self.reset.set_low().map_err(|_| Error::Pin)?;
        self.delay.delay_ms(10).await;
        self.reset.set_high().map_err(|_| Error::Pin)?;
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
        self.command(&[op::SET_STANDBY, STDBY_XOSC]).await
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
        let power = u8::from_be_bytes(c.tx_power_dbm.min(22).to_be_bytes());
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
        self.command(&[op::SET_TX, 0, 0, 0]).await?;
        self.dio1.wait_for_high().await.map_err(|_| Error::Pin)?;
        let status = self.irq_status().await?;
        self.clear_irq(IRQ_ALL).await?;
        self.rf_switch(false, false)?;
        self.command(&[op::SET_STANDBY, STDBY_XOSC]).await?;
        if status & IRQ_TX_DONE != 0 {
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
        let dst = buf.get_mut(..len).ok_or(Error::Spi)?;
        dst.copy_from_slice(read.get(3..end).ok_or(Error::Spi)?);
        Ok(Some(RxMeta {
            len,
            rssi_dbm: i16::from(rssi) / -2,
            snr_db: i8::from_be_bytes([snr]) / 4,
        }))
    }

    async fn start_cw(&mut self) -> Result<(), Error> {
        self.command(&[op::SET_STANDBY, STDBY_XOSC]).await?;
        self.rf_switch(true, false)?;
        self.command(&[op::SET_TX_CONTINUOUS_WAVE]).await
    }

    async fn stop_cw(&mut self) -> Result<(), Error> {
        // De-energize the PA before switching the RF switch off.
        self.command(&[op::SET_STANDBY, STDBY_XOSC]).await?;
        self.rf_switch(false, false)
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
    use embedded_hal::spi::{ErrorType, Operation};
    use futures_executor::block_on;
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::vec::Vec;

    /// Records every write, answers reads from a script, and never blocks.
    #[derive(Clone, Default)]
    struct Bus {
        writes: Rc<RefCell<Vec<Vec<u8>>>>,
        /// What a register read returns, by address.
        registers: Rc<RefCell<Vec<(u16, u8)>>>,
        irq_status: Rc<RefCell<u16>>,
        /// The payload a received packet holds, and its raw RSSI and SNR bytes.
        rx: Rc<RefCell<(Vec<u8>, u8, u8)>>,
    }

    impl ErrorType for Bus {
        type Error = Infallible;
    }

    impl SpiDevice<u8> for Bus {
        async fn transaction(
            &mut self,
            operations: &mut [Operation<'_, u8>],
        ) -> Result<(), Infallible> {
            for operation in operations {
                match operation {
                    Operation::Write(bytes) => self.writes.borrow_mut().push(bytes.to_vec()),
                    Operation::TransferInPlace(frame) => {
                        self.writes.borrow_mut().push(frame.to_vec());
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
            reset: Pin,
            busy: Wait0,
            dio1: Wait0,
            tx_enable: Pin,
            rx_enable: Pin,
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
            writes.iter().any(|w| w == &[0x83, 0, 0, 0]),
            "no TX timeout in the chip"
        );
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
                snr_db: 8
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

    #[derive(Clone, Debug, Eq, PartialEq)]
    enum Step {
        Spi(Vec<u8>),
        TxEn(bool),
        RxEn(bool),
    }

    type Trace = Rc<RefCell<Vec<Step>>>;
    type TracedRadio = Sx126x<TracedBus, Pin, Wait0, Wait0, TracedPin, TracedPin, NoDelay>;

    struct TracedBus {
        trace: Trace,
    }
    impl ErrorType for TracedBus {
        type Error = Infallible;
    }
    impl SpiDevice<u8> for TracedBus {
        async fn transaction(
            &mut self,
            operations: &mut [Operation<'_, u8>],
        ) -> Result<(), Infallible> {
            for operation in operations {
                if let Operation::Write(bytes) = operation {
                    self.trace.borrow_mut().push(Step::Spi(bytes.to_vec()));
                }
            }
            Ok(())
        }
    }

    struct TracedPin {
        trace: Trace,
        make: fn(bool) -> Step,
    }
    impl embedded_hal::digital::ErrorType for TracedPin {
        type Error = Infallible;
    }
    impl OutputPin for TracedPin {
        fn set_low(&mut self) -> Result<(), Infallible> {
            self.trace.borrow_mut().push((self.make)(false));
            Ok(())
        }
        fn set_high(&mut self) -> Result<(), Infallible> {
            self.trace.borrow_mut().push((self.make)(true));
            Ok(())
        }
    }

    fn traced_radio() -> (Trace, TracedRadio) {
        let trace = Rc::new(RefCell::new(Vec::new()));
        let radio = Sx126x::new(
            TracedBus {
                trace: trace.clone(),
            },
            Pins {
                reset: Pin,
                busy: Wait0,
                dio1: Wait0,
                tx_enable: TracedPin {
                    trace: trace.clone(),
                    make: Step::TxEn,
                },
                rx_enable: TracedPin {
                    trace: trace.clone(),
                    make: Step::RxEn,
                },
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
}
