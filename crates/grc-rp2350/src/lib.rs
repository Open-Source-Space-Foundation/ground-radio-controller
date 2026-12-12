//! What the RP2350 boards share, so a fix to the boot path is made once: the
//! chip reset, the BOOTSEL reboot, the USB interrupt, the chip identity and
//! (through [`board!`]) the image block, the fault handlers and the USB
//! tasks. The linker script (`memory.x`) is found through this crate's build
//! script.
#![no_std]

pub use embassy_rp;
pub use grc_board;

use embassy_rp::bind_interrupts;
use embassy_rp::otp;
use embassy_rp::peripherals::USB;
use embassy_rp::usb::InterruptHandler;
use grc_stick::serial::{ChipId, SerialBuf};
use static_cell::StaticCell;

bind_interrupts!(
    /// The USB controller's interrupt.
    pub struct Irqs {
        USBCTRL_IRQ => InterruptHandler<USB>;
    }
);

/// Text that `scripts/remote-flash.sh` looks for in a UF2 before it flashes
/// it. Its presence shows only that the image links the BOOTSEL reboot; the
/// HIL tests prove that TRIGGER_BOOTLOADER reaches it. It matches the
/// EnteringBootloader event, so F Prime images carried it too.
const REMOTE_ENTRY_MARKER: &str = "Rebooting into the ROM USB bootloader";

/// Resets into the boot ROM's USB loader (BOOTSEL).
pub fn reboot_into_bootsel() -> ! {
    // Only a board that wires this function links it, so only images that
    // can enter BOOTSEL remotely carry the marker.
    core::hint::black_box(REMOTE_ENTRY_MARKER);
    embassy_rp::rom_data::reset_to_usb_boot(0, 0);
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
    let watchdog = unsafe { embassy_rp::peripherals::WATCHDOG::steal() };
    embassy_rp::watchdog::Watchdog::new(watchdog).trigger_reset();
    loop {
        cortex_m::asm::wfe();
    }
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
        /// The boot ROM reads this block to accept the image.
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
