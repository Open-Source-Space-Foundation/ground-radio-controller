//! Cycles per call of the stick's hot paths on the v3 (STM32U575), read from
//! the Cortex-M33 cycle counter (DWT). See the v2's binary of the same name.
#![no_std]
#![no_main]

#[path = "../fault.rs"]
mod fault;

#[path = "../clocks.rs"]
mod clocks;

include!("../../../bench-cycles-body.rs");

use defmt_rtt as _;
use embassy_executor::Spawner;

#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    fault::set_stack_limit();
    let mut core =
        cortex_m::Peripherals::take().unwrap_or_else(|| panic!("core peripherals taken"));
    core.DCB.enable_trace();
    core.DWT.enable_cycle_counter();
    let _p = embassy_stm32::init(clocks::clocks());
    clocks::enable_instruction_cache();
    measure().await
}
