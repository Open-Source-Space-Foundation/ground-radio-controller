//! CCSDS framing for the stick: CRC-16/CCITT, TC frame detection, space
//! packets and TM frames.
//!
//! Every function here takes bytes and returns values. There is no I/O and no
//! allocation, and input never panics (architecture section 4.1), so the
//! arithmetic below is checked or saturating and slices are read with `get`.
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

mod crc;
mod space_packet;
mod tc_frame;
mod tm_frame;

pub use crc::crc16;
pub use space_packet::{SpacePacketHeader, TcPacket, parse_tc_packet};
pub use tc_frame::{MAX_TC_FRAME_LEN, Step, TC_RING_LEN, TcFrameDetector, tc_frame_payload};
pub use tm_frame::{TM_FRAME_LEN, TmFrameBuilder};

/// The spacecraft ID the stick answers to on the control port.
pub const SCID: u16 = 0x44;

/// The virtual channel the GDS uses on the control port.
pub const VCID: u8 = 1;
