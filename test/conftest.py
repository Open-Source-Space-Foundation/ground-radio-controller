"""Fixtures for the hardware-in-the-loop tests.

The bench file (see test/bench.py) says which sticks are plugged in. Each
test starts from a fresh boot of the sticks it uses that have a probe, and
fails if a stick reboots while it runs.
"""

import os
import subprocess
from pathlib import Path

import bench
import pytest
import serial


def pytest_addoption(parser):
    parser.addoption(
        "--bench",
        default="bench.toml",
        help="bench file describing the sticks (see bench.example.toml)",
    )
    parser.addoption(
        "--near",
        default=None,
        metavar="BUILD",
        help="make the stick with this CI build stick one",
    )
    parser.addoption(
        "--no-reset-before-test",
        action="store_true",
        default=False,
        help="do not reset the sticks before each test",
    )


def pytest_configure(config):
    config.addinivalue_line(
        "markers",
        "family(name): the test applies only when stick one is that chip family "
        "(rp2350 or stm32); it is deselected otherwise",
    )
    config.addinivalue_line(
        "markers",
        "rust_only: the test covers a behaviour only the Rust firmware has; it is "
        "deselected when stick one runs an F Prime image",
    )
    config.addinivalue_line(
        "markers",
        "reboots: the test reboots a stick on purpose, so its data port may disconnect",
    )


def _load_bench(config) -> dict[str, bench.Stick]:
    try:
        return bench.load(Path(config.getoption("--bench")), config.getoption("--near"))
    except bench.BenchError as error:
        raise pytest.UsageError(str(error)) from error


def pytest_collection_modifyitems(config, items):
    """Deselect the tests written for another chip family or another firmware."""
    one = _load_bench(config)["one"]
    rust = bench.is_rust_build(one)

    def applies(item) -> bool:
        marker = item.get_closest_marker("family")
        if marker is not None and one.family not in marker.args:
            return False
        return rust or item.get_closest_marker("rust_only") is None

    deselected = [item for item in items if not applies(item)]
    if deselected:
        config.hook.pytest_deselected(items=deselected)
        items[:] = [item for item in items if applies(item)]


@pytest.fixture(scope="session")
def sticks(request) -> dict[str, bench.Stick]:
    return _load_bench(request.config)


def _stick(sticks, role: str) -> bench.Stick:
    if role not in sticks:
        pytest.fail(f"this test needs stick {role}, and the bench has none")
    return sticks[role]


# A stick that answers no NO_OP within the deadline is reset once more.
BOOT_ATTEMPTS = 2
BOOT_DEADLINE_S = 10.0
# A boot NO_OP sent before the GDS has reopened its port is lost, and the next
# one goes out only after this wait, so it is short; the deadline is unchanged.
NO_OP_TIMEOUT_S = 0.5
NO_OP_ATTEMPTS = int(BOOT_DEADLINE_S / NO_OP_TIMEOUT_S)


def _booted(api) -> bool:
    """Whether stick one, which bench.reset saw leave USB, answers a NO_OP.

    Its boot events go out once, sometimes before the GDS has reopened its port,
    so they can be lost. A command sent before then is lost too, so it is
    sent again until one is answered. NO_OP is safe to send twice.
    """
    completed = api.get_event_pred(
        "cmdDisp.OpCodeCompleted",
        [api.translate_command_name("CdhCore.cmdDisp.CMD_NO_OP")],
    )
    return any(
        api.send_and_await_event(
            "CdhCore.cmdDisp.CMD_NO_OP", events=completed, timeout=NO_OP_TIMEOUT_S
        )
        is not None
        for _ in range(NO_OP_ATTEMPTS)
    )


def _reset_until_booted(api, stick: bench.Stick) -> None:
    """Wait for stick one's boot, which the caller has already reset once."""
    for attempt in range(BOOT_ATTEMPTS):
        if attempt > 0:
            api.clear_histories()
            bench.reset(stick)
            bench.wait_for_ports(stick)
        if _booted(api):
            return
    # Every later test would fail the same way, 20 s at a time, so stop the
    # session: bench.run_tests starts a new GDS and runs the tests again.
    pytest.exit(
        f"stick one answered no NO_OP after {BOOT_ATTEMPTS} resets",
        returncode=bench.GDS_LOST_EXIT,
    )


def _uses(request, role: str) -> bool:
    """Whether the test uses the stick: its data port, or for stick one, the
    GDS on its control port."""
    return f"data_port_{role}" in request.fixturenames or (
        role == "one" and "fprime_test_api" in request.fixturenames
    )


def _port_nodes(ports: bench.Ports) -> tuple[int, int]:
    """The inodes of the stick's port device nodes. A stick that re-enumerates
    gets new nodes, and devfs and devtmpfs give each new node a new inode, so
    a change means the stick rebooted, even while the test had its port closed."""
    return os.stat(ports.control).st_ino, os.stat(ports.data).st_ino


def _assert_not_rebooted(stick: bench.Stick, nodes: tuple[int, int]) -> None:
    ports = bench.find_ports(stick)
    if ports is None or _port_nodes(ports) != nodes:
        pytest.fail(
            f"stick {stick.role} rebooted during the test: its ports re-enumerated",
            pytrace=False,
        )


def _reset_and_wait(to_reset: list[bench.Stick], in_use: list[bench.Stick]) -> None:
    for stick in to_reset:
        bench.reset(stick)
    for stick in in_use:
        bench.wait_for_ports(stick)


@pytest.fixture(autouse=True)
def reset_sticks_between_tests(request, sticks):
    """Reset, over its probe, each stick the test uses, and fail the test if
    one reboots while it runs.

    A stick without a probe is not reset, so it carries its state from one
    test to the next. If the reset or the wait fails, the bench is recovered
    (`make recover`) and both are tried once more.
    """
    in_use = [_stick(sticks, role) for role in bench.ROLES if _uses(request, role)]
    to_reset = (
        []
        if request.config.getoption("--no-reset-before-test")
        else [stick for stick in in_use if stick.probe is not None]
    )
    api = None
    if "fprime_test_api" in request.fixturenames:
        # Join the GDS before the reset, so it reconnects while the stick boots.
        api = request.getfixturevalue("fprime_test_api_session")
        api.clear_histories()

    try:
        _reset_and_wait(to_reset, in_use)
    except (bench.BenchError, subprocess.SubprocessError) as error:
        # A probe or the USB controller can wedge partway through a suite (see
        # test/README.md). Recover the bench once and reset again, so a wedge
        # fails at most this test, not every test left in the suite. The
        # failure is passed on, since the probe may answer recover's check.
        print(f"bench: {error}; recovering the bench", flush=True)
        bench.recover(sticks, seen=(f"a reset failed: {error}",))
        _reset_and_wait(to_reset, in_use)

    if api is not None:
        for stick in to_reset:
            if stick.role == "one":
                _reset_until_booted(api, stick)
        # NO_OP confirms GDS can dispatch commands before the test starts.
        api.send_and_assert_command("CdhCore.cmdDisp.CMD_NO_OP", timeout=10)

    # After the boot wait: the second reset in _reset_until_booted makes new nodes.
    nodes = {stick.role: _port_nodes(bench.wait_for_ports(stick)) for stick in in_use}
    yield
    if request.node.get_closest_marker("reboots") is None:
        for stick in in_use:
            _assert_not_rebooted(stick, nodes[stick.role])


def _data_port(stick: bench.Stick):
    tty = serial.Serial(port=bench.wait_for_ports(stick).data, timeout=2.0)
    try:
        tty.reset_input_buffer()
        yield tty
    finally:
        tty.close()


@pytest.fixture
def data_port_one(sticks):
    yield from _data_port(_stick(sticks, "one"))


@pytest.fixture
def data_port_two(sticks):
    yield from _data_port(_stick(sticks, "two"))
