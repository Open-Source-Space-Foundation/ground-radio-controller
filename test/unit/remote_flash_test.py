"""scripts/remote-flash.sh against a fake stick, GDS, dfu-util and picotool.

These tests need no sticks. A small HTTP server plays the GDS: it serves the
real dictionary's event ids and answers the bootloader commands the way the
firmware named in `firmware` would. Stub `dfu-util`, `picotool`, `lsof` and
`id` on PATH move the fake stick between running (two port files),
USB DFU and ROM BOOTSEL.
"""

import json
import os
import subprocess
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "scripts" / "remote-flash.sh"
SERIAL = "291E95CA969699F2"
BOOT_CONFIRMED = "ReferenceDeployment.bootloaderTrigger.BootConfirmed"

STUBS = {
    "id": "echo 0",
    "lsof": "exit 0",
    "dfu-util": """
case "$1" in
  -l) [ "$(cat "$FAKE/state")" = dfu ] &&
        echo "Found DFU: [0028:0010] ver=0100, devnum=9, serial=\\"$FAKE_SERIAL\\"" ;;
  -d) echo "Download done."; echo app > "$FAKE/state"; touch "$FAKE/by-id/usb-GRC_${FAKE_SERIAL}-if00" "$FAKE/by-id/usb-GRC_${FAKE_SERIAL}-if02" ;;
esac
exit 0
""",
    "picotool": """
echo "$*" >> "$FAKE/picotool-calls"
case "$1" in
  version) echo "picotool v2.1.1 (Linux, GNU-13.2.0, Release)" ;;
  info) [ "$(cat "$FAKE/state")" = bootsel ] ;;
  reboot) echo app > "$FAKE/state"; touch "$FAKE/by-id/usb-GRC_${FAKE_SERIAL}-if00" "$FAKE/by-id/usb-GRC_${FAKE_SERIAL}-if02" ;;
  load) echo v3 > "$FAKE/firmware"; echo app > "$FAKE/state"; touch "$FAKE/by-id/usb-GRC_${FAKE_SERIAL}-if00" "$FAKE/by-id/usb-GRC_${FAKE_SERIAL}-if02" ;;
esac
""",
}


class FakeStick:
    """The stick and its GDS, with state kept in files the stubs share."""

    def __init__(self, root: Path, firmware: str, lost_confirms: int):
        self.root = root
        self.by_id = root / "by-id"
        self.by_id.mkdir()
        (root / "firmware").write_text(firmware)
        (root / "state").write_text("app")
        for suffix in ("if00", "if02"):
            (self.by_id / f"usb-GRC_{SERIAL}-{suffix}").touch()
        self.commands: list[str] = []
        self.events: list[dict] = []
        self.cursors: dict[str, int] = {}
        self.lost_confirms = lost_confirms  # after the flash
        self.drop_confirms = 0

    def firmware(self) -> str:
        return (self.root / "firmware").read_text().strip()

    def command(self, name: str) -> None:
        self.commands.append(name)
        firmware = self.firmware()
        if name == "CONFIRM_BOOT" and firmware != "old":
            if self.drop_confirms > 0:
                self.drop_confirms -= 1
            else:
                self.events.append(
                    {"id": BOOT_CONFIRMED_ID, "display_text": "Confirmed"}
                )
        elif name == "TRIGGER_BOOTLOADER":
            self.drop_confirms = self.lost_confirms
            for port in self.by_id.iterdir():
                port.unlink()
            target = "dfu" if firmware == "v3" else "bootsel"
            (self.root / "state").write_text(target)


def _boot_confirmed_id() -> int:
    from fprime_gds.common.loaders.event_json_loader import EventJsonLoader

    path = str(ROOT / "crates" / "grc-fprime" / "dictionary.json")
    events = EventJsonLoader(path).get_name_dict(path)
    return events[BOOT_CONFIRMED].get_id()


BOOT_CONFIRMED_ID = _boot_confirmed_id()


def _serve(stick: FakeStick) -> ThreadingHTTPServer:
    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def _json(self, body: dict, status: int = 200) -> None:
            data = json.dumps(body).encode()
            self.send_response(status)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        def do_PUT(self):
            self.rfile.read(int(self.headers["Content-Length"]))
            stick.command(self.path.rsplit(".", 1)[-1])
            self._json({"message": "success"})

        def do_GET(self):
            if self.path == "/dictionary/events":
                full = {
                    str(BOOT_CONFIRMED_ID): {
                        "id": BOOT_CONFIRMED_ID,
                        "full_name": BOOT_CONFIRMED,
                    }
                }
                self._json({"dictionary": full})
                return
            session = self.path.split("session=", 1)[1]
            start = stick.cursors.get(session, len(stick.events))
            stick.cursors[session] = len(stick.events)
            self._json({"history": stick.events[start:], "validation": 0, "errors": []})

    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server


@pytest.fixture
def make_stick(tmp_path):
    servers = []

    def make(firmware: str, lost_confirms: int = 0) -> tuple[FakeStick, callable]:
        stick = FakeStick(tmp_path, firmware, lost_confirms)
        bin_dir = tmp_path / "bin"
        bin_dir.mkdir()
        for name, body in STUBS.items():
            stub = bin_dir / name
            stub.write_text(f"#!/usr/bin/env bash\n{body}")
            stub.chmod(0o755)
        server = _serve(stick)
        servers.append(server)
        url = f"http://127.0.0.1:{server.server_address[1]}"
        env = {
            **os.environ,
            "PATH": f"{bin_dir}:{os.environ['PATH']}",
            "FAKE": str(tmp_path),
            "FAKE_SERIAL": SERIAL,
            "GRC_SERIAL_BY_ID": str(stick.by_id),
            "GRC_CONFIRM_WINDOW_S": "6",
        }

        def run(*args: str) -> subprocess.CompletedProcess:
            return subprocess.run(
                [
                    str(SCRIPT),
                    "--serial",
                    SERIAL,
                    "--gds",
                    url,
                    "--timeout",
                    "5",
                    *args,
                ],
                env=env,
                capture_output=True,
                text=True,
                timeout=60,
                check=False,
            )

        return stick, run

    yield make
    for server in servers:
        server.shutdown()


@pytest.fixture
def image(tmp_path):
    path = tmp_path / "proves_radio_stick_v2-rust.dfu.bin"
    path.write_bytes(b"\0" * 16)
    return str(path)


@pytest.fixture
def factory(tmp_path):
    path = tmp_path / "proves_radio_stick_v2-factory.uf2"
    path.write_bytes(b"\0" * 16)
    return str(path)


def test_confirms_only_once_the_stick_reports_boot_confirmed(make_stick, image):
    stick, run = make_stick("v3", lost_confirms=2)
    result = run("--image", image)
    assert result.returncode == 0, result.stderr
    assert stick.commands.count("CONFIRM_BOOT") == 4  # probe, two lost, one answered


def test_fails_when_the_stick_never_reports_boot_confirmed(make_stick, image):
    _, run = make_stick("v3", lost_confirms=1000)
    result = run("--image", image)
    assert result.returncode != 0
    assert "rolls back" in result.stderr


def test_refuses_firmware_without_confirm_boot_before_rebooting_it(make_stick, image):
    stick, run = make_stick("old")
    result = run("--image", image)
    assert result.returncode != 0
    assert "TRIGGER_BOOTLOADER" not in stick.commands
    assert "--migrate" in result.stderr


def test_brings_back_a_stick_that_lands_in_rom_bootsel(make_stick, image):
    stick, run = make_stick("confirms-but-old-bootloader")
    result = run("--image", image)
    assert result.returncode != 0
    assert (stick.root / "state").read_text().strip() == "app"
    assert "--migrate" in result.stderr


def test_migrates_an_old_stick_with_the_factory_image(make_stick, factory):
    stick, run = make_stick("old")
    result = run("--migrate", factory)
    assert result.returncode == 0, result.stderr
    assert (
        f"load -v -x --ser {SERIAL} {factory}"
        in (stick.root / "picotool-calls").read_text()
    )
    assert stick.commands[-1] == "CONFIRM_BOOT"


def test_migrate_refuses_a_stick_that_already_has_the_dfu_bootloader(
    make_stick, factory
):
    stick, run = make_stick("v3")
    result = run("--migrate", factory)
    assert result.returncode != 0
    assert "TRIGGER_BOOTLOADER" not in stick.commands
