//! `embassy-boot` + `embassy-usb-dfu` bootloader for RP2350 GRC sticks.
#![no_std]
#![no_main]

use core::cell::RefCell;
use defmt::{error, info, warn};
use defmt_rtt as _;
use embassy_boot::{
    AlignedBuffer, BlockingFirmwareUpdater, BootLoaderConfig, FirmwareUpdaterConfig, State,
};
use embassy_boot_rp::{BootLoader, WatchdogFlash};
use embassy_embedded_hal::flash::partition::BlockingPartition;
use embassy_executor::{Executor, Spawner};
use embassy_rp::bind_interrupts;
use embassy_rp::block::ImageDef;
use embassy_rp::flash::{Blocking, Flash};
use embassy_rp::otp;
use embassy_rp::peripherals::{FLASH, USB, WATCHDOG};
use embassy_rp::usb::{Driver, InterruptHandler};
use embassy_rp::watchdog::Watchdog;
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::NoopRawMutex;
use embassy_time::Duration;
use embassy_usb_dfu::Reset;
use grc_bootloader::layout::RP2350;
use grc_bootloader::{DFU_IDLE_TIMEOUT_S, WATCHDOG_TIMEOUT_S, is_dfu_magic, is_valid_vector_table};
use grc_stick::serial::{ChipId, SerialBuf};
use static_cell::StaticCell;

/// The RP2350 boot ROM scans the first 4 KiB of flash for this image block.
#[unsafe(link_section = ".start_block")]
#[used]
pub static IMAGE_DEF: ImageDef = ImageDef::secure_exe();

/// Board-specific 32-byte Ed25519 public key embedded at build time.
static PUBLIC_KEY: &[u8; 32] = include_bytes!(concat!(env!("OUT_DIR"), "/pubkey.bin"));

bind_interrupts!(struct Irqs {
    USBCTRL_IRQ => InterruptHandler<USB>;
});

/// Full-chip RP2350 watchdog reset so USB drops its pull-up cleanly.
fn rp_reset() -> ! {
    // SAFETY: The chip is about to reset; nothing else touches the watchdog afterwards.
    let watchdog = unsafe { WATCHDOG::steal() };
    Watchdog::new(watchdog).trigger_reset();
    loop {
        cortex_m::asm::wfe();
    }
}

#[derive(Clone, Copy)]
struct RpReset;

impl Reset for RpReset {
    fn sys_reset(&self) {
        rp_reset();
    }
}

/// Reads and clears the two watchdog scratch registers used for DFU handoff,
/// and pauses the watchdog when a debug probe halts the core.
fn take_dfu_magic(wdt: &mut Watchdog) -> bool {
    wdt.pause_on_debug(true);
    let w0 = wdt.get_scratch(0);
    let w1 = wdt.get_scratch(1);
    wdt.set_scratch(0, 0);
    wdt.set_scratch(1, 0);
    is_dfu_magic(w0, w1)
}

/// Checks whether the `ACTIVE` slot starts with a plausible ARMv8-M vector table.
fn active_slot_valid() -> bool {
    let base = RP2350.active_addr() as *const u32;
    // SAFETY: `RP2350.active_addr()` is a valid 4-byte-aligned XIP flash address.
    let (sp, reset_vec) = unsafe {
        (
            core::ptr::read_volatile(base),
            core::ptr::read_volatile(base.add(1)),
        )
    };
    is_valid_vector_table(sp, reset_vec, RP2350.ram_range, RP2350.active_range())
}

type RpFlash = Flash<'static, FLASH, Blocking, { RP2350.flash_size }>;
type RpPartition = BlockingPartition<'static, NoopRawMutex, RpFlash>;

#[embassy_executor::task]
async fn dfu_task(
    driver: Driver<'static, USB>,
    serial: &'static str,
    dfu_state: &'static mut grc_bootloader::dfu::GuardedDfuState<RpPartition, RpPartition, RpReset>,
    idle_timeout: Option<Duration>,
) -> ! {
    grc_bootloader::dfu::run_dfu(driver, serial, dfu_state, RpReset, idle_timeout).await
}

fn enter_dfu(
    flash: embassy_rp::Peri<'static, FLASH>,
    usb: embassy_rp::Peri<'static, USB>,
    app_valid: bool,
) -> ! {
    static FLASH_MUTEX: StaticCell<Mutex<NoopRawMutex, RefCell<RpFlash>>> = StaticCell::new();
    let flash = FLASH_MUTEX.init(Mutex::new(RefCell::new(Flash::new_blocking(flash))));

    // If DFU was entered during an unconfirmed trial boot (`State::Swap`),
    // run `prepare_boot` first so `embassy-boot` reverts cleanly and leaves
    // `STATE` ready for a new DFU write.
    let mut state_buf = AlignedBuffer([0_u8; RP2350.erase_size as usize]);
    {
        let mut bl = embassy_boot::BootLoader::new(BootLoaderConfig {
            active: BlockingPartition::new(flash, RP2350.active_offset, RP2350.active_size),
            dfu: BlockingPartition::new(flash, RP2350.dfu_offset, RP2350.dfu_size),
            state: BlockingPartition::new(flash, RP2350.state_offset, RP2350.state_size),
        });
        if matches!(bl.read_state(state_buf.as_mut()), Ok(State::Swap)) {
            warn!("reverting unconfirmed trial boot before entering dfu");
            if let Err(err) = bl.prepare_boot(state_buf.as_mut()) {
                error!("revert before dfu failed: {:?}", err);
            }
        }
    }

    static ALIGNED: StaticCell<[u8; RP2350.write_size as usize]> = StaticCell::new();
    let updater = BlockingFirmwareUpdater::new(
        FirmwareUpdaterConfig {
            dfu: BlockingPartition::new(flash, RP2350.dfu_offset, RP2350.dfu_size),
            state: BlockingPartition::new(flash, RP2350.state_offset, RP2350.state_size),
        },
        ALIGNED.init([0; RP2350.write_size as usize]),
    );

    let chip_id = ChipId::from_u64(otp::get_chipid().unwrap_or(0));
    static SERIAL: StaticCell<SerialBuf> = StaticCell::new();
    let serial = chip_id.serial(SERIAL.init([0; 32]));
    let driver = Driver::new(usb, Irqs);
    let idle = app_valid.then_some(Duration::from_secs(DFU_IDLE_TIMEOUT_S));

    static DFU_STATE: StaticCell<
        grc_bootloader::dfu::GuardedDfuState<RpPartition, RpPartition, RpReset>,
    > = StaticCell::new();
    let dfu_state = DFU_STATE.init(grc_bootloader::dfu::new_state(updater, RpReset, PUBLIC_KEY));

    static EXECUTOR: StaticCell<Executor> = StaticCell::new();
    let executor = EXECUTOR.init(Executor::new());
    executor.run(|spawner: Spawner| {
        spawner.spawn(defmt::unwrap!(dfu_task(driver, serial, dfu_state, idle)));
    });
}

#[cortex_m_rt::entry]
fn main() -> ! {
    let p = embassy_rp::init(Default::default());
    let dfu_requested = {
        let mut wdt = Watchdog::new(p.WATCHDOG);
        take_dfu_magic(&mut wdt)
    };
    let app_valid = active_slot_valid();
    info!(
        "grc-boot-rp2350 dfu_requested={} app_valid={}",
        dfu_requested, app_valid
    );

    if dfu_requested || !app_valid {
        enter_dfu(p.FLASH, p.USB, app_valid);
    }

    // SAFETY: The temporary `Watchdog` above has been dropped and we are the sole owner.
    let watchdog = unsafe { WATCHDOG::steal() };
    let flash = WatchdogFlash::<{ RP2350.flash_size }>::start(
        p.FLASH,
        watchdog,
        Duration::from_secs(WATCHDOG_TIMEOUT_S),
    );
    let flash = Mutex::<NoopRawMutex, _>::new(RefCell::new(flash));
    let config = BootLoaderConfig {
        active: BlockingPartition::new(&flash, RP2350.active_offset, RP2350.active_size),
        dfu: BlockingPartition::new(&flash, RP2350.dfu_offset, RP2350.dfu_size),
        state: BlockingPartition::new(&flash, RP2350.state_offset, RP2350.state_size),
    };
    let loader = BootLoader::<{ RP2350.erase_size as usize }>::prepare(config);
    info!("booting active slot at 0x{:x}", RP2350.active_addr());
    // SAFETY: Interrupts are masked, MSPLIM is cleared, and ACTIVE holds a valid vector table.
    unsafe {
        grc_bootloader::prepare_for_app_jump();
        loader.load(RP2350.active_addr());
    }
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    error!("bootloader panic: {}", defmt::Display2Format(info));
    rp_reset()
}
