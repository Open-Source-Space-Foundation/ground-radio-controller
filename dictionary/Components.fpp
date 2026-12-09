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

passive component QueueDepth {
  event port logOut
  text event port logTextOut
  telemetry port tlmOut
  time get port timeCaller

  @ Depth of queues of Fw::Buffer type
  telemetry buffQueueDepth: Svc.BuffQueueDepth id 0x1
}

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

  @ Event to indicate configuration failure
  event ConfigurationFailed(mode: Zephyr.LoRaMode) \
    severity warning high id 0x0 format "Failed to configure LoRa into mode: {}" throttle 2

  @ Event to indicate configuration failure
  event SendFailed(status: I32) \
    severity warning high id 0x1 format "Failed to send LoRa message: {}" throttle 2

  @ Event to indicate allocation failure
  event AllocationFailed(allocation_size: FwSizeType) \
    severity warning high id 0x2 format "Failed to allocate buffer of: {} bytes" throttle 2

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

  @ Second step: reboot into the ROM USB bootloader (BOOTSEL)
  sync command TRIGGER_BOOTLOADER(key: U32) opcode 0x1

  @ TRIGGER_BOOTLOADER is allowed for the next window_s seconds
  event BootloaderArmed(window_s: U32) \
    severity activity high id 0x0 \
    format "Bootloader entry armed for {} s; send TRIGGER_BOOTLOADER to reboot into BOOTSEL"

  @ A bootloader command carried another board's key
  event BootloaderKeyRejected(key: U32, expected: U32) \
    severity warning low id 0x1 \
    format "Bootloader command rejected: key 0x{x} is not this board's 0x{x}"

  @ TRIGGER_BOOTLOADER arrived without a live arm
  event BootloaderNotArmed \
    severity warning low id 0x2 format "TRIGGER_BOOTLOADER rejected: send ARM_BOOTLOADER first"

  @ Rebooting into the ROM bootloader now
  event EnteringBootloader \
    severity activity high id 0x3 format "Rebooting into the ROM USB bootloader"

  @ This board has no remote bootloader entry
  event BootloaderUnsupported \
    severity warning low id 0x4 format "This board cannot enter its bootloader remotely"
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
