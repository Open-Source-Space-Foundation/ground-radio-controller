//! The two CDC ACM ports (control `if00`, data `if02`), matching the Zephyr
//! stick's identity so the bench and the GDS find them unchanged.

use defmt::{info, unwrap};
use embassy_executor::Spawner;
use embassy_rp::peripherals::USB;
use embassy_rp::usb::{Driver, InterruptHandler};
use embassy_rp::{Peri, bind_interrupts};
use embassy_usb::class::cdc_acm::{CdcAcmClass, State};
use embassy_usb::{Builder, Config, Handler};
use static_cell::StaticCell;

bind_interrupts!(struct Irqs {
    USBCTRL_IRQ => InterruptHandler<USB>;
});

/// USB vendor id of the Pico 2 family; the Zephyr stick uses the same pair.
const VID: u16 = 0x0028;
/// USB product id of the Pico 2 family.
const PID: u16 = 0x000F;
/// CDC ACM packet size on a full-speed bus.
const PACKET: u16 = 64;

/// The serial string: the chip ID as 16 upper-case hex digits.
pub(crate) type Serial = [u8; 16];

/// Formats a chip ID as the USB serial string.
pub(crate) fn serial_from_chip_id(id: u64) -> Serial {
    const DIGITS: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = [b'0'; 16];
    for (i, byte) in out.iter_mut().enumerate() {
        let shift = 60_u32.saturating_sub(u32::try_from(i).unwrap_or(0).saturating_mul(4));
        let nibble = usize::try_from((id >> shift) & 0xF).unwrap_or(0);
        *byte = DIGITS.get(nibble).copied().unwrap_or(b'0');
    }
    out
}

struct Events;

impl Handler for Events {
    fn suspended(&mut self, suspended: bool) {
        info!("usb suspended={}", suspended);
    }

    fn reset(&mut self) {
        info!("usb reset");
    }

    fn configured(&mut self, configured: bool) {
        info!("usb configured={}", configured);
    }
}

type Port = CdcAcmClass<'static, Driver<'static, USB>>;

/// Starts USB and spawns one task per port.
pub(crate) fn start(spawner: Spawner, usb: Peri<'static, USB>, serial: &'static str) {
    static CONFIG: StaticCell<[u8; 256]> = StaticCell::new();
    static BOS: StaticCell<[u8; 64]> = StaticCell::new();
    static MSOS: StaticCell<[u8; 64]> = StaticCell::new();
    static CONTROL: StaticCell<[u8; 64]> = StaticCell::new();
    static HANDLER: StaticCell<Events> = StaticCell::new();
    static CTRL_STATE: StaticCell<State> = StaticCell::new();
    static DATA_STATE: StaticCell<State> = StaticCell::new();

    let mut config = Config::new(VID, PID);
    config.manufacturer = Some("F Prime");
    config.product = Some("Ground Radio Controller");
    config.serial_number = Some(serial);
    config.max_power = 100;
    config.max_packet_size_0 = 64;
    config.supports_remote_wakeup = false;
    // Two functions, so the device is composite with interface associations.
    config.device_class = 0xEF;
    config.device_sub_class = 0x02;
    config.device_protocol = 0x01;
    config.composite_with_iads = true;

    let mut builder = Builder::new(
        Driver::new(usb, Irqs),
        config,
        CONFIG.init([0; 256]),
        BOS.init([0; 64]),
        MSOS.init([0; 64]),
        CONTROL.init([0; 64]),
    );
    builder.handler(HANDLER.init(Events));
    let ctrl = CdcAcmClass::new(&mut builder, CTRL_STATE.init(State::new()), PACKET);
    let data = CdcAcmClass::new(&mut builder, DATA_STATE.init(State::new()), PACKET);
    let device = builder.build();

    spawner.spawn(unwrap!(run(device)));
    spawner.spawn(unwrap!(drain(ctrl)));
    spawner.spawn(unwrap!(drain(data)));
}

#[embassy_executor::task]
async fn run(mut device: embassy_usb::UsbDevice<'static, Driver<'static, USB>>) -> ! {
    device.run().await
}

/// Reads and drops what the host writes. The control and data tasks replace
/// this in the steps after bring-up.
#[embassy_executor::task(pool_size = 2)]
async fn drain(mut port: Port) -> ! {
    let mut buf = [0_u8; PACKET as usize];
    loop {
        port.wait_connection().await;
        while port.read_packet(&mut buf).await.is_ok() {}
    }
}

#[cfg(test)]
mod tests {
    use super::serial_from_chip_id;

    #[test]
    fn the_serial_is_the_chip_id_in_upper_case_hex() {
        assert_eq!(
            &serial_from_chip_id(0x2978_79DC_695E_88EE),
            b"297879DC695E88EE"
        );
    }
}
