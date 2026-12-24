"""scripts/remote-flash.sh against a fake stick, GDS, dfu-util and picotool.

These tests need no sticks. A small HTTP server plays the GDS: it serves the
real dictionary's event ids and answers commands the way the firmware named
in `firmware` would. Stub `dfu-util`, `picotool`, `lsof` and `id` on PATH
move the fake stick between running (two port files), USB DFU and ROM BOOTSEL.
"""

import json
import os
import struct
import subprocess
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

import pytest
from fprime_gds.common.loaders.event_json_loader import EventJsonLoader

ROOT = Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "scripts" / "remote-flash.sh"
SERIAL = "291E95CA969699F2"
BOARD = "proves_radio_stick_v2"
TRIGGER = "ReferenceDeployment.bootloaderTrigger"
REFUSED = 3

_DICTIONARY = str(ROOT / "crates" / "grc-fprime" / "dictionary.json")
EVENT_IDS = {
    name: template.get_id()
    for name, template in EventJsonLoader(_DICTIONARY)
    .get_name_dict(_DICTIONARY)
    .items()
    if name
    in (
        f"{TRIGGER}.BootConfirmed",
        "CdhCore.version.FirmwareVersion",
        "CdhCore.version.BoardName",
    )
}

PORTS = 'touch "$FAKE/by-id/usb-GRC_${FAKE_SERIAL}-if00" "$FAKE/by-id/usb-GRC_${FAKE_SERIAL}-if02"'
STUBS = {
    "id": "echo 0",
    "lsof": "exit 0",
    "dfu-util": f"""
case "$1" in
  -l) [ "$(cat "$FAKE/state")" = dfu ] &&
        echo "Found DFU: [0028:0010] ver=0100, devnum=9, serial=\\"$FAKE_SERIAL\\"" ;;
  -d) echo "Download done."; echo app > "$FAKE/state"; {PORTS}
      [ -f "$FAKE/reverts" ] || echo new > "$FAKE/version" ;;
esac
exit 0
""",
    "picotool": f"""
echo "$*" >> "$FAKE/picotool-calls"
case "$1" in
  version) echo "picotool v2.1.1 (Linux, GNU-13.2.0, Release)" ;;
  info) [ "$(cat "$FAKE/state")" = bootsel ] ;;
  reboot) echo app > "$FAKE/state"; {PORTS} ;;
  load) echo v3 > "$FAKE/firmware"; echo app > "$FAKE/state"; {PORTS} ;;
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
        (root / "version").write_text("old")
        for suffix in ("if00", "if02"):
            (self.by_id / f"usb-GRC_{SERIAL}-{suffix}").touch()
        self.board = BOARD
        self.event_ids = dict(EVENT_IDS)
        self.commands: list[str] = []
        self.events: list[dict] = []
        self.cursors: dict[str, int] = {}
        self.lost_confirms = lost_confirms  # after the flash
        self.drop_confirms = 0

    def read(self, name: str) -> str:
        return (self.root / name).read_text().strip()

    def _event(self, name: str, text: str) -> None:
        self.events.append({"id": EVENT_IDS[name], "display_text": text})

    def command(self, name: str) -> None:
        self.commands.append(name)
        firmware = self.read("firmware")
        if name == "CONFIRM_BOOT" and firmware != "old":
            if self.drop_confirms > 0:
                self.drop_confirms -= 1
            else:
                self._event(f"{TRIGGER}.BootConfirmed", "Confirmed trial firmware boot")
        elif name == "VERSION":
            self._event(
                "CdhCore.version.FirmwareVersion", f"firmware={self.read('version')}"
            )
            self._event("CdhCore.version.BoardName", f"board={self.board}")
        elif name == "TRIGGER_BOOTLOADER":
            self.drop_confirms = self.lost_confirms
            for port in self.by_id.iterdir():
                port.unlink()
            target = "dfu" if firmware == "v3" else "bootsel"
            (self.root / "state").write_text(target)


def _serve(stick: FakeStick) -> ThreadingHTTPServer:
    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def _json(self, body: dict) -> None:
            data = json.dumps(body).encode()
            self.send_response(200)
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
                events = {
                    str(i): {"id": i, "full_name": name}
                    for name, i in stick.event_ids.items()
                }
                self._json({"dictionary": events})
                return
            session = self.path.split("session=", 1)[1]
            start = stick.cursors.get(session, len(stick.events))
            stick.cursors[session] = len(stick.events)
            self._json({"history": stick.events[start:], "errors": []})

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

        def run(*args: str, gds: str = url) -> subprocess.CompletedProcess:
            return subprocess.run(
                [
                    str(SCRIPT),
                    "--serial",
                    SERIAL,
                    "--gds",
                    gds,
                    "--timeout",
                    "5",
                    *args,
                ],
                env=env,
                capture_output=True,
                text=True,
                timeout=90,
                check=False,
            )

        return stick, run

    yield make
    for server in servers:
        server.shutdown()


@pytest.fixture
def image(tmp_path):
    path = tmp_path / f"{BOARD}-rust.dfu.bin"
    path.write_bytes(b"\0" * 16)
    return str(path)


def _uf2(path: Path, payload: bytes) -> str:
    """A one-block UF2 holding `payload`."""
    path.parent.mkdir(exist_ok=True)
    header = struct.pack(
        "<IIIIIIII", 0x0A324655, 0x9E5D5157, 0, 0x10000000, len(payload), 0, 1, 0
    )
    block = header + payload.ljust(476, b"\0") + struct.pack("<I", 0x0AB16F30)
    path.write_bytes(block)
    return str(path)


@pytest.fixture
def factory(tmp_path):
    return _uf2(tmp_path / f"{BOARD}-factory.uf2", b"bootloader with a new key")


def test_confirms_only_once_the_stick_reports_boot_confirmed(make_stick, image):
    stick, run = make_stick("v3", lost_confirms=2)
    result = run("--image", image)
    assert result.returncode == 0, result.stderr
    assert stick.commands.count("CONFIRM_BOOT") == 4  # probe, two lost, one answered


def test_fails_when_the_stick_never_reports_boot_confirmed(make_stick, image):
    _, run = make_stick("v3", lost_confirms=1000)
    result = run("--image", image)
    assert result.returncode == 1
    assert "rolls back" in result.stderr


def test_fails_when_the_old_image_confirms_after_a_rollback(make_stick, image):
    stick, run = make_stick("v3")
    (stick.root / "reverts").touch()
    result = run("--image", image)
    assert result.returncode == 1
    assert "rolled back" in result.stderr


def test_fails_when_the_stick_runs_another_version_than_expected(make_stick, image):
    _, run = make_stick("v3")
    result = run("--image", image, "--expect-version", "other")
    assert result.returncode == 1


def test_refuses_firmware_without_confirm_boot_before_rebooting_it(make_stick, image):
    stick, run = make_stick("old")
    result = run("--image", image)
    assert result.returncode == REFUSED
    assert "ARM_BOOTLOADER" not in stick.commands
    assert "--migrate" in result.stderr


def test_refuses_when_the_gds_is_down(make_stick, image):
    _, run = make_stick("v3")
    result = run("--image", image, gds="http://127.0.0.1:9")
    assert result.returncode == REFUSED


def test_refuses_a_gds_dictionary_without_boot_confirmed(make_stick, image):
    stick, run = make_stick("v3")
    del stick.event_ids[f"{TRIGGER}.BootConfirmed"]
    result = run("--image", image)
    assert result.returncode == REFUSED
    assert stick.commands == []


def test_brings_back_a_stick_that_lands_in_rom_bootsel(make_stick, image):
    stick, run = make_stick("confirms-but-old-bootloader")
    result = run("--image", image)
    assert result.returncode == 1
    assert stick.read("state") == "app"
    assert "--migrate" in result.stderr


def test_migrates_an_old_stick_with_the_factory_image(make_stick, factory):
    stick, run = make_stick("old")
    result = run("--migrate", factory)
    assert result.returncode == 0, result.stderr
    assert f"load -v -x --ser {SERIAL} {factory}" in stick.read("picotool-calls")
    assert stick.commands[-1] == "CONFIRM_BOOT"


def test_migrate_refuses_a_stick_that_already_has_the_dfu_bootloader(
    make_stick, factory
):
    stick, run = make_stick("v3")
    result = run("--migrate", factory)
    assert result.returncode == REFUSED
    assert "TRIGGER_BOOTLOADER" not in stick.commands


def test_migrate_refuses_an_image_with_a_revoked_key(make_stick, tmp_path):
    stick, run = make_stick("old")
    v3_0_0_v2_key = (ROOT / "keys" / "prod" / "v2.pub").read_bytes()
    revoked = _uf2(tmp_path / "revoked" / f"{BOARD}-factory.uf2", v3_0_0_v2_key)
    result = run("--migrate", revoked)
    assert result.returncode == REFUSED
    assert stick.commands == []


def test_migrate_refuses_another_boards_image(make_stick, factory):
    stick, run = make_stick("old")
    stick.board = "proves_radio_stick_v1"
    result = run("--migrate", factory)
    assert result.returncode == REFUSED
    assert "TRIGGER_BOOTLOADER" not in stick.commands
