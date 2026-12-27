//! Decoding the commands the stick keeps.

use crate::opcode;
use crate::wire::Reader;

/// The command response codes (`Fw.CmdResponse`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CmdResponse {
    /// The command ran.
    Ok = 0,
    /// The opcode is not one the stick knows.
    InvalidOpcode = 1,
    /// An argument is out of range.
    ValidationError = 2,
    /// The arguments did not decode.
    FormatError = 3,
    /// The command was understood but failed.
    ExecutionError = 4,
}

/// Why a packet did not decode (`Fw.DeserialStatus`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DeserialStatus {
    /// The packet ended before it should have.
    BufferEmpty = 3,
    /// A value was not valid.
    FormatError = 4,
    /// The size did not match.
    SizeMismatch = 5,
}

/// Whether uplink transmission is enabled (`TransmitState`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TransmitState {
    /// Uplink frames are dropped instead of transmitted.
    Disabled = 0,
    /// Uplink frames are transmitted normally.
    Enabled = 1,
}

/// Continuous wave transmission state (`ContinuousWaveState`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContinuousWaveState {
    /// Carrier off.
    Off = 0,
    /// Unmodulated carrier on.
    On = 1,
}

/// A command the stick runs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Command {
    /// `CMD_NO_OP`: do nothing, and answer.
    NoOp,
    /// `RESTART`: warm-restart the stick. Returns no response because the stick
    /// resets.
    Restart,
    /// `VERSION`: report the firmware version and board name.
    Version,
    /// `SET_FREQ`: retune the radio.
    SetFreq {
        /// The new frequency in hertz.
        freq_hz: u32,
    },
    /// `SET_SPREADING_FACTOR`: change the LoRa spreading factor.
    SetSpreadingFactor {
        /// The new spreading factor.
        sf: u8,
    },
    /// `SET_TX_POWER`: change the radio chip's transmit power.
    SetTxPower {
        /// The new power in dBm.
        dbm: i8,
    },
    /// `GET_TX_POWER`: report the transmit power in use.
    GetTxPower,
    /// `TRANSMIT`: enable or disable uplink transmission.
    Transmit {
        /// The desired transmit state.
        state: TransmitState,
    },
    /// `CONTINUOUS_WAVE`: start or stop an unmodulated carrier.
    ContinuousWave {
        /// Target carrier state.
        state: ContinuousWaveState,
        /// Maximum duration in seconds when turning on.
        duration_s: u32,
    },
    /// `ARM_BOOTLOADER`: start the arm window.
    ArmBootloader {
        /// The key, the last 4 bytes of the chip id.
        key: u32,
    },
    /// `TRIGGER_BOOTLOADER`: reboot into the USB DFU bootloader if armed.
    TriggerBootloader {
        /// The key, the last 4 bytes of the chip id.
        key: u32,
    },
    /// `CONFIRM_BOOT`: mark a trial-booted image as confirmed so rollback stops.
    ConfirmBoot {
        /// The key, the last 4 bytes of the chip id.
        key: u32,
    },
    /// `FLUSH`: drop every frame waiting in the uplink queue.
    FlushUplink,
}

impl Command {
    /// The opcode the GDS addressed.
    #[must_use]
    pub const fn opcode(&self) -> u32 {
        match self {
            Self::NoOp => opcode::CMD_NO_OP,
            Self::Restart => opcode::RESTART,
            Self::Version => opcode::VERSION,
            Self::SetFreq { .. } => opcode::SET_FREQ,
            Self::SetSpreadingFactor { .. } => opcode::SET_SPREADING_FACTOR,
            Self::SetTxPower { .. } => opcode::SET_TX_POWER,
            Self::GetTxPower => opcode::GET_TX_POWER,
            Self::Transmit { .. } => opcode::TRANSMIT,
            Self::ContinuousWave { .. } => opcode::CONTINUOUS_WAVE,
            Self::ArmBootloader { .. } => opcode::ARM_BOOTLOADER,
            Self::TriggerBootloader { .. } => opcode::TRIGGER_BOOTLOADER,
            Self::ConfirmBoot { .. } => opcode::CONFIRM_BOOT,
            Self::FlushUplink => opcode::FLUSH,
        }
    }
}

/// Why a command packet was not run.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Rejection {
    /// The packet is not a command, or too short for a descriptor and opcode.
    /// The GDS sees `MalformedCommand`.
    Malformed(DeserialStatus),
    /// The opcode is not one the stick keeps. The GDS sees `InvalidCommand`.
    InvalidOpcode(u32),
    /// The opcode is known but its arguments do not decode. The GDS sees
    /// `OpCodeError` with `FORMAT_ERROR`.
    BadArguments(u32),
}

/// Decodes the data of a command space packet: a 2-byte descriptor (0), a
/// 4-byte opcode and the arguments.
///
/// # Errors
///
/// A [`Rejection`] saying which event the GDS should see.
#[cfg_attr(feature = "no-panic", no_panic::no_panic)]
pub fn decode_command(data: &[u8]) -> Result<Command, Rejection> {
    let mut reader = Reader::new(data);
    let (Some(descriptor), Some(op)) = (reader.u16(), reader.u32()) else {
        return Err(Rejection::Malformed(DeserialStatus::BufferEmpty));
    };
    if descriptor != crate::APID_COMMAND {
        return Err(Rejection::Malformed(DeserialStatus::FormatError));
    }
    let command = match op {
        opcode::CMD_NO_OP => Some(Command::NoOp),
        opcode::RESTART => Some(Command::Restart),
        opcode::VERSION => Some(Command::Version),
        opcode::SET_FREQ => reader.u32().map(|freq_hz| Command::SetFreq { freq_hz }),
        opcode::SET_SPREADING_FACTOR => reader.u8().map(|sf| Command::SetSpreadingFactor { sf }),
        opcode::SET_TX_POWER => reader.u8().map(|b| Command::SetTxPower {
            dbm: i8::from_be_bytes([b]),
        }),
        opcode::GET_TX_POWER => Some(Command::GetTxPower),
        opcode::TRANSMIT => reader.u8().and_then(|v| match v {
            0 => Some(Command::Transmit {
                state: TransmitState::Disabled,
            }),
            1 => Some(Command::Transmit {
                state: TransmitState::Enabled,
            }),
            _ => None,
        }),
        opcode::CONTINUOUS_WAVE => {
            let state = match reader.u8() {
                Some(0) => Some(ContinuousWaveState::Off),
                Some(1) => Some(ContinuousWaveState::On),
                _ => None,
            };
            match (state, reader.u32()) {
                (Some(state), Some(duration_s)) => {
                    Some(Command::ContinuousWave { state, duration_s })
                }
                _ => None,
            }
        }
        opcode::ARM_BOOTLOADER => reader.u32().map(|key| Command::ArmBootloader { key }),
        opcode::TRIGGER_BOOTLOADER => reader.u32().map(|key| Command::TriggerBootloader { key }),
        opcode::CONFIRM_BOOT => reader.u32().map(|key| Command::ConfirmBoot { key }),
        opcode::FLUSH => Some(Command::FlushUplink),
        _ => return Err(Rejection::InvalidOpcode(op)),
    };
    match command {
        Some(command) if reader.remaining() == 0 => Ok(command),
        _ => Err(Rejection::BadArguments(op)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet_data(opcode: u32, args: &[u8]) -> Vec<u8> {
        [&[0, 0][..], &opcode.to_be_bytes(), args].concat()
    }

    #[test]
    fn a_command_knows_its_opcode() {
        assert_eq!(Command::NoOp.opcode(), opcode::CMD_NO_OP);
        assert_eq!(Command::Restart.opcode(), opcode::RESTART);
        assert_eq!(Command::Version.opcode(), opcode::VERSION);
        assert_eq!(Command::SetFreq { freq_hz: 1 }.opcode(), opcode::SET_FREQ);
        assert_eq!(
            Command::SetSpreadingFactor { sf: 8 }.opcode(),
            opcode::SET_SPREADING_FACTOR
        );
        assert_eq!(
            Command::Transmit {
                state: TransmitState::Enabled,
            }
            .opcode(),
            opcode::TRANSMIT
        );
        assert_eq!(
            Command::ContinuousWave {
                state: ContinuousWaveState::On,
                duration_s: 5,
            }
            .opcode(),
            opcode::CONTINUOUS_WAVE
        );
        assert_eq!(
            Command::ArmBootloader { key: 1 }.opcode(),
            opcode::ARM_BOOTLOADER
        );
        assert_eq!(
            Command::TriggerBootloader { key: 1 }.opcode(),
            opcode::TRIGGER_BOOTLOADER
        );
        assert_eq!(
            Command::ConfirmBoot { key: 1 }.opcode(),
            opcode::CONFIRM_BOOT
        );
        assert_eq!(Command::FlushUplink.opcode(), opcode::FLUSH);
    }

    #[test]
    fn flush_decodes_with_no_arguments() {
        assert_eq!(
            decode_command(&packet_data(opcode::FLUSH, &[])),
            Ok(Command::FlushUplink)
        );
        assert_eq!(
            decode_command(&packet_data(opcode::FLUSH, &[0])),
            Err(Rejection::BadArguments(opcode::FLUSH))
        );
    }

    #[test]
    fn cmd_no_op_decodes() {
        assert_eq!(
            decode_command(&packet_data(opcode::CMD_NO_OP, &[])),
            Ok(Command::NoOp)
        );
    }

    #[test]
    fn restart_decodes_with_no_arguments() {
        assert_eq!(
            decode_command(&packet_data(opcode::RESTART, &[])),
            Ok(Command::Restart)
        );
        assert_eq!(
            decode_command(&packet_data(opcode::RESTART, &[0])),
            Err(Rejection::BadArguments(opcode::RESTART))
        );
    }

    #[test]
    fn version_decodes() {
        assert_eq!(
            decode_command(&packet_data(opcode::VERSION, &[])),
            Ok(Command::Version)
        );
        assert_eq!(
            decode_command(&packet_data(opcode::VERSION, &[0])),
            Err(Rejection::BadArguments(opcode::VERSION))
        );
    }

    #[test]
    fn set_freq_decodes_its_argument() {
        let data = packet_data(opcode::SET_FREQ, &437_400_000_u32.to_be_bytes());
        assert_eq!(
            decode_command(&data),
            Ok(Command::SetFreq {
                freq_hz: 437_400_000
            })
        );
    }

    #[test]
    fn set_spreading_factor_decodes_its_argument() {
        assert_eq!(
            decode_command(&packet_data(opcode::SET_SPREADING_FACTOR, &[7])),
            Ok(Command::SetSpreadingFactor { sf: 7 })
        );
    }

    #[test]
    fn set_tx_power_decodes_a_negative_power() {
        assert_eq!(
            decode_command(&packet_data(opcode::SET_TX_POWER, &[0xF7])),
            Ok(Command::SetTxPower { dbm: -9 })
        );
    }

    #[test]
    fn get_tx_power_takes_no_argument() {
        assert_eq!(
            decode_command(&packet_data(opcode::GET_TX_POWER, &[])),
            Ok(Command::GetTxPower)
        );
    }

    #[test]
    fn a_set_spreading_factor_without_its_argument_is_a_bad_argument() {
        assert_eq!(
            decode_command(&packet_data(opcode::SET_SPREADING_FACTOR, &[])),
            Err(Rejection::BadArguments(opcode::SET_SPREADING_FACTOR))
        );
    }

    #[test]
    fn transmit_decodes_disabled_and_enabled() {
        assert_eq!(
            decode_command(&packet_data(opcode::TRANSMIT, &[0])),
            Ok(Command::Transmit {
                state: TransmitState::Disabled
            })
        );
        assert_eq!(
            decode_command(&packet_data(opcode::TRANSMIT, &[1])),
            Ok(Command::Transmit {
                state: TransmitState::Enabled
            })
        );
    }

    #[test]
    fn continuous_wave_decodes_state_and_duration() {
        let mut on = vec![1];
        on.extend_from_slice(&15_u32.to_be_bytes());
        assert_eq!(
            decode_command(&packet_data(opcode::CONTINUOUS_WAVE, &on)),
            Ok(Command::ContinuousWave {
                state: ContinuousWaveState::On,
                duration_s: 15,
            })
        );
        let mut off = vec![0];
        off.extend_from_slice(&0_u32.to_be_bytes());
        assert_eq!(
            decode_command(&packet_data(opcode::CONTINUOUS_WAVE, &off)),
            Ok(Command::ContinuousWave {
                state: ContinuousWaveState::Off,
                duration_s: 0,
            })
        );
    }

    #[test]
    fn transmit_with_invalid_or_missing_argument_is_a_bad_argument() {
        for args in [&[][..], &[2], &[u8::MAX], &[1, 0]] {
            assert_eq!(
                decode_command(&packet_data(opcode::TRANSMIT, args)),
                Err(Rejection::BadArguments(opcode::TRANSMIT))
            );
        }
    }

    #[test]
    fn continuous_wave_rejects_unknown_state_or_short_args() {
        let mut invalid = vec![2];
        invalid.extend_from_slice(&5_u32.to_be_bytes());
        assert_eq!(
            decode_command(&packet_data(opcode::CONTINUOUS_WAVE, &invalid)),
            Err(Rejection::BadArguments(opcode::CONTINUOUS_WAVE))
        );
        assert_eq!(
            decode_command(&packet_data(opcode::CONTINUOUS_WAVE, &[1, 0, 0])),
            Err(Rejection::BadArguments(opcode::CONTINUOUS_WAVE))
        );
    }

    #[test]
    fn the_bootloader_commands_decode_their_key() {
        let key = 0x1234_5678_u32.to_be_bytes();
        assert_eq!(
            decode_command(&packet_data(opcode::ARM_BOOTLOADER, &key)),
            Ok(Command::ArmBootloader { key: 0x1234_5678 })
        );
        assert_eq!(
            decode_command(&packet_data(opcode::TRIGGER_BOOTLOADER, &key)),
            Ok(Command::TriggerBootloader { key: 0x1234_5678 })
        );
        assert_eq!(
            decode_command(&packet_data(opcode::CONFIRM_BOOT, &key)),
            Ok(Command::ConfirmBoot { key: 0x1234_5678 })
        );
    }

    #[test]
    fn a_dropped_command_is_an_invalid_opcode() {
        // CMD_NO_OP_STRING, which the stick no longer has.
        assert_eq!(
            decode_command(&packet_data(0x100_0001, &[])),
            Err(Rejection::InvalidOpcode(0x100_0001))
        );
    }

    #[test]
    fn a_short_argument_is_a_bad_argument() {
        assert_eq!(
            decode_command(&packet_data(opcode::SET_FREQ, &[1, 2])),
            Err(Rejection::BadArguments(opcode::SET_FREQ))
        );
    }

    #[test]
    fn extra_bytes_after_the_arguments_are_a_bad_argument() {
        assert_eq!(
            decode_command(&packet_data(opcode::CMD_NO_OP, &[1])),
            Err(Rejection::BadArguments(opcode::CMD_NO_OP))
        );
    }

    #[test]
    fn a_packet_too_short_for_an_opcode_is_malformed() {
        assert_eq!(
            decode_command(&[0, 0, 1]),
            Err(Rejection::Malformed(DeserialStatus::BufferEmpty))
        );
    }

    #[test]
    fn a_packet_that_is_not_a_command_is_malformed() {
        let mut data = packet_data(opcode::CMD_NO_OP, &[]);
        data[1] = 1;
        assert_eq!(
            decode_command(&data),
            Err(Rejection::Malformed(DeserialStatus::FormatError))
        );
    }

    #[test]
    fn the_recorded_gds_commands_decode() {
        // From research/bench/gds-session/tc-from-gds.bin: seven CMD_NO_OP, then
        // CMD_NO_OP_STRING (dropped), then SET_FREQ.
        let recorded = include_bytes!("../../../research/bench/gds-session/tc-from-gds.bin");
        let mut decoded = Vec::new();
        let mut at = 0;
        while at + 5 <= recorded.len() {
            let len = (usize::from(recorded[at + 2] & 3) << 8 | usize::from(recorded[at + 3])) + 1;
            let packet = grc_ccsds::tc_frame_payload(&recorded[at..at + len]).unwrap();
            let parsed = grc_ccsds::parse_tc_packet(packet).unwrap();
            decoded.push(decode_command(parsed.data));
            at += len;
        }
        assert_eq!(decoded.len(), 9);
        assert!(decoded[..7].iter().all(|c| *c == Ok(Command::NoOp)));
        assert_eq!(decoded[7], Err(Rejection::InvalidOpcode(0x100_0001)));
        assert_eq!(
            decoded[8],
            Ok(Command::SetFreq {
                freq_hz: 437_400_000
            })
        );
    }
}
