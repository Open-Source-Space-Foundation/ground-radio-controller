//! F Prime packets for the stick: decoding the GDS's commands, and encoding
//! the events and telemetry it sends back.
//!
//! The ids and names come from `dictionary.json`, which `dictionary/` (an FPP
//! model) generates. The same file is the dictionary the GDS loads, so the
//! firmware and the GDS read one source.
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

mod command;
mod report;
mod wire;

pub use command::{
    CmdResponse, Command, ContinuousWaveState, DeserialStatus, Rejection, TransmitState,
    decode_command,
};
pub use report::{
    ContinuousWaveRejectReason, Event, LoRaMode, SendFailureCause, Telemetry, Time, encode_event,
    encode_telemetry,
};

/// The severity of an event, as the GDS shows it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Severity {
    /// A command was dispatched or finished.
    Command,
    /// Something useful for an operator.
    ActivityHi,
    /// Something of lesser use.
    ActivityLo,
    /// A fault an operator should look at.
    WarningHi,
    /// A lesser fault.
    WarningLo,
    /// A fault that resets the stick.
    Fatal,
    /// Detail for debugging.
    Diagnostic,
}

/// An event's id, severity and dictionary name.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EventInfo {
    /// The id the GDS decodes the event by.
    pub id: u32,
    /// The event's severity.
    pub severity: Severity,
    /// The dictionary name.
    pub name: &'static str,
}

/// A telemetry channel's id and dictionary name.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ChannelInfo {
    /// The id the GDS decodes the channel by.
    pub id: u32,
    /// The dictionary name.
    pub name: &'static str,
}

include!(concat!(env!("OUT_DIR"), "/ids.rs"));

/// The space packet APID and F Prime packet descriptor of a command.
pub const APID_COMMAND: u16 = 0;
/// The space packet APID and F Prime packet descriptor of telemetry.
pub const APID_TELEMETRY: u16 = 1;
/// The space packet APID and F Prime packet descriptor of an event.
pub const APID_EVENT: u16 = 2;
