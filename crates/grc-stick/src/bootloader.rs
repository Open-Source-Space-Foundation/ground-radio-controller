//! The remote bootloader entry (architecture section 6.2).
//!
//! `ARM_BOOTLOADER` with the right key opens a 30 s window. `TRIGGER_BOOTLOADER`
//! with the right key inside it reboots into BOOTSEL. Anything else disarms.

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
    /// Armed and triggered: reboot into BOOTSEL after the event is out.
    Entering,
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
}

/// The bootloader state machine.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Bootloader {
    expected_key: u32,
    armed_at_ms: Option<u64>,
}

/// The key for a chip id: its last 4 bytes, big-endian, which is the last 8
/// hex digits of the USB serial number.
#[must_use]
pub fn key_from_chip_id(chip_id: u64) -> u32 {
    u32::try_from(chip_id & 0xFFFF_FFFF).unwrap_or(0)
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
            Input::Arm { key } | Input::Trigger { key } => key,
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
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: u32 = 0x695E_88EE;

    #[test]
    fn the_key_is_the_last_four_bytes_of_the_chip_id() {
        assert_eq!(key_from_chip_id(0x2978_79DC_695E_88EE), KEY);
    }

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
    }
}
