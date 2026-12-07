//! The task wrappers: Embassy tasks cannot be generic, so each one fixes the
//! USB driver type and calls the shared function in `grc-board`.

use embassy_stm32::peripherals::USB_OTG_FS;
use embassy_stm32::usb::Driver;
use embassy_usb::UsbDevice;
use embassy_usb::class::cdc_acm::{Receiver, Sender};

type UsbDriver = Driver<'static, USB_OTG_FS>;

/// The v3 has no remote bootloader entry (`Control::without_bootloader_entry`
/// keeps this from being called); a reset is the safe answer if it ever is.
fn reboot() -> ! {
    crate::fault::reset()
}

#[embassy_executor::task]
pub(crate) async fn usb(mut device: UsbDevice<'static, UsbDriver>) -> ! {
    device.run().await
}

#[embassy_executor::task]
pub(crate) async fn control_receive(
    port: Receiver<'static, UsbDriver>,
    key: u32,
    range_hz: (u32, u32),
) -> ! {
    grc_board::control_port::receive(port, key, range_hz, false).await
}

#[embassy_executor::task]
pub(crate) async fn control_transmit(port: Sender<'static, UsbDriver>) -> ! {
    grc_board::control_port::transmit(port, reboot).await
}

#[embassy_executor::task]
pub(crate) async fn data_receive(port: Receiver<'static, UsbDriver>) -> ! {
    grc_board::data_port::receive(port).await
}

#[embassy_executor::task]
pub(crate) async fn data_transmit(port: Sender<'static, UsbDriver>) -> ! {
    grc_board::data_port::transmit(port).await
}
