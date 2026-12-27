# The commands, events and telemetry the stick keeps, one component per
# source. Ids and names are the ones the F Prime firmware had, so the HIL tests
# and the GDS see the same dictionary. Each component has the ports a
# dictionary needs and nothing else; the firmware itself is in crates/.

module Svc {
  @ Array of queue depths for Fw::Buffer types
  array BuffQueueDepth = [1] U32
}

module Zephyr {
  enum LoRaMode : U8 {
    Transmit = 0
    Receive = 1
  } default Transmit
}

@ Whether uplink transmission is enabled
enum TransmitState : U8 {
  DISABLED = 0
  ENABLED = 1
} default ENABLED

active component CommandDispatcher {
  command recv port cmdIn
  command reg port cmdRegOut
  command resp port cmdResponseOut
  event port logOut
  text event port logTextOut
  telemetry port tlmOut
  time get port timeCaller

  @ No-op command
  async command CMD_NO_OP opcode 0x0

  @ Op code dispatched event
  event OpCodeDispatched(
    @ The opcode dispatched
    Opcode: FwOpcodeType
    @ The port dispatched to
    $port: I32
  ) severity command id 0x1 format "Opcode 0x{x} dispatched to port {}"

  @ Op code completed event
  event OpCodeCompleted(
    @ The I32 command argument
    Opcode: FwOpcodeType
  ) severity command id 0x2 format "Opcode 0x{x} completed"

  @ Op code completed with error event
  event OpCodeError(
    @ The opcode with the error
    Opcode: FwOpcodeType
    @ The error value
    error: Fw.CmdResponse
  ) severity command id 0x3 format "Opcode 0x{x} completed with error {}"

  @ Received a malformed command packet
  event MalformedCommand(
    @ The deserialization error
    Status: Fw.DeserialStatus
  ) severity warning high id 0x4 format "Received malformed command packet. Status: {}"

  @ Received an invalid opcode
  event InvalidCommand(
    @ Invalid opcode
    Opcode: FwOpcodeType
  ) severity warning high id 0x5 format "Invalid opcode 0x{x} received"

  @ The command dispatcher has successfully received a NO-OP command
  event NoOpReceived severity activity high id 0x7 format "Received a NO-OP command"

  @ Number of commands dispatched
  telemetry CommandsDispatched: U32 id 0x0 update on change
}

passive component FatalHandler {
  command recv port cmdIn
  command reg port cmdRegOut
  command resp port cmdResponseOut
  event port logOut
  text event port logTextOut
  time get port timeCaller

  @ Warm-restart the stick. Returns no command response because the stick resets.
  sync command RESTART opcode 0x0

  @ The stick is about to warm-restart
  event Rebooting \
    severity activity high id 0x0 format "Warm-restarting the stick"

  @ The stick booted with its default link settings
  event Booted(freq_hz: U32, sf: U8) \
    severity activity high id 0x1 format "Booted at {} Hz, SF{}"
}

passive component QueueDepth {
  command recv port cmdIn
  command reg port cmdRegOut
  command resp port cmdResponseOut
  event port logOut
  text event port logTextOut
  telemetry port tlmOut
  time get port timeCaller

  @ Drop every frame waiting in the uplink queue
  sync command FLUSH opcode 0x0

  @ Uplink queue full, frame dropped
  event QueueOverflow(overflows: U32) \
    severity warning high id 0x0 format "Uplink queue full, dropped frame (total: {})" throttle 2

  @ Uplink queue flushed by command
  event QueueFlushed(dropped: U32) \
    severity activity high id 0x1 format "Flushed {} queued uplink frames"

  @ Depth of queues of Fw::Buffer type
  telemetry buffQueueDepth: Svc.BuffQueueDepth id 0x1

  @ Frames dropped because the uplink queue was full
  telemetry QueueOverflows: U32 id 0x2 update on change
}

enum SendFailureCause : U8 {
  TX_TIMEOUT = 0
  SPI_ERROR = 1
  PIN_ERROR = 2
  RADIO_BUSY = 3
  CHIP_ERROR = 4
  CARRIER_UNSETTLED = 5
  UNSUPPORTED = 6
  INVALID_PAYLOAD = 7
} default CHIP_ERROR

enum ContinuousWaveState : U8 {
  OFF = 0
  ON = 1
} default OFF

enum ContinuousWaveRejectReason : U8 {
  RADIO_BUSY = 0
  UNSUPPORTED = 1
  RADIO_FAILED = 2
  TRANSMIT_DISABLED = 3
} default RADIO_FAILED

passive component Radio {
  command recv port cmdIn
  command reg port cmdRegOut
  command resp port cmdResponseOut
  event port logOut
  text event port logTextOut
  telemetry port tlmOut
  time get port timeCaller

  @ Set the LoRa frequency in Hz
  sync command SET_FREQ(freq_hz: U32) opcode 0x9

  @ Set the LoRa spreading factor, 7 or 8. Both sticks must use the same one.
  sync command SET_SPREADING_FACTOR(sf: U8) opcode 0xA

  @ Enable or disable uplink transmission
  sync command TRANSMIT($state: TransmitState) opcode 0xB

  @ Turn unmodulated continuous wave carrier on (bounded by duration_s) or off
  sync command CONTINUOUS_WAVE($state: ContinuousWaveState, duration_s: U32) opcode 0xC

  @ Set the radio chip's transmit power in dBm, within the board's range
  @ (-9 to 22 on the E22 sticks, 2 to 17 on the v1). Boots at full power; not
  @ persisted. It is the chip's drive level: the E22's PA adds about 8 dB.
  sync command SET_TX_POWER(dbm: I8) opcode 0xD

  @ Report the transmit power in use as a TxPower event and channel
  sync command GET_TX_POWER opcode 0xE

  @ Event to indicate configuration failure
  event ConfigurationFailed(mode: Zephyr.LoRaMode) \
    severity warning high id 0x0 format "Failed to configure LoRa into mode: {}" throttle 2

  @ Event to indicate a failed radio send
  event SendFailed(status: SendFailureCause) \
    severity warning high id 0x1 format "Failed to send LoRa message: {}" throttle 2

  @ Event to indicate allocation failure
  event AllocationFailed(allocation_size: FwSizeType) \
    severity warning high id 0x2 format "Failed to allocate buffer of: {} bytes" throttle 2

  @ Uplink transmission enabled
  event TransmitEnabled severity activity high id 0x5 format "Uplink transmission enabled"

  @ Uplink transmission disabled
  event TransmitDisabled severity activity high id 0x6 format "Uplink transmission disabled"

  @ Uplink frame dropped while TX disabled
  event TransmitDropped(dropped: U32) \
    severity warning low id 0x7 format "Dropped uplink frame while TX disabled (total: {})" throttle 2

  @ Continuous wave state changed
  event ContinuousWaveChanged($state: ContinuousWaveState, duration_s: U32) \
    severity activity high id 0x8 format "Continuous wave {} (duration {} s)"

  @ Continuous wave command was rejected
  event ContinuousWaveRejected(reason: ContinuousWaveRejectReason) \
    severity warning low id 0x9 format "Continuous wave rejected: {}"

  @ The transmit power the radio chip took without error, before the module's
  @ PA. The driver wrote it: the chip cannot report its own output.
  event TxPower(dbm: I8) \
    severity activity high id 0xA format "Radio chip transmit power {} dBm"

  @ Bytes received
  telemetry BytesReceived: FwSizeType id 0x0 update on change

  @ Bytes received
  telemetry BytesSent: FwSizeType id 0x1 update on change

  @ Sends the radio reported as failed, such as a TX-done timeout
  telemetry SendFailures: U32 id 0x2 update on change

  @ Last received RSSI
  telemetry LastRssi: I16 id 0x3 update on change

  @ Last received SNR
  telemetry LastSnr: I8 id 0x4 update on change

  @ Whether uplink transmission is enabled
  telemetry TransmitState: TransmitState id 0x5 update on change

  @ Whether continuous wave transmission is currently active
  telemetry ContinuousWaveActive: ContinuousWaveState id 0x6 update on change

  @ Carrier offset of the last received packet in Hz, as the radio estimated it
  telemetry LastFreqError: I32 id 0x7 update on change

  @ The transmit power in dBm the radio chip last took without error
  telemetry TxPower: I8 id 0x8 update on change
}

passive component FrameAccumulator {
  event port logOut
  text event port logTextOut
  time get port timeCaller

  @ An error occurred while deserializing a packet
  event NoBufferAvailable \
    severity warning high id 0x0 format "Could not allocate a valid buffer to fit the detected frame"

  @ A frame was detected whose size exceeds the internal accumulation buffer
  @ capacity. No choice but to drop the frame.
  event FrameDetectionSizeError(size_out: FwSizeType) \
    severity warning high id 0x1 format "Reported size_out={} exceeds accumulation buffer capacity"
}

passive component BootloaderTrigger {
  command recv port cmdIn
  command reg port cmdRegOut
  command resp port cmdResponseOut
  event port logOut
  text event port logTextOut
  time get port timeCaller

  @ First step: opens the arm window
  sync command ARM_BOOTLOADER(key: U32) opcode 0x0

  @ Second step: reboot into the USB DFU bootloader
  sync command TRIGGER_BOOTLOADER(key: U32) opcode 0x1

  @ Confirm a trial-booted firmware image so the bootloader stops rollback
  sync command CONFIRM_BOOT(key: U32) opcode 0x2

  @ TRIGGER_BOOTLOADER is allowed for the next window_s seconds
  event BootloaderArmed(window_s: U32) \
    severity activity high id 0x0 \
    format "Bootloader entry armed for {} s; send TRIGGER_BOOTLOADER to reboot into USB DFU"

  @ A bootloader command carried another board's key
  event BootloaderKeyRejected(key: U32, expected: U32) \
    severity warning low id 0x1 \
    format "Bootloader command rejected: key 0x{x} is not this board's 0x{x}"

  @ TRIGGER_BOOTLOADER arrived without a live arm
  event BootloaderNotArmed \
    severity warning low id 0x2 format "TRIGGER_BOOTLOADER rejected: send ARM_BOOTLOADER first"

  @ Rebooting into the USB DFU bootloader now
  event EnteringBootloader \
    severity activity high id 0x3 format "Rebooting into the USB DFU bootloader"

  @ This board has no remote bootloader entry
  event BootloaderUnsupported \
    severity warning low id 0x4 format "This board cannot enter its bootloader remotely"

  @ Trial-booted firmware confirmed in bootloader state
  event BootConfirmed \
    severity activity high id 0x5 format "Confirmed trial firmware boot"
}

passive component Version {
  command recv port cmdIn
  command reg port cmdRegOut
  command resp port cmdResponseOut
  event port logOut
  text event port logTextOut
  telemetry port tlmOut
  time get port timeCaller

  @ Report the firmware version and board name
  sync command VERSION opcode 0x0

  @ Firmware commit hash (with -dirty when unclean)
  event FirmwareVersion(version: string size 64) \
    severity activity high id 0x0 format "firmware={}"

  @ Board release name (matches crates/boards.toml)
  event BoardName(board: string size 64) \
    severity activity high id 0x1 format "board={}"

  @ Emitted once at boot with the board name and firmware version
  event BootVersion(board: string size 64, version: string size 64) \
    severity activity high id 0x2 format "boot board={} firmware={}"

  @ Firmware commit hash
  telemetry FirmwareVersion: string size 64 id 0x0 update on change
}
