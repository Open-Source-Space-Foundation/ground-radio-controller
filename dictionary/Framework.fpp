# What fpp-to-dict needs from the F Prime framework to build a dictionary, and
# nothing else: the configuration types and constants it names, and the
# command, event and telemetry ports a component declares. The types the
# dictionary carries (FwOpcodeType, Fw.CmdResponse, ...) keep the names and
# values F Prime gives them, so the GDS decodes them as before.

constant FW_FIXED_LENGTH_STRING_SIZE = 256

@ The id type.
type FwIdType = U32
@ The type of a command opcode
type FwOpcodeType = FwIdType
type PlatformSizeType = U64
@ The unsigned type of larger sizes internal to the software,
@ e.g., memory buffer sizes, file sizes. Must be unsigned.
type FwSizeType = PlatformSizeType
type FwSizeStoreType = U16
type FwIndexType = I32
type FwChanIdType = U32
type FwEventIdType = U32
type FwDpIdType = U32
type FwDpPriorityType = U32
type FwPacketDescriptorType = U16
type FwTlmPacketizeIdType = U16
type FwTimeBaseStoreType = U16
type FwTimeContextStoreType = U8

module Fw {
  type Time

  @ Enum representing event severity
  enum LogSeverity : U8 {
    @ A fatal non-recoverable event
    FATAL = 1
    @ A serious but recoverable event
    WARNING_HI = 2
    @ A less serious but recoverable event
    WARNING_LO = 3
    @ An activity related to commanding
    COMMAND = 4
    @ Important informational events
    ACTIVITY_HI = 5
    @ Less important informational events
    ACTIVITY_LO = 6
    @ Software diagnostic events
    DIAGNOSTIC = 7
  } default FATAL

  @ Enum representing a command response
  enum CmdResponse : U8 {
    @ Command successfully executed
    OK = 0
    @ Invalid opcode dispatched
    INVALID_OPCODE = 1
    @ Command failed validation
    VALIDATION_ERROR = 2
    @ Command failed to deserialize
    FORMAT_ERROR = 3
    @ Command had execution error
    EXECUTION_ERROR = 4
    @ Component busy
    BUSY = 5
    @ Command tracking was cleared before the command completed
    CLEARED = 6
    @ Command was dispatched but the response tracking failed, indicating unknown state
    DISPATCHED_UNTRACKED = 7
  } default OK

  @ Deserialization status
  enum DeserialStatus : U8 {
    OK = 0
    @ Deserialization buffer was empty when trying to read data
    BUFFER_EMPTY = 3
    @ Deserialization data had incorrect values (unexpected data types)
    FORMAT_ERROR = 4
    @ Data was left in in the buffer, but not enough to deserialize
    SIZE_MISMATCH = 5
    @ Deserialized type ID didn't match
    TYPE_MISMATCH = 6
  } default OK

  module DpCfg {
    constant CONTAINER_USER_DATA_SIZE = 32
    enum ProcType : U8 { PROC_TYPE_ONE = 0 } default PROC_TYPE_ONE
  }
  enum DpState : U8 { UNTRANSMITTED = 0 } default UNTRANSMITTED

  port Cmd(opCode: FwOpcodeType, cmdSeq: U32, args: string)
  port CmdReg(opCode: FwOpcodeType)
  port CmdResponse(opCode: FwOpcodeType, cmdSeq: U32, response: Fw.CmdResponse)
  port Log(eventId: FwEventIdType, timeTag: Fw.Time, sev: Fw.LogSeverity, logArgs: string)
  port LogText(eventId: FwEventIdType, timeTag: Fw.Time, sev: Fw.LogSeverity, msg: string)
  port Tlm(chanId: FwChanIdType, timeTag: Fw.Time, val: string)
  port Time(timeNow: Fw.Time)
}
