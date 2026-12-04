"""Frames and checks shared by the hardware-in-the-loop tests."""

from fprime_gds.common.communication.ccsds.space_data_link import (
    SpaceDataLinkFramerDeframer,
)
from fprime_gds.common.utils.event_severity import EventSeverity

SCID = 0x44
VCID = 1
# Largest TC frame the stick relays: one LoRa packet.
MAX_LORA_DATA_FRAME_SIZE = 248
# TC frame primary header (5 bytes) plus frame error control field (2 bytes).
TC_FRAME_OVERHEAD_SIZE = 7
MAX_TC_FRAME_PAYLOAD_SIZE = MAX_LORA_DATA_FRAME_SIZE - TC_FRAME_OVERHEAD_SIZE
# UPLINK_QUEUE_DEPTH in instances.fpp; one more buffer covers the frame in flight.
UPLINK_QUEUE_DEPTH = 16
UPLINK_FRAME_BUFFERS = UPLINK_QUEUE_DEPTH + 1
# One max-size frame is about 0.4 s on air at SF7/125 kHz/CR 4/5, and a frame
# cycle takes about 0.41 s; this paces a host just above that.
MAX_FRAME_AIRTIME_S = 0.5

# FATAL counts: an assert that reboots the stick is never a pass.
_BAD_SEVERITIES = {
    EventSeverity.WARNING_LO,
    EventSeverity.WARNING_HI,
    EventSeverity.FATAL,
}


def tc_frame(payload: bytes, scid: int = SCID, vcid: int = VCID) -> bytes:
    return SpaceDataLinkFramerDeframer(scid=scid, vcid=vcid, frame_size=None).frame(
        payload
    )


def max_size_tc_frame(fill: int) -> bytes:
    """A frame as large as the stick relays, every payload byte set to `fill`."""
    return tc_frame(bytes([fill]) * MAX_TC_FRAME_PAYLOAD_SIZE)


def assert_no_warnings(fprime_test_api) -> None:
    warnings = [
        event.get_str(verbose=True)
        for event in fprime_test_api.get_event_test_history().retrieve()
        if event.get_severity() in _BAD_SEVERITIES
    ]
    assert not warnings, "Unexpected warning events:\n" + "\n".join(warnings)
