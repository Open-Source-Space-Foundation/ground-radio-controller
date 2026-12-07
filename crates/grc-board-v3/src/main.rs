//! The v3 stick firmware (STM32U575, SX1262 in an E22-400M30S).
//!
//! The tasks and the policy are the v2's, in `grc-board` and the portable
//! crates. This crate owns the clocks, the pins, the USB driver and the
//! executor.
#![no_std]
#![no_main]

mod fault;
mod tasks;

use defmt::{info, unwrap};
use defmt_rtt as _;
use embassy_embedded_hal::shared_bus::asynch::spi::SpiDevice;
use embassy_executor::Spawner;
use embassy_stm32::exti::ExtiInput;
use embassy_stm32::gpio::{Level, Output, Pull, Speed};
use embassy_stm32::mode::Async;
use embassy_stm32::peripherals::{self, USB_OTG_FS};
use embassy_stm32::rcc::{
    Hse, HseMode, Pll, PllDiv, PllMul, PllPreDiv, PllSource, Sysclk, VoltageScale, mux,
};
use embassy_stm32::spi::mode::Master;
use embassy_stm32::spi::{Config as SpiConfig, Spi};
use embassy_stm32::time::Hertz;
use embassy_stm32::usb::{Config as UsbConfig, Driver};
use embassy_stm32::{bind_interrupts, exti, interrupt, uid, usb};
use embassy_sync::blocking_mutex::raw::NoopRawMutex;
use embassy_sync::mutex::Mutex;
use embassy_time::Delay;
use grc_radio::sx126x::{Config as RadioConfig, Pins, Sx126x};
use grc_stick::bootloader::key_from_chip_id;
use grc_stick::config::{BOOT_FREQUENCY_HZ, E22_400M30S_FREQUENCY_RANGE_HZ};
use grc_stick::serial::{SerialBuf, low_u64, serial_from_bytes, stm32_chip_id};
use static_cell::StaticCell;

bind_interrupts!(struct Irqs {
    OTG_FS => usb::InterruptHandler<USB_OTG_FS>;
    EXTI8 => exti::InterruptHandler<interrupt::typelevel::EXTI8>;
    EXTI9 => exti::InterruptHandler<interrupt::typelevel::EXTI9>;
    GPDMA1_CHANNEL0 => embassy_stm32::dma::InterruptHandler<peripherals::GPDMA1_CH0>;
    GPDMA1_CHANNEL1 => embassy_stm32::dma::InterruptHandler<peripherals::GPDMA1_CH1>;
});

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

/// The radio SPI clock, as the Zephyr v3 runs it (#69).
const SPI_HZ: u32 = 562_500;

/// The spreading factor, from the build: `GRC_SF=7` or `8` (ADR 0007).
const SPREADING_FACTOR: u8 = match option_env!("GRC_SF") {
    Some(sf) if sf.len() == 1 && sf.as_bytes()[0] == b'8' => 8,
    _ => 7,
};

type RadioSpi = SpiDevice<'static, NoopRawMutex, Spi<'static, Async, Master>, Output<'static>>;
type V3Radio = Sx126x<
    RadioSpi,
    Output<'static>,
    ExtiInput<'static, Async>,
    ExtiInput<'static, Async>,
    Output<'static>,
    Output<'static>,
    Delay,
>;

#[embassy_executor::task]
async fn radio(sx: V3Radio) -> ! {
    grc_board::radio_task::run(sx, async |radio: &mut V3Radio| radio.init().await.is_ok()).await
}

/// The clocks as the Zephyr v3 sets them: a 16 MHz crystal, PLL1 at 288 MHz,
/// 144 MHz for the core and 48 MHz from PLL1 Q for USB.
fn clocks() -> embassy_stm32::Config {
    let mut config = embassy_stm32::Config::default();
    config.rcc.hse = Some(Hse {
        freq: Hertz(16_000_000),
        mode: HseMode::Oscillator,
    });
    config.rcc.pll1 = Some(Pll {
        source: PllSource::HSE,
        prediv: PllPreDiv::DIV1,
        mul: PllMul::MUL18,
        divp: None,
        divq: Some(PllDiv::DIV6),
        divr: Some(PllDiv::DIV2),
    });
    config.rcc.sys = Sysclk::PLL1_R;
    config.rcc.voltage_range = VoltageScale::RANGE1;
    config.rcc.mux.iclksel = mux::Iclksel::PLL1_Q;
    config
}

#[embassy_executor::main]
async fn main(spawner: Spawner) {
    fault::set_stack_limit();
    let p = embassy_stm32::init(clocks());
    #[cfg(feature = "tracing")]
    {
        grc_board::trace::init();
        tracing::info!(version = VERSION_STR, "boot");
    }
    info!("version={}", VERSION_STR);

    // The key and the serial string come from the chip id, read once.
    let chip_id = stm32_chip_id(&uid::uid());
    static SERIAL: StaticCell<SerialBuf> = StaticCell::new();
    let serial = serial_from_bytes(&chip_id, SERIAL.init([0; 32]));
    info!("serial={}", serial);

    // The USB ports come up before the radio starts, so the control port
    // answers even when the radio does not.
    static EP_OUT: StaticCell<[u8; 256]> = StaticCell::new();
    let mut usb_config = UsbConfig::default();
    usb_config.vbus_detection = false; // the board has no VBUS sense pin
    let driver = Driver::new_fs(
        p.USB_OTG_FS,
        Irqs,
        p.PA12,
        p.PA11,
        EP_OUT.init([0; 256]),
        usb_config,
    );
    let (device, control, data) = grc_board::usb::build(driver, serial);
    let (control_tx, control_rx) = control.split();
    let (data_tx, data_rx) = data.split();
    spawner.spawn(unwrap!(tasks::usb(device)));
    spawner.spawn(unwrap!(tasks::control_receive(
        control_rx,
        key_from_chip_id(low_u64(&chip_id)),
        E22_400M30S_FREQUENCY_RANGE_HZ
    )));
    spawner.spawn(unwrap!(tasks::control_transmit(control_tx)));
    spawner.spawn(unwrap!(tasks::data_receive(data_rx)));
    spawner.spawn(unwrap!(tasks::data_transmit(data_tx)));

    // The radio module's supply is held high for the life of the stick.
    static RF_POWER: StaticCell<Output<'static>> = StaticCell::new();
    RF_POWER.init(Output::new(p.PE2, Level::High, Speed::Low));

    let mut spi_config = SpiConfig::default();
    spi_config.frequency = Hertz(SPI_HZ);
    let spi = Spi::new(
        p.SPI1,
        p.PA5,
        p.PA7,
        p.PA6,
        p.GPDMA1_CH0,
        p.GPDMA1_CH1,
        Irqs,
        spi_config,
    );
    static BUS: StaticCell<Mutex<NoopRawMutex, Spi<'static, Async, Master>>> = StaticCell::new();
    let bus = BUS.init(Mutex::new(spi));
    let device = SpiDevice::new(bus, Output::new(p.PC4, Level::High, Speed::VeryHigh));
    let pins = Pins {
        reset: Output::new(p.PE3, Level::High, Speed::Low),
        busy: ExtiInput::new(p.PB9, p.EXTI9, Pull::None, Irqs),
        dio1: ExtiInput::new(p.PB8, p.EXTI8, Pull::None, Irqs),
        tx_enable: Output::new(p.PA2, Level::Low, Speed::Low),
        rx_enable: Output::new(p.PA3, Level::Low, Speed::Low),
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

    loop {
        embassy_time::Timer::after_secs(1).await;
    }
}
