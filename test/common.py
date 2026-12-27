"""Frames and checks shared by the hardware-in-the-loop tests."""

import os
import re
import struct
import time

import bench
import serial
from fprime_gds.common.communication.ccsds.space_data_link import (
    SpaceDataLinkFramerDeframer,
)
from fprime_gds.common.utils.event_severity import EventSeverity

SCID = 0x44
VCID = 1
BOOT_FREQUENCY_HZ = 437400000
BOOT_SPREADING_FACTOR = 8
BOOT_DEADLINE_S = 10.0
NO_OP_TIMEOUT_S = 0.5
# Largest TC frame the stick relays: one LoRa packet.
MAX_LORA_DATA_FRAME_SIZE = 248
# TC frame primary header (5 bytes) plus frame error control field (2 bytes).
TC_FRAME_OVERHEAD_SIZE = 7
MAX_TC_FRAME_PAYLOAD_SIZE = MAX_LORA_DATA_FRAME_SIZE - TC_FRAME_OVERHEAD_SIZE
# UPLINK_QUEUE_DEPTH in instances.fpp; one more buffer covers the frame in flight.
UPLINK_QUEUE_DEPTH = 16
UPLINK_FRAME_BUFFERS = UPLINK_QUEUE_DEPTH + 1
# Airtime of one max-size frame is about 0.9 s at SF8/125 kHz.
MAX_FRAME_AIRTIME_S = 1.0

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


def _port_inodes(ports: bench.Ports) -> tuple[int, int]:
    return os.stat(ports.control).st_ino, os.stat(ports.data).st_ino


def warm_restart(fprime_test_api, stick: bench.Stick) -> bench.Ports:
    """Send RESTART to stick one, verify Rebooting, wait for USB re-enumeration
    with new device nodes and an answered NO_OP, and return its new ports."""
    before_control, before_data = _port_inodes(bench.wait_for_ports(stick))
    fprime_test_api.clear_histories()
    fprime_test_api.send_command("CdhCore.fatalHandler.RESTART")
    assert fprime_test_api.await_event(
        "CdhCore.fatalHandler.Rebooting", start=0, timeout=2
    )

    deadline = time.monotonic() + bench.ENUMERATE_S
    ports = None
    while time.monotonic() < deadline:
        found = bench.find_ports(stick)
        if found is not None:
            try:
                control_ino, data_ino = _port_inodes(found)
            except OSError:
                pass
            else:
                if control_ino != before_control and data_ino != before_data:
                    ports = found
                    break
        time.sleep(bench.RESET_POLL_S)
    assert ports is not None, (
        f"stick {stick.role} ({stick.usb_serial}) did not re-enumerate "
        f"within {bench.ENUMERATE_S:g}s after RESTART"
    )

    completed = fprime_test_api.get_event_pred(
        "cmdDisp.OpCodeCompleted",
        [fprime_test_api.translate_command_name("CdhCore.cmdDisp.CMD_NO_OP")],
    )
    assert any(
        fprime_test_api.send_and_await_event(
            "CdhCore.cmdDisp.CMD_NO_OP", events=completed, timeout=NO_OP_TIMEOUT_S
        )
        is not None
        for _ in range(int(BOOT_DEADLINE_S / NO_OP_TIMEOUT_S))
    ), f"stick {stick.role} answered no NO_OP after RESTART"
    return ports


def tx_power_range_dbm(stick: bench.Stick) -> tuple[int, int]:
    """The stick's SET_TX_POWER range, ends included (TX_POWER_RANGE_DBM in
    crates/grc-radio): the v1's SX1276, or the E22's SX1268."""
    return (2, 17) if stick.build == "proves_radio_stick_v1" else (-9, 22)


_OPCODE_COMPLETED_EVENT_ID = 0x01000002
_TM_FRAME_LEN = 1024


def fprime_command_frame(opcode: int, args: bytes = b"") -> bytes:
    """Wrap an F Prime command in a CCSDS TC space packet and TC frame."""
    data = struct.pack(">HI", 0, opcode) + args
    space_packet = struct.pack(">HHH", 0x1000, 0xC000, len(data) - 1) + data
    return tc_frame(space_packet)


def set_peer_spreading_factor(stick: bench.Stick, opcode: int, sf: int) -> None:
    """Command a stick directly over its USB control port to switch spreading factor."""
    command_peer(stick, opcode, struct.pack(">B", sf), f"SET_SPREADING_FACTOR({sf})")


def command_peer(stick: bench.Stick, opcode: int, args: bytes, name: str) -> None:
    """Run a command on a stick the GDS is not attached to, over its USB
    control port, and wait for it to complete."""
    frame = fprime_command_frame(opcode, args)
    completed = re.compile(
        re.escape(struct.pack(">HI", 2, _OPCODE_COMPLETED_EVENT_ID))
        + rb".{11}"
        + re.escape(struct.pack(">I", opcode)),
        re.DOTALL,
    )
    ports = bench.wait_for_ports(stick)
    with serial.Serial(port=ports.control, timeout=0.5) as ctrl:
        ctrl.reset_input_buffer()
        ctrl.write(frame)
        ctrl.flush()
        buf = bytearray()
        deadline = time.monotonic() + 5.0
        while time.monotonic() < deadline:
            chunk = ctrl.read(_TM_FRAME_LEN)
            if chunk:
                buf.extend(chunk)
                if completed.search(buf):
                    # Finish reading any partial 1024-byte TM frame so a second
                    # call does not see leftover bytes from this reply.
                    rem = len(buf) % _TM_FRAME_LEN
                    if rem:
                        ctrl.read(_TM_FRAME_LEN - rem)
                    return
    raise AssertionError(f"stick {stick.role} did not complete {name} within 5s")


_LAST_RSSI_CHANNEL_ID = 0x10017003


def peer_last_rssi(stick: bench.Stick, send) -> list[int]:
    """Every LastRssi value, in dBm, that a stick the GDS is not attached to
    reports on its control port while `send()` runs and for a second after.
    LastRssi goes out on change only, so a packet as loud as the last one
    adds nothing."""
    packet = re.compile(
        re.escape(struct.pack(">HI", 1, _LAST_RSSI_CHANNEL_ID)) + rb".{11}(..)",
        re.DOTALL,
    )
    ports = bench.wait_for_ports(stick)
    with serial.Serial(port=ports.control, timeout=0.2) as ctrl:
        ctrl.reset_input_buffer()
        buf = bytearray()
        send()
        deadline = time.monotonic() + 1.0
        while time.monotonic() < deadline:
            buf.extend(ctrl.read(_TM_FRAME_LEN))
    return [struct.unpack(">h", m.group(1))[0] for m in packet.finditer(buf)]


def assert_version_matches(fprime_test_api, stick: bench.Stick) -> None:
    """Send VERSION and verify events and telemetry match the stick's ELF and board."""
    expected = bench.firmware_version(bench.elf(stick))
    start_ev = fprime_test_api.get_event_test_history().size()
    start_tlm = fprime_test_api.get_telemetry_test_history().size()
    fprime_test_api.send_and_assert_command("CdhCore.version.VERSION", timeout=5)
    assert fprime_test_api.await_event(
        "CdhCore.version.FirmwareVersion",
        args=[expected],
        start=start_ev,
        timeout=2,
    )
    assert fprime_test_api.await_event(
        "CdhCore.version.BoardName",
        args=[stick.build],
        start=start_ev,
        timeout=2,
    )
    assert fprime_test_api.await_telemetry(
        "CdhCore.version.FirmwareVersion",
        value=expected,
        start=start_tlm,
        timeout=2,
    )


def assert_tx_timeout_recovers(
    fprime_test_api, data_port_one, data_port_two, stick: bench.Stick
) -> None:
    """Inject a one-shot TX timeout, verify SendFailed(TX_TIMEOUT), and confirm recovery."""
    ev_start = fprime_test_api.get_event_test_history().size()
    tlm_start = fprime_test_api.get_telemetry_test_history().size()
    bench.inject_tx_timeout(stick)
    data_port_one.write(tc_frame(b"will-fail"))
    assert fprime_test_api.await_event(
        "ReferenceDeployment.uhf.SendFailed",
        args=["TX_TIMEOUT"],
        start=ev_start,
        timeout=5,
    )
    assert fprime_test_api.await_telemetry(
        "ReferenceDeployment.uhf.SendFailures",
        value=1,
        start=tlm_start,
        timeout=5,
    )
    next_frame = tc_frame(b"after-fail")
    data_port_one.write(next_frame)
    assert data_port_two.read(len(next_frame)) == next_frame


def restart_and_reopen(fprime_test_api, stick: bench.Stick, data_port) -> None:
    """Close `data_port`, warm-restart `stick`, and reopen `data_port` on the new node."""
    data_port.close()
    ports = warm_restart(fprime_test_api, stick)
    data_port.port = ports.data
    data_port.open()
    data_port.reset_input_buffer()
