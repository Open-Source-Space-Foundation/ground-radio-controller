//! The v2 stick firmware. Step 2 only boots the executor; the tasks arrive in
//! the steps after it.
#![no_std]
#![no_main]

use defmt::info;
use defmt_rtt as _;
use embassy_executor::Spawner;
use embassy_rp::block::ImageDef;
use embassy_time::Timer;
use panic_probe as _;

/// The boot ROM reads this block to accept the image.
#[unsafe(link_section = ".start_block")]
#[used]
pub static IMAGE_DEF: ImageDef = ImageDef::secure_exe();

/// The firmware version: the commit hash, from the build system (§10). The
/// build fails without it.
#[unsafe(link_section = ".version")]
#[used]
static VERSION: [u8; VERSION_STR.len()] = {
    let mut bytes = [0; VERSION_STR.len()];
    let mut i = 0;
    while i < bytes.len() {
        bytes[i] = VERSION_STR.as_bytes()[i];
        i += 1;
    }
    bytes
};
const VERSION_STR: &str = env!("GRC_VERSION");

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    let _peripherals = embassy_rp::init(Default::default());
    info!("version={}", VERSION_STR);
    loop {
        Timer::after_secs(1).await;
    }
}
