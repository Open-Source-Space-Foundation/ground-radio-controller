//! Cycles per call of the stick's hot paths, read from the Cortex-M33 cycle
//! counter (DWT). A separate binary, so the shipped image stays unchanged and
//! reproducible. Run it with `probe-rs run` and read the RTT lines.
#![no_std]
#![no_main]

include!("../../../bench-cycles-body.rs");

use defmt_rtt as _;
use embassy_executor::Spawner;

grc_rp2350::image_and_faults!();

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    grc_board::fault::set_stack_limit();
    let mut core =
        cortex_m::Peripherals::take().unwrap_or_else(|| panic!("core peripherals taken"));
    core.DCB.enable_trace();
    core.DWT.enable_cycle_counter();
    let _p = embassy_rp::init(Default::default());
    measure().await
}
