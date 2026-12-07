//! The stick's behavior: relay policy, command dispatch, the bootloader state
//! machine and the configuration constants.
//!
//! Each state machine is a pure `step(state, input, now) -> (state, actions)`:
//! time comes in as a value, so the tests need no clock and the checks need no
//! hardware.
#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation
)]

pub mod bootloader;
pub mod config;
pub mod control;
pub mod downlink;
pub mod link;
pub mod pool;
pub mod radio;
pub mod serial;
pub mod throttle;
