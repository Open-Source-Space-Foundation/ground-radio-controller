//! Fault recovery: the shared handlers (`grc_board::fault`) with the RP2350's
//! reset.

pub(crate) use grc_board::fault::set_stack_limit;

grc_board::fault_handlers!(grc_rp2350::reset);
