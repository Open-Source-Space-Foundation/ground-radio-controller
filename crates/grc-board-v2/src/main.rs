//! The v2 stick firmware.
//!
//! Bring-up (step 3 of the implementation plan): the version over RTT, a
//! `tracing` subscriber, fault recovery and the two USB ports. The control and
//! data tasks come in the steps after it.
#![no_std]
#![no_main]

mod fault;
mod trace;
mod usb;

use defmt::{info, unwrap};
use defmt_rtt as _;
use embassy_executor::Spawner;
use embassy_rp::block::ImageDef;
use embassy_rp::otp;
use embassy_time::Timer;
use static_cell::StaticCell;

/// The boot ROM reads this block to accept the image.
#[unsafe(link_section = ".start_block")]
#[used]
pub static IMAGE_DEF: ImageDef = ImageDef::secure_exe();

/// The firmware version: the commit hash, from the build system (§10). The
/// build fails without it.
const VERSION_STR: &str = env!("GRC_VERSION");

/// The same string in flash, so a probe attached after boot can read it.
#[used]
#[unsafe(link_section = ".rodata.grc_version")]
static VERSION: [u8; VERSION_STR.len()] = {
    let mut bytes = [0; VERSION_STR.len()];
    let mut i = 0;
    while i < bytes.len() {
        bytes[i] = VERSION_STR.as_bytes()[i];
        i += 1;
    }
    bytes
};

#[embassy_executor::main]
async fn main(spawner: Spawner) {
    fault::set_stack_limit();
    let p = embassy_rp::init(Default::default());
    trace::init();
    tracing::info!(version = VERSION_STR, "boot");
    info!("version={}", VERSION_STR);

    let chip_id = unwrap!(otp::get_chipid().map_err(|_| "chip id unreadable"));
    static SERIAL: StaticCell<usb::Serial> = StaticCell::new();
    let serial = SERIAL.init(usb::serial_from_chip_id(chip_id));
    let serial = unwrap!(core::str::from_utf8(serial).map_err(|_| "serial is not text"));
    info!("serial={}", serial);

    usb::start(spawner, p.USB, serial);

    #[cfg(feature = "fault-test-panic")]
    {
        Timer::after_secs(8).await;
        panic!("forced panic");
    }
    #[cfg(feature = "fault-test-overflow")]
    {
        Timer::after_secs(8).await;
        core::hint::black_box(fault::overflow_stack(0));
    }
    #[allow(unreachable_code)]
    loop {
        Timer::after_secs(1).await;
    }
}
