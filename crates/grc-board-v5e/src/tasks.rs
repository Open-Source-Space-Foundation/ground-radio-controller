//! The task wrappers; the USB interrupt and the BOOTSEL reboot are shared.

use embassy_rp::peripherals::USB;
use embassy_rp::usb::Driver;

pub(crate) use grc_rp2350::{Irqs, reboot_into_bootsel};

grc_board::board_tasks!(Driver<'static, USB>);
