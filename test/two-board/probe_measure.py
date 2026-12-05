"""CPU idle fraction and stack headroom of each stick, read over its probe, for
the autoresearch loop.

Not collected by `make test2`. Flash both sticks, then:

    make test2 PYTEST_TESTS=test/two-board/probe_measure.py PT_ARGS="-s -q"

No firmware change is needed:

- CPU idle: the Cortex-M33 DWT program-counter sample register (PCSR) is read
  over the probe while the CPU runs. The share of samples inside
  `arch_cpu_idle` is the idle fraction. Samples are about 0.5 s apart, so a
  run of N samples has a standard error near 0.5 / sqrt(N).
- Stack headroom: the build sets CONFIG_INIT_STACKS, which fills a thread's
  stack with 0xAA. Each F Prime thread stack is STACK_SIZE bytes, and its
  untouched bottom is a run of 0xAA. The shortest such run is the least
  headroom any thread has had since boot.

Only an STM32 stick with a probe is measured. The RP2350's PCSR reads
0xFFFFFFFF whether the core sleeps or not, so its idle fraction cannot be told
apart from asleep, and its stack layout is unchecked: that stick is
unmeasured by this method.
"""

import re
import subprocess
import time
from concurrent.futures import ThreadPoolExecutor

import bench
from common import max_size_tc_frame

DEMCR = "0xE000EDFC"
TRCENA = "0x01000000"
PCSR = "0xE000101C"
IDLE_SAMPLES = 40
BURST_FRAMES = 16
BURSTS = 3
# Dynamic thread stacks live in the heap, near the start of RAM.
SCAN_BASE = 0x20000000
SCAN_SIZE = 0x40000
SCAN_CHUNK = 0x10000
FILL = 0xAA
MIN_RUN_BYTES = 1024
# A thread stack's base sits at this offset in a 4 KiB page in these builds.
STACK_STRIDE = 0x1000
STACK_SIZE = 8192


def _probe(stick) -> list[str]:
    return bench.probe_args(stick)


def _idle_range(stick) -> tuple[int, int]:
    out = subprocess.run(
        ["arm-none-eabi-nm", "-S", str(bench.elf(stick))],
        capture_output=True, text=True, check=True,
    ).stdout  # fmt: skip
    match = re.search(
        r"^([0-9a-f]+) ([0-9a-f]+) [Tt] arch_cpu_idle$", out, re.MULTILINE
    )
    assert match, "arch_cpu_idle not in the image"
    start = int(match.group(1), 16)
    return start, start + int(match.group(2), 16)


def _read_word(args: list[str]) -> int:
    out = subprocess.run(
        ["probe-rs", "read", "b32", PCSR, "1", *args],
        capture_output=True, text=True, check=True,
    ).stdout  # fmt: skip
    return int(out.split(":")[1].split()[0], 16)


def _idle_fraction(stick, samples: int | None, until: float | None) -> float:
    args = _probe(stick)
    subprocess.run(
        ["probe-rs", "write", "b32", DEMCR, TRCENA, *args],
        capture_output=True, check=True,
    )  # fmt: skip
    low, high = _idle_range(stick)
    idle = total = 0
    while (samples is None or total < samples) and (
        until is None or time.monotonic() < until
    ):
        idle += low <= _read_word(args) < high
        total += 1
    return idle / total


def _stack_free_min(stick) -> int:
    args = _probe(stick)
    ram = bytearray()
    for offset in range(0, SCAN_SIZE, SCAN_CHUNK):
        out = subprocess.run(
            ["probe-rs", "read", "b8", hex(SCAN_BASE + offset), str(SCAN_CHUNK), *args],
            capture_output=True, text=True, check=True,
        ).stdout  # fmt: skip
        for line in out.splitlines():
            ram += bytes(int(x, 16) for x in line.split(":")[1].split())
    runs = []
    i = 0
    while i < len(ram):
        if ram[i] != FILL:
            i += 1
            continue
        j = i
        while j < len(ram) and ram[j] == FILL:
            j += 1
        if j - i >= MIN_RUN_BYTES and (SCAN_BASE + i) % STACK_STRIDE >= 0x800:
            runs.append(j - i)
        i = j
    assert runs, "no untouched stack bottoms found"
    return min(runs)


def test_cpu_idle_and_stack_headroom(sticks, data_port_one, data_port_two):
    probed = {
        role: stick
        for role, stick in sticks.items()
        if stick.probe and stick.family == "stm32"
    }
    assert probed, "the bench has no STM32 stick with a probe"
    with ThreadPoolExecutor() as pool:
        idle = {
            role: pool.submit(_idle_fraction, stick, IDLE_SAMPLES, None)
            for role, stick in probed.items()
        }
        for role, future in idle.items():
            print(f"METRIC cpu_idle_{role}_no_traffic {future.result():.3f}")

        frames = b"".join(max_size_tc_frame(n) for n in range(BURST_FRAMES))
        until = time.monotonic() + BURSTS * BURST_FRAMES * 0.7
        load = {
            role: pool.submit(_idle_fraction, stick, None, until)
            for role, stick in probed.items()
        }
        data_port_two.timeout = 30.0
        for _ in range(BURSTS):
            data_port_one.write(frames)
            data_port_two.read(len(frames))
        for role, future in load.items():
            print(f"METRIC cpu_idle_{role}_streaming {future.result():.3f}")

        scans = {role: pool.submit(_stack_free_min, s) for role, s in probed.items()}
        for role, future in scans.items():
            free = future.result()
            print(f"METRIC stack_free_min_{role}_bytes {free}")
            print(f"METRIC stack_used_max_{role}_bytes {STACK_SIZE - free}")
