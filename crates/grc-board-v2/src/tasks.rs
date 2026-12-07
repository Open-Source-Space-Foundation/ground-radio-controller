//! The task wrappers: Embassy tasks cannot be generic, so each one fixes the
//! USB driver type and calls the shared function in `grc-board`.

use embassy_rp::bind_interrupts;
use embassy_rp::peripherals::USB;
use embassy_rp::usb::{Driver, InterruptHandler};
use embassy_usb::UsbDevice;
use embassy_usb::class::cdc_acm::{Receiver, Sender};

bind_interrupts!(pub(crate) struct Irqs {
    USBCTRL_IRQ => InterruptHandler<USB>;
});

type UsbDriver = Driver<'static, USB>;

/// Resets into the boot ROM's USB loader (BOOTSEL).
fn reboot_into_bootsel() -> ! {
    embassy_rp::rom_data::reset_to_usb_boot(0, 0);
    loop {
        cortex_m::asm::wfe();
    }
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
    grc_board::control_port::receive(port, key, range_hz, true).await
}

#[embassy_executor::task]
pub(crate) async fn control_transmit(port: Sender<'static, UsbDriver>) -> ! {
    grc_board::control_port::transmit(port, reboot_into_bootsel).await
}

#[embassy_executor::task]
pub(crate) async fn data_receive(port: Receiver<'static, UsbDriver>) -> ! {
    grc_board::data_port::receive(port).await
}

#[embassy_executor::task]
pub(crate) async fn data_transmit(port: Sender<'static, UsbDriver>) -> ! {
    grc_board::data_port::transmit(port).await
}
