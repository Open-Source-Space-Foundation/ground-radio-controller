//! The radio task's state machine (architecture section 6.1).
//!
//! It is a pure function of the state, an input and the time. The task awaits
//! the real events, feeds them in, and carries out the action it gets back, so
//! the policy is tested without a radio and without a clock.
//!
//! The behavior is today's, plus one change: a failed RX re-arm is retried
//! every 5 ms, up to 10 times, and then the stick resets. Today a failed
//! re-arm leaves the radio deaf until the next send or command.

use crate::config::{RX_REARM_DELAY_MS, RX_REARM_RETRIES};
use grc_fprime::ContinuousWaveRejectReason;

/// Where the radio task is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    /// Receiving, waiting for an uplink frame or a command.
    Listening,
    /// A send is in progress (one await in the task).
    Sending,
    /// A send finished; RX is re-armed at `deadline_ms` unless a frame or a
    /// command comes first.
    ReArmWait {
        /// When to re-arm, in the task's milliseconds.
        deadline_ms: u64,
    },
    /// Transmitting an unmodulated continuous wave carrier until `deadline_ms`
    /// or an explicit stop command.
    ContinuousWave {
        /// When to stop transmitting and resume reception, in milliseconds.
        deadline_ms: u64,
    },
    /// The radio did not start at boot. Frames are dropped and `SET_FREQ`
    /// fails, each reported when it happens.
    Failed,
}

/// What happened.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Input {
    /// An uplink frame is ready.
    Uplink,
    /// `SET_FREQ` with a range-checked frequency.
    SetFreq(u32),
    /// `SET_SPREADING_FACTOR` with a range-checked spreading factor.
    SetSpreadingFactor(u8),
    /// `SET_TX_POWER` with a range-checked power in dBm.
    SetTxPower(i8),
    /// `TRANSMIT`: enable or disable uplink transmission.
    SetTransmit(bool),
    /// `CONTINUOUS_WAVE` on, bounded by `duration_ms`.
    StartCw {
        /// Requested carrier duration in milliseconds.
        duration_ms: u64,
    },
    /// `CONTINUOUS_WAVE` off.
    StopCw,
    /// The radio received a packet.
    Packet,
    /// The send finished.
    TxDone,
    /// The send failed or timed out.
    TxError,
    /// The time passed; the task feeds this when a deadline is due.
    Tick,
    /// RX started.
    RxStarted,
    /// RX failed to start.
    RxStartFailed,
    /// The boot-time radio setup gave up.
    InitFailed,
    /// A retune failed, so RX is not running: retry the start.
    RetuneFailed,
    /// A packet could not be read from the chip, so RX cannot be trusted:
    /// retry the start.
    RxLost,
    /// The chip was read well but held no packet to deliver (a CRC error, or
    /// a wake-up with nothing in it).
    NoPacket,
}

/// What the task does next.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    /// Nothing.
    None,
    /// Stop RX, prepend the link header, send the frame.
    Send,
    /// Stop RX, set the frequency, start RX, reply to the command.
    Retune(u32),
    /// Stop RX, set the spreading factor, start RX, reply to the command.
    SetSpreadingFactor(u8),
    /// Stop RX, set the transmit power, start RX, report it, reply.
    SetTxPower(i8),
    /// Update transmit state, emit event and telemetry, reply to the command.
    SetTransmit(bool),
    /// Drop the frame without transmitting because TX is disabled.
    DropTxDisabled,
    /// Handle the received packet: strip the header, hand it to the downlink.
    Deliver,
    /// A send finished: count the bytes and clear the event throttles.
    SentOk,
    /// A send failed: drop the frame, count it, report `SendFailed` (throttled).
    SentFailed,
    /// Configure and start RX.
    StartRx,
    /// RX did not start: report `ConfigurationFailed(Receive)` (throttled). The
    /// state is ReArmWait with a new deadline.
    RxRetry,
    /// Too many RX start or packet read failures in a row: log and reset.
    Reset,
    /// Drop the frame, count it and report `ConfigurationFailed` (throttled).
    DropFrame,
    /// Reply `EXECUTION_ERROR` to a radio command.
    RejectCommand,
    /// Start continuous wave transmission.
    StartCw,
    /// Extend an already-active continuous wave carrier's deadline without restarting TX.
    ExtendCw,
    /// Stop continuous wave transmission and restore reception.
    StopCw,
    /// Stop continuous wave transmission, disable TX, and restore reception.
    StopCwAndDisableTx,
    /// Reject `CONTINUOUS_WAVE` with the given reason.
    RejectCw(ContinuousWaveRejectReason),
}

/// The radio task's policy.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Machine {
    state: State,
    /// RX starts that failed in a row.
    rx_failures: u8,
    /// Packet reads that failed in a row. A restart that works does not clear
    /// it: only a packet that reads well does.
    rx_lost: u8,
    /// Whether uplink transmission is enabled. Boots `true` and is not
    /// persisted across reboots.
    tx_enabled: bool,
}

impl Default for Machine {
    fn default() -> Self {
        Self::new()
    }
}

impl Machine {
    /// A machine that has just started RX.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            state: State::Listening,
            rx_failures: 0,
            rx_lost: 0,
            tx_enabled: true,
        }
    }

    /// The current state.
    #[must_use]
    pub const fn state(&self) -> State {
        self.state
    }

    /// Whether uplink transmission is enabled.
    #[must_use]
    pub const fn tx_enabled(&self) -> bool {
        self.tx_enabled
    }

    /// Whether the radio task should pull frames from the uplink queue.
    #[must_use]
    pub const fn accepts_uplink(&self) -> bool {
        !matches!(self.state, State::ContinuousWave { .. })
    }

    /// Whether the radio task should wait on the radio's RX interrupt pin.
    #[must_use]
    pub const fn accepts_irq(&self) -> bool {
        matches!(self.state, State::Listening)
    }

    /// Next timer deadline in task milliseconds, if any.
    #[must_use]
    pub const fn deadline_ms(&self) -> Option<u64> {
        match self.state {
            State::ReArmWait { deadline_ms } | State::ContinuousWave { deadline_ms } => {
                Some(deadline_ms)
            }
            State::Listening | State::Sending | State::Failed => None,
        }
    }

    /// Takes `input` at `now_ms` and returns what to do.
    pub fn step(&mut self, input: Input, now_ms: u64) -> Action {
        match (self.state, input) {
            (_, Input::InitFailed) => {
                self.state = State::Failed;
                Action::None
            }
            (State::Failed, Input::Uplink) => Action::DropFrame,
            (
                State::Failed,
                Input::SetFreq(_)
                | Input::SetSpreadingFactor(_)
                | Input::SetTxPower(_)
                | Input::SetTransmit(_),
            ) => Action::RejectCommand,
            (State::Failed, Input::StartCw { .. }) => {
                Action::RejectCw(ContinuousWaveRejectReason::RadioFailed)
            }
            (State::Failed, _) => Action::None,

            (State::Listening | State::ReArmWait { .. }, Input::Uplink) if !self.tx_enabled => {
                Action::DropTxDisabled
            }
            (State::Listening | State::ReArmWait { .. }, Input::Uplink) => {
                self.state = State::Sending;
                Action::Send
            }
            (State::Listening | State::ReArmWait { .. }, Input::SetFreq(freq_hz)) => {
                self.state = State::Listening;
                Action::Retune(freq_hz)
            }
            (State::Listening | State::ReArmWait { .. }, Input::SetSpreadingFactor(sf)) => {
                self.state = State::Listening;
                Action::SetSpreadingFactor(sf)
            }
            (State::Listening | State::ReArmWait { .. }, Input::SetTxPower(dbm)) => {
                self.state = State::Listening;
                Action::SetTxPower(dbm)
            }
            (State::Listening | State::ReArmWait { .. }, Input::SetTransmit(enabled)) => {
                self.tx_enabled = enabled;
                Action::SetTransmit(enabled)
            }
            (State::ContinuousWave { .. }, Input::SetTransmit(false)) => {
                self.tx_enabled = false;
                self.state = State::Listening;
                Action::StopCwAndDisableTx
            }
            (State::ContinuousWave { .. }, Input::SetTransmit(true)) => {
                self.tx_enabled = true;
                Action::SetTransmit(true)
            }
            (
                State::Listening | State::ReArmWait { .. } | State::ContinuousWave { .. },
                Input::StartCw { .. },
            ) if !self.tx_enabled => Action::RejectCw(ContinuousWaveRejectReason::TransmitDisabled),
            (State::Listening | State::ReArmWait { .. }, Input::StartCw { duration_ms }) => {
                self.state = State::ContinuousWave {
                    deadline_ms: now_ms.saturating_add(duration_ms),
                };
                Action::StartCw
            }
            (State::ContinuousWave { .. }, Input::StartCw { duration_ms }) => {
                self.state = State::ContinuousWave {
                    deadline_ms: now_ms.saturating_add(duration_ms),
                };
                Action::ExtendCw
            }
            (State::Sending, Input::StartCw { .. }) => {
                Action::RejectCw(ContinuousWaveRejectReason::RadioBusy)
            }
            (State::ContinuousWave { .. }, Input::StopCw) => {
                self.state = State::Listening;
                Action::StopCw
            }
            (State::ContinuousWave { deadline_ms }, Input::Tick) if now_ms >= deadline_ms => {
                self.state = State::Listening;
                Action::StopCw
            }
            (
                State::ContinuousWave { .. },
                Input::SetFreq(_) | Input::SetSpreadingFactor(_) | Input::SetTxPower(_),
            ) => Action::RejectCommand,
            (State::Listening, Input::Packet) => {
                self.rx_lost = 0;
                Action::Deliver
            }
            (State::Listening, Input::NoPacket) => {
                self.rx_lost = 0;
                Action::None
            }
            (State::Listening | State::ReArmWait { .. }, Input::RxLost) => {
                self.rx_lost = self.rx_lost.saturating_add(1);
                if self.rx_lost >= RX_REARM_RETRIES {
                    return Action::Reset;
                }
                self.state = State::ReArmWait {
                    deadline_ms: now_ms.saturating_add(RX_REARM_DELAY_MS),
                };
                Action::None
            }
            (State::Listening | State::ReArmWait { .. }, Input::RetuneFailed) => {
                self.state = State::ReArmWait {
                    deadline_ms: now_ms.saturating_add(RX_REARM_DELAY_MS),
                };
                Action::None
            }

            (State::Sending, Input::TxDone) => {
                self.state = State::ReArmWait {
                    deadline_ms: now_ms.saturating_add(RX_REARM_DELAY_MS),
                };
                Action::SentOk
            }
            (State::Sending, Input::TxError) => {
                self.state = State::ReArmWait {
                    deadline_ms: now_ms.saturating_add(RX_REARM_DELAY_MS),
                };
                Action::SentFailed
            }

            (State::ReArmWait { deadline_ms }, Input::Tick) if now_ms >= deadline_ms => {
                Action::StartRx
            }
            (State::ReArmWait { .. }, Input::RxStarted) => {
                self.state = State::Listening;
                self.rx_failures = 0;
                Action::None
            }
            (State::ReArmWait { .. }, Input::RxStartFailed) => {
                self.rx_failures = self.rx_failures.saturating_add(1);
                if self.rx_failures >= RX_REARM_RETRIES {
                    Action::Reset
                } else {
                    self.state = State::ReArmWait {
                        deadline_ms: now_ms.saturating_add(RX_REARM_DELAY_MS),
                    };
                    Action::RxRetry
                }
            }

            // A send is one await, so nothing else arrives while Sending, and
            // anything else in another state has nothing to do.
            _ => Action::None,
        }
    }
}

/// Kani proofs of the policy: `cargo kani -p grc-stick`.
#[cfg(kani)]
mod proofs {
    use super::*;
    use crate::config::MAX_CW_DURATION_S;

    fn any_state() -> State {
        match kani::any::<u8>() % 5 {
            0 => State::Listening,
            1 => State::Sending,
            2 => State::ReArmWait {
                deadline_ms: kani::any(),
            },
            3 => State::ContinuousWave {
                deadline_ms: kani::any(),
            },
            _ => State::Failed,
        }
    }

    fn any_input() -> Input {
        match kani::any::<u8>() % 17 {
            0 => Input::Uplink,
            1 => Input::SetFreq(kani::any()),
            2 => Input::Packet,
            3 => Input::TxDone,
            4 => Input::TxError,
            5 => Input::Tick,
            6 => Input::RxStarted,
            7 => Input::RxStartFailed,
            8 => Input::InitFailed,
            9 => Input::RetuneFailed,
            10 => Input::NoPacket,
            11 => Input::SetSpreadingFactor(kani::any()),
            12 => Input::SetTransmit(kani::any()),
            13 => Input::StartCw {
                duration_ms: kani::any(),
            },
            14 => Input::StopCw,
            15 => Input::SetTxPower(kani::any()),
            _ => Input::RxLost,
        }
    }

    fn any_machine() -> Machine {
        let rx_failures: u8 = kani::any();
        kani::assume(rx_failures < RX_REARM_RETRIES);
        let rx_lost: u8 = kani::any();
        kani::assume(rx_lost < RX_REARM_RETRIES);
        Machine {
            state: any_state(),
            rx_failures,
            rx_lost,
            tx_enabled: kani::any(),
        }
    }

    /// Whatever the state, input and time, a step returns.
    ///
    /// Source: project policy (no datasheet basis): proves-omni-radio-stick issue #18 (GRC transmit
    /// safety).
    #[kani::proof]
    fn step_never_panics() {
        let mut machine = any_machine();
        let _ = machine.step(any_input(), kani::any());
    }

    /// A radio that failed at boot stays failed and never sends or retunes.
    ///
    /// Source: project policy (no datasheet basis): proves-omni-radio-stick issue #18 (GRC transmit
    /// safety).
    #[kani::proof]
    fn failed_is_absorbing() {
        let mut machine = Machine {
            state: State::Failed,
            rx_failures: kani::any(),
            rx_lost: kani::any(),
            tx_enabled: kani::any(),
        };
        let action = machine.step(any_input(), kani::any());
        assert_eq!(machine.state(), State::Failed);
        assert!(matches!(
            action,
            Action::None
                | Action::DropFrame
                | Action::RejectCommand
                | Action::RejectCw(ContinuousWaveRejectReason::RadioFailed)
        ));
    }

    /// A machine with transmit disabled never starts a send or continuous wave.
    ///
    /// Source: project policy (no datasheet basis): proves-omni-radio-stick issue #18 (GRC transmit
    /// safety).
    #[kani::proof]
    fn disabled_tx_never_sends() {
        let mut machine = any_machine();
        kani::assume(!machine.tx_enabled);
        let action = machine.step(any_input(), kani::any());
        assert!(!matches!(
            action,
            Action::Send | Action::StartCw | Action::ExtendCw
        ));
    }

    /// A send starts only from a state that is receiving or waiting to, and a
    /// send is never started while one is in progress.
    ///
    /// Source: project policy (no datasheet basis): proves-omni-radio-stick issue #18 (GRC transmit
    /// safety).
    #[kani::proof]
    fn a_send_never_starts_while_sending() {
        let mut machine = any_machine();
        let before = machine.state();
        let action = machine.step(any_input(), kani::any());
        if action == Action::Send {
            assert!(matches!(before, State::Listening | State::ReArmWait { .. }));
            assert_eq!(machine.state(), State::Sending);
        }
    }

    /// A reset is asked for only once the retries are used up.
    ///
    /// Source: project policy (no datasheet basis): proves-omni-radio-stick issue #18 (GRC transmit
    /// safety).
    #[kani::proof]
    fn reset_only_after_the_retries() {
        let mut machine = any_machine();
        let action = machine.step(Input::RxStartFailed, kani::any());
        if action == Action::Reset {
            assert!(machine.rx_failures >= RX_REARM_RETRIES);
        }
    }

    /// Continuous wave exits on `StopCw` or on a `Tick` at or after `deadline_ms`.
    ///
    /// Source: project policy (no datasheet basis): proves-omni-radio-stick issue #18 (GRC transmit
    /// safety).
    #[kani::proof]
    fn continuous_wave_exits_on_stop_or_deadline() {
        let machine = any_machine();
        let Some(deadline_ms) = machine.deadline_ms() else {
            return;
        };
        kani::assume(matches!(machine.state, State::ContinuousWave { .. }));
        let now_ms: u64 = kani::any();
        let mut stop_machine = machine;
        assert_eq!(stop_machine.step(Input::StopCw, now_ms), Action::StopCw);
        assert_eq!(stop_machine.state(), State::Listening);

        kani::assume(now_ms >= deadline_ms);
        let mut tick_machine = machine;
        assert_eq!(tick_machine.step(Input::Tick, now_ms), Action::StopCw);
        assert_eq!(tick_machine.state(), State::Listening);
    }

    /// The longest carrier the control port allows, in milliseconds. A fn, not
    /// a const, so cargo-mutants files its mutants under `proofs::` and skips
    /// them with the rest of this Kani-only module.
    fn max_cw_ms() -> u64 {
        u64::from(MAX_CW_DURATION_S) * 1_000
    }

    fn any_input_but_start_cw() -> Input {
        let input = any_input();
        kani::assume(!matches!(input, Input::StartCw { .. }));
        input
    }

    /// A carrier started or extended for at most the cap ends at most the cap
    /// after now, for any now.
    ///
    /// Source: project policy: CW deadline, proves-omni-radio-stick issue #18 (GRC transmit
    /// safety); needed because the chip has no CW timeout: Semtech DS_SX1268 Rev 1.2, §13.1.9
    /// SetTxContinuousWave, p.78.
    #[kani::proof]
    fn a_cw_deadline_is_at_most_the_cap_after_now() {
        let mut machine = any_machine();
        let now_ms: u64 = kani::any();
        let duration_ms: u64 = kani::any();
        kani::assume(duration_ms <= max_cw_ms());
        let action = machine.step(Input::StartCw { duration_ms }, now_ms);
        if matches!(action, Action::StartCw | Action::ExtendCw) {
            let State::ContinuousWave { deadline_ms } = machine.state() else {
                panic!("a carrier started outside ContinuousWave");
            };
            assert!(u128::from(deadline_ms) <= u128::from(now_ms) + u128::from(max_cw_ms()));
        }
    }

    /// Without a new `StartCw`, no input moves a carrier's deadline later, so
    /// a `Tick` once that deadline has passed always ends it.
    ///
    /// Source: project policy: CW deadline, proves-omni-radio-stick issue #18 (GRC transmit
    /// safety); needed because the chip has no CW timeout: Semtech DS_SX1268 Rev 1.2, §13.1.9
    /// SetTxContinuousWave, p.78.
    #[kani::proof]
    #[kani::unwind(5)]
    fn without_start_cw_a_tick_past_the_deadline_ends_cw() {
        let mut machine = any_machine();
        let Some(deadline_ms) = machine.deadline_ms() else {
            return;
        };
        kani::assume(matches!(machine.state, State::ContinuousWave { .. }));
        let mut now_ms: u64 = kani::any();
        for _ in 0..4 {
            let later: u64 = kani::any();
            kani::assume(later >= now_ms);
            now_ms = later;
            machine.step(any_input_but_start_cw(), now_ms);
            if let State::ContinuousWave { deadline_ms: d } = machine.state() {
                assert!(d <= deadline_ms);
            }
        }
        let tick_ms: u64 = kani::any();
        kani::assume(tick_ms >= now_ms && tick_ms >= deadline_ms);
        machine.step(Input::Tick, tick_ms);
        assert!(!matches!(machine.state(), State::ContinuousWave { .. }));
    }

    /// Once `SetTransmit(false)` is taken, no run of inputs without
    /// `SetTransmit(true)` starts a send or a carrier.
    ///
    /// Source: project policy (no datasheet basis): proves-omni-radio-stick issue #18 (GRC transmit
    /// safety).
    #[kani::proof]
    #[kani::unwind(5)]
    fn transmit_stays_off_until_set_transmit_true() {
        let mut machine = any_machine();
        let mut now_ms: u64 = kani::any();
        let taken = machine.step(Input::SetTransmit(false), now_ms);
        // The task never feeds a command while Sending, and Failed rejects it.
        kani::assume(matches!(
            taken,
            Action::SetTransmit(false) | Action::StopCwAndDisableTx
        ));
        for _ in 0..4 {
            let input = any_input();
            kani::assume(input != Input::SetTransmit(true));
            let later: u64 = kani::any();
            kani::assume(later >= now_ms);
            now_ms = later;
            let action = machine.step(input, now_ms);
            assert!(!matches!(
                action,
                Action::Send | Action::StartCw | Action::ExtendCw
            ));
        }
    }
}

#[cfg(test)]
#[allow(clippy::arithmetic_side_effects)] // tests may panic
mod tests {
    use super::*;

    fn after_a_send(machine: &mut Machine, now_ms: u64) {
        assert_eq!(machine.step(Input::Uplink, now_ms), Action::Send);
        assert_eq!(machine.step(Input::TxDone, now_ms), Action::SentOk);
    }

    #[test]
    fn a_cw_extension_counts_from_now_not_from_the_old_deadline() {
        let mut machine = Machine::new();
        machine.step(
            Input::StartCw {
                duration_ms: 30_000,
            },
            0,
        );
        assert_eq!(
            machine.step(
                Input::StartCw {
                    duration_ms: 30_000
                },
                10_000
            ),
            Action::ExtendCw
        );
        assert_eq!(machine.deadline_ms(), Some(40_000));
    }

    #[test]
    fn a_tick_at_the_deadline_stops_cw_whatever_the_counters() {
        let mut machine = Machine::new();
        machine.step(Input::RxLost, 0);
        machine.step(Input::StartCw { duration_ms: 1_000 }, 0);
        assert_eq!(machine.step(Input::Tick, 1_000), Action::StopCw);
        assert_eq!(machine.state(), State::Listening);
    }

    #[test]
    fn transmit_stays_off_until_set_transmit_true() {
        let mut machine = Machine::new();
        machine.step(Input::SetTransmit(false), 0);
        for input in [Input::RetuneFailed, Input::Tick, Input::RxStarted] {
            machine.step(input, 10);
        }
        assert_eq!(machine.step(Input::Uplink, 10), Action::DropTxDisabled);
        machine.step(Input::SetTransmit(true), 10);
        assert_eq!(machine.step(Input::Uplink, 10), Action::Send);
    }

    #[test]
    fn an_uplink_frame_while_listening_starts_a_send() {
        let mut machine = Machine::new();
        assert_eq!(machine.step(Input::Uplink, 0), Action::Send);
        assert_eq!(machine.state(), State::Sending);
    }

    #[test]
    fn a_packet_while_listening_is_delivered() {
        assert_eq!(Machine::new().step(Input::Packet, 0), Action::Deliver);
    }

    #[test]
    fn a_finished_send_waits_five_ms_then_re_arms() {
        let mut machine = Machine::new();
        after_a_send(&mut machine, 100);
        assert_eq!(machine.state(), State::ReArmWait { deadline_ms: 105 });
        assert_eq!(machine.step(Input::Tick, 104), Action::None);
        assert_eq!(machine.step(Input::Tick, 105), Action::StartRx);
        assert_eq!(machine.step(Input::RxStarted, 105), Action::None);
        assert_eq!(machine.state(), State::Listening);
    }

    #[test]
    fn a_failed_send_is_dropped_and_still_re_arms() {
        let mut machine = Machine::new();
        machine.step(Input::Uplink, 0);
        assert_eq!(machine.step(Input::TxError, 10), Action::SentFailed);
        assert_eq!(machine.state(), State::ReArmWait { deadline_ms: 15 });
    }

    #[test]
    fn back_to_back_frames_skip_the_re_arm() {
        let mut machine = Machine::new();
        after_a_send(&mut machine, 0);
        assert_eq!(machine.step(Input::Uplink, 1), Action::Send);
    }

    #[test]
    fn set_freq_while_listening_or_waiting_retunes_and_listens() {
        let mut machine = Machine::new();
        assert_eq!(
            machine.step(Input::SetFreq(437_000_000), 0),
            Action::Retune(437_000_000)
        );
        assert_eq!(machine.state(), State::Listening);
        after_a_send(&mut machine, 0);
        assert_eq!(
            machine.step(Input::SetFreq(437_100_000), 1),
            Action::Retune(437_100_000)
        );
        assert_eq!(machine.state(), State::Listening);
    }

    #[test]
    fn a_new_spreading_factor_while_listening_or_waiting_is_set_and_listens() {
        let mut machine = Machine::new();
        assert_eq!(
            machine.step(Input::SetSpreadingFactor(7), 0),
            Action::SetSpreadingFactor(7)
        );
        assert_eq!(machine.state(), State::Listening);
        after_a_send(&mut machine, 0);
        assert_eq!(
            machine.step(Input::SetSpreadingFactor(8), 1),
            Action::SetSpreadingFactor(8)
        );
        assert_eq!(machine.state(), State::Listening);
    }

    #[test]
    fn a_failed_re_arm_is_retried_every_five_ms() {
        let mut machine = Machine::new();
        after_a_send(&mut machine, 0);
        assert_eq!(machine.step(Input::Tick, 5), Action::StartRx);
        assert_eq!(machine.step(Input::RxStartFailed, 5), Action::RxRetry);
        assert_eq!(machine.state(), State::ReArmWait { deadline_ms: 10 });
        assert_eq!(machine.step(Input::Tick, 10), Action::StartRx);
        assert_eq!(machine.step(Input::RxStarted, 10), Action::None);
        assert_eq!(machine.state(), State::Listening);
    }

    #[test]
    fn ten_failed_re_arms_in_a_row_reset_the_stick() {
        let mut machine = Machine::new();
        after_a_send(&mut machine, 0);
        for attempt in 1..=9_u64 {
            machine.step(Input::Tick, attempt * 5);
            assert_eq!(
                machine.step(Input::RxStartFailed, attempt * 5),
                Action::RxRetry
            );
        }
        machine.step(Input::Tick, 50);
        assert_eq!(machine.step(Input::RxStartFailed, 50), Action::Reset);
    }

    #[test]
    fn a_success_clears_the_failure_count() {
        let mut machine = Machine::new();
        for round in 0..3_u64 {
            after_a_send(&mut machine, round * 100);
            for attempt in 1..=9_u64 {
                machine.step(Input::Tick, round * 100 + attempt * 5);
                assert_eq!(
                    machine.step(Input::RxStartFailed, round * 100 + attempt * 5),
                    Action::RxRetry
                );
            }
            machine.step(Input::Tick, round * 100 + 50);
            machine.step(Input::RxStarted, round * 100 + 50);
        }
        assert_eq!(machine.state(), State::Listening);
    }

    #[test]
    fn a_failed_retune_leaves_the_re_arm_to_the_retry_loop() {
        let mut machine = Machine::new();
        assert_eq!(machine.step(Input::RetuneFailed, 10), Action::None);
        assert_eq!(machine.state(), State::ReArmWait { deadline_ms: 15 });
    }

    /// A failed read and the restart that works, `times` times.
    fn lose_and_restart(machine: &mut Machine, times: u8) {
        for _ in 0..times {
            assert_eq!(machine.step(Input::RxLost, 0), Action::None);
            assert_eq!(machine.step(Input::Tick, 5), Action::StartRx);
            assert_eq!(machine.step(Input::RxStarted, 5), Action::None);
        }
    }

    #[test]
    fn reads_that_keep_failing_reset_the_stick_although_rx_restarts() {
        let mut machine = Machine::new();
        lose_and_restart(&mut machine, RX_REARM_RETRIES - 1);
        assert_eq!(machine.step(Input::RxLost, 0), Action::Reset);
    }

    #[test]
    fn a_packet_that_reads_well_clears_the_failed_reads() {
        let mut machine = Machine::new();
        lose_and_restart(&mut machine, RX_REARM_RETRIES - 1);
        machine.step(Input::Packet, 0);
        assert_eq!(machine.step(Input::RxLost, 0), Action::None);
    }

    #[test]
    fn a_read_with_no_packet_clears_the_failed_reads_too() {
        let mut machine = Machine::new();
        lose_and_restart(&mut machine, RX_REARM_RETRIES - 1);
        machine.step(Input::NoPacket, 0);
        assert_eq!(machine.step(Input::RxLost, 0), Action::None);
    }

    #[test]
    fn a_failed_radio_ignores_everything_else() {
        let mut machine = Machine::new();
        machine.step(Input::InitFailed, 0);
        for input in [
            Input::Packet,
            Input::Tick,
            Input::TxDone,
            Input::RxStarted,
            Input::RetuneFailed,
        ] {
            assert_eq!(machine.step(input, 10), Action::None);
            assert_eq!(machine.state(), State::Failed);
        }
    }

    #[test]
    fn a_failed_radio_drops_frames_and_rejects_retunes() {
        let mut machine = Machine::new();
        assert_eq!(machine.step(Input::InitFailed, 0), Action::None);
        assert_eq!(machine.step(Input::Uplink, 1), Action::DropFrame);
        assert_eq!(
            machine.step(Input::SetFreq(437_000_000), 2),
            Action::RejectCommand
        );
        assert_eq!(machine.state(), State::Failed);
    }

    #[test]
    fn every_retune_gets_exactly_one_answering_action() {
        for start in [
            State::Listening,
            State::ReArmWait { deadline_ms: 9 },
            State::ContinuousWave { deadline_ms: 9 },
            State::Failed,
        ] {
            let mut machine = Machine {
                state: start,
                rx_failures: 0,
                rx_lost: 0,
                tx_enabled: true,
            };
            let action = machine.step(Input::SetFreq(437_000_000), 0);
            assert!(matches!(action, Action::Retune(_) | Action::RejectCommand));
        }
    }

    #[test]
    fn a_new_tx_power_while_listening_or_waiting_is_set_and_listens() {
        let mut machine = Machine::new();
        assert_eq!(
            machine.step(Input::SetTxPower(-9), 0),
            Action::SetTxPower(-9)
        );
        assert_eq!(machine.state(), State::Listening);
        after_a_send(&mut machine, 0);
        assert_eq!(
            machine.step(Input::SetTxPower(22), 1),
            Action::SetTxPower(22)
        );
        assert_eq!(machine.state(), State::Listening);
    }

    #[test]
    fn a_failed_radio_or_a_carrier_rejects_a_tx_power_change() {
        let mut machine = Machine::new();
        machine.step(Input::StartCw { duration_ms: 2_000 }, 0);
        assert_eq!(
            machine.step(Input::SetTxPower(10), 1),
            Action::RejectCommand
        );
        machine.step(Input::InitFailed, 2);
        assert_eq!(
            machine.step(Input::SetTxPower(10), 3),
            Action::RejectCommand
        );
    }

    #[test]
    fn a_failed_radio_rejects_a_spreading_factor_change() {
        let mut machine = Machine::new();
        machine.step(Input::InitFailed, 0);
        assert_eq!(
            machine.step(Input::SetSpreadingFactor(7), 1),
            Action::RejectCommand
        );
    }

    #[test]
    fn transmit_boots_enabled_and_disabling_drops_uplinks_without_sending() {
        let mut machine = Machine::new();
        assert!(machine.tx_enabled());
        assert_eq!(
            machine.step(Input::SetTransmit(false), 0),
            Action::SetTransmit(false)
        );
        assert!(!machine.tx_enabled());
        assert_eq!(machine.state(), State::Listening);

        assert_eq!(machine.step(Input::Uplink, 1), Action::DropTxDisabled);
        assert_eq!(
            machine.step(Input::StartCw { duration_ms: 1_000 }, 2),
            Action::RejectCw(ContinuousWaveRejectReason::TransmitDisabled)
        );
        assert_eq!(machine.state(), State::Listening);
    }

    #[test]
    fn disabling_transmit_during_continuous_wave_stops_carrier() {
        let mut machine = Machine::new();
        assert_eq!(
            machine.step(Input::StartCw { duration_ms: 5_000 }, 10),
            Action::StartCw
        );
        assert_eq!(
            machine.step(Input::SetTransmit(false), 20),
            Action::StopCwAndDisableTx
        );
        assert!(!machine.tx_enabled());
        assert_eq!(machine.state(), State::Listening);
    }

    #[test]
    fn continuous_wave_stops_at_deadline() {
        let mut machine = Machine::new();
        assert_eq!(
            machine.step(Input::StartCw { duration_ms: 5_000 }, 1_000),
            Action::StartCw
        );
        assert_eq!(
            machine.state(),
            State::ContinuousWave { deadline_ms: 6_000 }
        );
        assert_eq!(machine.step(Input::Tick, 6_000 - 1), Action::None);
        assert_eq!(machine.step(Input::Tick, 6_000), Action::StopCw);
        assert_eq!(machine.state(), State::Listening);
    }

    #[test]
    fn disabling_transmit_in_rearm_wait_preserves_state_and_drops_uplinks() {
        let mut machine = Machine::new();
        after_a_send(&mut machine, 100);
        assert_eq!(
            machine.step(Input::SetTransmit(false), 101),
            Action::SetTransmit(false)
        );
        assert_eq!(machine.state(), State::ReArmWait { deadline_ms: 105 });
        assert_eq!(machine.step(Input::Uplink, 102), Action::DropTxDisabled);
        assert_eq!(machine.state(), State::ReArmWait { deadline_ms: 105 });
    }

    #[test]
    fn downlink_packets_still_deliver_while_transmit_is_disabled() {
        let mut machine = Machine::new();
        machine.step(Input::SetTransmit(false), 0);
        assert_eq!(machine.step(Input::Packet, 1), Action::Deliver);
        assert_eq!(machine.state(), State::Listening);
    }

    #[test]
    fn re_enabling_transmit_allows_sending_again() {
        let mut machine = Machine::new();
        machine.step(Input::SetTransmit(false), 0);
        assert_eq!(machine.step(Input::Uplink, 1), Action::DropTxDisabled);
        assert_eq!(
            machine.step(Input::SetTransmit(true), 2),
            Action::SetTransmit(true)
        );
        assert!(machine.tx_enabled());
        assert_eq!(machine.step(Input::Uplink, 3), Action::Send);
        assert_eq!(machine.state(), State::Sending);
    }

    #[test]
    fn a_failed_radio_rejects_transmit_toggle() {
        let mut machine = Machine::new();
        machine.step(Input::InitFailed, 0);
        assert_eq!(
            machine.step(Input::SetTransmit(false), 1),
            Action::RejectCommand
        );
        assert_eq!(machine.state(), State::Failed);
    }

    #[test]
    fn continuous_wave_refreshes_deadline_and_stops_on_command() {
        let mut machine = Machine::new();
        assert_eq!(
            machine.step(Input::StartCw { duration_ms: 2_000 }, 100),
            Action::StartCw
        );
        assert_eq!(
            machine.step(Input::StartCw { duration_ms: 5_000 }, 500),
            Action::ExtendCw
        );
        assert_eq!(
            machine.state(),
            State::ContinuousWave { deadline_ms: 5_500 }
        );
        assert_eq!(machine.step(Input::StopCw, 600), Action::StopCw);
        assert_eq!(machine.state(), State::Listening);
        assert_eq!(machine.step(Input::StopCw, 600), Action::None);
    }

    #[test]
    fn continuous_wave_rejects_retunes_and_ignores_packets_and_rejects_when_busy_or_failed() {
        let mut machine = Machine::new();
        machine.step(Input::Uplink, 0);
        assert_eq!(
            machine.step(Input::StartCw { duration_ms: 2_000 }, 1),
            Action::RejectCw(ContinuousWaveRejectReason::RadioBusy)
        );
        assert_eq!(machine.state(), State::Sending);
        machine.step(Input::TxDone, 2);

        assert_eq!(
            machine.step(Input::StartCw { duration_ms: 2_000 }, 3),
            Action::StartCw
        );
        assert_eq!(
            machine.step(Input::SetFreq(437_000_000), 4),
            Action::RejectCommand
        );
        assert_eq!(
            machine.step(Input::SetSpreadingFactor(7), 4),
            Action::RejectCommand
        );
        assert_eq!(machine.step(Input::Packet, 4), Action::None);

        machine.step(Input::InitFailed, 5);
        assert_eq!(
            machine.step(Input::StartCw { duration_ms: 2_000 }, 6),
            Action::RejectCw(ContinuousWaveRejectReason::RadioFailed)
        );
        assert_eq!(machine.step(Input::StopCw, 6), Action::None);
    }
}
