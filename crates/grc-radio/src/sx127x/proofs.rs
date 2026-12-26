//! Kani proofs of the SX1276 driver's PA power and key-up: `cargo kani -p
//! grc-radio`.
//!
//! The fake chip holds only `RegOpMode` and `RegPaDac`, from any start. Every
//! SPI transfer and wait may fail, and a write that fails may or may not have
//! reached the chip. Reads return any byte. The chip never stands itself by
//! after TX done, so only the driver ends a key-up. Payloads are at most 4
//! bytes: the driver copies them whole, so a longer one takes no other path.

use super::*;
use core::cell::Cell;
use core::future::Future;
use core::task::Poll;
use embassy_futures::poll_once;
use embedded_hal::spi::ErrorType;

#[derive(Clone, Copy)]
struct Chip {
    op_mode: u8,
    pa_dac: u8,
    /// The chip entered TX at some point.
    ever_keyed: bool,
    /// It entered TX with `RegPaDac` at 0x87, the +20 dBm setting.
    keyed_above_17_dbm: bool,
    /// A standby write failed while the chip was in TX.
    standby_failed_while_keyed: bool,
}

impl Chip {
    fn new(op_mode: u8) -> Cell<Self> {
        Cell::new(Self {
            op_mode,
            pa_dac: kani::any(),
            ever_keyed: false,
            keyed_above_17_dbm: false,
            standby_failed_while_keyed: false,
        })
    }

    const fn keyed(&self) -> bool {
        self.op_mode & 0x07 == MODE_TX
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

struct Bus<'a>(&'a Cell<Chip>);

impl Bus<'_> {
    fn wrote(&self, address: u8, value: u8, ok: bool) {
        let mut chip = self.0.get();
        let landed = ok || kani::any();
        match address {
            reg::OP_MODE => {
                chip.standby_failed_while_keyed |=
                    !ok && chip.keyed() && value & 0x07 == MODE_STANDBY;
                if landed {
                    chip.op_mode = value;
                    if chip.keyed() {
                        chip.ever_keyed = true;
                        chip.keyed_above_17_dbm |= chip.pa_dac == 0x87;
                    }
                }
            }
            reg::PA_DAC if landed => chip.pa_dac = value,
            _ => {}
        }
        self.0.set(chip);
    }
}

fn spi_result(ok: bool) -> Result<(), embedded_hal::spi::ErrorKind> {
    if ok {
        Ok(())
    } else {
        Err(embedded_hal::spi::ErrorKind::Other)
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
        let ok: bool = kani::any();
        // A register write is the address, then the data; a FIFO read leaves
        // the buffer as it was.
        if let [Operation::Write(address), Operation::Write(data)] = operations
            && let (Some(address), Some(value)) = (address.first(), data.first())
        {
            self.wrote(address & 0x7F, *value, ok);
        }
        spi_result(ok)
    }

    async fn transfer_in_place(&mut self, frame: &mut [u8]) -> Result<(), Self::Error> {
        if let Some(b) = frame.get_mut(1) {
            *b = kani::any();
        }
        spi_result(kani::any())
    }
}

struct Reset;

impl embedded_hal::digital::ErrorType for Reset {
    type Error = embedded_hal::digital::ErrorKind;
}

impl OutputPin for Reset {
    fn set_low(&mut self) -> Result<(), Self::Error> {
        any_wait()
    }
    fn set_high(&mut self) -> Result<(), Self::Error> {
        any_wait()
    }
}

fn any_wait() -> Result<(), embedded_hal::digital::ErrorKind> {
    if kani::any() {
        Ok(())
    } else {
        Err(embedded_hal::digital::ErrorKind::Other)
    }
}

/// DIO0: high or failed.
struct Dio0;

impl embedded_hal::digital::ErrorType for Dio0 {
    type Error = embedded_hal::digital::ErrorKind;
}

impl Wait for Dio0 {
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

type Fake<'a> = Sx127x<Bus<'a>, Reset, Dio0, NoDelay>;

/// Any power, carrier and PHY; the driver refuses the PHYs it does not run
/// before it touches the chip.
fn radio(chip: &Cell<Chip>, in_fsk_cw: bool) -> Fake<'_> {
    let mut radio = Sx127x::new(
        Bus(chip),
        Pins {
            reset: Reset,
            dio0: Dio0,
        },
        NoDelay,
        Config {
            tx_power_dbm: kani::any(),
            phy: LoraPhy {
                spreading_factor: kani::any(),
                bandwidth: if kani::any() {
                    Bandwidth::Khz125
                } else {
                    Bandwidth::Khz250
                },
                coding_rate: crate::CodingRate::Cr4_5,
                preamble: kani::any(),
                public_network: kani::any(),
            },
            frequency_hz: kani::any(),
        },
    );
    radio.in_fsk_cw = in_fsk_cw;
    radio
}

/// The PA registers the driver writes never select +20 dBm, whatever the
/// configured power: `RegPaDac` stays at 0x84, so PA_BOOST gives at most
/// +17 dBm, the most it may run continuously; +20 dBm (`RegPaDac` 0x87) is
/// limited to 1 % duty. `set_power` is the only writer of `RegPaDac`, whose
/// reset value is 0x84 (Table 41, p.92), so no packet or carrier keys up
/// above +17 dBm.
/// Source: Semtech DS_SX1276 Rev 7, §5.4.2 RF Power Amplifiers, Table 33, p.83; §5.4.3 High Power +20 dBm Operation, Tables 34-35, p.84 (3.4.2 and 3.4.3 in the page headings)
#[kani::proof]
fn the_sx1276_pa_never_selects_20_dbm() {
    let (pa_config, pa_dac, _ocp) = power_registers(kani::any());
    assert_eq!(pa_dac, 0x84);
    assert_ne!(pa_config & 0x80, 0, "PA_BOOST");
}

/// A continuous wave keys up at no more than +17 dBm whatever the PA
/// registers held before: a carrier is 100 % duty, and PA_BOOST runs
/// continuously only up to +17 dBm.
/// Source: Semtech DS_SX1276 Rev 7, §5.4.2 RF Power Amplifiers, Table 33, p.83; §5.4.3 High Power +20 dBm Operation, Tables 34-35, p.84 (3.4.2 and 3.4.3 in the page headings)
#[kani::proof]
fn an_sx1276_carrier_never_keys_up_above_17_dbm() {
    let chip = Chip::new(kani::any());
    let _ = block_on(radio(&chip, kani::any()).start_cw());
    kani::cover!(chip.get().ever_keyed);
    assert!(!chip.get().keyed_above_17_dbm);
}

/// A send that keyed the chip ends in standby whatever failed after key-up (a
/// failed IRQ read, say), unless that standby write itself failed: the chip
/// returns to standby by itself only after TX done. The send starts in LoRa
/// mode: leaving a continuous wave first runs `configure_lora`, which ends
/// before key-up either way. About 16 minutes, so it runs nightly.
/// Source: Semtech DS_SX1276 Rev 7, LoRa Modem State Machine Sequences, Data Transmission Sequence, Figure 9, p.38 (under §4.1.6 in the contents)
#[kani::proof]
fn an_sx1276_send_that_keyed_ends_in_standby() {
    let chip = Chip::new(MODE_STANDBY);
    let bytes: [u8; 4] = kani::any();
    let len: usize = kani::any();
    kani::assume(len <= bytes.len());
    let result = block_on(radio(&chip, false).send(bytes.get(..len).unwrap_or_default()));
    let chip = chip.get();
    kani::cover!(result.is_err() && chip.ever_keyed && !chip.keyed());
    assert!(!chip.keyed() || chip.standby_failed_while_keyed);
}
