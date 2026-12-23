//! What the RP2350 boards share, so a fix to the boot path is made once: the
//! chip reset, the USB DFU bootloader handoff, trial-boot confirmation, the
//! hardware watchdog feeder, the USB interrupt, the chip identity and
//! (through [`board!`]) the fault handlers and USB tasks. The linker script
//! (`memory.x`) is found through this crate's build script.
#![no_std]

pub use embassy_rp;
pub use grc_board;

use core::cell::RefCell;
use embassy_boot::{BlockingFirmwareState, State};
use embassy_embedded_hal::flash::partition::BlockingPartition;
use embassy_executor::Spawner;
use embassy_rp::bind_interrupts;
use embassy_rp::flash::{Blocking, Flash};
use embassy_rp::otp;
use embassy_rp::peripherals::{FLASH, USB, WATCHDOG};
use embassy_rp::usb::InterruptHandler;
use embassy_rp::watchdog::Watchdog;
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_time::{Duration, Instant, Timer};
use grc_board::bus::Bus;
use grc_bootloader::layout::RP2350;
use grc_bootloader::{
    DFU_MAGIC_0, DFU_MAGIC_1, TRIAL_CONFIRM_TIMEOUT_S, WATCHDOG_FEED_INTERVAL_S, WATCHDOG_TIMEOUT_S,
};
use grc_stick::serial::{ChipId, SerialBuf};
use static_cell::StaticCell;

bind_interrupts!(
    /// The USB controller's interrupt.
    pub struct Irqs {
        USBCTRL_IRQ => InterruptHandler<USB>;
    }
);

type RpFlash = Flash<'static, FLASH, Blocking, { RP2350.flash_size }>;
type StatePartition = BlockingPartition<'static, CriticalSectionRawMutex, RpFlash>;

/// Stored after [`start_boot_guard`] so [`confirm_boot`] can write `BOOT_MAGIC`
/// to the `BOOTLOADER_STATE` partition on `CONFIRM_BOOT`.
static BOOT_STATE: Mutex<
    CriticalSectionRawMutex,
    RefCell<Option<BlockingFirmwareState<'static, StatePartition>>>,
> = Mutex::new(RefCell::new(None));

/// Writes the DFU handoff magic to watchdog scratch registers 0 and 1 and
/// resets the whole chip so `grc-boot-rp2350` enters USB DFU mode.
pub fn reboot_into_dfu() -> ! {
    // SAFETY: The stick is about to reset, so nothing else uses the watchdog afterwards.
    let watchdog = unsafe { WATCHDOG::steal() };
    let mut wdt = Watchdog::new(watchdog);
    wdt.set_scratch(0, DFU_MAGIC_0);
    wdt.set_scratch(1, DFU_MAGIC_1);
    wdt.trigger_reset();
    loop {
        cortex_m::asm::wfe();
    }
}

/// Resets the whole chip, USB controller included, so the host sees the stick
/// leave and come back. `SYSRESETREQ` resets only the cores on the RP2350 and
/// leaves the USB pull-up on, so the host would never notice.
pub fn reset() -> ! {
    // SAFETY: the stick is about to reset, so nothing else uses the watchdog
    // afterwards, and the panic and fault paths never return to code that does.
    let watchdog = unsafe { WATCHDOG::steal() };
    Watchdog::new(watchdog).trigger_reset();
    loop {
        cortex_m::asm::wfe();
    }
}

/// Marks a trial-booted image confirmed in the `BOOTLOADER_STATE` partition so
/// `grc-boot-rp2350` stops automatic rollback on subsequent resets.
pub fn confirm_boot() -> bool {
    BOOT_STATE.lock(|cell| {
        let mut guard = cell.borrow_mut();
        match guard.as_mut() {
            Some(state) => state.mark_booted().is_ok(),
            None => false,
        }
    })
}

#[embassy_executor::task]
async fn watchdog_task(mut watchdog: Watchdog, bus: &'static Bus, trial_boot: bool) -> ! {
    let confirm_deadline = Instant::now() + Duration::from_secs(TRIAL_CONFIRM_TIMEOUT_S);
    let timeout = Duration::from_secs(WATCHDOG_TIMEOUT_S);
    let feed_interval = Duration::from_secs(WATCHDOG_FEED_INTERVAL_S);
    loop {
        watchdog.feed(timeout);
        if trial_boot && !bus.boot_confirmed.signaled() && Instant::now() >= confirm_deadline {
            defmt::warn!("trial boot unconfirmed; resetting to roll back");
            reset();
        }
        Timer::after(feed_interval).await;
    }
}

/// Initializes the bootloader state handle, checks whether this boot is an
/// unconfirmed trial swap, and spawns the hardware watchdog and trial-boot
/// rollback guard task.
pub fn start_boot_guard(
    spawner: &Spawner,
    flash: embassy_rp::Peri<'static, FLASH>,
    watchdog: embassy_rp::Peri<'static, WATCHDOG>,
    bus: &'static Bus,
) {
    static FLASH_MUTEX: StaticCell<Mutex<CriticalSectionRawMutex, RefCell<RpFlash>>> =
        StaticCell::new();
    static ALIGNED: StaticCell<[u8; RP2350.write_size as usize]> = StaticCell::new();
    let flash_ref = FLASH_MUTEX.init(Mutex::new(RefCell::new(Flash::new_blocking(flash))));
    let part = BlockingPartition::new(flash_ref, RP2350.state_offset, RP2350.state_size);
    let mut state = BlockingFirmwareState::new(part, ALIGNED.init([0; RP2350.write_size as usize]));
    let trial_boot = matches!(state.get_state(), Ok(State::Swap));
    defmt::info!("boot_state trial_boot={}", trial_boot);
    BOOT_STATE.lock(|cell| {
        *cell.borrow_mut() = Some(state);
    });

    let mut wdt = Watchdog::new(watchdog);
    wdt.pause_on_debug(true);
    wdt.start(Duration::from_secs(WATCHDOG_TIMEOUT_S));
    spawner.spawn(defmt::unwrap!(watchdog_task(wdt, bus, trial_boot)));
}

/// The chip id and the USB serial string made from it, read once: the key and
/// the serial both come from the id.
pub fn identity() -> (ChipId, &'static str) {
    let chip_id = ChipId::from_u64(defmt::unwrap!(
        otp::get_chipid().map_err(|_| "chip id unreadable")
    ));
    static SERIAL: StaticCell<SerialBuf> = StaticCell::new();
    let serial = chip_id.serial(SERIAL.init([0; 32]));
    defmt::info!("serial={}", serial);
    (chip_id, serial)
}

/// The boot ROM's image block and the panic and fault handlers (which reset
/// the chip): all a binary needs to boot and recover. A board's `main.rs`
/// uses [`board!`], which adds the USB tasks.
#[macro_export]
macro_rules! image_and_faults {
    () => {
        /// The boot ROM reads this block to accept standalone bench binaries.
        #[unsafe(link_section = ".start_block")]
        #[used]
        pub static IMAGE_DEF: $crate::embassy_rp::block::ImageDef =
            $crate::embassy_rp::block::ImageDef::secure_exe();

        $crate::grc_board::fault_handlers!($crate::reset);
    };
}

/// What a board's `main.rs` defines at its root: [`image_and_faults!`] and the
/// USB tasks with `start_usb`.
#[macro_export]
macro_rules! board {
    () => {
        $crate::image_and_faults!();

        $crate::grc_board::board_tasks!(
            $crate::embassy_rp::usb::Driver<'static, $crate::embassy_rp::peripherals::USB>
        );
    };
}
