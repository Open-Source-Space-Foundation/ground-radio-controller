//! Compile-time configuration. Every value is a constant: the stick has no
//! filesystem and no parameters.

/// Radio frequency at boot, in hertz.
pub const BOOT_FREQUENCY_HZ: u32 = 437_400_000;

/// The spreading factors `SET_SPREADING_FACTOR` accepts, ends included, and the
/// one the stick boots with. Both sticks of a link must use the same one.
pub const SPREADING_FACTORS: (u8, u8) = (7, 8);

/// The spreading factor at boot.
pub const BOOT_SPREADING_FACTOR: u8 = 8;

/// The 4-byte all-zero header in front of every LoRa payload.
pub const LINK_HEADER_LEN: usize = 4;

/// Largest LoRa payload.
pub const MAX_LORA_PAYLOAD: usize = 252;

/// Frames waiting in the uplink queue. Pinned by `UPLINK_QUEUE_DEPTH` in the
/// HIL tests.
pub const UPLINK_QUEUE_DEPTH: usize = 16;

/// Uplink frame buffers: the queue plus the frame in flight. Pinned by
/// `UPLINK_FRAME_BUFFERS = 17` in the HIL tests.
pub const UPLINK_FRAME_BUFFERS: usize = UPLINK_QUEUE_DEPTH + 1;

/// Received packets waiting for the host. Pinned by the HIL tests' downlink
/// depth.
pub const DOWNLINK_DEPTH: usize = 2;

/// Milliseconds to wait after a send before re-arming RX.
pub const RX_REARM_DELAY_MS: u64 = 5;

/// Failed RX starts in a row before the stick resets.
pub const RX_REARM_RETRIES: u8 = 10;

/// Attempts to start the radio at boot.
pub const RADIO_INIT_ATTEMPTS: u8 = 3;

/// Milliseconds between radio start attempts.
pub const RADIO_INIT_RETRY_MS: u64 = 100;

/// Longest wait for a radio command reply, in milliseconds.
pub const RADIO_COMMAND_REPLY_MS: u64 = 2_000;

/// Bounded wait to stop an active CW carrier before resetting or entering BOOTSEL.
pub const RESET_STOP_CW_MS: u64 = 200;

/// How long the bootloader stays armed, in seconds.
pub const BOOTLOADER_ARM_WINDOW_S: u32 = 30;

/// Longest wait for the TM frame with `EnteringBootloader` or `Rebooting` to
/// leave before the stick resets anyway, in milliseconds.
pub const RESET_FLUSH_DEADLINE_MS: u64 = 500;

/// How long a TM frame may wait to fill before it is sent, in milliseconds.
pub const TM_FLUSH_MS: u64 = 10;

/// Events of one kind raised before the next delivery clears them.
pub const EVENT_THROTTLE: u8 = 2;

/// Hard firmware cap on continuous wave duration, in seconds.
pub const MAX_CW_DURATION_S: u32 = 30;

/// Hard firmware cap on continuous wave duration, in milliseconds.
pub const MAX_CW_DURATION_MS: u64 = (MAX_CW_DURATION_S as u64).saturating_mul(1_000);
