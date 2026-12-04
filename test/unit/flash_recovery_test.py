"""Flashing recovers a bench whose probe cannot be opened.

These tests need no sticks: a stub `probe-rs` on PATH fails the way the real
one does, and the bench's USB checks are replaced.
"""

import os
import subprocess
from pathlib import Path

import bench
import pytest

STUB = """#!/usr/bin/env bash
dir="$STUB_DIR"
echo "$1" >> "$dir/calls"
if [ -f "$dir/healthy" ]; then
  exit 0
fi
case "$1" in
  download)
    if [ -f "$dir/flash-fails" ]; then
      echo "Error: the flash algorithm failed" >&2
    else
      echo "Error: Failed to open the debug probe." >&2
    fi
    exit 1 ;;
  read)
    [ -f "$dir/probe-answers" ] && exit 0
    echo "Error: Failed to open the debug probe." >&2
    exit 1 ;;
esac
"""

STICK = bench.Stick(
    role="one",
    usb_serial="0",
    family="stm32",
    build="stub",
    board="stub",
    probe="2e8a:000c:STUB",
    chip="STM32U575VI",
)


@pytest.fixture(autouse=True)
def reset_sticks_between_tests():
    """Overrides the conftest fixture of the same name: no stick is used."""
    yield


@pytest.fixture
def stub(tmp_path, monkeypatch):
    """A stub probe-rs, and a bench whose USB checks and recover are replaced.

    Yields the directory whose files steer the stub, and the recover calls.
    """
    (tmp_path / "bin").mkdir()
    script = tmp_path / "bin" / "probe-rs"
    script.write_text(STUB)
    script.chmod(0o755)
    image = tmp_path / "zephyr.elf"
    image.write_text("image")
    monkeypatch.setenv("STUB_DIR", str(tmp_path))
    monkeypatch.setenv("PATH", f"{tmp_path / 'bin'}:{os.environ['PATH']}")
    recovered = []
    monkeypatch.setattr(bench, "elf", lambda _stick: image)
    monkeypatch.setattr(bench, "missing", lambda _sticks: [])
    monkeypatch.setattr(bench, "_left_usb", lambda _stick: True)
    monkeypatch.setattr(bench, "wait_for_ports", lambda *_args, **_kwargs: None)
    monkeypatch.setattr(
        bench, "recover", lambda _sticks, seen=(): recovered.append(seen)
    )
    return tmp_path, recovered


def _calls(directory: Path, command: str) -> int:
    return (directory / "calls").read_text().split().count(command)


def test_flash_recovers_a_probe_that_cannot_be_opened(stub, monkeypatch):
    directory, recovered = stub
    # The bench is healthy once recovered: the next probe-rs call succeeds.
    monkeypatch.setattr(
        bench,
        "recover",
        lambda _sticks, seen=(): (
            recovered.append(seen),
            (directory / "healthy").touch(),
        ),
    )

    bench.flash_recovering({"one": STICK}, STICK)

    assert len(recovered) == 1
    assert _calls(directory, "download") == 2


def test_flash_does_not_retry_a_failure_with_a_healthy_bench(stub):
    directory, recovered = stub
    (directory / "flash-fails").touch()
    (directory / "probe-answers").touch()

    with pytest.raises(subprocess.CalledProcessError):
        bench.flash_recovering({"one": STICK}, STICK)

    assert recovered == []
    assert _calls(directory, "download") == 1


def test_flash_fails_when_recover_does_not_help(stub):
    directory, recovered = stub

    with pytest.raises(subprocess.CalledProcessError):
        bench.flash_recovering({"one": STICK}, STICK)

    assert len(recovered) == 1
    assert _calls(directory, "download") == 2
