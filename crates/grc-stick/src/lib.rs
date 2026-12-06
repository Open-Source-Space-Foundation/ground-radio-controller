//! The stick's behavior: relay policy, command dispatch, the bootloader state
//! machine and the configuration constants.
//!
//! Each state machine is a pure `step(state, input, now) -> (state, actions)`.
#![no_std]
#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation
)]
