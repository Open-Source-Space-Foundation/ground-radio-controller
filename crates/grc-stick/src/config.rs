//! Compile-time configuration. Every value is a constant: the stick has no
//! filesystem and no parameters.

/// Radio frequency at boot, in hertz.
pub const BOOT_FREQUENCY_HZ: u32 = 437_400_000;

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

/// Longest wait for a `SET_FREQ` reply, in milliseconds.
pub const SET_FREQ_REPLY_MS: u64 = 2_000;

/// How long the bootloader stays armed, in seconds.
pub const BOOTLOADER_ARM_WINDOW_S: u32 = 30;

/// Longest wait for the TM frame with `EnteringBootloader` to leave before
/// the stick resets anyway, in milliseconds.
pub const RESET_FLUSH_DEADLINE_MS: u64 = 500;

/// How long a TM frame may wait to fill before it is sent, in milliseconds.
pub const TM_FLUSH_MS: u64 = 10;

/// Changed telemetry channels are sent at most this often, in milliseconds:
/// once a second, as the F Prime image does. The HIL tests wait for a channel
/// to arrive after the command that changed it, so it may not ride in the
/// same frame as the command's events.
pub const TELEMETRY_PERIOD_MS: u64 = 1_000;

/// Events of one kind raised before the next delivery clears them.
pub const EVENT_THROTTLE: u8 = 2;

/// The `SET_FREQ` range of the E22-400M30S on the v2: about 410 to 493 MHz.
/// To confirm against the module's datasheet.
pub const V2_FREQUENCY_RANGE_HZ: (u32, u32) = (410_000_000, 493_000_000);
