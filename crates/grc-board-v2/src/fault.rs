//! Fault recovery: the shared handlers (`grc_board::fault`) with the RP2350's
//! reset.

pub(crate) use grc_board::fault::set_stack_limit;

/// Resets the whole chip, USB controller included, so the host sees the stick
/// leave and come back. `SYSRESETREQ` resets only the cores on the RP2350 and
/// leaves the USB pull-up on, so the host would never notice.
pub(crate) fn reset() -> ! {
    // SAFETY: the stick is about to reset, so nothing else uses the watchdog
    // afterwards, and the panic and fault paths never return to code that does.
    let watchdog = unsafe { embassy_rp::peripherals::WATCHDOG::steal() };
    embassy_rp::watchdog::Watchdog::new(watchdog).trigger_reset();
    loop {
        cortex_m::asm::wfe();
    }
}

grc_board::fault_handlers!(reset);
