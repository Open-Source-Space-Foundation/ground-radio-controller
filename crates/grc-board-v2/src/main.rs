//! The v2 stick firmware.
//!
//! The tasks follow architecture section 5: two USB ports (each a receive and
//! a transmit task), and the radio. The policy lives in the portable crates;
//! this crate owns the pins, the USB stack and the executor.
#![no_std]
#![no_main]

mod fault;
mod tasks;

use defmt::{info, unwrap};
use defmt_rtt as _;
use embassy_embedded_hal::shared_bus::asynch::spi::SpiDevice;
use embassy_executor::Spawner;
use embassy_rp::block::ImageDef;
use embassy_rp::gpio::{Input, Level, Output, Pull};
use embassy_rp::peripherals::{DMA_CH0, DMA_CH1, SPI1};
use embassy_rp::spi::{Async, Config as SpiConfig, Spi};
use embassy_rp::usb::Driver;
use embassy_rp::{bind_interrupts, dma, otp};
use embassy_sync::blocking_mutex::raw::NoopRawMutex;
use embassy_sync::mutex::Mutex;
use embassy_time::Delay;
use grc_radio::sx126x::{Config as RadioConfig, Pins, Sx126x};
use grc_stick::bootloader::key_from_chip_id;
use grc_stick::config::{BOOT_FREQUENCY_HZ, E22_400M30S_FREQUENCY_RANGE_HZ};
use grc_stick::serial::{SerialBuf, serial_from_bytes};
use static_cell::StaticCell;

bind_interrupts!(struct Irqs {
    DMA_IRQ_0 => dma::InterruptHandler<DMA_CH0>, dma::InterruptHandler<DMA_CH1>;
});

/// The boot ROM reads this block to accept the image.
#[unsafe(link_section = ".start_block")]
#[used]
pub static IMAGE_DEF: ImageDef = ImageDef::secure_exe();

/// The firmware version: the commit hash, from the build system (§10). The
/// build fails without it.
const VERSION_STR: &str = env!("GRC_VERSION");

/// The same string in flash, so a probe attached after boot can read it.
#[used]
#[unsafe(link_section = ".rodata.grc_version")]
static VERSION: [u8; VERSION_STR.len()] = {
    let mut bytes = [0; VERSION_STR.len()];
    let mut i = 0;
    while i < bytes.len() {
        bytes[i] = VERSION_STR.as_bytes()[i];
        i += 1;
    }
    bytes
};

/// The radio SPI clock. Today's firmware runs 562.5 kHz (#69); step 1 found
/// 2 MHz and up meets the per-frame budget.
const SPI_HZ: u32 = 562_500;

/// The spreading factor, from the build: `GRC_SF=7` or `8`. The CI images run
/// SF8 and the local builds SF7; the spike targets both (ADR 0007).
const SPREADING_FACTOR: u8 = match option_env!("GRC_SF") {
    Some(sf) if sf.len() == 1 && sf.as_bytes()[0] == b'8' => 8,
    _ => 7,
};

type RadioSpi = SpiDevice<'static, NoopRawMutex, Spi<'static, SPI1, Async>, Output<'static>>;
type V2Radio = Sx126x<
    RadioSpi,
    Output<'static>,
    Input<'static>,
    Input<'static>,
    Output<'static>,
    Output<'static>,
    Delay,
>;

#[embassy_executor::task]
async fn radio(sx: V2Radio) -> ! {
    grc_board::radio_task::run(sx, async |radio: &mut V2Radio| radio.init().await.is_ok()).await
}

#[embassy_executor::main]
async fn main(spawner: Spawner) {
    fault::set_stack_limit();
    let p = embassy_rp::init(Default::default());
    #[cfg(feature = "tracing")]
    {
        grc_board::trace::init();
        tracing::info!(version = VERSION_STR, "boot");
    }
    info!("version={}", VERSION_STR);

    // The key and the serial string come from the chip id, read once.
    let chip_id = unwrap!(otp::get_chipid().map_err(|_| "chip id unreadable"));
    static SERIAL: StaticCell<SerialBuf> = StaticCell::new();
    let serial = serial_from_bytes(&chip_id.to_be_bytes(), SERIAL.init([0; 32]));
    info!("serial={}", serial);

    // The USB ports come up before the radio starts, so the control port
    // answers (and BOOTSEL works) even when the radio does not.
    let (device, control, data) = grc_board::usb::build(Driver::new(p.USB, tasks::Irqs), serial);
    let (control_tx, control_rx) = control.split();
    let (data_tx, data_rx) = data.split();
    spawner.spawn(unwrap!(tasks::usb(device)));
    spawner.spawn(unwrap!(tasks::control_receive(
        control_rx,
        key_from_chip_id(chip_id),
        E22_400M30S_FREQUENCY_RANGE_HZ
    )));
    spawner.spawn(unwrap!(tasks::control_transmit(control_tx)));
    spawner.spawn(unwrap!(tasks::data_receive(data_rx)));
    spawner.spawn(unwrap!(tasks::data_transmit(data_tx)));

    // The radio module's supply is held high for the life of the stick.
    static RF_POWER: StaticCell<Output<'static>> = StaticCell::new();
    RF_POWER.init(Output::new(p.PIN_18, Level::High));

    let mut spi_config = SpiConfig::default();
    spi_config.frequency = SPI_HZ;
    let spi = Spi::new(
        p.SPI1, p.PIN_10, p.PIN_11, p.PIN_8, p.DMA_CH0, p.DMA_CH1, Irqs, spi_config,
    );
    static BUS: StaticCell<Mutex<NoopRawMutex, Spi<'static, SPI1, Async>>> = StaticCell::new();
    let bus = BUS.init(Mutex::new(spi));
    let device = SpiDevice::new(bus, Output::new(p.PIN_9, Level::High));
    let pins = Pins {
        reset: Output::new(p.PIN_6, Level::High),
        busy: Input::new(p.PIN_14, Pull::None),
        dio1: Input::new(p.PIN_15, Pull::None),
        tx_enable: Output::new(p.PIN_21, Level::Low),
        rx_enable: Output::new(p.PIN_20, Level::Low),
    };
    let config = RadioConfig {
        tcxo: Some((2, 4)), // DIO3 supplies 1.8 V, 4 ms to start
        dcdc: true,
        rx_boosted: true,
        tx_power_dbm: 22,
        spreading_factor: SPREADING_FACTOR,
        bandwidth: 4,   // 125 kHz
        coding_rate: 1, // 4/5
        preamble: 8,
        sync_word: 0x1424, // private network
        frequency_hz: BOOT_FREQUENCY_HZ,
    };
    spawner.spawn(unwrap!(radio(Sx126x::new(device, pins, Delay, config))));

    #[cfg(feature = "fault-test-panic")]
    {
        embassy_time::Timer::after_secs(8).await;
        panic!("forced panic");
    }
    #[cfg(feature = "fault-test-overflow")]
    {
        embassy_time::Timer::after_secs(8).await;
        core::hint::black_box(fault::overflow_stack(0));
    }
    #[allow(unreachable_code)]
    loop {
        embassy_time::Timer::after_secs(1).await;
    }
}
