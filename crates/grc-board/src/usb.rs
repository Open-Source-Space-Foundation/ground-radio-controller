//! The two CDC ACM ports (control `if00`, data `if02`), matching the Zephyr
//! stick's identity so the bench and the GDS find them unchanged.

use defmt::info;
use embassy_usb::class::cdc_acm::{CdcAcmClass, State};
use embassy_usb::driver::Driver;
use embassy_usb::{Builder, Config, Handler, UsbDevice};
use static_cell::StaticCell;

/// USB vendor id, the same pair the Zephyr sticks use.
const VID: u16 = 0x0028;
/// USB product id.
const PID: u16 = 0x000F;
/// CDC ACM packet size on a full-speed bus.
const PACKET: u16 = 64;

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

/// A CDC ACM port on the USB driver.
pub type Port<D> = CdcAcmClass<'static, D>;

/// Builds the USB device with the control and data ports. The board spawns a
/// task that runs the returned device; it enumerates as soon as that runs,
/// before the radio starts.
pub fn build<D: Driver<'static>>(
    driver: D,
    serial: &'static str,
) -> (UsbDevice<'static, D>, Port<D>, Port<D>) {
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
        driver,
        config,
        CONFIG.init([0; 256]),
        BOS.init([0; 64]),
        MSOS.init([0; 64]),
        CONTROL.init([0; 64]),
    );
    builder.handler(HANDLER.init(Events));
    let ctrl = CdcAcmClass::new(&mut builder, CTRL_STATE.init(State::new()), PACKET);
    let data = CdcAcmClass::new(&mut builder, DATA_STATE.init(State::new()), PACKET);
    (builder.build(), ctrl, data)
}
