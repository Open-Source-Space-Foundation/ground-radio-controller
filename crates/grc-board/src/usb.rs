//! The two CDC ACM ports (control `if00`, data `if02`), matching the Zephyr
//! stick's identity so the bench and the GDS find them unchanged.

use defmt::info;
use embassy_usb::class::cdc_acm::{CdcAcmClass, Sender, State};
use embassy_usb::driver::Driver;
use embassy_usb::{Builder, Config, Handler, UsbDevice};
use static_cell::StaticCell;

/// USB vendor id, the same pair the Zephyr sticks use.
const VID: u16 = 0x0028;
/// USB product id.
const PID: u16 = 0x000F;
/// CDC ACM packet size on a full-speed bus.
const PACKET: u16 = 64;
/// The same, as a length.
const PACKET_LEN: usize = PACKET as usize;
/// The most one USB transfer to the host carries. macOS 27's CDC driver is
/// reported to drop transfers over 1019 bytes, so a 1024-byte TM frame goes
/// out as two.
const MAX_TRANSFER: usize = 8 * PACKET_LEN;
const _: () = assert!(MAX_TRANSFER.is_multiple_of(PACKET_LEN));

/// The packets that carry `bytes` to the host: transfers of at most
/// [`MAX_TRANSFER`] bytes, each a run of full packets and a short last one.
/// A transfer that ends on a full packet gets a zero-length packet, or the
/// host never sees it end: macOS 27 then delivers nothing (Borrego,
/// 2026-12-27), though Linux does not notice.
fn packets(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    bytes.chunks(MAX_TRANSFER).flat_map(|transfer| {
        let end = transfer.len().is_multiple_of(PACKET_LEN).then_some(&[][..]);
        transfer.chunks(PACKET_LEN).chain(end)
    })
}

/// Writes `bytes` to the host, ending each transfer as `packets` does. False
/// if a packet could not be queued, which leaves part of `bytes` sent. A host
/// that is not reading blocks the write; it does not fail it.
pub async fn write<D: Driver<'static>>(port: &mut Sender<'static, D>, bytes: &[u8]) -> bool {
    for packet in packets(bytes) {
        if port.write_packet(packet).await.is_err() {
            return false;
        }
    }
    true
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

#[cfg(test)]
mod tests {
    use super::packets;

    /// `packets` of `len` bytes has exactly the `expected` lengths.
    fn assert_lengths(len: usize, expected: &[usize]) {
        let bytes = [0_u8; 1024];
        let mut got = packets(&bytes[..len]).map(<[u8]>::len);
        for &want in expected {
            assert_eq!(got.next(), Some(want));
        }
        assert_eq!(got.next(), None);
    }

    #[test]
    fn a_tm_frame_goes_out_as_two_transfers_each_ended_by_a_zero_length_packet() {
        assert_lengths(
            1024,
            &[
                64, 64, 64, 64, 64, 64, 64, 64, 0, 64, 64, 64, 64, 64, 64, 64, 64, 0,
            ],
        );
    }

    #[test]
    fn a_packet_that_fills_its_last_usb_packet_is_ended_by_a_zero_length_packet() {
        assert_lengths(64, &[64, 0]);
        assert_lengths(128, &[64, 64, 0]);
    }

    #[test]
    fn a_short_last_packet_ends_the_transfer_by_itself() {
        assert_lengths(100, &[64, 36]);
        assert_lengths(252, &[64, 64, 64, 60]);
    }

    #[test]
    fn nothing_is_sent_for_nothing() {
        assert_lengths(0, &[]);
    }
}
