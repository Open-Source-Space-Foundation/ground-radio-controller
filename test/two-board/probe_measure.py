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
  untouched bottom is a run of 0xAA. The shortest run of at least MIN_RUN_BYTES
  is the least headroom any such thread has had since boot. A thread that used
  more than STACK_SIZE - MIN_RUN_BYTES leaves no run, so none is counted.

Any stick with a probe gets the stack scan. Only an STM32 stick gets the idle
fraction: the RP2350's PCSR reads 0xFFFFFFFF whether the core sleeps or not,
so its idle cannot be told apart from asleep.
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
MIN_RUN_BYTES = 2048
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
    if not match:
        return _wfe_range(stick)
    start = int(match.group(1), 16)
    return start, start + int(match.group(2), 16)


# The executor's thread-mode loop: the one place the Rust port waits for work.
EXECUTOR_RUN = re.compile(r"^embassy_executor::.*Executor::run$")


def _wfe_range(stick) -> tuple[int, int]:
    """The Rust port has no `arch_cpu_idle`: its executor sleeps on a `wfe`.
    The core counts as idle only on that `wfe` and the branch after it (PCSR
    may report the address after the `wfe` while the core sleeps), not
    anywhere in the executor's `run` function: its loop also pops the run
    queue and calls the tasks, which is work. The function is found by its
    name, not by being the only one with a `wfe`: the reset and bootloader
    loops hold one too."""
    elf = str(bench.elf(stick))
    sizes = subprocess.run(
        ["arm-none-eabi-nm", "-S", "-C", "--defined-only", elf],
        capture_output=True, text=True, check=True,
    ).stdout  # fmt: skip
    runs = []
    for line in sizes.splitlines():
        parts = line.split(maxsplit=3)
        if len(parts) == 4 and parts[2] in "Tt" and EXECUTOR_RUN.match(parts[3]):
            start = int(parts[0], 16)
            runs.append((start, start + int(parts[1], 16)))
    assert len(runs) == 1, (
        f"expected one executor run function, found {len(runs)}: "
        "was it inlined into another function?"
    )
    start, end = runs[0]
    listing = subprocess.run(
        [
            "arm-none-eabi-objdump", "-d",
            f"--start-address={start:#x}", f"--stop-address={end:#x}", elf,
        ],
        capture_output=True, text=True, check=True,
    ).stdout  # fmt: skip
    sleeps = [
        int(m.group(1), 16)
        for m in re.finditer(
            r"^\s*([0-9a-f]+):\s+(?:[0-9a-f]{2,4} )+\s*wfe\b", listing, re.MULTILINE
        )
    ]
    assert len(sleeps) == 1, f"expected one wfe in the executor, found {len(sleeps)}"
    # The 2-byte `wfe` and the 2-byte branch back to the loop.
    return sleeps[0], sleeps[0] + 4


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


# The Rust port paints its one main stack with this byte (cortex-m-rt's
# `paint-stack`), from `_stack_end` up to `_stack_start`.
RUST_FILL = 0xCC


def _symbols(stick, *names: str) -> dict[str, int]:
    out = subprocess.run(
        ["arm-none-eabi-nm", str(bench.elf(stick))],
        capture_output=True, text=True, check=True,
    ).stdout  # fmt: skip
    found = {}
    for line in out.splitlines():
        parts = line.split()
        if len(parts) == 3 and parts[2] in names:
            found[parts[2]] = int(parts[0], 16)
    return found


def _is_rust_image(stick) -> bool:
    return "_stack_start" in _symbols(stick, "_stack_start")


# flip-link gives the stack all the RAM the statics leave, far more than it
# needs. The scan reads the top of it, the budget of architecture section 9.
RUST_STACK_WINDOW = 16384


def _rust_stack_free(stick) -> tuple[int, int]:
    """Untouched bytes at the bottom of the scanned top of the main stack, and
    the size of that window."""
    symbols = _symbols(stick, "_stack_start", "_stack_end")
    size = min(RUST_STACK_WINDOW, symbols["_stack_start"] - symbols["_stack_end"])
    out = subprocess.run(
        ["probe-rs", "read", "b8", hex(symbols["_stack_start"] - size), str(size), *_probe(stick)],
        capture_output=True, text=True, check=True,
    ).stdout  # fmt: skip
    stack = bytearray()
    for line in out.splitlines():
        stack += bytes(int(x, 16) for x in line.split(":")[1].split())
    free = 0
    while free < len(stack) and stack[free] == RUST_FILL:
        free += 1
    return free, size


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
        if j - i >= MIN_RUN_BYTES:
            runs.append(j - i)
        i = j
    assert runs, "no untouched stack bottoms found"
    return min(runs)


def test_cpu_idle_and_stack_headroom(sticks, data_port_one, data_port_two):
    probed = {role: stick for role, stick in sticks.items() if stick.probe}
    assert probed, "the bench has no stick with a probe"
    with ThreadPoolExecutor() as pool:
        stm32 = {role: s for role, s in probed.items() if s.family == "stm32"}
        idle = {
            role: pool.submit(_idle_fraction, stick, IDLE_SAMPLES, None)
            for role, stick in stm32.items()
        }
        for role, future in idle.items():
            print(f"METRIC cpu_idle_{role}_no_traffic {future.result():.3f}")

        frames = b"".join(max_size_tc_frame(n) for n in range(BURST_FRAMES))
        until = time.monotonic() + BURSTS * BURST_FRAMES * 0.7
        load = {
            role: pool.submit(_idle_fraction, stick, None, until)
            for role, stick in stm32.items()
        }
        data_port_two.timeout = 30.0
        for _ in range(BURSTS):
            data_port_one.write(frames)
            data_port_two.read(len(frames))
        for role, future in load.items():
            print(f"METRIC cpu_idle_{role}_streaming {future.result():.3f}")

        scans = {
            role: pool.submit(
                _rust_stack_free if _is_rust_image(s) else _stack_free_min, s
            )
            for role, s in probed.items()
        }
        for role, future in scans.items():
            result = future.result()
            free, size = result if isinstance(result, tuple) else (result, STACK_SIZE)
            print(f"METRIC stack_free_min_{role}_bytes {free}")
            print(f"METRIC stack_used_max_{role}_bytes {size - free}")
