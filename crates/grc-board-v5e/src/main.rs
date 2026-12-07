//! The v5e flight control board firmware, run as a ground station: the v2's
//! SX126x radio on other pins.
//!
//! Not run on hardware yet; the pins come from the Zephyr board definition
//! (`boards/proves/proves_flight_control_board_v5e`).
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
use grc_board::board::Board;
use grc_board::bus::Bus;
use grc_radio::e22_400m30s;
use grc_radio::sx126x::{Config, Pins, Sx126x};
use grc_stick::config::BOOT_FREQUENCY_HZ;
use grc_stick::serial::{ChipId, SerialBuf};
use static_cell::StaticCell;

bind_interrupts!(struct Irqs {
    DMA_IRQ_0 => dma::InterruptHandler<DMA_CH0>, dma::InterruptHandler<DMA_CH1>;
});

/// The boot ROM reads this block to accept the image.
#[unsafe(link_section = ".start_block")]
#[used]
pub static IMAGE_DEF: ImageDef = ImageDef::secure_exe();

grc_board::version!();

/// What the tasks share.
static TASK_BUS: Bus = Bus::new();

/// The radio SPI clock: the board definition's `spi-max-frequency`.
const SPI_HZ: u32 = 125_000;

type RadioSpi = SpiDevice<'static, NoopRawMutex, Spi<'static, SPI1, Async>, Output<'static>>;
type V5eRadio = Sx126x<
    RadioSpi,
    Output<'static>,
    Input<'static>,
    Input<'static>,
    Output<'static>,
    Output<'static>,
    Delay,
>;

#[embassy_executor::task]
async fn radio(sx: V5eRadio) -> ! {
    grc_board::radio_task::run(sx, &TASK_BUS).await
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
    let chip_id = ChipId::from_u64(unwrap!(otp::get_chipid().map_err(|_| "chip id unreadable")));
    static SERIAL: StaticCell<SerialBuf> = StaticCell::new();
    let serial = chip_id.serial(SERIAL.init([0; 32]));
    info!("serial={}", serial);
    let board = Board {
        chip_id,
        frequency_range_hz: e22_400m30s::FREQUENCY_RANGE_HZ,
        bootloader: Some(tasks::reboot_into_bootsel),
    };

    // The USB ports come up before the radio starts, so the control port
    // answers (and BOOTSEL works) even when the radio does not.
    let (device, control, data) = grc_board::usb::build(Driver::new(p.USB, tasks::Irqs), serial);
    let (control_tx, control_rx) = control.split();
    let (data_tx, data_rx) = data.split();
    spawner.spawn(unwrap!(tasks::usb(device)));
    spawner.spawn(unwrap!(tasks::control_receive(
        control_rx, &TASK_BUS, board
    )));
    spawner.spawn(unwrap!(tasks::control_transmit(
        control_tx, &TASK_BUS, board
    )));
    spawner.spawn(unwrap!(tasks::data_receive(data_rx, &TASK_BUS)));
    spawner.spawn(unwrap!(tasks::data_transmit(data_tx, &TASK_BUS)));

    let mut spi_config = SpiConfig::default();
    spi_config.frequency = SPI_HZ;
    let spi = Spi::new(
        p.SPI1, p.PIN_10, p.PIN_11, p.PIN_12, p.DMA_CH0, p.DMA_CH1, Irqs, spi_config,
    );
    static BUS: StaticCell<Mutex<NoopRawMutex, Spi<'static, SPI1, Async>>> = StaticCell::new();
    let bus = BUS.init(Mutex::new(spi));
    let device = SpiDevice::new(bus, Output::new(p.PIN_9, Level::High));
    let pins = Pins {
        reset: Output::new(p.PIN_6, Level::High),
        busy: Input::new(p.PIN_13, Pull::None),
        dio1: Input::new(p.PIN_14, Pull::None),
        tx_enable: Output::new(p.PIN_21, Level::Low),
        rx_enable: Output::new(p.PIN_22, Level::Low),
    };
    // The v5e's TCXO takes 10 ms to start; the module's own default is 4 ms.
    let config = Config {
        tcxo: Some((2, 10)),
        ..e22_400m30s::config(grc_board::board::PHY, BOOT_FREQUENCY_HZ)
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
        core::hint::black_box(grc_board::fault::overflow_stack(0));
    }
    #[allow(unreachable_code)]
    loop {
        embassy_time::Timer::after_secs(1).await;
    }
}
