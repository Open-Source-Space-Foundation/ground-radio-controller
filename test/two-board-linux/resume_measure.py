"""Time to resume after a USB suspend of stick two, for the autoresearch loop.

Not collected by `make test2-linux`. Needs the same sysfs write access as
usb_suspend_test.py. Run it by path:

    make test2-linux PYTEST_TESTS=test/two-board-linux/resume_measure.py PT_ARGS="-s -q"

Prints `METRIC resume_usb_active_s`: from the host waking the bus to the kernel
reporting the device active, and `resume_usb_fresh_frame_s`: from then to a
fresh frame sent from stick one reaching the host.
"""

import time

from common import MAX_FRAME_AIRTIME_S, max_size_tc_frame
from usb_suspend_test import _usb_device, _wait_until_suspended


def test_resume_after_usb_suspend(data_port_one, data_port_two, sticks):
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
        woke = time.monotonic()
        (power / "control").write_text("on", encoding="ascii")
        (power / "autosuspend_delay_ms").write_text(delay, encoding="ascii")
    while (power / "runtime_status").read_text(encoding="ascii").strip() != "active":
        time.sleep(0.005)
    active_s = time.monotonic() - woke
    data_port_two.open()
    data_port_two.timeout = 10.0
    fresh = max_size_tc_frame(0x44)
    start = time.monotonic()
    data_port_one.write(fresh)
    # The frame queued while suspended may arrive first.
    assert data_port_two.read_until(fresh, size=len(fresh) * 2).endswith(fresh)
    print(f"METRIC resume_usb_active_s {active_s:.3f}")
    print(f"METRIC resume_usb_fresh_frame_s {time.monotonic() - start:.3f}")
