//! What the v2 and v3 stick firmware share (architecture section 5): the
//! channels between the tasks, the control and data port tasks, the radio
//! task, and the USB identity. A board crate owns the chip: the clocks, the
//! pins, the USB driver, the reset paths and the executor.
//!
//! Embassy tasks cannot be generic, so each board spawns thin task wrappers
//! that call the generic functions here with its own driver type.
#![no_std]

pub mod bus;
pub mod control_port;
pub mod data_port;
pub mod radio_task;
#[cfg(feature = "tracing")]
pub mod trace;
pub mod usb;
