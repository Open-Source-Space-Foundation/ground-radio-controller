//! What the stick firmware of every board (v1, v2, v3 and v5e) shares (architecture section 5): the
//! channels between the tasks, the control and data port tasks, the radio
//! task, and the USB identity. A board crate owns the chip: the clocks, the
//! pins, the USB driver, the reset paths and the executor.
//!
//! Embassy tasks cannot be generic, so each board spawns thin task wrappers
//! that call the generic functions here with its own driver type.
#![no_std]

#[cfg(test)]
extern crate std;

#[cfg(test)]
pub(crate) static MOCK_CLOCK_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub mod board;
#[doc(hidden)]
pub use defmt;
pub use embassy_usb;
pub mod bus;
pub mod control_port;
pub mod data_port;
pub mod fault;
pub mod radio_task;
pub mod tasks;
#[cfg(feature = "tracing")]
pub mod trace;
pub mod usb;
pub mod version;
