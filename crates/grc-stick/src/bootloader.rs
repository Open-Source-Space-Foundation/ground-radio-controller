//! The remote bootloader entry and trial-boot confirmation state machine.
//!
//! `ARM_BOOTLOADER` with the right key opens a 30 s window. `TRIGGER_BOOTLOADER`
//! with the right key inside it reboots into the USB DFU bootloader.
//! `CONFIRM_BOOT` with the right key confirms a trial boot and disarms.
//! Anything else disarms.

use crate::config::BOOTLOADER_ARM_WINDOW_S;

/// What the bootloader command did.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    /// The key was wrong, or the stick has none. Now disarmed.
    KeyRejected {
        /// The key given.
        key: u32,
        /// The key expected (0 when the chip id could not be read).
        expected: u32,
    },
    /// Armed for the window.
    Armed,
    /// `TRIGGER_BOOTLOADER` without an open window. Now disarmed.
    NotArmed,
    /// Armed and triggered: reboot into the USB DFU bootloader after the event is out.
    Entering,
    /// `CONFIRM_BOOT` with the right key: mark the trial boot confirmed.
    Confirmed,
}

/// A bootloader command and its key.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Input {
    /// `ARM_BOOTLOADER`.
    Arm {
        /// The key given.
        key: u32,
    },
    /// `TRIGGER_BOOTLOADER`.
    Trigger {
        /// The key given.
        key: u32,
    },
    /// `CONFIRM_BOOT`.
    Confirm {
        /// The key given.
        key: u32,
    },
}

/// The bootloader state machine.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Bootloader {
    expected_key: u32,
    armed_at_ms: Option<u64>,
}

impl Bootloader {
    /// A disarmed bootloader that accepts `expected_key`. A key of 0 is never
    /// accepted: it is what a chip id that could not be read gives, so the
    /// stick fails closed.
    #[must_use]
    pub const fn new(expected_key: u32) -> Self {
        Self {
            expected_key,
            armed_at_ms: None,
        }
    }

    /// Runs one command at `now_ms`.
    pub fn step(&mut self, input: Input, now_ms: u64) -> Outcome {
        let key = match input {
            Input::Arm { key } | Input::Trigger { key } | Input::Confirm { key } => key,
        };
        if self.expected_key == 0 || key != self.expected_key {
            self.armed_at_ms = None;
            return Outcome::KeyRejected {
                key,
                expected: self.expected_key,
            };
        }
        match input {
            Input::Arm { .. } => {
                self.armed_at_ms = Some(now_ms);
                Outcome::Armed
            }
            Input::Trigger { .. } => {
                let armed_at = self.armed_at_ms.take();
                let window_ms = u64::from(BOOTLOADER_ARM_WINDOW_S).saturating_mul(1000);
                match armed_at {
                    Some(at) if now_ms.saturating_sub(at) <= window_ms => Outcome::Entering,
                    _ => Outcome::NotArmed,
                }
            }
            Input::Confirm { .. } => {
                self.armed_at_ms = None;
                Outcome::Confirmed
            }
        }
    }
}

/// Kani proofs: `cargo kani -p grc-stick`.
#[cfg(kani)]
mod proofs {
    use super::*;

    fn any_input() -> Input {
        let key = kani::any();
        match kani::any::<u8>() % 3 {
            0 => Input::Arm { key },
            1 => Input::Trigger { key },
            _ => Input::Confirm { key },
        }
    }

    /// A stick with no key never enters the bootloader, whatever the commands.
    ///
    /// Source: project policy (no datasheet basis): arm-then-trigger entry,
    /// docs/adr/0008-embassy-boot-dfu.md.
    #[kani::proof]
    #[kani::unwind(4)]
    fn a_stick_without_a_key_never_enters() {
        let mut boot = Bootloader::new(0);
        for _ in 0..3 {
            let outcome = boot.step(any_input(), kani::any());
            assert!(matches!(outcome, Outcome::KeyRejected { .. }));
        }
    }

    /// Entering takes the right key on a trigger that follows an arm with the
    /// right key by no more than the window.
    ///
    /// Source: project policy (no datasheet basis): arm-then-trigger entry,
    /// docs/adr/0008-embassy-boot-dfu.md.
    #[kani::proof]
    fn entering_needs_the_key_and_an_open_window() {
        let expected: u32 = kani::any();
        let mut boot = Bootloader::new(expected);
        let armed_at: u64 = kani::any();
        let before = boot.step(Input::Arm { key: kani::any() }, armed_at);
        let now: u64 = kani::any();
        let key: u32 = kani::any();
        let outcome = boot.step(Input::Trigger { key }, now);
        if outcome == Outcome::Entering {
            let window_ms = u64::from(BOOTLOADER_ARM_WINDOW_S) * 1000;
            assert!(expected != 0 && key == expected);
            assert_eq!(before, Outcome::Armed);
            assert!(now.saturating_sub(armed_at) <= window_ms);
        }
    }

    /// Confirming requires a non-zero key that matches the board's key.
    ///
    /// Source: project policy (no datasheet basis): arm-then-trigger entry,
    /// docs/adr/0008-embassy-boot-dfu.md.
    #[kani::proof]
    fn confirming_requires_a_nonzero_matching_key() {
        let expected: u32 = kani::any();
        let key: u32 = kani::any();
        let mut boot = Bootloader::new(expected);
        let outcome = boot.step(Input::Confirm { key }, kani::any());
        if outcome == Outcome::Confirmed {
            assert!(expected != 0 && key == expected);
        }
    }

    /// Any command, right or wrong, leaves the stick unarmed after a trigger,
    /// so a second trigger never enters.
    ///
    /// Source: project policy (no datasheet basis): arm-then-trigger entry,
    /// docs/adr/0008-embassy-boot-dfu.md.
    #[kani::proof]
    fn a_trigger_always_disarms() {
        let mut boot = Bootloader::new(kani::any());
        let _ = boot.step(any_input(), kani::any());
        let _ = boot.step(Input::Trigger { key: kani::any() }, kani::any());
        let again = boot.step(Input::Trigger { key: kani::any() }, kani::any());
        assert!(again != Outcome::Entering);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: u32 = 0x695E_88EE;

    #[test]
    fn arm_then_trigger_with_the_right_key_enters() {
        let mut boot = Bootloader::new(KEY);
        assert_eq!(boot.step(Input::Arm { key: KEY }, 1_000), Outcome::Armed);
        assert_eq!(
            boot.step(Input::Trigger { key: KEY }, 2_000),
            Outcome::Entering
        );
    }

    #[test]
    fn trigger_without_arm_is_not_armed() {
        let mut boot = Bootloader::new(KEY);
        assert_eq!(boot.step(Input::Trigger { key: KEY }, 0), Outcome::NotArmed);
    }

    #[test]
    fn trigger_after_the_window_is_not_armed() {
        let mut boot = Bootloader::new(KEY);
        boot.step(Input::Arm { key: KEY }, 0);
        assert_eq!(
            boot.step(Input::Trigger { key: KEY }, 30_001),
            Outcome::NotArmed
        );
    }

    #[test]
    fn trigger_at_the_edge_of_the_window_enters() {
        let mut boot = Bootloader::new(KEY);
        boot.step(Input::Arm { key: KEY }, 0);
        assert_eq!(
            boot.step(Input::Trigger { key: KEY }, 30_000),
            Outcome::Entering
        );
    }

    #[test]
    fn a_wrong_key_reports_the_expected_one_and_disarms() {
        let mut boot = Bootloader::new(KEY);
        boot.step(Input::Arm { key: KEY }, 0);
        assert_eq!(
            boot.step(Input::Arm { key: 1 }, 1),
            Outcome::KeyRejected {
                key: 1,
                expected: KEY
            }
        );
        assert_eq!(boot.step(Input::Trigger { key: KEY }, 2), Outcome::NotArmed);
    }

    #[test]
    fn a_successful_trigger_disarms() {
        let mut boot = Bootloader::new(KEY);
        boot.step(Input::Arm { key: KEY }, 0);
        boot.step(Input::Trigger { key: KEY }, 1);
        assert_eq!(boot.step(Input::Trigger { key: KEY }, 2), Outcome::NotArmed);
    }

    #[test]
    fn a_key_of_zero_is_never_accepted() {
        let mut boot = Bootloader::new(0);
        assert_eq!(
            boot.step(Input::Arm { key: 0 }, 0),
            Outcome::KeyRejected {
                key: 0,
                expected: 0
            }
        );
        assert_eq!(
            boot.step(Input::Trigger { key: 0 }, 1),
            Outcome::KeyRejected {
                key: 0,
                expected: 0
            }
        );
        assert_eq!(
            boot.step(Input::Confirm { key: 0 }, 2),
            Outcome::KeyRejected {
                key: 0,
                expected: 0
            }
        );
    }

    #[test]
    fn confirm_with_right_key_confirms_and_disarms() {
        let mut boot = Bootloader::new(KEY);
        boot.step(Input::Arm { key: KEY }, 0);
        assert_eq!(
            boot.step(Input::Confirm { key: KEY }, 1),
            Outcome::Confirmed
        );
        assert_eq!(boot.step(Input::Trigger { key: KEY }, 2), Outcome::NotArmed);
    }

    #[test]
    fn confirm_with_wrong_key_is_rejected() {
        let mut boot = Bootloader::new(KEY);
        assert_eq!(
            boot.step(Input::Confirm { key: 1 }, 0),
            Outcome::KeyRejected {
                key: 1,
                expected: KEY
            }
        );
    }
}
