"""Command round trip and boot time, for the autoresearch loop.

Not collected by `make test1`: the name has no `test` in it. Flash stick one,
then run it by path and keep the output:

    make test1 PYTEST_TESTS=test/one-board/command_measure.py PT_ARGS=-s

Each test prints `METRIC` lines (seconds).
"""

import statistics
import time

import bench
import pytest

COMMANDS = 100
BOOT_DEADLINE_S = 10.0
# Longer than a command round trip, so an answered NO_OP is not cut short.
NO_OP_TIMEOUT_S = 0.5


def test_command_round_trip(fprime_test_api, data_port_one):
    round_trips_s = []
    for _ in range(COMMANDS):
        start = time.monotonic()
        fprime_test_api.send_and_assert_command("CdhCore.cmdDisp.CMD_NO_OP", timeout=5)
        round_trips_s.append(time.monotonic() - start)
    round_trips_s.sort()
    print(f"METRIC cmd_rtt_median_s {statistics.median(round_trips_s):.4f}")
    print(f"METRIC cmd_rtt_p95_s {round_trips_s[int(0.95 * COMMANDS)]:.4f}")


@pytest.mark.reboots
def test_boot_to_ready(fprime_test_api, sticks):
    """Host time from a probe reset to USB enumerated, and to an answered NO_OP."""
    stick = sticks["one"]
    bench.reset(stick)
    start = time.monotonic()
    bench.wait_for_ports(stick)
    enumerated_s = time.monotonic() - start
    completed = fprime_test_api.get_event_pred(
        "cmdDisp.OpCodeCompleted",
        [fprime_test_api.translate_command_name("CdhCore.cmdDisp.CMD_NO_OP")],
    )
    for _ in range(int(BOOT_DEADLINE_S / NO_OP_TIMEOUT_S)):
        answered = fprime_test_api.send_and_await_event(
            "CdhCore.cmdDisp.CMD_NO_OP", events=completed, timeout=NO_OP_TIMEOUT_S
        )
        if answered is not None:
            break
    else:
        raise AssertionError("no NO_OP answered after the reset")
    print(f"METRIC boot_enumerated_s {enumerated_s:.3f}")
    print(f"METRIC boot_ready_s {time.monotonic() - start:.3f}")
