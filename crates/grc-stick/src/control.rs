//! The control port's command handling: what each command does, which events
//! and telemetry it raises, and what is left for the tasks to carry out.

use crate::bootloader::{Bootloader, Input, Outcome};
use crate::config::{BOOTLOADER_ARM_WINDOW_S, MAX_CW_DURATION_S, SPREADING_FACTORS};
use grc_fprime::{
    CmdResponse, Command, ContinuousWaveState, Event, Rejection, Telemetry, TransmitState,
};

/// Something the control task reports to the GDS.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Report {
    /// An event.
    Event(Event),
    /// A telemetry value that changed.
    Telemetry(Telemetry),
}

/// A command delegated to the radio task.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RadioOp {
    /// Retune the radio to this range-checked frequency in hertz.
    SetFreq(u32),
    /// Change the LoRa spreading factor (range-checked).
    SetSpreadingFactor(u8),
    /// Change the radio chip's transmit power in dBm (range-checked).
    SetTxPower(i8),
    /// Report the transmit power in use.
    GetTxPower,
    /// Enable or disable uplink transmission.
    SetTransmit(bool),
    /// Start an unmodulated continuous wave carrier for a clamped duration in seconds.
    StartCw {
        /// Clamped duration in seconds (`1..=MAX_CW_DURATION_S`).
        duration_s: u32,
    },
    /// Stop any active continuous wave carrier.
    StopCw,
}

impl RadioOp {
    /// The dictionary opcode answered once this radio operation finishes.
    #[must_use]
    pub const fn opcode(self) -> u32 {
        match self {
            Self::SetFreq(_) => grc_fprime::opcode::SET_FREQ,
            Self::SetSpreadingFactor(_) => grc_fprime::opcode::SET_SPREADING_FACTOR,
            Self::SetTxPower(_) => grc_fprime::opcode::SET_TX_POWER,
            Self::GetTxPower => grc_fprime::opcode::GET_TX_POWER,
            Self::SetTransmit(_) => grc_fprime::opcode::TRANSMIT,
            Self::StartCw { .. } | Self::StopCw => grc_fprime::opcode::CONTINUOUS_WAVE,
        }
    }
}

/// What the tasks must do after a command.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Effect {
    /// Nothing more.
    None,
    /// Run a radio command, then call [`Control::radio_op_done`].
    Radio(RadioOp),
    /// Flush the TM frame, then reboot into the USB DFU bootloader (section 6.3).
    EnterBootloader,
    /// Mark the trial boot confirmed in flash, then call [`Control::confirm_boot_done`].
    ConfirmBoot,
    /// Flush the TM frame, then warm-restart the stick.
    Restart,
    /// Drop every frame waiting in the uplink queue, then call
    /// [`Control::flush_uplink_done`].
    FlushUplink,
}

/// Command handling state.
#[derive(Debug)]
pub struct Control {
    bootloader: Bootloader,
    dispatched: u32,
    freq_range_hz: (u32, u32),
    tx_power_range_dbm: (i8, i8),
    /// Whether the board can reboot into its bootloader on command.
    bootloader_entry: bool,
    board_name: &'static str,
    version: &'static str,
}

impl Control {
    /// A command handler. `key` is the bootloader key, and `freq_range_hz` and
    /// `tx_power_range_dbm` the `SET_FREQ` and `SET_TX_POWER` ranges of the
    /// board's radio module, ends included.
    #[must_use]
    pub const fn new(key: u32, freq_range_hz: (u32, u32), tx_power_range_dbm: (i8, i8)) -> Self {
        Self {
            bootloader: Bootloader::new(key),
            dispatched: 0,
            freq_range_hz,
            tx_power_range_dbm,
            bootloader_entry: true,
            board_name: "",
            version: "",
        }
    }

    /// Sets the board release name and firmware version reported by `VERSION`.
    #[must_use]
    pub const fn with_identity(mut self, board_name: &'static str, version: &'static str) -> Self {
        self.board_name = board_name;
        self.version = version;
        self
    }

    /// For a board that cannot reboot into its bootloader (the v3): a
    /// `TRIGGER_BOOTLOADER` that would enter it reports `BootloaderUnsupported`
    /// and fails instead.
    #[must_use]
    pub const fn without_bootloader_entry(mut self) -> Self {
        self.bootloader_entry = false;
        self
    }

    /// Handles one decoded command packet at `now_ms`, calling `report` for
    /// each event and telemetry value, in the order the GDS should see them.
    pub fn handle(
        &mut self,
        decoded: Result<Command, Rejection>,
        now_ms: u64,
        report: &mut impl FnMut(Report),
    ) -> Effect {
        let command = match decoded {
            Err(Rejection::Malformed(status)) => {
                report(Report::Event(Event::MalformedCommand { status }));
                return Effect::None;
            }
            Err(Rejection::InvalidOpcode(opcode)) => {
                report(Report::Event(Event::InvalidCommand { opcode }));
                return Effect::None;
            }
            Err(Rejection::BadArguments(opcode)) => {
                self.dispatch(opcode, report);
                report(Report::Event(Event::OpCodeError {
                    opcode,
                    response: CmdResponse::FormatError,
                }));
                return Effect::None;
            }
            Ok(command) => command,
        };
        let opcode = command.opcode();
        self.dispatch(opcode, report);
        match command {
            Command::NoOp => {
                report(Report::Event(Event::NoOpReceived));
                complete(opcode, CmdResponse::Ok, report);
                Effect::None
            }
            Command::Restart => {
                // No response: the stick is about to reset.
                report(Report::Event(Event::Rebooting));
                Effect::Restart
            }
            Command::Version => {
                report(Report::Event(Event::FirmwareVersion {
                    version: self.version,
                }));
                report(Report::Event(Event::BoardName {
                    board: self.board_name,
                }));
                report(Report::Telemetry(Telemetry::FirmwareVersion(self.version)));
                complete(opcode, CmdResponse::Ok, report);
                Effect::None
            }
            Command::SetFreq { freq_hz } => {
                let (low, high) = self.freq_range_hz;
                if freq_hz < low || freq_hz > high {
                    complete(opcode, CmdResponse::ValidationError, report);
                    Effect::None
                } else {
                    Effect::Radio(RadioOp::SetFreq(freq_hz))
                }
            }
            Command::SetSpreadingFactor { sf } => {
                let (low, high) = SPREADING_FACTORS;
                if sf < low || sf > high {
                    complete(opcode, CmdResponse::ValidationError, report);
                    Effect::None
                } else {
                    Effect::Radio(RadioOp::SetSpreadingFactor(sf))
                }
            }
            Command::SetTxPower { dbm } => {
                let (low, high) = self.tx_power_range_dbm;
                if dbm < low || dbm > high {
                    complete(opcode, CmdResponse::ValidationError, report);
                    Effect::None
                } else {
                    Effect::Radio(RadioOp::SetTxPower(dbm))
                }
            }
            Command::GetTxPower => Effect::Radio(RadioOp::GetTxPower),
            Command::Transmit { state } => {
                Effect::Radio(RadioOp::SetTransmit(state == TransmitState::Enabled))
            }
            Command::ContinuousWave { state, duration_s } => match state {
                ContinuousWaveState::On => {
                    if duration_s == 0 {
                        complete(opcode, CmdResponse::ValidationError, report);
                        Effect::None
                    } else {
                        Effect::Radio(RadioOp::StartCw {
                            duration_s: duration_s.min(MAX_CW_DURATION_S),
                        })
                    }
                }
                ContinuousWaveState::Off => Effect::Radio(RadioOp::StopCw),
            },
            Command::ArmBootloader { key } => {
                self.bootloader_command(Input::Arm { key }, opcode, now_ms, report)
            }
            Command::TriggerBootloader { key } => {
                self.bootloader_command(Input::Trigger { key }, opcode, now_ms, report)
            }
            Command::ConfirmBoot { key } => {
                self.bootloader_command(Input::Confirm { key }, opcode, now_ms, report)
            }
            Command::FlushUplink => Effect::FlushUplink,
        }
    }

    /// Answers a `FLUSH` after the control task has drained the uplink queue.
    pub fn flush_uplink_done(&self, dropped: u32, report: &mut impl FnMut(Report)) {
        report(Report::Event(Event::QueueFlushed { dropped }));
        complete(grc_fprime::opcode::FLUSH, CmdResponse::Ok, report);
    }

    /// Answers `CONFIRM_BOOT` after the board writes `BOOT_MAGIC` to flash.
    pub fn confirm_boot_done(&self, ok: bool, report: &mut impl FnMut(Report)) {
        if ok {
            report(Report::Event(Event::BootConfirmed));
            complete(grc_fprime::opcode::CONFIRM_BOOT, CmdResponse::Ok, report);
        } else {
            complete(
                grc_fprime::opcode::CONFIRM_BOOT,
                CmdResponse::ExecutionError,
                report,
            );
        }
    }

    /// Answers a [`RadioOp`] the radio task has finished.
    pub fn radio_op_done(&self, op: RadioOp, ok: bool, report: &mut impl FnMut(Report)) {
        let response = if ok {
            CmdResponse::Ok
        } else {
            CmdResponse::ExecutionError
        };
        complete(op.opcode(), response, report);
    }

    fn dispatch(&mut self, opcode: u32, report: &mut impl FnMut(Report)) {
        report(Report::Event(Event::OpCodeDispatched { opcode, port: 0 }));
        self.dispatched = self.dispatched.saturating_add(1);
        report(Report::Telemetry(Telemetry::CommandsDispatched(
            self.dispatched,
        )));
    }

    fn bootloader_command(
        &mut self,
        input: Input,
        opcode: u32,
        now_ms: u64,
        report: &mut impl FnMut(Report),
    ) -> Effect {
        match self.bootloader.step(input, now_ms) {
            Outcome::KeyRejected { key, expected } => {
                report(Report::Event(Event::BootloaderKeyRejected {
                    key,
                    expected,
                }));
                complete(opcode, CmdResponse::ValidationError, report);
                Effect::None
            }
            Outcome::Armed => {
                report(Report::Event(Event::BootloaderArmed {
                    window_s: BOOTLOADER_ARM_WINDOW_S,
                }));
                complete(opcode, CmdResponse::Ok, report);
                Effect::None
            }
            Outcome::NotArmed => {
                report(Report::Event(Event::BootloaderNotArmed));
                complete(opcode, CmdResponse::ExecutionError, report);
                Effect::None
            }
            Outcome::Entering if !self.bootloader_entry => {
                report(Report::Event(Event::BootloaderUnsupported));
                complete(opcode, CmdResponse::ExecutionError, report);
                Effect::None
            }
            Outcome::Entering => {
                // No response: the stick is about to leave USB.
                report(Report::Event(Event::EnteringBootloader));
                Effect::EnterBootloader
            }
            Outcome::Confirmed => Effect::ConfirmBoot,
        }
    }
}

fn complete(opcode: u32, response: CmdResponse, report: &mut impl FnMut(Report)) {
    let event = if response == CmdResponse::Ok {
        Event::OpCodeCompleted { opcode }
    } else {
        Event::OpCodeError { opcode, response }
    };
    report(Report::Event(event));
}

/// Kani proofs of the radio commands' bounds: `cargo kani -p grc-stick`.
#[cfg(kani)]
mod proofs {
    use super::*;

    const RANGE: (u32, u32) = (410_000_000, 493_000_000);

    /// A carrier the radio task is asked to start lasts 1 to
    /// `MAX_CW_DURATION_S` seconds, whatever duration the command carried.
    ///
    /// Source: project policy: MAX_CW_DURATION_S cap, proves-omni-radio-stick issue #18 (GRC
    /// transmit safety); needed because the chip has no CW timeout: Semtech DS_SX1268 Rev 1.2,
    /// §13.1.9 SetTxContinuousWave, p.78.
    #[kani::proof]
    fn a_continuous_wave_command_is_clamped_to_the_cap() {
        let mut control = Control::new(kani::any(), RANGE);
        let state = if kani::any() {
            ContinuousWaveState::On
        } else {
            ContinuousWaveState::Off
        };
        let command = Command::ContinuousWave {
            state,
            duration_s: kani::any(),
        };
        let effect = control.handle(Ok(command), kani::any(), &mut |_| {});
        if let Effect::Radio(RadioOp::StartCw { duration_s }) = effect {
            assert!(duration_s >= 1 && duration_s <= MAX_CW_DURATION_S);
        }
    }

    /// A retune the radio task is asked for is inside the board's range.
    ///
    /// Source: docs/adr/0006-set-freq-is-range-checked.md; Ebyte E22-400M30S User Manual V1.3, §2
    /// specification, operating frequency 410-493 MHz, p.5.
    #[kani::proof]
    fn a_set_freq_command_stays_in_the_board_range() {
        let low: u32 = kani::any();
        let high: u32 = kani::any();
        let mut control = Control::new(kani::any(), (low, high));
        let command = Command::SetFreq {
            freq_hz: kani::any(),
        };
        let effect = control.handle(Ok(command), kani::any(), &mut |_| {});
        if let Effect::Radio(RadioOp::SetFreq(hz)) = effect {
            assert!(hz >= low && hz <= high);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use grc_fprime::{DeserialStatus, opcode};

    const KEY: u32 = 0x695E_88EE;
    const RANGE: (u32, u32) = (410_000_000, 493_000_000);
    const POWER: (i8, i8) = (-9, 22);

    fn run(
        control: &mut Control,
        decoded: Result<Command, Rejection>,
        now_ms: u64,
    ) -> (Effect, Vec<Report>) {
        let mut reports = Vec::new();
        let effect = control.handle(decoded, now_ms, &mut |r| reports.push(r));
        (effect, reports)
    }

    fn events(reports: &[Report]) -> Vec<Event> {
        reports
            .iter()
            .filter_map(|r| match r {
                Report::Event(e) => Some(*e),
                Report::Telemetry(_) => None,
            })
            .collect()
    }

    #[test]
    fn no_op_is_dispatched_noted_and_completed() {
        let mut control = Control::new(KEY, RANGE, POWER);
        let (effect, reports) = run(&mut control, Ok(Command::NoOp), 0);
        assert_eq!(effect, Effect::None);
        assert_eq!(
            events(&reports),
            [
                Event::OpCodeDispatched {
                    opcode: opcode::CMD_NO_OP,
                    port: 0
                },
                Event::NoOpReceived,
                Event::OpCodeCompleted {
                    opcode: opcode::CMD_NO_OP
                },
            ]
        );
    }

    #[test]
    fn restart_reports_rebooting_without_a_response() {
        let mut control = Control::new(KEY, RANGE, POWER);
        let (effect, reports) = run(&mut control, Ok(Command::Restart), 0);
        assert_eq!(effect, Effect::Restart);
        assert_eq!(
            events(&reports),
            [
                Event::OpCodeDispatched {
                    opcode: opcode::RESTART,
                    port: 0
                },
                Event::Rebooting,
            ]
        );
    }

    #[test]
    fn version_reports_firmware_version_board_name_telemetry_and_completes() {
        let hash = "0123456789abcdef0123456789abcdef01234567-dirty";
        let board = "proves_radio_stick_v2";
        let mut control = Control::new(KEY, RANGE, POWER).with_identity(board, hash);
        let (effect, reports) = run(&mut control, Ok(Command::Version), 0);
        assert_eq!(effect, Effect::None);
        assert_eq!(
            events(&reports),
            [
                Event::OpCodeDispatched {
                    opcode: opcode::VERSION,
                    port: 0
                },
                Event::FirmwareVersion { version: hash },
                Event::BoardName { board },
                Event::OpCodeCompleted {
                    opcode: opcode::VERSION
                },
            ]
        );
        assert!(reports.contains(&Report::Telemetry(Telemetry::FirmwareVersion(hash))));
    }

    #[test]
    fn commands_dispatched_counts_up_and_is_reported_when_it_changes() {
        let mut control = Control::new(KEY, RANGE, POWER);
        run(&mut control, Ok(Command::NoOp), 0);
        let (_, reports) = run(&mut control, Ok(Command::NoOp), 1);
        assert!(reports.contains(&Report::Telemetry(Telemetry::CommandsDispatched(2))));
    }

    #[test]
    fn a_valid_set_freq_asks_the_radio_task_to_retune() {
        let mut control = Control::new(KEY, RANGE, POWER);
        let (effect, reports) = run(
            &mut control,
            Ok(Command::SetFreq {
                freq_hz: 437_000_000,
            }),
            0,
        );
        assert_eq!(effect, Effect::Radio(RadioOp::SetFreq(437_000_000)));
        assert_eq!(events(&reports).len(), 1, "the reply waits for the radio");
    }

    #[test]
    fn a_set_freq_outside_the_band_is_a_validation_error_and_does_not_touch_the_radio() {
        let mut control = Control::new(KEY, RANGE, POWER);
        for freq_hz in [0, 409_999_999, 493_000_001, u32::MAX] {
            let (effect, reports) = run(&mut control, Ok(Command::SetFreq { freq_hz }), 0);
            assert_eq!(effect, Effect::None);
            assert_eq!(
                events(&reports).last(),
                Some(&Event::OpCodeError {
                    opcode: opcode::SET_FREQ,
                    response: CmdResponse::ValidationError
                })
            );
        }
    }

    #[test]
    fn the_band_edges_are_accepted() {
        let mut control = Control::new(KEY, RANGE, POWER);
        for freq_hz in [410_000_000, 493_000_000] {
            let (effect, _) = run(&mut control, Ok(Command::SetFreq { freq_hz }), 0);
            assert_eq!(effect, Effect::Radio(RadioOp::SetFreq(freq_hz)));
        }
    }

    #[test]
    fn a_finished_set_freq_is_answered() {
        let control = Control::new(KEY, RANGE, POWER);
        let mut ok = Vec::new();
        control.radio_op_done(RadioOp::SetFreq(437_000_000), true, &mut |r| ok.push(r));
        assert_eq!(
            ok,
            [Report::Event(Event::OpCodeCompleted {
                opcode: opcode::SET_FREQ
            })]
        );
        let mut failed = Vec::new();
        control.radio_op_done(RadioOp::SetFreq(437_000_000), false, &mut |r| {
            failed.push(r)
        });
        assert_eq!(
            failed,
            [Report::Event(Event::OpCodeError {
                opcode: opcode::SET_FREQ,
                response: CmdResponse::ExecutionError
            })]
        );
    }

    #[test]
    fn a_valid_spreading_factor_asks_the_radio_task_to_change_it() {
        let mut control = Control::new(KEY, RANGE, POWER);
        for sf in [7, 8] {
            let (effect, _) = run(&mut control, Ok(Command::SetSpreadingFactor { sf }), 0);
            assert_eq!(effect, Effect::Radio(RadioOp::SetSpreadingFactor(sf)));
        }
    }

    #[test]
    fn a_spreading_factor_outside_7_and_8_is_a_validation_error_and_does_not_touch_the_radio() {
        let mut control = Control::new(KEY, RANGE, POWER);
        for sf in [0, 6, 9, 12, u8::MAX] {
            let (effect, reports) = run(&mut control, Ok(Command::SetSpreadingFactor { sf }), 0);
            assert_eq!(effect, Effect::None);
            assert_eq!(
                events(&reports).last(),
                Some(&Event::OpCodeError {
                    opcode: opcode::SET_SPREADING_FACTOR,
                    response: CmdResponse::ValidationError
                })
            );
        }
    }

    #[test]
    fn a_tx_power_in_the_range_asks_the_radio_task_to_set_it() {
        let mut control = Control::new(KEY, RANGE, POWER);
        for dbm in [-9, 0, 22] {
            let (effect, _) = run(&mut control, Ok(Command::SetTxPower { dbm }), 0);
            assert_eq!(effect, Effect::Radio(RadioOp::SetTxPower(dbm)));
        }
    }

    #[test]
    fn a_tx_power_outside_the_range_is_a_validation_error_and_does_not_touch_the_radio() {
        let mut control = Control::new(KEY, RANGE, POWER);
        for dbm in [-10, 23, i8::MIN, i8::MAX] {
            let (effect, reports) = run(&mut control, Ok(Command::SetTxPower { dbm }), 0);
            assert_eq!(effect, Effect::None);
            assert!(events(&reports).contains(&Event::OpCodeError {
                opcode: opcode::SET_TX_POWER,
                response: CmdResponse::ValidationError,
            }));
        }
    }

    #[test]
    fn get_tx_power_asks_the_radio_task_which_power_it_uses() {
        let mut control = Control::new(KEY, RANGE, POWER);
        let (effect, _) = run(&mut control, Ok(Command::GetTxPower), 0);
        assert_eq!(effect, Effect::Radio(RadioOp::GetTxPower));
    }

    #[test]
    fn a_finished_spreading_factor_change_is_answered() {
        let control = Control::new(KEY, RANGE, POWER);
        let mut ok = Vec::new();
        control.radio_op_done(RadioOp::SetSpreadingFactor(7), true, &mut |r| ok.push(r));
        assert_eq!(
            ok,
            [Report::Event(Event::OpCodeCompleted {
                opcode: opcode::SET_SPREADING_FACTOR
            })]
        );
    }

    #[test]
    fn a_failed_spreading_factor_change_is_an_execution_error() {
        let control = Control::new(KEY, RANGE, POWER);
        let mut failed = Vec::new();
        control.radio_op_done(RadioOp::SetSpreadingFactor(7), false, &mut |r| {
            failed.push(r)
        });
        assert_eq!(
            failed,
            [Report::Event(Event::OpCodeError {
                opcode: opcode::SET_SPREADING_FACTOR,
                response: CmdResponse::ExecutionError
            })]
        );
    }

    #[test]
    fn transmit_asks_the_radio_task_to_toggle_tx() {
        let mut control = Control::new(KEY, RANGE, POWER);
        let (effect, reports) = run(
            &mut control,
            Ok(Command::Transmit {
                state: TransmitState::Disabled,
            }),
            0,
        );
        assert_eq!(effect, Effect::Radio(RadioOp::SetTransmit(false)));
        assert_eq!(events(&reports).len(), 1, "the reply waits for the radio");

        let (effect, _) = run(
            &mut control,
            Ok(Command::Transmit {
                state: TransmitState::Enabled,
            }),
            1,
        );
        assert_eq!(effect, Effect::Radio(RadioOp::SetTransmit(true)));
    }

    #[test]
    fn a_finished_transmit_command_is_answered() {
        let control = Control::new(KEY, RANGE, POWER);
        let mut ok = Vec::new();
        control.radio_op_done(RadioOp::SetTransmit(false), true, &mut |r| ok.push(r));
        assert_eq!(
            ok,
            [Report::Event(Event::OpCodeCompleted {
                opcode: opcode::TRANSMIT
            })]
        );
        let mut failed = Vec::new();
        control.radio_op_done(RadioOp::SetTransmit(false), false, &mut |r| failed.push(r));
        assert_eq!(
            failed,
            [Report::Event(Event::OpCodeError {
                opcode: opcode::TRANSMIT,
                response: CmdResponse::ExecutionError
            })]
        );
    }

    #[test]
    fn an_unknown_opcode_raises_only_invalid_command() {
        let mut control = Control::new(KEY, RANGE, POWER);
        let (effect, reports) = run(&mut control, Err(Rejection::InvalidOpcode(0x100_0001)), 0);
        assert_eq!(effect, Effect::None);
        assert_eq!(
            reports,
            [Report::Event(Event::InvalidCommand { opcode: 0x100_0001 })]
        );
    }

    #[test]
    fn a_malformed_packet_raises_only_malformed_command() {
        let mut control = Control::new(KEY, RANGE, POWER);
        let (_, reports) = run(
            &mut control,
            Err(Rejection::Malformed(DeserialStatus::BufferEmpty)),
            0,
        );
        assert_eq!(
            reports,
            [Report::Event(Event::MalformedCommand {
                status: DeserialStatus::BufferEmpty
            })]
        );
    }

    #[test]
    fn bad_arguments_are_dispatched_then_fail_with_a_format_error() {
        let mut control = Control::new(KEY, RANGE, POWER);
        let (_, reports) = run(
            &mut control,
            Err(Rejection::BadArguments(opcode::SET_FREQ)),
            0,
        );
        assert_eq!(
            events(&reports),
            [
                Event::OpCodeDispatched {
                    opcode: opcode::SET_FREQ,
                    port: 0
                },
                Event::OpCodeError {
                    opcode: opcode::SET_FREQ,
                    response: CmdResponse::FormatError
                },
            ]
        );
    }

    #[test]
    fn arming_reports_the_window_and_completes() {
        let mut control = Control::new(KEY, RANGE, POWER);
        let (_, reports) = run(&mut control, Ok(Command::ArmBootloader { key: KEY }), 0);
        assert_eq!(
            events(&reports)[1..],
            [
                Event::BootloaderArmed { window_s: 30 },
                Event::OpCodeCompleted {
                    opcode: opcode::ARM_BOOTLOADER
                }
            ]
        );
    }

    #[test]
    fn a_wrong_key_reports_the_expected_one_and_fails_validation() {
        let mut control = Control::new(KEY, RANGE, POWER);
        let (_, reports) = run(&mut control, Ok(Command::TriggerBootloader { key: 7 }), 0);
        assert_eq!(
            events(&reports)[1..],
            [
                Event::BootloaderKeyRejected {
                    key: 7,
                    expected: KEY
                },
                Event::OpCodeError {
                    opcode: opcode::TRIGGER_BOOTLOADER,
                    response: CmdResponse::ValidationError
                },
            ]
        );
    }

    #[test]
    fn trigger_after_arm_enters_the_bootloader_without_a_response() {
        let mut control = Control::new(KEY, RANGE, POWER);
        run(&mut control, Ok(Command::ArmBootloader { key: KEY }), 0);
        let (effect, reports) = run(
            &mut control,
            Ok(Command::TriggerBootloader { key: KEY }),
            1_000,
        );
        assert_eq!(effect, Effect::EnterBootloader);
        assert_eq!(events(&reports).last(), Some(&Event::EnteringBootloader));
    }

    #[test]
    fn confirm_boot_with_right_key_returns_effect_and_completes() {
        let mut control = Control::new(KEY, RANGE, POWER);
        let (effect, reports) = run(&mut control, Ok(Command::ConfirmBoot { key: KEY }), 0);
        assert_eq!(effect, Effect::ConfirmBoot);
        assert_eq!(
            events(&reports),
            [Event::OpCodeDispatched {
                opcode: opcode::CONFIRM_BOOT,
                port: 0
            }]
        );

        let mut ok_reports = Vec::new();
        control.confirm_boot_done(true, &mut |r| ok_reports.push(r));
        assert_eq!(
            events(&ok_reports),
            [
                Event::BootConfirmed,
                Event::OpCodeCompleted {
                    opcode: opcode::CONFIRM_BOOT
                }
            ]
        );

        let mut err_reports = Vec::new();
        control.confirm_boot_done(false, &mut |r| err_reports.push(r));
        assert_eq!(
            events(&err_reports),
            [Event::OpCodeError {
                opcode: opcode::CONFIRM_BOOT,
                response: CmdResponse::ExecutionError
            }]
        );
    }

    #[test]
    fn a_board_without_bootloader_entry_reports_unsupported_and_fails() {
        let mut control = Control::new(KEY, RANGE, POWER).without_bootloader_entry();
        run(&mut control, Ok(Command::ArmBootloader { key: KEY }), 0);
        let (effect, reports) = run(
            &mut control,
            Ok(Command::TriggerBootloader { key: KEY }),
            1_000,
        );
        assert_eq!(effect, Effect::None);
        assert_eq!(
            events(&reports)[1..],
            [
                Event::BootloaderUnsupported,
                Event::OpCodeError {
                    opcode: opcode::TRIGGER_BOOTLOADER,
                    response: CmdResponse::ExecutionError
                },
            ]
        );
    }

    #[test]
    fn trigger_without_arm_reports_not_armed_and_an_execution_error() {
        let mut control = Control::new(KEY, RANGE, POWER);
        let (effect, reports) = run(&mut control, Ok(Command::TriggerBootloader { key: KEY }), 0);
        assert_eq!(effect, Effect::None);
        assert_eq!(
            events(&reports)[1..],
            [
                Event::BootloaderNotArmed,
                Event::OpCodeError {
                    opcode: opcode::TRIGGER_BOOTLOADER,
                    response: CmdResponse::ExecutionError
                },
            ]
        );
    }

    #[test]
    fn flush_uplink_returns_effect_and_completes_with_dropped_count() {
        let mut control = Control::new(KEY, RANGE, POWER);
        let (effect, reports) = run(&mut control, Ok(Command::FlushUplink), 0);
        assert_eq!(effect, Effect::FlushUplink);
        assert_eq!(
            events(&reports),
            [Event::OpCodeDispatched {
                opcode: opcode::FLUSH,
                port: 0
            }]
        );

        let mut done = Vec::new();
        control.flush_uplink_done(5, &mut |r| done.push(r));
        assert_eq!(
            events(&done),
            [
                Event::QueueFlushed { dropped: 5 },
                Event::OpCodeCompleted {
                    opcode: opcode::FLUSH
                },
            ]
        );
    }

    #[test]
    fn continuous_wave_on_rejects_zero_duration_and_clamps_above_max() {
        let mut control = Control::new(KEY, RANGE, POWER);
        let (effect, reports) = run(
            &mut control,
            Ok(Command::ContinuousWave {
                state: ContinuousWaveState::On,
                duration_s: 0,
            }),
            0,
        );
        assert_eq!(effect, Effect::None);
        assert_eq!(
            events(&reports).last(),
            Some(&Event::OpCodeError {
                opcode: opcode::CONTINUOUS_WAVE,
                response: CmdResponse::ValidationError,
            })
        );

        let (effect, _) = run(
            &mut control,
            Ok(Command::ContinuousWave {
                state: ContinuousWaveState::On,
                duration_s: MAX_CW_DURATION_S + 100,
            }),
            1,
        );
        assert_eq!(
            effect,
            Effect::Radio(RadioOp::StartCw {
                duration_s: MAX_CW_DURATION_S,
            })
        );

        let (effect, _) = run(
            &mut control,
            Ok(Command::ContinuousWave {
                state: ContinuousWaveState::Off,
                duration_s: 99,
            }),
            2,
        );
        assert_eq!(effect, Effect::Radio(RadioOp::StopCw));
    }

    #[test]
    fn a_finished_continuous_wave_is_answered() {
        let control = Control::new(KEY, RANGE, POWER);
        let mut ok = Vec::new();
        control.radio_op_done(RadioOp::StartCw { duration_s: 5 }, true, &mut |r| {
            ok.push(r)
        });
        assert_eq!(
            ok,
            [Report::Event(Event::OpCodeCompleted {
                opcode: opcode::CONTINUOUS_WAVE
            })]
        );
        let mut failed = Vec::new();
        control.radio_op_done(RadioOp::StopCw, false, &mut |r| failed.push(r));
        assert_eq!(
            failed,
            [Report::Event(Event::OpCodeError {
                opcode: opcode::CONTINUOUS_WAVE,
                response: CmdResponse::ExecutionError
            })]
        );
    }
}
