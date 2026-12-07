//! The USB interrupt, the BOOTSEL reboot and the task wrappers.

use embassy_rp::bind_interrupts;
use embassy_rp::peripherals::USB;
use embassy_rp::usb::{Driver, InterruptHandler};

bind_interrupts!(pub(crate) struct Irqs {
    USBCTRL_IRQ => InterruptHandler<USB>;
});

/// Resets into the boot ROM's USB loader (BOOTSEL).
pub(crate) fn reboot_into_bootsel() -> ! {
    embassy_rp::rom_data::reset_to_usb_boot(0, 0);
    loop {
        cortex_m::asm::wfe();
    }
}

grc_board::board_tasks!(Driver<'static, USB>);
