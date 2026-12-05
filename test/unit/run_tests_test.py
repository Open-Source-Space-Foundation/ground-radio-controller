"""run_tests starts a new GDS and runs again when stick one is unreachable.

No GDS, pytest or stick is used: the GDS, recover and the pytest run are
replaced, and the pytest exit codes are scripted.
"""

import contextlib
import subprocess
from pathlib import Path
from types import SimpleNamespace

import bench
import pytest

STICK = bench.Stick(
    role="one",
    usb_serial="0",
    family="stm32",
    build="stub",
    board="stub",
    probe=None,
    chip=None,
)


@pytest.fixture(autouse=True)
def reset_sticks_between_tests():
    """Overrides the conftest fixture of the same name: no stick is used."""
    yield


@pytest.fixture
def runs(monkeypatch):
    """Scripts the exit code of each pytest run; yields the GDS starts, the
    recover calls and the list of codes to return."""
    starts, recovered, codes = [], [], []

    @contextlib.contextmanager
    def fake_gds(*_args):
        starts.append(1)
        yield SimpleNamespace(), ["--zmq-transport", "in", "out"]

    monkeypatch.setattr(bench, "gds", fake_gds)
    monkeypatch.setattr(bench, "wait_for_ports", lambda _s: bench.Ports("c", "d"))
    monkeypatch.setattr(bench, "dictionary", lambda _s: Path("dictionary.json"))
    monkeypatch.setattr(bench, "_wait_until", lambda *_args: None)
    monkeypatch.setattr(
        bench, "recover", lambda _sticks, seen=(): recovered.append(seen)
    )
    monkeypatch.setattr(
        subprocess,
        "run",
        lambda *_args, **_kwargs: SimpleNamespace(returncode=codes.pop(0)),
    )
    return starts, recovered, codes


def _run() -> int:
    return bench.run_tests({"one": STICK}, Path("bench.toml"), None, [])


def test_run_tests_runs_again_against_a_new_gds_when_stick_one_is_lost(runs):
    starts, recovered, codes = runs
    codes += [bench.GDS_LOST_EXIT, 0]

    assert _run() == 0
    assert len(starts) == 2
    assert len(recovered) == 1


def test_run_tests_runs_at_most_twice(runs):
    starts, recovered, codes = runs
    codes += [bench.GDS_LOST_EXIT, bench.GDS_LOST_EXIT]

    assert _run() == bench.GDS_LOST_EXIT
    assert len(starts) == 2
    assert len(recovered) == 1


def test_run_tests_does_not_rerun_a_failing_test(runs):
    starts, recovered, codes = runs
    codes += [1]

    assert _run() == 1
    assert len(starts) == 1
    assert recovered == []
