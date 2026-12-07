//! The task wrappers.

use embassy_stm32::peripherals::USB_OTG_FS;
use embassy_stm32::usb::Driver;

grc_board::board_tasks!(Driver<'static, USB_OTG_FS>);
