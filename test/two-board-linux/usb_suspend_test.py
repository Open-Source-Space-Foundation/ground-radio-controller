"""These tests require two flashed boards connected to a Linux PC.

They suspend stick two's USB through sysfs runtime power management, which
needs write access to its power/ attributes (see test/README.md).
"""

import time
from pathlib import Path

from common import max_size_tc_frame

SYSFS_USB_DEVICES = Path("/sys/bus/usb/devices")
SUSPEND_TIMEOUT_S = 10.0
# Airtime of one max-size frame is about 0.9 s at SF8/125 kHz.
MAX_FRAME_AIRTIME_S = 1.0


def _usb_device(usb_serial: str) -> Path:
    devices = [
        path.parent
        for path in SYSFS_USB_DEVICES.glob("*/serial")
        if path.read_text(encoding="ascii").strip() == usb_serial
    ]
    assert len(devices) == 1, (
        f"expected one USB device with serial {usb_serial}, found {devices}"
    )
    return devices[0]


def _wait_until_suspended(power: Path) -> None:
    deadline = time.monotonic() + SUSPEND_TIMEOUT_S
    while (power / "runtime_status").read_text(encoding="ascii").strip() != "suspended":
        assert time.monotonic() < deadline, (
            f"stick two did not suspend within {SUSPEND_TIMEOUT_S:g}s; "
            "is something else holding one of its ports open?"
        )
        time.sleep(0.1)


def test_link_delivers_after_usb_suspend(data_port_one, data_port_two, sticks):
    # Data stick two queues for the host while suspended must not stall its
    # downlink once the bus resumes.
    power = _usb_device(sticks["two"].usb_serial) / "power"
    delay = (power / "autosuspend_delay_ms").read_text(encoding="ascii").strip()
    data_port_two.close()
    (power / "autosuspend_delay_ms").write_text("0", encoding="ascii")
    (power / "control").write_text("auto", encoding="ascii")
    try:
        _wait_until_suspended(power)
        data_port_one.write(max_size_tc_frame(0x33))
        time.sleep(MAX_FRAME_AIRTIME_S)
    finally:
        (power / "control").write_text("on", encoding="ascii")
        (power / "autosuspend_delay_ms").write_text(delay, encoding="ascii")
    data_port_two.open()

    fresh = max_size_tc_frame(0x44)
    data_port_one.write(fresh)

    # The frame queued while suspended may arrive first.
    received = data_port_two.read_until(fresh, size=len(fresh) * 2)
    assert received.endswith(fresh)
