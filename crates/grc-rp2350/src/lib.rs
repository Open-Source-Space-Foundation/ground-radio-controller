//! What the RP2350 boards share, so a fix to the boot path is made once: the
//! chip reset, the BOOTSEL reboot and the USB interrupt. The linker script
//! (`memory.x`) is found through this crate's build script.
#![no_std]

use embassy_rp::bind_interrupts;
use embassy_rp::peripherals::USB;
use embassy_rp::usb::InterruptHandler;

bind_interrupts!(
    /// The USB controller's interrupt.
    pub struct Irqs {
        USBCTRL_IRQ => InterruptHandler<USB>;
    }
);

/// Resets into the boot ROM's USB loader (BOOTSEL).
pub fn reboot_into_bootsel() -> ! {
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
