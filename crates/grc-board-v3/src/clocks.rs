//! The chip's clock tree and instruction cache, shared by the firmware and
//! the `bench-cycles` binary.

use embassy_stm32::rcc::{
    Hse, HseMode, LsConfig, Pll, PllDiv, PllMul, PllPreDiv, PllSource, Sysclk, VoltageScale, mux,
};
use embassy_stm32::time::Hertz;

/// The clocks as the Zephyr v3 sets them: a 16 MHz crystal, PLL1 at 288 MHz,
/// 144 MHz for the core and 48 MHz from PLL1 Q for USB, with LSI enabled for
/// IWDG.
pub(crate) fn clocks() -> embassy_stm32::Config {
    let mut config = embassy_stm32::Config::default();
    config.rcc.ls = LsConfig::default_lsi();
    config.rcc.hse = Some(Hse {
        freq: Hertz(16_000_000),
        mode: HseMode::Oscillator,
    });
    config.rcc.pll1 = Some(Pll {
        source: PllSource::HSE,
        prediv: PllPreDiv::DIV1,
        mul: PllMul::MUL18,
        divp: None,
        divq: Some(PllDiv::DIV6),
        divr: Some(PllDiv::DIV2),
    });
    config.rcc.sys = Sysclk::PLL1_R;
    config.rcc.voltage_range = VoltageScale::RANGE1;
    config.rcc.mux.iclksel = mux::Iclksel::PLL1_Q;
    config
}

/// Turns on the instruction cache. `embassy-stm32` leaves it off, so code ran
/// from flash at about 2.3 times the cycles per call; Zephyr turns it on.
/// Idempotent: setting the enable bit again changes nothing.
pub(crate) fn enable_instruction_cache() {
    // Direct mapped (one way), as the measurements ran: the write of `1` used
    // to clear `WAYSEL`, whose reset value is n-way, so it is now explicit.
    embassy_stm32::pac::ICACHE.cr().modify(|cr| {
        cr.set_waysel(embassy_stm32::pac::icache::vals::Waysel::DIRECT_MAPPED);
        cr.set_en(true);
    });
}
