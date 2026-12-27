//! Encoding events and telemetry as F Prime packets.
//!
//! An event packet is a 2-byte descriptor (2), the event id, an 11-byte time
//! tag and the arguments. A telemetry packet is the same with descriptor 1 and
//! the channel value. Everything is big-endian.

use crate::wire::Writer;
use crate::{APID_EVENT, APID_TELEMETRY};
use crate::{
    CmdResponse, ContinuousWaveState, DeserialStatus, EventInfo, TransmitState, channel, event,
};

/// Maximum length of the `string size 64` fields on `Version` events and
/// telemetry, matching `dictionary/Components.fpp`.
const VERSION_STRING_MAX: usize = 64;

/// The time tag of a report: the uptime, with time base 0 and context 0.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Time {
    /// Whole seconds since boot.
    pub seconds: u32,
    /// Microseconds into the second.
    pub useconds: u32,
}

/// The radio mode in `ConfigurationFailed` (`Zephyr.LoRaMode`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LoRaMode {
    /// Setting up to transmit.
    Transmit = 0,
    /// Setting up to receive.
    Receive = 1,
}

/// Why a radio send failed (`SendFailureCause`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum SendFailureCause {
    /// The radio did not report TX done within the deadline.
    TxTimeout = 0,
    /// The SPI transfer failed.
    SpiError = 1,
    /// A control or interrupt pin failed.
    PinError = 2,
    /// The radio stayed busy past its deadline.
    RadioBusy = 3,
    /// The chip rejected a command or did not report TX done.
    ChipError = 4,
    /// A previous retune or spreading factor change could not be settled.
    CarrierUnsettled = 5,
    /// The driver does not support the requested configuration.
    Unsupported = 6,
    /// The frame could not be built into a LoRa payload.
    InvalidPayload = 7,
}

/// Why `CONTINUOUS_WAVE` was rejected (`ContinuousWaveRejectReason`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContinuousWaveRejectReason {
    /// A transmission is already in flight.
    RadioBusy = 0,
    /// This radio does not support continuous wave mode.
    Unsupported = 1,
    /// The radio failed to enter continuous wave mode or failed at boot.
    RadioFailed = 2,
    /// Transmit is disabled (receive-only mode).
    TransmitDisabled = 3,
}

/// The events the stick raises.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Event {
    /// A command went to its handler.
    OpCodeDispatched {
        /// The command's opcode.
        opcode: u32,
        /// The dispatcher port that took it.
        port: i32,
    },
    /// A command finished with `OK`.
    OpCodeCompleted {
        /// The command's opcode.
        opcode: u32,
    },
    /// A command finished with an error.
    OpCodeError {
        /// The command's opcode.
        opcode: u32,
        /// How it failed.
        response: CmdResponse,
    },
    /// A command packet did not decode.
    MalformedCommand {
        /// Why.
        status: DeserialStatus,
    },
    /// A command had an opcode the stick does not know.
    InvalidCommand {
        /// The opcode.
        opcode: u32,
    },
    /// `CMD_NO_OP` ran.
    NoOpReceived,
    /// The stick is about to warm-restart.
    Rebooting,
    /// The stick booted with its default link settings.
    Booted {
        /// The boot frequency in hertz.
        freq_hz: u32,
        /// The boot LoRa spreading factor.
        sf: u8,
    },
    /// The radio could not be set up.
    ConfigurationFailed {
        /// What it was being set up for.
        mode: LoRaMode,
    },
    /// A send failed.
    SendFailed {
        /// Why the send failed.
        status: SendFailureCause,
    },
    /// The uplink queue was full and a frame was dropped.
    QueueOverflow {
        /// Total uplink frames dropped because the queue was full.
        overflows: u32,
    },
    /// Queued uplink frames were dropped by `FLUSH`.
    QueueFlushed {
        /// Number of queued frames dropped.
        dropped: u32,
    },
    /// The downlink had no buffer for a received packet.
    AllocationFailed {
        /// The size wanted.
        size: u64,
    },
    /// Uplink transmission was enabled.
    TransmitEnabled,
    /// Uplink transmission was disabled.
    TransmitDisabled,
    /// An uplink frame was dropped because transmission is disabled.
    TransmitDropped {
        /// Total uplink frames dropped while TX was disabled.
        dropped: u32,
    },
    /// The uplink had no frame buffer.
    NoBufferAvailable,
    /// A header claimed a frame larger than the stick relays.
    FrameDetectionSizeError {
        /// The claimed size.
        size: u64,
    },
    /// The bootloader was armed.
    BootloaderArmed {
        /// How long it stays armed, in seconds.
        window_s: u32,
    },
    /// A bootloader command had the wrong key.
    BootloaderKeyRejected {
        /// The key given.
        key: u32,
        /// The key expected.
        expected: u32,
    },
    /// `TRIGGER_BOOTLOADER` came while disarmed.
    BootloaderNotArmed,
    /// The stick is about to reboot into the USB DFU bootloader.
    EnteringBootloader,
    /// The board cannot enter its bootloader on command.
    BootloaderUnsupported,
    /// Trial-booted firmware was confirmed in the bootloader state.
    BootConfirmed,
    /// Continuous wave state changed.
    ContinuousWaveChanged {
        /// New state.
        state: ContinuousWaveState,
        /// Bounded duration in seconds (0 when off).
        duration_s: u32,
    },
    /// `CONTINUOUS_WAVE` was rejected.
    ContinuousWaveRejected {
        /// Why it was rejected.
        reason: ContinuousWaveRejectReason,
    },
    /// The transmit power the radio chip took without error, in dBm.
    TxPower {
        /// The power in dBm.
        dbm: i8,
    },
    /// The firmware commit hash, reported by `VERSION`.
    FirmwareVersion {
        /// The commit hash (`<hash>-dirty` when built from an unclean tree).
        version: &'static str,
    },
    /// The board release name, reported by `VERSION`.
    BoardName {
        /// The board's release name from `crates/boards.toml`.
        board: &'static str,
    },
    /// Emitted once at boot with the board name and firmware version.
    BootVersion {
        /// The board's release name from `crates/boards.toml`.
        board: &'static str,
        /// The commit hash (`<hash>-dirty` when built from an unclean tree).
        version: &'static str,
    },
}

impl Event {
    /// The dictionary entry of this event.
    #[must_use]
    pub const fn info(&self) -> EventInfo {
        match self {
            Self::OpCodeDispatched { .. } => event::OP_CODE_DISPATCHED,
            Self::OpCodeCompleted { .. } => event::OP_CODE_COMPLETED,
            Self::OpCodeError { .. } => event::OP_CODE_ERROR,
            Self::MalformedCommand { .. } => event::MALFORMED_COMMAND,
            Self::InvalidCommand { .. } => event::INVALID_COMMAND,
            Self::NoOpReceived => event::NO_OP_RECEIVED,
            Self::Rebooting => event::REBOOTING,
            Self::Booted { .. } => event::BOOTED,
            Self::ConfigurationFailed { .. } => event::CONFIGURATION_FAILED,
            Self::SendFailed { .. } => event::SEND_FAILED,
            Self::QueueOverflow { .. } => event::QUEUE_OVERFLOW,
            Self::QueueFlushed { .. } => event::QUEUE_FLUSHED,
            Self::AllocationFailed { .. } => event::ALLOCATION_FAILED,
            Self::TransmitEnabled => event::TRANSMIT_ENABLED,
            Self::TransmitDisabled => event::TRANSMIT_DISABLED,
            Self::TransmitDropped { .. } => event::TRANSMIT_DROPPED,
            Self::NoBufferAvailable => event::NO_BUFFER_AVAILABLE,
            Self::FrameDetectionSizeError { .. } => event::FRAME_DETECTION_SIZE_ERROR,
            Self::BootloaderArmed { .. } => event::BOOTLOADER_ARMED,
            Self::BootloaderKeyRejected { .. } => event::BOOTLOADER_KEY_REJECTED,
            Self::BootloaderNotArmed => event::BOOTLOADER_NOT_ARMED,
            Self::EnteringBootloader => event::ENTERING_BOOTLOADER,
            Self::BootloaderUnsupported => event::BOOTLOADER_UNSUPPORTED,
            Self::BootConfirmed => event::BOOT_CONFIRMED,
            Self::ContinuousWaveChanged { .. } => event::CONTINUOUS_WAVE_CHANGED,
            Self::ContinuousWaveRejected { .. } => event::CONTINUOUS_WAVE_REJECTED,
            Self::TxPower { .. } => event::TX_POWER,
            Self::FirmwareVersion { .. } => event::FIRMWARE_VERSION,
            Self::BoardName { .. } => event::BOARD_NAME,
            Self::BootVersion { .. } => event::BOOT_VERSION,
        }
    }
}

/// The telemetry channels the stick keeps, with their values.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Telemetry {
    /// Commands dispatched since boot.
    CommandsDispatched(u32),
    /// Frames waiting in the uplink queue.
    UplinkQueueDepth(u32),
    /// Frames dropped because the uplink queue was full.
    QueueOverflows(u32),
    /// Bytes received over the radio.
    BytesReceived(u64),
    /// Bytes sent over the radio.
    BytesSent(u64),
    /// Sends the radio reported as failed.
    SendFailures(u32),
    /// RSSI of the last packet, in dBm.
    LastRssi(i16),
    /// SNR of the last packet, in dB.
    LastSnr(i8),
    /// Carrier offset of the last packet, in Hz.
    LastFreqError(i32),
    /// Whether uplink transmission is enabled.
    TransmitState(TransmitState),
    /// Whether continuous wave transmission is currently active.
    ContinuousWaveActive(ContinuousWaveState),
    /// The transmit power in dBm the radio chip last took without error.
    TxPower(i8),
    /// Firmware commit hash.
    FirmwareVersion(&'static str),
}

fn tag(w: &mut Writer<'_>, descriptor: u16, id: u32, time: Time) {
    w.u16(descriptor);
    w.u32(id);
    w.u16(0); // time base
    w.u8(0); // time context
    w.u32(time.seconds);
    w.u32(time.useconds);
}

/// Writes the event as an F Prime packet into `out` and returns its length,
/// or `None` if `out` is too small.
pub fn encode_event(event: &Event, time: Time, out: &mut [u8]) -> Option<usize> {
    let mut w = Writer::new(out);
    tag(&mut w, APID_EVENT, event.info().id, time);
    match *event {
        Event::OpCodeDispatched { opcode, port } => {
            w.u32(opcode);
            w.i32(port);
        }
        Event::OpCodeCompleted { opcode } | Event::InvalidCommand { opcode } => w.u32(opcode),
        Event::OpCodeError { opcode, response } => {
            w.u32(opcode);
            w.u8(response as u8);
        }
        Event::MalformedCommand { status } => w.u8(status as u8),
        Event::ConfigurationFailed { mode } => w.u8(mode as u8),
        Event::SendFailed { status } => w.u8(status as u8),
        Event::QueueOverflow { overflows } => w.u32(overflows),
        Event::QueueFlushed { dropped } => w.u32(dropped),
        Event::AllocationFailed { size } | Event::FrameDetectionSizeError { size } => w.u64(size),
        Event::TransmitDropped { dropped } => w.u32(dropped),
        Event::BootloaderArmed { window_s } => w.u32(window_s),
        Event::BootloaderKeyRejected { key, expected } => {
            w.u32(key);
            w.u32(expected);
        }
        Event::Booted { freq_hz, sf } => {
            w.u32(freq_hz);
            w.u8(sf);
        }
        Event::ContinuousWaveChanged { state, duration_s } => {
            w.u8(state as u8);
            w.u32(duration_s);
        }
        Event::ContinuousWaveRejected { reason } => w.u8(reason as u8),
        Event::TxPower { dbm } => w.i8(dbm),
        Event::FirmwareVersion { version } => w.string(version, VERSION_STRING_MAX),
        Event::BoardName { board } => w.string(board, VERSION_STRING_MAX),
        Event::BootVersion { board, version } => {
            w.string(board, VERSION_STRING_MAX);
            w.string(version, VERSION_STRING_MAX);
        }
        Event::NoOpReceived
        | Event::Rebooting
        | Event::TransmitEnabled
        | Event::TransmitDisabled
        | Event::NoBufferAvailable
        | Event::BootloaderNotArmed
        | Event::EnteringBootloader
        | Event::BootloaderUnsupported
        | Event::BootConfirmed => {}
    }
    w.finish()
}

/// Writes the channel value as an F Prime packet into `out` and returns its
/// length, or `None` if `out` is too small.
pub fn encode_telemetry(value: &Telemetry, time: Time, out: &mut [u8]) -> Option<usize> {
    let mut w = Writer::new(out);
    let info = match *value {
        Telemetry::CommandsDispatched(_) => channel::COMMANDS_DISPATCHED,
        Telemetry::UplinkQueueDepth(_) => channel::BUFF_QUEUE_DEPTH,
        Telemetry::QueueOverflows(_) => channel::QUEUE_OVERFLOWS,
        Telemetry::BytesReceived(_) => channel::BYTES_RECEIVED,
        Telemetry::BytesSent(_) => channel::BYTES_SENT,
        Telemetry::SendFailures(_) => channel::SEND_FAILURES,
        Telemetry::LastRssi(_) => channel::LAST_RSSI,
        Telemetry::LastSnr(_) => channel::LAST_SNR,
        Telemetry::LastFreqError(_) => channel::LAST_FREQ_ERROR,
        Telemetry::TransmitState(_) => channel::TRANSMIT_STATE,
        Telemetry::ContinuousWaveActive(_) => channel::CONTINUOUS_WAVE_ACTIVE,
        Telemetry::TxPower(_) => channel::TX_POWER,
        Telemetry::FirmwareVersion(_) => channel::FIRMWARE_VERSION,
    };
    tag(&mut w, APID_TELEMETRY, info.id, time);
    match *value {
        Telemetry::CommandsDispatched(v)
        | Telemetry::UplinkQueueDepth(v)
        | Telemetry::QueueOverflows(v)
        | Telemetry::SendFailures(v) => {
            w.u32(v);
        }
        Telemetry::BytesReceived(v) | Telemetry::BytesSent(v) => w.u64(v),
        Telemetry::LastRssi(v) => w.i16(v),
        Telemetry::LastSnr(v) | Telemetry::TxPower(v) => w.i8(v),
        Telemetry::LastFreqError(v) => w.i32(v),
        Telemetry::TransmitState(v) => w.u8(v as u8),
        Telemetry::ContinuousWaveActive(state) => w.u8(state as u8),
        Telemetry::FirmwareVersion(v) => w.string(v, VERSION_STRING_MAX),
    }
    w.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Severity;

    fn encoded(event: &Event) -> Vec<u8> {
        let mut out = [0_u8; 160];
        let len = encode_event(
            event,
            Time {
                seconds: 3,
                useconds: 7,
            },
            &mut out,
        )
        .unwrap();
        out[..len].to_vec()
    }

    #[test]
    fn an_event_packet_has_descriptor_id_time_and_arguments() {
        assert_eq!(
            encoded(&Event::OpCodeCompleted { opcode: 0x100_0000 }),
            [
                0, 2, // descriptor: log
                1, 0, 0, 2, // id 0x1000002
                0, 0, 0, 0, 0, 0, 3, 0, 0, 0, 7, // time: base 0, context 0, 3 s, 7 us
                1, 0, 0, 0, // opcode
            ]
        );
    }

    #[test]
    fn a_response_code_is_one_byte() {
        let bytes = encoded(&Event::OpCodeError {
            opcode: 1,
            response: CmdResponse::ValidationError,
        });
        assert_eq!(&bytes[17..], &[0, 0, 0, 1, 2]);
    }

    #[test]
    fn a_size_argument_is_64_bits_as_the_dictionary_says() {
        let bytes = encoded(&Event::FrameDetectionSizeError { size: 300 });
        assert_eq!(&bytes[17..], &300_u64.to_be_bytes());
    }

    #[test]
    fn a_telemetry_packet_has_descriptor_one_and_the_value() {
        let mut out = [0_u8; 32];
        let len = encode_telemetry(&Telemetry::LastRssi(-60), Time::default(), &mut out).unwrap();
        assert_eq!(&out[..2], &[0, 1]);
        assert_eq!(&out[2..6], &channel::LAST_RSSI.id.to_be_bytes());
        assert_eq!(&out[len - 2..len], &(-60_i16).to_be_bytes());
    }

    #[test]
    fn the_frequency_error_is_a_32_bit_uhf_channel() {
        let mut out = [0_u8; 32];
        let len =
            encode_telemetry(&Telemetry::LastFreqError(-1000), Time::default(), &mut out).unwrap();
        assert_eq!(&out[2..6], &0x1001_7007_u32.to_be_bytes());
        assert_eq!(&out[len - 4..len], &(-1000_i32).to_be_bytes());
    }

    #[test]
    fn signed_values_are_written_big_endian() {
        let mut out = [0_u8; 32];
        let len = encode_telemetry(&Telemetry::LastSnr(-5), Time::default(), &mut out).unwrap();
        assert_eq!(out[len - 1], (-5_i8).to_be_bytes()[0]);
        let bytes = encoded(&Event::OpCodeDispatched {
            opcode: 7,
            port: -1,
        });
        assert_eq!(&bytes[21..], &(-1_i32).to_be_bytes());
    }

    #[test]
    fn send_failed_encodes_cause_as_one_byte() {
        for (cause, wire) in [
            (SendFailureCause::TxTimeout, 0_u8),
            (SendFailureCause::SpiError, 1),
            (SendFailureCause::PinError, 2),
            (SendFailureCause::RadioBusy, 3),
            (SendFailureCause::ChipError, 4),
            (SendFailureCause::CarrierUnsettled, 5),
            (SendFailureCause::Unsupported, 6),
            (SendFailureCause::InvalidPayload, 7),
        ] {
            let bytes = encoded(&Event::SendFailed { status: cause });
            assert_eq!(&bytes[2..6], &event::SEND_FAILED.id.to_be_bytes());
            assert_eq!(&bytes[17..], &[wire]);
        }
    }

    #[test]
    fn uplink_queue_events_and_telemetry_encode_with_dictionary_ids() {
        let overflow = encoded(&Event::QueueOverflow { overflows: 3 });
        assert_eq!(&overflow[2..6], &0x1000_4000_u32.to_be_bytes());
        assert_eq!(&overflow[17..], &3_u32.to_be_bytes());

        let flushed = encoded(&Event::QueueFlushed { dropped: 12 });
        assert_eq!(&flushed[2..6], &0x1000_4001_u32.to_be_bytes());
        assert_eq!(&flushed[17..], &12_u32.to_be_bytes());

        let mut out = [0_u8; 32];
        let len =
            encode_telemetry(&Telemetry::QueueOverflows(9), Time::default(), &mut out).unwrap();
        assert_eq!(&out[2..6], &0x1000_4002_u32.to_be_bytes());
        assert_eq!(&out[len - 4..len], &9_u32.to_be_bytes());
    }

    #[test]
    fn a_buffer_that_is_too_small_gives_none() {
        let mut out = [0_u8; 10];
        assert!(encode_event(&Event::NoOpReceived, Time::default(), &mut out).is_none());
    }

    #[test]
    fn severities_match_the_dictionary() {
        assert_eq!(event::OP_CODE_COMPLETED.severity, Severity::Command);
        assert_eq!(
            event::FRAME_DETECTION_SIZE_ERROR.severity,
            Severity::WarningHi
        );
        assert_eq!(event::BOOTLOADER_KEY_REJECTED.severity, Severity::WarningLo);
        assert_eq!(event::ENTERING_BOOTLOADER.severity, Severity::ActivityHi);
        assert_eq!(event::BOOT_CONFIRMED.severity, Severity::ActivityHi);
        assert_eq!(event::TRANSMIT_ENABLED.severity, Severity::ActivityHi);
        assert_eq!(event::TRANSMIT_DISABLED.severity, Severity::ActivityHi);
        assert_eq!(event::TRANSMIT_DROPPED.severity, Severity::WarningLo);
        assert_eq!(event::REBOOTING.severity, Severity::ActivityHi);
        assert_eq!(event::BOOTED.severity, Severity::ActivityHi);
        assert_eq!(event::FIRMWARE_VERSION.severity, Severity::ActivityHi);
        assert_eq!(event::BOARD_NAME.severity, Severity::ActivityHi);
        assert_eq!(event::BOOT_VERSION.severity, Severity::ActivityHi);
    }

    #[test]
    fn transmit_events_and_telemetry_encode() {
        let enabled = encoded(&Event::TransmitEnabled);
        assert_eq!(&enabled[2..6], &event::TRANSMIT_ENABLED.id.to_be_bytes());
        assert_eq!(enabled.len(), 17);

        let disabled = encoded(&Event::TransmitDisabled);
        assert_eq!(&disabled[2..6], &event::TRANSMIT_DISABLED.id.to_be_bytes());
        assert_eq!(disabled.len(), 17);

        let dropped = encoded(&Event::TransmitDropped { dropped: 42 });
        assert_eq!(&dropped[2..6], &event::TRANSMIT_DROPPED.id.to_be_bytes());
        assert_eq!(&dropped[17..], &42_u32.to_be_bytes());

        let mut out = [0_u8; 32];
        let len = encode_telemetry(
            &Telemetry::TransmitState(TransmitState::Disabled),
            Time::default(),
            &mut out,
        )
        .unwrap();
        assert_eq!(&out[..2], &[0, 1]);
        assert_eq!(&out[2..6], &channel::TRANSMIT_STATE.id.to_be_bytes());
        assert_eq!(&out[17..len], &[0]);

        let len = encode_telemetry(
            &Telemetry::TransmitState(TransmitState::Enabled),
            Time::default(),
            &mut out,
        )
        .unwrap();
        assert_eq!(&out[17..len], &[1]);
    }

    #[test]
    fn rebooting_and_booted_encode_their_ids_and_arguments() {
        let rebooting = encoded(&Event::Rebooting);
        assert_eq!(&rebooting[2..6], &0x0100_1000_u32.to_be_bytes());
        assert_eq!(rebooting.len(), 17);

        let booted = encoded(&Event::Booted {
            freq_hz: 437_400_000,
            sf: 8,
        });
        assert_eq!(&booted[2..6], &0x0100_1001_u32.to_be_bytes());
        assert_eq!(&booted[17..21], &437_400_000_u32.to_be_bytes());
        assert_eq!(&booted[21..], &[8]);
    }

    #[test]
    fn string_events_write_length_prefix_and_raw_utf8_bytes() {
        let hash = "0123456789abcdef0123456789abcdef01234567-dirty";
        let bytes = encoded(&Event::FirmwareVersion { version: hash });
        assert_eq!(&bytes[2..6], &0x0100_2000_u32.to_be_bytes());
        assert_eq!(&bytes[17..19], &46_u16.to_be_bytes());
        assert_eq!(&bytes[19..], hash.as_bytes());

        let board = "proves_flight_control_board_v5e";
        let boot = encoded(&Event::BootVersion {
            board,
            version: hash,
        });
        assert_eq!(&boot[2..6], &0x0100_2002_u32.to_be_bytes());
        let b_end = 19 + board.len();
        assert_eq!(&boot[17..19], &31_u16.to_be_bytes());
        assert_eq!(&boot[19..b_end], board.as_bytes());
        assert_eq!(&boot[b_end..b_end + 2], &46_u16.to_be_bytes());
        assert_eq!(&boot[b_end + 2..], hash.as_bytes());
    }

    #[test]
    fn string_encoding_truncates_to_the_dictionary_size_on_a_char_boundary() {
        const LONG: &str =
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        assert_eq!(LONG.len(), 80);
        let bytes = encoded(&Event::BoardName { board: LONG });
        assert_eq!(&bytes[17..19], &64_u16.to_be_bytes());
        assert_eq!(bytes[19..].len(), 64);

        // 63 ASCII bytes plus a 2-byte UTF-8 character: truncating at 64 would
        // split the character, so it drops to 63 bytes.
        const BOUNDARY: &str =
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\u{00e9}";
        assert_eq!(BOUNDARY.len(), 65);
        let bytes = encoded(&Event::BoardName { board: BOUNDARY });
        assert_eq!(&bytes[17..19], &63_u16.to_be_bytes());
        assert_eq!(bytes[19..].len(), 63);
    }

    #[test]
    fn a_negative_tx_power_is_one_twos_complement_byte() {
        let bytes = encoded(&Event::TxPower { dbm: -9 });
        assert_eq!(&bytes[2..6], &event::TX_POWER.id.to_be_bytes());
        assert_eq!(&bytes[17..], &[0xF7]);
        let mut out = [0_u8; 32];
        let len = encode_telemetry(&Telemetry::TxPower(-9), Time::default(), &mut out).unwrap();
        assert_eq!(&out[2..6], &channel::TX_POWER.id.to_be_bytes());
        assert_eq!(&out[17..len], &[0xF7]);
    }

    #[test]
    fn string_telemetry_writes_length_prefix_and_raw_utf8_bytes() {
        let hash = "0123456789abcdef0123456789abcdef01234567-dirty";
        let mut out = [0_u8; 96];
        let len =
            encode_telemetry(&Telemetry::FirmwareVersion(hash), Time::default(), &mut out).unwrap();
        assert_eq!(&out[..2], &[0, 1]);
        assert_eq!(&out[2..6], &channel::FIRMWARE_VERSION.id.to_be_bytes());
        assert_eq!(&out[17..19], &46_u16.to_be_bytes());
        assert_eq!(&out[19..len], hash.as_bytes());
    }

    #[test]
    fn ids_and_names_equal_the_ones_in_the_f_prime_dictionary() {
        assert_eq!(
            opcode_of("CdhCore.cmdDisp.CMD_NO_OP"),
            crate::opcode::CMD_NO_OP
        );
        assert_eq!(
            opcode_of("ReferenceDeployment.uhf.TRANSMIT"),
            crate::opcode::TRANSMIT
        );
        assert_eq!(crate::opcode::TRANSMIT, 0x1001_700B);
        assert_eq!(
            opcode_of("CdhCore.fatalHandler.RESTART"),
            crate::opcode::RESTART
        );
        assert_eq!(crate::opcode::RESTART, 0x0100_1000);
        assert_eq!(opcode_of("CdhCore.version.VERSION"), crate::opcode::VERSION);
        assert_eq!(crate::opcode::VERSION, 0x0100_2000);
        assert_eq!(event::REBOOTING.name, "CdhCore.fatalHandler.Rebooting");
        assert_eq!(event::REBOOTING.id, 0x0100_1000);
        assert_eq!(event::BOOTED.name, "CdhCore.fatalHandler.Booted");
        assert_eq!(event::BOOTED.id, 0x0100_1001);
        assert_eq!(
            event::FIRMWARE_VERSION.name,
            "CdhCore.version.FirmwareVersion"
        );
        assert_eq!(event::FIRMWARE_VERSION.id, 0x0100_2000);
        assert_eq!(event::BOARD_NAME.name, "CdhCore.version.BoardName");
        assert_eq!(event::BOARD_NAME.id, 0x0100_2001);
        assert_eq!(event::BOOT_VERSION.name, "CdhCore.version.BootVersion");
        assert_eq!(event::BOOT_VERSION.id, 0x0100_2002);
        assert_eq!(event::OP_CODE_ERROR.name, "CdhCore.cmdDisp.OpCodeError");
        assert_eq!(event::OP_CODE_ERROR.id, 0x100_0003);
        assert_eq!(
            event::TRANSMIT_ENABLED.name,
            "ReferenceDeployment.uhf.TransmitEnabled"
        );
        assert_eq!(event::TRANSMIT_ENABLED.id, 0x1001_7005);
        assert_eq!(
            event::TRANSMIT_DISABLED.name,
            "ReferenceDeployment.uhf.TransmitDisabled"
        );
        assert_eq!(event::TRANSMIT_DISABLED.id, 0x1001_7006);
        assert_eq!(
            event::TRANSMIT_DROPPED.name,
            "ReferenceDeployment.uhf.TransmitDropped"
        );
        assert_eq!(event::TRANSMIT_DROPPED.id, 0x1001_7007);
        assert_eq!(channel::LAST_SNR.name, "ReferenceDeployment.uhf.LastSnr");
        assert_eq!(
            channel::TRANSMIT_STATE.name,
            "ReferenceDeployment.uhf.TransmitState"
        );
        assert_eq!(channel::TRANSMIT_STATE.id, 0x1001_7005);
        assert_eq!(
            channel::BUFF_QUEUE_DEPTH.name,
            "ReferenceDeployment.uplinkComQueue.buffQueueDepth"
        );
        assert_eq!(
            opcode_of("ReferenceDeployment.uplinkComQueue.FLUSH"),
            crate::opcode::FLUSH
        );
        assert_eq!(crate::opcode::FLUSH, 0x1000_4000);
        assert_eq!(
            event::QUEUE_OVERFLOW.name,
            "ReferenceDeployment.uplinkComQueue.QueueOverflow"
        );
        assert_eq!(event::QUEUE_OVERFLOW.severity, Severity::WarningHi);
        assert_eq!(
            event::QUEUE_FLUSHED.name,
            "ReferenceDeployment.uplinkComQueue.QueueFlushed"
        );
        assert_eq!(event::QUEUE_FLUSHED.severity, Severity::ActivityHi);
        assert_eq!(
            channel::QUEUE_OVERFLOWS.name,
            "ReferenceDeployment.uplinkComQueue.QueueOverflows"
        );
        assert_eq!(channel::QUEUE_OVERFLOWS.id, 0x1000_4002);
        assert_eq!(
            opcode_of("ReferenceDeployment.uhf.CONTINUOUS_WAVE"),
            0x1001_700C
        );
        assert_eq!(event::CONTINUOUS_WAVE_CHANGED.id, 0x1001_7008);
        assert_eq!(event::CONTINUOUS_WAVE_REJECTED.id, 0x1001_7009);
        assert_eq!(channel::CONTINUOUS_WAVE_ACTIVE.id, 0x1001_7006);
        // 0x1001700D and 0x1001700E are free in the v1 F Prime dictionary too,
        // so a v1-dictionary GDS cannot reach them by another name.
        assert_eq!(
            opcode_of("ReferenceDeployment.uhf.SET_TX_POWER"),
            0x1001_700D
        );
        assert_eq!(
            opcode_of("ReferenceDeployment.uhf.GET_TX_POWER"),
            0x1001_700E
        );
        assert_eq!(event::TX_POWER.id, 0x1001_700A);
        assert_eq!(channel::TX_POWER.id, 0x1001_7008);
        assert_eq!(
            channel::FIRMWARE_VERSION.name,
            "CdhCore.version.FirmwareVersion"
        );
        assert_eq!(channel::FIRMWARE_VERSION.id, 0x0100_2000);
        assert_eq!(
            opcode_of("ReferenceDeployment.bootloaderTrigger.CONFIRM_BOOT"),
            crate::opcode::CONFIRM_BOOT
        );
        assert_eq!(crate::opcode::CONFIRM_BOOT, 0x1001_E002);
        assert_eq!(
            event::BOOT_CONFIRMED.name,
            "ReferenceDeployment.bootloaderTrigger.BootConfirmed"
        );
        assert_eq!(event::BOOT_CONFIRMED.id, 0x1001_E005);
    }

    #[test]
    fn continuous_wave_events_and_telemetry_encode_their_arguments() {
        let changed = encoded(&Event::ContinuousWaveChanged {
            state: ContinuousWaveState::On,
            duration_s: 12,
        });
        assert_eq!(&changed[17..], &[1, 0, 0, 0, 12]);
        let rejected = encoded(&Event::ContinuousWaveRejected {
            reason: ContinuousWaveRejectReason::Unsupported,
        });
        assert_eq!(&rejected[17..], &[1]);
        let mut out = [0_u8; 32];
        let len = encode_telemetry(
            &Telemetry::ContinuousWaveActive(ContinuousWaveState::On),
            Time::default(),
            &mut out,
        )
        .unwrap();
        assert_eq!(out[len - 1], 1);
    }

    fn opcode_of(name: &str) -> u32 {
        let json: serde_json::Value =
            serde_json::from_str(include_str!("../dictionary.json")).unwrap();
        let command = json["commands"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["name"] == name)
            .unwrap();
        u32::try_from(command["opcode"].as_u64().unwrap()).unwrap()
    }
}
