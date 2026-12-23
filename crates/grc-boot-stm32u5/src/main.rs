//! `embassy-boot` + `embassy-usb-dfu` bootloader for the v3 STM32U575 stick.
#![no_std]
#![no_main]

use core::cell::RefCell;
use defmt::{error, info, warn};
use defmt_rtt as _;
use embassy_boot::{
    AlignedBuffer, BlockingFirmwareUpdater, BootLoaderConfig, FirmwareUpdaterConfig, State,
};
use embassy_boot_stm32::BootLoader;
use embassy_embedded_hal::flash::partition::BlockingPartition;
use embassy_executor::{Executor, Spawner};
use embassy_stm32::flash::{Blocking, Flash};
use embassy_stm32::peripherals::{IWDG, PA11, PA12, USB_OTG_FS};
use embassy_stm32::rcc::{
    Hse, HseMode, LsConfig, Pll, PllDiv, PllMul, PllPreDiv, PllSource, Sysclk, VoltageScale, mux,
};
use embassy_stm32::time::Hertz;
use embassy_stm32::usb::{Config as UsbConfig, Driver};
use embassy_stm32::wdg::IndependentWatchdog;
use embassy_stm32::{Peri, bind_interrupts, pac, uid, usb};
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::NoopRawMutex;
use embassy_time::Duration;
use embassy_usb_dfu::Reset;
use embedded_storage::nor_flash::{ErrorType, NorFlash, ReadNorFlash};
use grc_bootloader::layout::STM32U5;
use grc_bootloader::{DFU_IDLE_TIMEOUT_S, WATCHDOG_TIMEOUT_S, is_dfu_magic, is_valid_vector_table};
use grc_stick::serial::{ChipId, SerialBuf};
use static_cell::StaticCell;

/// Board-specific 32-byte Ed25519 public key embedded at build time.
static PUBLIC_KEY: &[u8; 32] = include_bytes!(concat!(env!("OUT_DIR"), "/pubkey.bin"));

bind_interrupts!(struct Irqs {
    OTG_FS => usb::InterruptHandler<USB_OTG_FS>;
});

#[derive(Clone, Copy)]
struct Stm32Reset;

impl Reset for Stm32Reset {
    fn sys_reset(&self) {
        cortex_m::peripheral::SCB::sys_reset();
    }
}

/// Flash wrapper that pets the STM32 IWDG on every flash operation during swap.
struct IwdgFlash<'d> {
    flash: Flash<'d, Blocking>,
    wdg: IndependentWatchdog<'d, IWDG>,
}

impl ErrorType for IwdgFlash<'_> {
    type Error = <Flash<'static, Blocking> as ErrorType>::Error;
}

impl ReadNorFlash for IwdgFlash<'_> {
    const READ_SIZE: usize = <Flash<'static, Blocking> as ReadNorFlash>::READ_SIZE;

    fn read(&mut self, offset: u32, bytes: &mut [u8]) -> Result<(), Self::Error> {
        self.wdg.pet();
        self.flash.blocking_read(offset, bytes)
    }

    fn capacity(&self) -> usize {
        self.flash.capacity()
    }
}

impl NorFlash for IwdgFlash<'_> {
    const WRITE_SIZE: usize = <Flash<'static, Blocking> as NorFlash>::WRITE_SIZE;
    const ERASE_SIZE: usize = <Flash<'static, Blocking> as NorFlash>::ERASE_SIZE;

    fn erase(&mut self, from: u32, to: u32) -> Result<(), Self::Error> {
        self.wdg.pet();
        self.flash.blocking_erase(from, to)
    }

    fn write(&mut self, offset: u32, bytes: &[u8]) -> Result<(), Self::Error> {
        self.wdg.pet();
        self.flash.blocking_write(offset, bytes)
    }
}

/// Clocks matching `grc-board-v3`, with LSI enabled for IWDG.
fn clocks() -> embassy_stm32::Config {
    let mut config = embassy_stm32::Config::default();
    config.rcc.ls = LsConfig::default_lsi();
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

/// Reads and clears `TAMP_BKP0R` and `TAMP_BKP1R` used for DFU handoff.
fn take_dfu_magic() -> bool {
    pac::RCC.ahb3enr().modify(|w| w.set_pwren(true));
    pac::RCC.apb3enr().modify(|w| w.set_rtcapben(true));
    pac::PWR.dbpcr().modify(|w| w.set_dbp(true));
    let w0 = pac::TAMP.bkpr(0).read().bkp();
    let w1 = pac::TAMP.bkpr(1).read().bkp();
    pac::TAMP.bkpr(0).write(|w| w.set_bkp(0));
    pac::TAMP.bkpr(1).write(|w| w.set_bkp(0));
    is_dfu_magic(w0, w1)
}

/// Checks whether the `ACTIVE` slot starts with a plausible ARMv8-M vector table.
fn active_slot_valid() -> bool {
    let base = STM32U5.active_addr() as *const u32;
    // SAFETY: `STM32U5.active_addr()` is a valid 4-byte-aligned internal flash address.
    let (sp, reset_vec) = unsafe {
        (
            core::ptr::read_volatile(base),
            core::ptr::read_volatile(base.add(1)),
        )
    };
    is_valid_vector_table(sp, reset_vec, STM32U5.ram_range, STM32U5.active_range())
}

type Stm32Partition = BlockingPartition<'static, NoopRawMutex, Flash<'static, Blocking>>;

#[embassy_executor::task]
async fn dfu_task(
    driver: Driver<'static, USB_OTG_FS>,
    serial: &'static str,
    dfu_state: &'static mut grc_bootloader::dfu::GuardedDfuState<
        Stm32Partition,
        Stm32Partition,
        Stm32Reset,
    >,
    idle_timeout: Option<Duration>,
) -> ! {
    grc_bootloader::dfu::run_dfu(driver, serial, dfu_state, Stm32Reset, idle_timeout).await
}

fn enter_dfu(
    flash: Peri<'static, embassy_stm32::peripherals::FLASH>,
    usb_otg: Peri<'static, USB_OTG_FS>,
    pa12: Peri<'static, PA12>,
    pa11: Peri<'static, PA11>,
    app_valid: bool,
) -> ! {
    static FLASH_MUTEX: StaticCell<Mutex<NoopRawMutex, RefCell<Flash<'static, Blocking>>>> =
        StaticCell::new();
    let flash = FLASH_MUTEX.init(Mutex::new(RefCell::new(Flash::new_blocking(flash))));

    // If DFU was entered during an unconfirmed trial boot (`State::Swap`),
    // revert cleanly so `STATE` allows writing a new DFU image.
    let mut state_buf = AlignedBuffer([0_u8; STM32U5.erase_size as usize]);
    {
        let mut bl = embassy_boot::BootLoader::new(BootLoaderConfig {
            active: BlockingPartition::new(flash, STM32U5.active_offset, STM32U5.active_size),
            dfu: BlockingPartition::new(flash, STM32U5.dfu_offset, STM32U5.dfu_size),
            state: BlockingPartition::new(flash, STM32U5.state_offset, STM32U5.state_size),
        });
        if matches!(bl.read_state(state_buf.as_mut()), Ok(State::Swap)) {
            warn!("reverting unconfirmed trial boot before entering dfu");
            if let Err(err) = bl.prepare_boot(state_buf.as_mut()) {
                error!("revert before dfu failed: {:?}", err);
            }
        }
    }

    static ALIGNED: StaticCell<[u8; STM32U5.write_size as usize]> = StaticCell::new();
    let updater = BlockingFirmwareUpdater::new(
        FirmwareUpdaterConfig {
            dfu: BlockingPartition::new(flash, STM32U5.dfu_offset, STM32U5.dfu_size),
            state: BlockingPartition::new(flash, STM32U5.state_offset, STM32U5.state_size),
        },
        ALIGNED.init([0; STM32U5.write_size as usize]),
    );

    let chip_id = ChipId::from_stm32_uid(&uid::uid());
    static SERIAL: StaticCell<SerialBuf> = StaticCell::new();
    let serial = chip_id.serial(SERIAL.init([0; 32]));

    static EP_OUT: StaticCell<[u8; 256]> = StaticCell::new();
    let mut usb_config = UsbConfig::default();
    usb_config.vbus_detection = false;
    let driver = Driver::new_fs(usb_otg, Irqs, pa12, pa11, EP_OUT.init([0; 256]), usb_config);
    let idle = app_valid.then_some(Duration::from_secs(DFU_IDLE_TIMEOUT_S));

    static DFU_STATE: StaticCell<
        grc_bootloader::dfu::GuardedDfuState<Stm32Partition, Stm32Partition, Stm32Reset>,
    > = StaticCell::new();
    let dfu_state = DFU_STATE.init(grc_bootloader::dfu::new_state(
        updater, Stm32Reset, PUBLIC_KEY,
    ));

    static EXECUTOR: StaticCell<Executor> = StaticCell::new();
    let executor = EXECUTOR.init(Executor::new());
    executor.run(|spawner: Spawner| {
        spawner.spawn(defmt::unwrap!(dfu_task(driver, serial, dfu_state, idle)));
    });
}

#[cortex_m_rt::entry]
fn main() -> ! {
    // Freeze IWDG when a debug probe halts the core.
    pac::DBGMCU.apb1lfzr().modify(|w| w.set_dbg_iwdg_stop(true));

    let dfu_requested = take_dfu_magic();
    let app_valid = active_slot_valid();
    info!(
        "grc-boot-stm32u5 dfu_requested={} app_valid={}",
        dfu_requested, app_valid
    );

    if dfu_requested || !app_valid {
        let p = embassy_stm32::init(clocks());
        enter_dfu(p.FLASH, p.USB_OTG_FS, p.PA12, p.PA11, app_valid);
    }

    // Keep SYSCLK on the default MSI clock (do not touch HSE or PLL1) so the
    // application can configure PLL1 cleanly from reset state after the jump.
    let mut boot_cfg = embassy_stm32::Config::default();
    boot_cfg.rcc.ls = LsConfig::default_lsi();
    let p = embassy_stm32::init(boot_cfg);

    let mut wdg = IndependentWatchdog::new(p.IWDG, (WATCHDOG_TIMEOUT_S * 1_000_000) as u32);
    wdg.unleash();
    let flash = IwdgFlash {
        flash: Flash::new_blocking(p.FLASH),
        wdg,
    };
    let flash = Mutex::<NoopRawMutex, _>::new(RefCell::new(flash));
    let config = BootLoaderConfig {
        active: BlockingPartition::new(&flash, STM32U5.active_offset, STM32U5.active_size),
        dfu: BlockingPartition::new(&flash, STM32U5.dfu_offset, STM32U5.dfu_size),
        state: BlockingPartition::new(&flash, STM32U5.state_offset, STM32U5.state_size),
    };
    let loader = BootLoader::prepare::<_, _, _, { STM32U5.erase_size as usize }>(config);
    info!("booting active slot at 0x{:x}", STM32U5.active_addr());
    // SAFETY: SysTick/NVIC are disabled, MSPLIM is cleared, PRIMASK is restored,
    // and ACTIVE holds a valid vector table.
    unsafe {
        grc_bootloader::prepare_for_app_jump();
        loader.load(STM32U5.active_addr());
    }
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    error!("bootloader panic: {}", defmt::Display2Format(info));
    cortex_m::peripheral::SCB::sys_reset()
}
