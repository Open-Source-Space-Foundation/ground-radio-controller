//! Cycles per call of the stick's hot paths, read from the Cortex-M33 cycle
//! counter (DWT). A separate binary, so the shipped image stays unchanged and
//! reproducible. Run it with `probe-rs run` and read the RTT lines.
#![no_std]
#![no_main]

#[path = "../fault.rs"]
mod fault;

include!("../../../bench-cycles-body.rs");

use defmt_rtt as _;
use embassy_executor::Spawner;
use embassy_rp::block::ImageDef;

/// The boot ROM reads this block to accept the image.
#[unsafe(link_section = ".start_block")]
#[used]
pub static IMAGE_DEF: ImageDef = ImageDef::secure_exe();

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    fault::set_stack_limit();
    let mut core =
        cortex_m::Peripherals::take().unwrap_or_else(|| panic!("core peripherals taken"));
    core.DCB.enable_trace();
    core.DWT.enable_cycle_counter();
    let _p = embassy_rp::init(Default::default());
    measure().await
}
