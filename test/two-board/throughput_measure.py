"""Sustained one-way link throughput, for the autoresearch loop.

Not collected by `make test2`: the name has no `test` in it. Flash both sticks,
then run it by path and keep the output:

    make test2 PYTEST_TESTS=test/two-board/throughput_measure.py PT_ARGS=-s

Each test writes max-size frames back to back and prints one `METRIC` line
(bytes per second). It fails unless every byte arrives intact.
"""

import time

from common import max_size_tc_frame

FRAME_COUNT = 16
# Longest the whole burst may take: far above its airtime, so a stall fails.
DEADLINE_S = 60.0


def _measure(metric: str, tx, rx) -> None:
    sent = b"".join(max_size_tc_frame(n) for n in range(FRAME_COUNT))
    received = b""
    start = time.monotonic()
    tx.write(sent)
    while len(received) < len(sent) and time.monotonic() - start < DEADLINE_S:
        received += rx.read(len(sent) - len(received))
    elapsed_s = time.monotonic() - start
    assert received == sent
    print(f"METRIC {metric} {len(sent) / elapsed_s:.1f}")


def test_throughput_one_to_two(data_port_one, data_port_two):
    _measure("link_one_to_two_Bps", data_port_one, data_port_two)


def test_throughput_two_to_one(data_port_one, data_port_two):
    _measure("link_two_to_one_Bps", data_port_two, data_port_one)
