//! The v3 stick firmware (STM32U575, SX1268 in an E22-400M30S).
//!
//! The tasks and the policy are the v2's, in `grc-board` and the portable
//! crates. This crate owns the clocks, the pins, the USB driver and the
//! executor.
#![no_std]
#![no_main]

mod clocks;
mod fault;
mod tasks;

use core::cell::RefCell;
use defmt::{info, unwrap, warn};
use defmt_rtt as _;
use embassy_boot::{BlockingFirmwareState, State};
use embassy_embedded_hal::flash::partition::BlockingPartition;
use embassy_embedded_hal::shared_bus::asynch::spi::SpiDevice;
use embassy_executor::Spawner;
use embassy_stm32::exti::ExtiInput;
use embassy_stm32::flash::{Blocking, Flash};
use embassy_stm32::gpio::{Level, Output, Pull, Speed};
use embassy_stm32::mode::Async;
use embassy_stm32::peripherals::{self, IWDG, USB_OTG_FS};
use embassy_stm32::spi::mode::Master;
use embassy_stm32::spi::{Config as SpiConfig, Spi};
use embassy_stm32::time::Hertz;
use embassy_stm32::usb::{Config as UsbConfig, Driver};
use embassy_stm32::wdg::IndependentWatchdog;
use embassy_stm32::{bind_interrupts, exti, interrupt, pac, uid, usb};
use embassy_sync::blocking_mutex::Mutex as BlockingMutex;
use embassy_sync::blocking_mutex::raw::{CriticalSectionRawMutex, NoopRawMutex};
use embassy_sync::mutex::Mutex;
use embassy_time::{Delay, Duration, Instant, Timer};
use grc_board::board::Board;
use grc_board::bus::Bus;
use grc_bootloader::layout::STM32U5;
use grc_bootloader::{
    DFU_MAGIC_0, DFU_MAGIC_1, TRIAL_CONFIRM_TIMEOUT_S, WATCHDOG_FEED_INTERVAL_S, WATCHDOG_TIMEOUT_S,
};
use grc_radio::e22_400m30s;
use grc_radio::sx126x::{Pins, Sx126x};
use grc_stick::config::BOOT_FREQUENCY_HZ;
use grc_stick::serial::{ChipId, SerialBuf};
use static_cell::StaticCell;

bind_interrupts!(struct Irqs {
    OTG_FS => usb::InterruptHandler<USB_OTG_FS>;
    EXTI8 => exti::InterruptHandler<interrupt::typelevel::EXTI8>;
    EXTI9 => exti::InterruptHandler<interrupt::typelevel::EXTI9>;
    GPDMA1_CHANNEL0 => embassy_stm32::dma::InterruptHandler<peripherals::GPDMA1_CH0>;
    GPDMA1_CHANNEL1 => embassy_stm32::dma::InterruptHandler<peripherals::GPDMA1_CH1>;
});

grc_board::version!();

/// What the tasks share.
static TASK_BUS: Bus = Bus::new();

/// The radio SPI clock, as the Zephyr v3 runs it (#69).
const SPI_HZ: u32 = 562_500;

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

type StatePartition = BlockingPartition<'static, CriticalSectionRawMutex, Flash<'static, Blocking>>;

static BOOT_STATE: BlockingMutex<
    CriticalSectionRawMutex,
    RefCell<Option<BlockingFirmwareState<'static, StatePartition>>>,
> = BlockingMutex::new(RefCell::new(None));

/// Writes the DFU handoff magic to `TAMP_BKP0R` and `TAMP_BKP1R` and resets so
/// `grc-boot-stm32u5` enters USB DFU mode.
fn reboot_into_dfu() -> ! {
    pac::RCC.ahb3enr().modify(|w| w.set_pwren(true));
    pac::RCC.apb3enr().modify(|w| w.set_rtcapben(true));
    pac::PWR.dbpcr().modify(|w| w.set_dbp(true));
    pac::TAMP.bkpr(0).write(|w| w.set_bkp(DFU_MAGIC_0));
    pac::TAMP.bkpr(1).write(|w| w.set_bkp(DFU_MAGIC_1));
    fault::reset()
}

fn confirm_boot() -> bool {
    BOOT_STATE.lock(|cell| {
        let mut guard = cell.borrow_mut();
        match guard.as_mut() {
            Some(state) => state.mark_booted().is_ok(),
            None => false,
        }
    })
}

#[embassy_executor::task]
async fn watchdog_task(mut wdg: IndependentWatchdog<'static, IWDG>, trial_boot: bool) -> ! {
    let confirm_deadline = Instant::now() + Duration::from_secs(TRIAL_CONFIRM_TIMEOUT_S);
    let feed_interval = Duration::from_secs(WATCHDOG_FEED_INTERVAL_S);
    loop {
        wdg.pet();
        if trial_boot && !TASK_BUS.boot_confirmed.signaled() && Instant::now() >= confirm_deadline {
            warn!("trial boot unconfirmed; resetting to roll back");
            fault::reset();
        }
        Timer::after(feed_interval).await;
    }
}

#[embassy_executor::task]
async fn radio(sx: V3Radio, boot_hz: u32) -> ! {
    grc_board::radio_task::run(sx, &TASK_BUS, boot_hz).await
}

#[embassy_executor::main]
async fn main(spawner: Spawner) {
    fault::set_stack_limit();
    let p = embassy_stm32::init(clocks::clocks());
    pac::DBGMCU.apb1lfzr().modify(|w| w.set_dbg_iwdg_stop(true));
    clocks::enable_instruction_cache();

    static FLASH_MUTEX: StaticCell<
        BlockingMutex<CriticalSectionRawMutex, RefCell<Flash<'static, Blocking>>>,
    > = StaticCell::new();
    static ALIGNED: StaticCell<[u8; STM32U5.write_size as usize]> = StaticCell::new();
    let flash_ref = FLASH_MUTEX.init(BlockingMutex::new(RefCell::new(Flash::new_blocking(
        p.FLASH,
    ))));
    let part = BlockingPartition::new(flash_ref, STM32U5.state_offset, STM32U5.state_size);
    let mut state =
        BlockingFirmwareState::new(part, ALIGNED.init([0; STM32U5.write_size as usize]));
    let trial_boot = matches!(state.get_state(), Ok(State::Swap));
    info!("boot_state trial_boot={}", trial_boot);
    BOOT_STATE.lock(|cell| {
        *cell.borrow_mut() = Some(state);
    });

    let mut wdg = IndependentWatchdog::new(p.IWDG, (WATCHDOG_TIMEOUT_S * 1_000_000) as u32);
    wdg.unleash();
    spawner.spawn(unwrap!(watchdog_task(wdg, trial_boot)));

    #[cfg(feature = "tracing")]
    {
        grc_board::trace::init();
        tracing::info!(version = VERSION_STR, "boot");
    }
    info!("version={}", VERSION_STR);

    // The key and the serial string come from the chip id, read once.
    let chip_id = ChipId::from_stm32_uid(&uid::uid());
    static SERIAL: StaticCell<SerialBuf> = StaticCell::new();
    let serial = chip_id.serial(SERIAL.init([0; 32]));
    info!("serial={}", serial);
    let board = Board {
        chip_id,
        frequency_range_hz: e22_400m30s::FREQUENCY_RANGE_HZ,
        tx_power_range_dbm: e22_400m30s::TX_POWER_RANGE_DBM,
        bootloader: Some(reboot_into_dfu),
        confirm_boot,
        reset: fault::reset,
        board_name: "proves_radio_stick_v3",
        version: VERSION_STR,
    };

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
    tasks::start_usb(&spawner, driver, serial, &TASK_BUS, board);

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
    let config = e22_400m30s::config(grc_board::board::PHY, BOOT_FREQUENCY_HZ);
    spawner.spawn(unwrap!(radio(
        Sx126x::new(device, pins, Delay, config),
        config.frequency_hz
    )));

    #[cfg(feature = "fault-test-panic")]
    #[allow(clippy::panic)] // the point of the fault-test-panic feature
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
