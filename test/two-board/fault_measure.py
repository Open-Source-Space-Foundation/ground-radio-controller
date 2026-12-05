"""Time to resume after each injected fault, for the autoresearch loop.

Not collected by `make test2`. Flash both sticks, then:

    make test2 PYTEST_TESTS=test/two-board/fault_measure.py PT_ARGS="-s -q"

After each fault a fresh max-size frame is written; the metric is the time from
that write to its last byte on the far port, in seconds. Compare it with
`frame_latency_median_s`: the excess is the recovery cost. A fault the link
does not resume from fails the test (the read times out).
"""

import os
import time

from common import (
    MAX_FRAME_AIRTIME_S,
    UPLINK_FRAME_BUFFERS,
    max_size_tc_frame,
)

UNREAD_FRAMES = 10
GARBAGE_BYTES = 1000
DRAIN_TIMEOUT_S = UPLINK_FRAME_BUFFERS * 2.0
FREQ_HZ = 437400000
OFFSET_FREQ_HZ = 437425000
STREAM_FRAMES = 8


def _time_to_fresh(tx, rx, size: int) -> float:
    fresh = max_size_tc_frame(0xFF)
    rx.timeout = DRAIN_TIMEOUT_S
    start = time.monotonic()
    tx.write(fresh)
    received = rx.read_until(fresh, size=size)
    elapsed_s = time.monotonic() - start
    assert received.endswith(fresh)
    return elapsed_s


def test_resume_after_unread_data_port(data_port_one, data_port_two):
    data_port_one.close()
    for fill in range(UNREAD_FRAMES):
        data_port_two.write(max_size_tc_frame(fill))
        time.sleep(MAX_FRAME_AIRTIME_S)
    data_port_one.open()
    elapsed_s = _time_to_fresh(
        data_port_two, data_port_one, len(max_size_tc_frame(0)) * (UNREAD_FRAMES + 1)
    )
    print(f"METRIC resume_unread_port_s {elapsed_s:.3f}")


def test_resume_after_buffer_exhaustion(data_port_one, data_port_two):
    frame = max_size_tc_frame(ord("x"))
    data_port_one.write(frame * (UPLINK_FRAME_BUFFERS + 1))
    data_port_two.timeout = DRAIN_TIMEOUT_S
    data_port_two.read(UPLINK_FRAME_BUFFERS * len(frame))
    elapsed_s = _time_to_fresh(data_port_one, data_port_two, len(frame))
    print(f"METRIC resume_buffer_exhaustion_s {elapsed_s:.3f}")


def test_resume_after_unframed_bytes(data_port_one, data_port_two):
    data_port_one.write(os.urandom(GARBAGE_BYTES))
    elapsed_s = _time_to_fresh(data_port_one, data_port_two, len(max_size_tc_frame(0)))
    print(f"METRIC resume_unframed_bytes_s {elapsed_s:.3f}")


def test_frames_lost_at_frequency_change(fprime_test_api, data_port_one, data_port_two):
    """Frames lost when stick one retunes (to an offset the link tolerates)
    while it still relays a burst."""
    frames = [max_size_tc_frame(n) for n in range(STREAM_FRAMES)]
    data_port_one.write(b"".join(frames))
    fprime_test_api.send_and_assert_command(
        "ReferenceDeployment.uhf.SET_FREQ", [OFFSET_FREQ_HZ], timeout=2
    )
    time.sleep(STREAM_FRAMES * MAX_FRAME_AIRTIME_S)
    received = b""
    while data_port_two.in_waiting:
        received += data_port_two.read(data_port_two.in_waiting)
    fprime_test_api.send_and_assert_command(
        "ReferenceDeployment.uhf.SET_FREQ", [FREQ_HZ], timeout=2
    )
    lost = sum(frame not in received for frame in frames)
    print(f"METRIC frames_lost_at_freq_change {lost}")
