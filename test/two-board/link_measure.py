"""Link latency and delivery ratio, for the autoresearch loop.

Not collected by `make test2`: the name has no `test` in it. Flash both sticks,
then run it by path and keep the output:

    make test2 PYTEST_TESTS=test/two-board/link_measure.py PT_ARGS=-s

Each test prints `METRIC` lines. Neither asserts speed: a lost frame is data
here, not a failure, so a baseline can say how many a load loses.
"""

import time

from common import MAX_FRAME_AIRTIME_S, max_size_tc_frame

LATENCY_FRAMES = 8
LOAD_BURSTS = (4, 8, 16)
# After the last byte, how long the far port may stay silent before the run ends.
QUIET_S = 3 * MAX_FRAME_AIRTIME_S
# Longest a run may take whatever arrives: far above its airtime.
DEADLINE_S = 90.0


def _read_until_quiet(port, deadline_s: float) -> bytes:
    received = b""
    last_byte = time.monotonic()
    while time.monotonic() - last_byte < QUIET_S and time.monotonic() < deadline_s:
        chunk = port.read(port.in_waiting or 1)
        if chunk:
            received += chunk
            last_byte = time.monotonic()
    return received


def test_frame_latency_one_to_two(data_port_one, data_port_two):
    """Host write on one data port to the last byte on the other, one frame at a
    time, so nothing queues behind it."""
    latencies_s = []
    for n in range(LATENCY_FRAMES):
        sent = max_size_tc_frame(n)
        start = time.monotonic()
        data_port_one.write(sent)
        received = data_port_two.read(len(sent))
        latencies_s.append(time.monotonic() - start)
        assert received == sent
    latencies_s.sort()
    print(f"METRIC frame_latency_median_s {latencies_s[len(latencies_s) // 2]:.3f}")
    print(f"METRIC frame_latency_max_s {latencies_s[-1]:.3f}")


def _delivery_ratio(count: int, tx, rx) -> float:
    frames = [max_size_tc_frame(n) for n in range(count)]
    tx.write(b"".join(frames))
    received = _read_until_quiet(rx, time.monotonic() + DEADLINE_S)
    return sum(frame in received for frame in frames) / count


def test_delivery_ratio_under_burst(data_port_one, data_port_two):
    """Frames written back to back, faster than the radio sends them: the share
    that arrives whole. A burst past the uplink buffers is expected to lose."""
    for count in LOAD_BURSTS:
        ratio = _delivery_ratio(count, data_port_one, data_port_two)
        print(f"METRIC delivery_ratio_burst{count} {ratio:.3f}")
        # The next burst must not meet frames still on the air.
        data_port_two.reset_input_buffer()
        time.sleep(QUIET_S)
