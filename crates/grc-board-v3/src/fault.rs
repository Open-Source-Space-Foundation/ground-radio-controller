//! Fault recovery: the shared handlers (`grc_board::fault`) with the STM32's
//! reset.

pub(crate) use grc_board::fault::set_stack_limit;

/// Resets the whole chip, USB controller included, so the host sees the stick
/// leave and come back.
pub(crate) fn reset() -> ! {
    cortex_m::peripheral::SCB::sys_reset()
}

grc_board::fault_handlers!(reset);
