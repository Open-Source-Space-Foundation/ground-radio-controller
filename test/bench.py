"""The hardware-in-the-loop bench: which sticks are plugged in, and how to
build for, flash, reset and reach each one.

A TOML file describes the bench (bench.example.toml shows the format). The
Makefile, CI and the pytest fixtures all go through this module, so each
stick's ports, image and probe are worked out in one place.

    python test/bench.py build                 build each stick's image into hil-images/
    python test/bench.py flash one             flash stick one with its image
    python test/bench.py test -- PYTEST_ARGS   run pytest against a GDS on stick one
    python test/bench.py gds                   run an interactive GDS on stick one
    python test/bench.py recover               bring back sticks and probes that are off USB or do not
                                               answer, by resetting them or the USB controller
    python test/bench.py port one data         print a stick's data (or control) port
    python test/bench.py elf one               print the path of a stick's image
    python test/bench.py probe-args one        print a stick's probe-rs selector flags

Stick one is the near stick: the GDS runs on its control port. Stick two is
the far stick at the other end of the RF link; the tests use only its data
port. --near BUILD swaps the bench file's roles when stick two has that build,
so CI can put the stick under test near.
"""

import argparse
import os
import re
import shutil
import signal
import socket
import struct
import subprocess
import sys
import time
import urllib.error
import urllib.request
from collections.abc import Callable, Iterator
from contextlib import contextmanager
from dataclasses import dataclass, replace
from pathlib import Path

import tomllib
from serial.tools import list_ports
from serial.tools.list_ports_common import ListPortInfo

ROOT = Path(__file__).resolve().parent.parent
ROLES = ("one", "two")
FAMILIES = ("rp2350", "stm32")
IMAGES = ROOT / "hil-images"
DICTIONARY = Path("dictionary.json")
USB_VID = 0x0028  # CONFIG_LOCAL_USB_VID in prj.conf
LINUX_PORT = (
    "/dev/serial/by-id/usb-F_Prime_Ground_Radio_Controller_{serial}-if0{interface}"
)
CONTROL_INTERFACE, DATA_INTERFACE = 0, 2
CONTROL_BAUD = 115200  # the control port is a CDC ACM port, so this only has to match
ENUMERATE_S = 15.0
GDS_START_S = 30.0
PROBE_RS_S = 180.0
REMOTE_FLASH_S = 240.0
POLL_S = 0.2
LIST_PORTS_ATTEMPTS = 3
RESET_DROP_S = 3.0
RESET_POLL_S = 0.02
# probe-rs can report a reset that did not happen, leaving the stick on USB,
# so reset() tries once more before failing.
RESET_ATTEMPTS = 2
# Installed by ansible/hil-runner.yml, with a sudo rule for the runner user.
RESET_USB_SCRIPT = Path("/usr/local/sbin/grc-hil-reset-usb")
RESET_USB = ["sudo", "--non-interactive", str(RESET_USB_SCRIPT)]
RESET_USB_S = 180.0
POWER_CYCLE_SCRIPT = Path("/usr/local/sbin/grc-hil-cycle-usb-power")
POWER_CYCLE = ["sudo", "--non-interactive", str(POWER_CYCLE_SCRIPT)]
POWER_CYCLE_S = 180.0
RECOVER_S = 60.0
# CPUID is at this address on every Cortex-M, and reading it does not halt the core.
CPUID = "0xE000ED00"
PROBE_CHECK_S = 30.0
REAP_S = 5.0

SERIAL_PATTERN = re.compile(r"[0-9A-F]{16,32}")
BUILD_PATTERN = re.compile(r"[A-Za-z0-9_.-]+")
REQUIRED_KEYS = ("usb_serial", "family", "build")
# `board` named the Zephyr board; a bench file written for it still loads.
OPTIONAL_KEYS = ("probe", "chip", "board")


class BenchError(Exception):
    """The bench file is wrong, or a stick did not do what the bench needs."""


@dataclass(frozen=True)
class Stick:
    """One stick on the bench, as the bench file describes it."""

    role: str  # "one" or "two"; see the module docstring
    usb_serial: str  # serial number the stick enumerates with on USB
    family: str  # "rp2350" or "stm32": picks the tests that apply
    build: str  # the board's release name; the image lives in hil-images/<build>
    probe: str | None  # probe-rs selector VID:PID:SERIAL; None without a probe
    chip: str | None  # probe-rs chip name; None lets probe-rs detect it


@dataclass(frozen=True)
class Ports:
    control: str
    data: str


# ----------------------------------------------------------------------
# The bench file
# ----------------------------------------------------------------------


def parse(text: str) -> dict[str, Stick]:
    """Sticks by role, from the text of a bench file."""
    try:
        tables = tomllib.loads(text)
    except tomllib.TOMLDecodeError as error:
        raise BenchError(f"bench file is not valid TOML: {error}") from error
    unknown = sorted(set(tables) - set(ROLES))
    if unknown:
        raise BenchError(f"unknown sticks {unknown}; a bench has sticks {ROLES}")
    if "one" not in tables:
        raise BenchError("a bench needs stick one")
    sticks = {role: _stick(role, tables[role]) for role in ROLES if role in tables}
    return sticks


def _stick(role: str, table: object) -> Stick:
    if not isinstance(table, dict):
        raise BenchError(f"stick {role} must be a table")
    unknown = sorted(set(table) - set(REQUIRED_KEYS) - set(OPTIONAL_KEYS))
    missing = [key for key in REQUIRED_KEYS if key not in table]
    if unknown or missing:
        raise BenchError(
            f"stick {role}: unknown keys {unknown}, missing keys {missing}"
        )
    values = {key: table.get(key) for key in REQUIRED_KEYS + OPTIONAL_KEYS}
    values.pop("board")  # legacy, ignored
    if not all(
        isinstance(value, str) for value in values.values() if value is not None
    ):
        raise BenchError(f"stick {role}: every value must be a string")
    stick = Stick(role=role, **values)
    problem = _problem(stick)
    if problem:
        raise BenchError(f"stick {role}: {problem}")
    return stick


def _problem(stick: Stick) -> str | None:
    """Why the stick can't be used as written, or None."""
    if not SERIAL_PATTERN.fullmatch(stick.usb_serial):
        return f"usb_serial {stick.usb_serial!r} must be 16-32 uppercase hex digits"
    if stick.family not in FAMILIES:
        return f"family {stick.family!r} must be one of {FAMILIES}"
    if not BUILD_PATTERN.fullmatch(stick.build) or board_name(stick) is None:
        names = sorted(board["release_name"] for board in rust_boards().values())
        return f"build {stick.build!r} must be the release name of a board in crates/boards.toml, one of {names}"
    if stick.probe is None and stick.family != "rp2350":
        return "only an RP2350 stick can be flashed without a probe (over USB)"
    if stick.chip is not None and stick.probe is None:
        return "chip is set but probe is not"
    return None


def with_near(sticks: dict[str, Stick], build: str | None) -> dict[str, Stick]:
    """Sticks by role, with the one built as `build` as stick one.

    None keeps the bench file's roles.
    """
    if build is None:
        return sticks
    matches = [stick for stick in sticks.values() if stick.build == build]
    if len(matches) != 1:
        raise BenchError(
            f"--near {build}: the bench needs exactly one stick with that build, "
            f"and has {len(matches)}"
        )
    if matches[0].role == "one":
        return sticks
    return {
        "one": replace(sticks["two"], role="one"),
        "two": replace(sticks["one"], role="two"),
    }


def load(path: Path, near: str | None = None) -> dict[str, Stick]:
    try:
        text = path.read_text(encoding="utf-8")
    except OSError as error:
        raise BenchError(
            f"cannot read the bench file {path} ({error.strerror}); "
            "copy bench.example.toml to bench.toml and describe your sticks"
        ) from error
    return with_near(parse(text), near)


# ----------------------------------------------------------------------
# Images
# ----------------------------------------------------------------------


def image_dir(stick: Stick) -> Path:
    return IMAGES / stick.build


def elf(stick: Stick) -> Path:
    return image_dir(stick) / "firmware.elf"


def uf2(stick: Stick) -> Path:
    return image_dir(stick) / "firmware.uf2"


def dictionary(stick: Stick) -> Path:
    return image_dir(stick) / DICTIONARY


def firmware_version(elf_path: Path) -> str:
    """The commit hash embedded in an ELF32 firmware image's version symbol or section."""
    data = _existing(elf_path).read_bytes()
    if len(data) < 52 or data[:4] != b"\x7fELF" or data[4] != 1:
        raise BenchError(f"{elf_path} is not a 32-bit ELF file")
    endian = {1: "<", 2: ">"}.get(data[5])
    if endian is None:
        raise BenchError(f"{elf_path} has unknown ELF endianness {data[5]}")
    (shoff,) = struct.unpack_from(f"{endian}I", data, 32)
    shentsize, shnum, shstrndx = struct.unpack_from(f"{endian}HHH", data, 46)
    if shentsize < 40 or shstrndx >= shnum or shoff + shnum * shentsize > len(data):
        raise BenchError(f"{elf_path} has an invalid ELF section header table")

    sections = [
        struct.unpack_from(f"{endian}10I", data, shoff + index * shentsize)
        for index in range(shnum)
    ]
    _, _, _, _, str_off, str_size, _, _, _, _ = sections[shstrndx]
    if str_off + str_size > len(data):
        raise BenchError(f"{elf_path} has an out-of-bounds .shstrtab section")
    shstrtab = data[str_off : str_off + str_size]

    for sh_name, _, _, _, sh_offset, sh_size, _, _, _, _ in sections:
        if sh_name >= len(shstrtab):
            continue
        name = shstrtab[sh_name:].split(b"\x00", 1)[0]
        if name == b".rodata.grc_version":
            if sh_offset + sh_size > len(data) or sh_size == 0:
                raise BenchError(
                    f"{elf_path} has an invalid .rodata.grc_version section"
                )
            return data[sh_offset : sh_offset + sh_size].rstrip(b"\x00").decode("utf-8")

    # cortex-m-rt's link.x merges .rodata.* into .rodata, so locate the
    # unmangled GRC_FIRMWARE_VERSION symbol in .symtab and read its slice.
    for _, sh_type, _, _, sh_offset, sh_size, sh_link, _, _, sh_entsize in sections:
        if sh_type != 2:  # SHT_SYMTAB
            continue
        entsize = sh_entsize or 16
        if entsize < 16 or sh_link >= len(sections):
            continue
        _, _, _, _, sym_str_off, sym_str_size, _, _, _, _ = sections[sh_link]
        if sh_offset + sh_size > len(data) or sym_str_off + sym_str_size > len(data):
            continue
        strtab = data[sym_str_off : sym_str_off + sym_str_size]
        for off in range(sh_offset, sh_offset + sh_size - 16 + 1, entsize):
            st_name, st_value, st_size, _, _, st_shndx = struct.unpack_from(
                f"{endian}IIIBBH", data, off
            )
            if st_shndx == 0 or st_shndx >= len(sections) or st_size == 0:
                continue
            if st_name >= len(strtab):
                continue
            sym_name = strtab[st_name:].split(b"\x00", 1)[0]
            if sym_name == b"GRC_FIRMWARE_VERSION":
                _, _, _, sec_addr, sec_off, sec_size, _, _, _, _ = sections[st_shndx]
                rel = st_value - sec_addr
                if (
                    rel < 0
                    or rel + st_size > sec_size
                    or sec_off + rel + st_size > len(data)
                ):
                    raise BenchError(
                        f"{elf_path} has an out-of-bounds GRC_FIRMWARE_VERSION symbol"
                    )
                start = sec_off + rel
                return data[start : start + st_size].rstrip(b"\x00").decode("utf-8")

    raise BenchError(
        f"{elf_path} has no .rodata.grc_version section or GRC_FIRMWARE_VERSION symbol"
    )


def _existing(path: Path) -> Path:
    if not path.is_file():
        raise BenchError(
            f"{path} is missing; build it with `make images`, or install a release with `make install-images`"
        )
    return path


def rust_boards() -> dict[str, dict]:
    """What crates/boards.toml says about each board."""
    with (ROOT / "crates" / "boards.toml").open("rb") as file:
        return tomllib.load(file)


def board_name(stick: Stick) -> str | None:
    """The board (`v2`) whose release name is the stick's build, if there is one."""
    for name, board in rust_boards().items():
        if board["release_name"] == stick.build:
            return name
    return None


def _write_image(
    stick: Stick, elf_file: Path, uf2_file: Path | None, dictionary_file: Path
) -> None:
    """Put an image where flashing, attach, gdb and the tests look for it."""
    target = image_dir(stick)
    if target.exists():
        shutil.rmtree(target)
    target.mkdir(parents=True)
    shutil.copy(elf_file, target / "firmware.elf")
    if uf2_file is not None:
        shutil.copy(uf2_file, target / "firmware.uf2")
    shutil.copy(dictionary_file, target / DICTIONARY)


def _build_image(stick: Stick) -> None:
    """Build the stick's firmware with nix."""
    # The board v2 builds .#firmware-v2; its crate and files are named for it.
    name = board_name(stick)
    board = rust_boards()[name]
    crate = board["crate"]
    command = ["nix", "build", f".#firmware-{name}", "--no-link", "--print-out-paths"]
    print("+", " ".join(command), flush=True)
    out = Path(
        subprocess.run(
            command, check=True, capture_output=True, text=True, cwd=ROOT
        ).stdout.strip()
    )
    _write_image(
        stick,
        out / f"{crate}.elf",
        out / f"{crate}.uf2" if "uf2_family" in board else None,
        out / "dictionary.json",
    )


def build_images(sticks: dict[str, Stick]) -> None:
    """Build each distinct image the bench needs and copy it into hil-images/."""
    for stick in {stick.build: stick for stick in sticks.values()}.values():
        _build_image(stick)


def install_images(sticks: dict[str, Stick], source: Path) -> None:
    """Install each stick's firmware from `source`, a directory of the files a
    release carries: `<build>-rust.elf`, `<build>-rust.uf2` (RP2350 boards) and
    `dictionary.json`. Fails when a stick's ELF or the dictionary is missing."""
    for stick in {stick.build: stick for stick in sticks.values()}.values():
        uf2_file = source / f"{stick.build}-rust.uf2"
        _write_image(
            stick,
            _existing(source / f"{stick.build}-rust.elf"),
            uf2_file if uf2_file.is_file() else None,
            _existing(source / "dictionary.json"),
        )


# ----------------------------------------------------------------------
# Ports
# ----------------------------------------------------------------------


def _comports() -> list[ListPortInfo]:
    """The serial ports on USB right now.

    pyserial raises TypeError when a port leaves USB while it lists them: the
    /dev node is still there, but the sysfs files it reads are gone. The next
    listing skips that port, so the ports are listed again, and the last
    attempt's error is raised.
    """
    for _ in range(LIST_PORTS_ATTEMPTS - 1):
        try:
            return list_ports.comports()
        except TypeError as error:
            print(f"bench: listing serial ports failed ({error}); retrying", flush=True)
            time.sleep(POLL_S)
    return list_ports.comports()


def find_ports(stick: Stick) -> Ports | None:
    """The stick's serial ports if it is enumerated right now, else None.

    Linux gets the /dev/serial/by-id links, which keep their names when the
    stick re-enumerates after a reset. macOS names ports after the USB
    location, which is just as stable.
    """
    if sys.platform.startswith("linux"):
        control, data = (
            LINUX_PORT.format(serial=stick.usb_serial, interface=interface)
            for interface in (CONTROL_INTERFACE, DATA_INTERFACE)
        )
        return (
            Ports(control, data)
            if os.path.exists(control) and os.path.exists(data)
            else None
        )
    if sys.platform == "darwin":
        devices = sorted(
            port.device
            for port in _comports()
            if port.vid == USB_VID and port.serial_number == stick.usb_serial
        )
        return Ports(*devices) if len(devices) == 2 else None
    raise BenchError(
        f"finding a stick's serial ports is not implemented on {sys.platform}"
    )


def wait_for_ports(stick: Stick, timeout_s: float = ENUMERATE_S) -> Ports:
    deadline = time.monotonic() + timeout_s
    while True:
        ports = find_ports(stick)
        if ports is not None:
            return ports
        if time.monotonic() >= deadline:
            raise BenchError(
                f"stick {stick.role} ({stick.usb_serial}) did not enumerate both "
                f"serial ports within {timeout_s:g}s"
            )
        time.sleep(POLL_S)


def missing(sticks: dict[str, Stick]) -> list[str]:
    """The sticks and probes in the bench file that are not on USB right now.

    An RP2350 stick in BOOTSEL is on USB, though it runs no image: with a
    broken image, no reset brings it back, and flashing it does. A probe is found by the serial
    number in its selector, through the serial port every Raspberry Pi Debug
    Probe has.
    """
    serials = {port.serial_number for port in _comports()}
    return [
        f"stick {stick.role} ({stick.usb_serial})"
        for stick in sticks.values()
        if find_ports(stick) is None
        and not (stick.family == "rp2350" and _in_bootsel(stick))
    ] + [
        f"stick {stick.role}'s probe ({stick.probe})"
        for stick in sticks.values()
        if stick.probe is not None and stick.probe.split(":")[-1] not in serials
    ]


def _answers(stick: Stick) -> bool:
    """Whether the stick's probe can read its chip's memory."""
    try:
        result = subprocess.run(
            ["probe-rs", "read", *probe_args(stick), "b32", CPUID, "1"],
            # The return code is the answer, so a failure is not an exception.
            check=False,
            capture_output=True,
            text=True,
            timeout=PROBE_CHECK_S,
        )
    except subprocess.TimeoutExpired:
        # A hung probe is what this checks for, so it is an answer, not an error.
        return False
    if result.returncode != 0:
        print(result.stderr, end="", file=sys.stderr, flush=True)
    return result.returncode == 0


def faults(sticks: dict[str, Stick]) -> list[str]:
    """What is wrong with the bench's USB right now: the sticks and probes that
    are off it, or else the probes that are on it but do not answer."""
    return missing(sticks) or [
        f"stick {stick.role}'s probe ({stick.probe}) does not answer"
        for stick in sticks.values()
        if stick.probe is not None and not _answers(stick)
    ]


def _faults_after(sticks: dict[str, Stick], timeout_s: float) -> list[str]:
    """The bench's faults once they clear, or those left after timeout_s."""
    deadline = time.monotonic() + timeout_s
    while found := faults(sticks):
        if time.monotonic() >= deadline:
            return found
        time.sleep(POLL_S)
    return []


def _flash_off_usb(sticks: dict[str, Stick]) -> bool:
    """Flash each stick that is still off USB while its probe answers and its
    image is built: a stick with a broken image, such as one whose flash was
    cut short, never comes back from a reset. Whether it flashed any. A flash
    that fails is reported and leaves the stick for the next step."""
    dead = [
        stick
        for stick in sticks.values()
        if stick.probe is not None
        and find_ports(stick) is None
        and elf(stick).exists()
        and _answers(stick)
    ]
    for stick in dead:
        print(f"bench: flashing stick {stick.role}, which stays off USB", flush=True)
        try:
            flash(stick)
        except (
            BenchError,
            subprocess.CalledProcessError,
            subprocess.TimeoutExpired,
        ) as error:
            print(f"bench: {error}", flush=True)
    return bool(dead)


def _reset_off_usb(sticks: dict[str, Stick]) -> bool:
    """Reset, over its probe, each stick that is off USB while its probe
    answers. Whether it reset any."""
    off_usb = [
        stick
        for stick in sticks.values()
        if stick.probe is not None and find_ports(stick) is None and _answers(stick)
    ]
    for stick in off_usb:
        print(f"bench: resetting stick {stick.role} over its probe", flush=True)
        reset(stick)
    return bool(off_usb)


def recover(sticks: dict[str, Stick], seen: tuple[str, ...] = ()) -> None:
    """If a stick or probe is off USB, or a probe does not answer, bring them
    back: reset each stick that is off USB over its probe, and if that is not
    enough, reset the host's USB controller. If that is not enough either,
    switch the USB power off and on and try both once more. Then reset each
    stick left in BOOTSEL over its probe, once.

    `seen` is the faults the caller already hit. A probe can fail a reset,
    answer the check here, and fail the next reset, so when the check finds
    nothing, those faults are recovered from instead.

    The controller can stop enumerating every device on it, or leave the
    probes on USB without answering; rebinding its driver brings them back.
    A stick can stop answering USB on its own, after a USB suspend; the
    controller reset does not bring it back, and resetting the stick does. A
    probe can stop enumerating altogether; only losing power brings it back.
    An RP2350 can come back from the controller reset in BOOTSEL.
    """
    _reap_probe_rs(sticks)
    _bring_back(sticks, seen)
    _reset_in_bootsel(sticks)


def _reap_probe_rs(sticks: dict[str, Stick]) -> None:
    """Stop each probe-rs process left holding one of the bench's probes, by
    an earlier run that was killed or hung. Its hold on the probe makes the
    probe fail to answer. Each is matched by its probe's serial, so nothing
    else is touched. SIGTERM first, SIGKILL if it is still there after REAP_S."""
    for stick in sticks.values():
        if stick.probe is None:
            continue
        pattern = f"probe-rs .*{re.escape(stick.probe.split(':')[-1])}"
        for signal_name in ("TERM", "KILL"):
            # pkill exits 1 when nothing matched, which is the good case.
            if (
                subprocess.run(
                    ["pkill", f"-{signal_name}", "-f", pattern], check=False
                ).returncode
                != 0
            ):
                break
            print(
                f"bench: stopped a stale probe-rs on stick {stick.role}'s probe ({signal_name})",
                flush=True,
            )
            deadline = time.monotonic() + REAP_S
            while (
                subprocess.run(
                    ["pgrep", "-f", pattern], check=False, capture_output=True
                ).returncode
                == 0
            ):
                if time.monotonic() >= deadline:
                    break
                time.sleep(POLL_S)


def _reset_in_bootsel(sticks: dict[str, Stick]) -> None:
    """Reset, over its probe, each stick in BOOTSEL whose probe answers. One
    with a good image boots it. One with a broken image stays in BOOTSEL,
    which is not a fault: flashing it brings it back."""
    for stick in sticks.values():
        if not (
            stick.probe is not None
            and stick.family == "rp2350"
            and _in_bootsel(stick)
            and _answers(stick)
        ):
            continue
        print(f"bench: resetting stick {stick.role} out of BOOTSEL", flush=True)
        _run(["probe-rs", "reset", *probe_args(stick)], timeout_s=30.0)
        try:
            wait_for_ports(stick)
        except BenchError as error:
            # Expected for a broken image; the flash that follows fixes it.
            print(f"bench: {error}; it stays in BOOTSEL until flashed", flush=True)


def _bring_back(sticks: dict[str, Stick], seen: tuple[str, ...]) -> None:
    found = faults(sticks) or list(seen)
    if not found:
        print(
            "bench: every stick and probe is on USB, and every probe answers",
            flush=True,
        )
        return
    print(f"bench: {', '.join(found)}", flush=True)
    if not (found := _reset(sticks, found)):
        return
    if not POWER_CYCLE_SCRIPT.exists():
        raise BenchError(
            f"{', '.join(found)}, and this host has no USB power cycle "
            f"({POWER_CYCLE_SCRIPT}; see ansible/README.md)"
        )
    if found := _reset(sticks, _cycle_power(sticks)):
        raise BenchError(
            "after resetting the sticks and the USB controller, and switching "
            f"the USB power off and on: {', '.join(found)}"
        )
    print("bench: every stick and probe is back, and every probe answers", flush=True)


def _reset(sticks: dict[str, Stick], found: list[str]) -> list[str]:
    """Clear the bench's faults: reset each stick that is off USB over its
    probe, then flash each one that stays off USB, and if that is not enough,
    reset the host's USB controller. The faults left."""
    if not found:
        return []
    if _reset_off_usb(sticks) and not (found := _faults_after(sticks, ENUMERATE_S)):
        print("bench: every stick is back on USB", flush=True)
        return []
    if _flash_off_usb(sticks) and not (found := faults(sticks)):
        print("bench: every stick is back on USB", flush=True)
        return []
    if not RESET_USB_SCRIPT.exists():
        print(
            f"bench: this host has no USB controller reset ({RESET_USB_SCRIPT})",
            flush=True,
        )
        return found
    print("bench: resetting the USB controller", flush=True)
    _run(RESET_USB, timeout_s=RESET_USB_S)
    found = _faults_after(sticks, RECOVER_S)
    if found and _reset_off_usb(sticks):
        found = _faults_after(sticks, ENUMERATE_S)
    if not found:
        print(
            "bench: every stick and probe is back, and every probe answers", flush=True
        )
    return found


def _cycle_power(sticks: dict[str, Stick]) -> list[str]:
    """Switch the power of the bench's USB ports off and on. The faults left
    once the bench is back on USB, or after RECOVER_S."""
    print("bench: switching the USB power off and on", flush=True)
    _run(POWER_CYCLE, timeout_s=POWER_CYCLE_S)
    found = _faults_after(sticks, RECOVER_S)
    if found:
        print(f"bench: {', '.join(found)}", flush=True)
    return found


# ----------------------------------------------------------------------
# Probe, flash and reset
# ----------------------------------------------------------------------


def probe_args(stick: Stick) -> list[str]:
    if stick.probe is None:
        raise BenchError(f"stick {stick.role} has no debug probe")
    chip = ["--chip", stick.chip] if stick.chip is not None else []
    return ["--probe", stick.probe, *chip]


_ELF_MAGIC = b"\x7fELF"
_ELFCLASS32 = 1
_ELFDATA2LSB = 1
_ELFDATA2MSB = 2
_SHT_SYMTAB = 2
_SHN_UNDEF = 0
_ELF32_EHDR_SIZE = 52
_ELF32_SHDR_SIZE = 40
_ELF32_SYM_SIZE = 16


def symbol_address(elf_path: Path, name: str) -> int:
    """Address of the defined symbol `name` in an ELF32 binary's `.symtab`."""
    try:
        data = elf_path.read_bytes()
    except OSError as error:
        raise BenchError(f"cannot read ELF {elf_path}: {error.strerror}") from error
    if len(data) < _ELF32_EHDR_SIZE or data[:4] != _ELF_MAGIC or data[4] != _ELFCLASS32:
        raise BenchError(f"{elf_path} is not a valid ELF32 file")
    if data[5] == _ELFDATA2LSB:
        endian = "<"
    elif data[5] == _ELFDATA2MSB:
        endian = ">"
    else:
        raise BenchError(f"{elf_path} has unknown ELF endianness {data[5]}")

    _, _, _, _, _, _, e_shoff, _, _, _, _, e_shentsize, e_shnum, _ = struct.unpack_from(
        f"{endian}16sHHIIIIIHHHHHH", data, 0
    )
    if e_shoff == 0 or e_shnum == 0 or e_shentsize < _ELF32_SHDR_SIZE:
        raise BenchError(f"{elf_path} has no section headers")
    if e_shoff + e_shentsize * e_shnum > len(data):
        raise BenchError(f"{elf_path} section table extends past end of file")

    sections = [
        struct.unpack_from(f"{endian}10I", data, e_shoff + i * e_shentsize)
        for i in range(e_shnum)
    ]
    target = name.encode("utf-8")
    for _, sh_type, _, _, sh_offset, sh_size, sh_link, _, _, sh_entsize in sections:
        if sh_type != _SHT_SYMTAB:
            continue
        entsize = sh_entsize or _ELF32_SYM_SIZE
        if entsize < _ELF32_SYM_SIZE or sh_link >= len(sections):
            continue
        _, _, _, _, str_off, str_size, _, _, _, _ = sections[sh_link]
        if sh_offset + sh_size > len(data) or str_off + str_size > len(data):
            raise BenchError(f"{elf_path} symbol or string table is truncated")
        strtab = data[str_off : str_off + str_size]
        for off in range(sh_offset, sh_offset + sh_size - _ELF32_SYM_SIZE + 1, entsize):
            st_name, st_value, _, _, _, st_shndx = struct.unpack_from(
                f"{endian}IIIBBH", data, off
            )
            if st_shndx == _SHN_UNDEF or st_name >= len(strtab):
                continue
            end = strtab.find(b"\x00", st_name)
            sym_name = strtab[st_name:] if end == -1 else strtab[st_name:end]
            if sym_name == target:
                return st_value
    raise BenchError(f"symbol {name!r} not found in {elf_path}")


def inject_tx_timeout(stick: Stick) -> None:
    """Arm the one-shot TX timeout injector on `stick` over SWD (#29, #102)."""
    addr = symbol_address(_existing(elf(stick)), "GRC_INJECT_TX_TIMEOUT")
    _run(
        ["probe-rs", "write", *probe_args(stick), "b32", f"{addr:#x}", "1"],
        timeout_s=PROBE_CHECK_S,
    )


def reset(stick: Stick) -> None:
    """Reset the stick and wait until it has left USB, so the caller's
    wait_for_ports finds its new ports and not the old ones.

    probe-rs returns about 0.1 s before the stick drops off USB, and the stick
    is gone for about 0.3 s, so polling every RESET_POLL_S cannot miss it.
    """
    for _ in range(RESET_ATTEMPTS):
        if _reset_and_leave_usb(stick):
            return
    raise BenchError(
        f"stick {stick.role} ({stick.usb_serial}) did not leave USB within "
        f"{RESET_DROP_S:g}s of any of {RESET_ATTEMPTS} resets"
    )


def _reset_and_leave_usb(stick: Stick) -> bool:
    _run(["probe-rs", "reset", *probe_args(stick)], timeout_s=30.0)
    return _left_usb(stick)


def _left_usb(stick: Stick) -> bool:
    """Whether the stick drops off USB within RESET_DROP_S."""
    deadline = time.monotonic() + RESET_DROP_S
    while find_ports(stick) is not None:
        if time.monotonic() >= deadline:
            return False
        time.sleep(RESET_POLL_S)
    return True


def flash(stick: Stick) -> None:
    """Flash the stick with its image and wait until it is back on USB."""
    if stick.probe is not None:
        image = _existing(elf(stick))
        # Reset in the same session. A halted RP2350 stays on USB without
        # answering, so the next probe-rs process waits ~40 s listing devices.
        _run(
            [
                "probe-rs",
                "download",
                "--verify",
                "--reset",
                *probe_args(stick),
                str(image),
            ],
            timeout_s=PROBE_RS_S,
        )
        # probe-rs returns before the stick leaves USB, as with reset(); without
        # this wait, wait_for_ports finds the old image's ports.
        if not _left_usb(stick):
            reset(stick)
    else:
        _flash_over_usb(stick)
    wait_for_ports(stick)


def flash_recovering(sticks: dict[str, Stick], stick: Stick) -> None:
    """Flash the stick; if that fails while the bench has a fault, recover the
    bench and flash once more.

    A probe that cannot be opened is such a fault (see test/README.md), and
    `make recover` fixes it, so it need not fail the job. A flash that fails
    with the bench healthy is a real failure and is raised at once, as is a
    second failure. Flashing twice is safe.
    """
    try:
        flash(stick)
    except (
        subprocess.CalledProcessError,
        subprocess.TimeoutExpired,
        BenchError,
    ) as error:
        found = faults(sticks)
        if not found:
            raise
        print(
            f"bench: flashing stick {stick.role} failed ({error}); "
            f"recovering the bench: {'; '.join(found)}",
            flush=True,
        )
        recover(sticks, seen=tuple(found))
        flash(stick)


def _flash_over_usb(stick: Stick) -> None:
    """Flash an RP2350 stick that has no probe, through BOOTSEL.

    scripts/remote-flash.sh drives the running image's bootloaderTrigger
    through a GDS on the stick's control port, then loads the UF2 with
    picotool. A stick already in BOOTSEL (a blank RP2350 boots into it) needs
    no GDS. One running an image without bootloaderTrigger needs a person to
    hold BOOTSEL while plugging it in, once.
    """
    image = _existing(uf2(stick))
    gui_port = _free_port()
    url = f"http://127.0.0.1:{gui_port}"
    command = [
        str(ROOT / "scripts" / "remote-flash.sh"),
        "--serial", stick.usb_serial,
        "--gds", url,
        "--uf2", str(image),
    ]  # fmt: skip
    if _in_bootsel(stick):
        _run(command, timeout_s=REMOTE_FLASH_S)
        return
    # The new image's dictionary also addresses the old image: bootloaderTrigger's
    # opcodes stay put as long as the topology keeps its base id.
    gui = ["--gui", "html", "--gui-port", str(gui_port)]
    with gds(wait_for_ports(stick).control, dictionary(stick), gui) as (process, _):
        _wait_until(lambda: _http_answers(url), f"{url} answered", process)
        _run(command, timeout_s=REMOTE_FLASH_S)


def _free_port() -> int:
    """A TCP port on localhost that nothing is listening on, for the web UI of
    the GDS remote-flash.sh drives: two flashes run at once, and macOS holds
    5000, the GDS default, for AirPlay."""
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as probe:
        probe.bind(("127.0.0.1", 0))
        return probe.getsockname()[1]


def _in_bootsel(stick: Stick) -> bool:
    found = subprocess.run(
        ["picotool", "info", "--ser", stick.usb_serial],
        capture_output=True,
        check=False,  # a non-zero exit is the answer: the stick is not in BOOTSEL
        timeout=30.0,
    )
    return found.returncode == 0


# ----------------------------------------------------------------------
# GDS
# ----------------------------------------------------------------------


@contextmanager
def gds(
    control_port: str, dictionary_path: Path, options: list[str]
) -> Iterator[tuple[subprocess.Popen, list[str]]]:
    """Run a GDS on a control port for the length of the block.

    Yields the process and the --zmq-transport arguments its clients must
    use. Each run gets its own ZMQ sockets, so it never joins a stray GDS.
    The GDS runs in its own process group so that stopping it also stops the
    children it starts.
    """
    # Unix socket paths are capped at about 104 bytes, too short for $TMPDIR on macOS.
    base = f"/tmp/grc-hil-{os.getpid()}"
    transport = ["--zmq-transport", f"ipc://{base}-in", f"ipc://{base}-out"]
    process = subprocess.Popen(
        [
            "fprime-gds",
            "--communication-selection", "uart",
            "--uart-device", control_port,
            "--uart-baud", str(CONTROL_BAUD),
            "--uart-skip-port-check",
            "--no-app",
            "--dictionary", str(_existing(dictionary_path)),
            # Without it the GDS looks for an F Prime project (a settings.ini).
            "--deployment", str(dictionary_path.parent),
            *transport,
            *options,
        ],
        start_new_session=True,
    )  # fmt: skip
    try:
        yield process, transport
    finally:
        _stop(process)


def _stop(process: subprocess.Popen) -> None:
    if process.poll() is not None:
        return
    os.killpg(process.pid, signal.SIGTERM)
    try:
        process.wait(timeout=10.0)
    except subprocess.TimeoutExpired:
        os.killpg(process.pid, signal.SIGKILL)
        process.wait(timeout=10.0)


def _wait_until(
    ready: Callable[[], bool], what: str, process: subprocess.Popen
) -> None:
    deadline = time.monotonic() + GDS_START_S
    while not ready():
        if process.poll() is not None:
            raise BenchError(f"the GDS exited with {process.returncode} before {what}")
        if time.monotonic() >= deadline:
            raise BenchError(
                f"the GDS did not start within {GDS_START_S:g}s: waited for {what}"
            )
        time.sleep(POLL_S)


def _bound_since(transport: list[str], started: float) -> bool:
    """Whether the GDS has bound both of its ZMQ sockets since it started."""
    paths = [Path(url.removeprefix("ipc://")) for url in transport[1:]]
    try:
        return all(path.stat().st_mtime >= started for path in paths)
    except FileNotFoundError:
        return False  # not bound yet; the caller polls until its deadline


def _http_answers(url: str) -> bool:
    try:
        with urllib.request.urlopen(url, timeout=1.0):
            return True
    except (urllib.error.URLError, OSError):
        return False  # server not up yet; the caller polls until its deadline


# pytest's exit code when stick one stays unreachable after its resets (see
# test/conftest.py). A USB controller reset can leave the GDS without a reader
# for the stick's port, which only a new GDS fixes, so run_tests starts one and
# runs the tests once more.
GDS_LOST_EXIT = 75
RUN_ATTEMPTS = 2


def run_tests(
    sticks: dict[str, Stick],
    bench_path: Path,
    near: str | None,
    pytest_args: list[str],
) -> int:
    """Run pytest against a GDS on stick one's control port; pytest's exit code.

    If pytest stops because stick one is unreachable, recover the bench and run
    again once, against a new GDS.
    """
    for attempt in range(RUN_ATTEMPTS):
        code = _run_tests_once(sticks, bench_path, near, pytest_args)
        if code != GDS_LOST_EXIT or attempt + 1 == RUN_ATTEMPTS:
            return code
        print(
            "bench: stick one answered no NO_OP; recovering the bench and "
            "running the tests again against a new GDS",
            flush=True,
        )
        recover(sticks, seen=("stick one answered no NO_OP",))
    raise AssertionError("unreachable: the last attempt returns above")


def _run_tests_once(
    sticks: dict[str, Stick],
    bench_path: Path,
    near: str | None,
    pytest_args: list[str],
) -> int:
    one = sticks["one"]
    options = ["--gui", "none", "--output-unframed-data", "unframed-data.log"]
    started = time.time()
    with gds(wait_for_ports(one).control, dictionary(one), options) as (
        process,
        transport,
    ):
        _wait_until(
            lambda: _bound_since(transport, started), "it bound its sockets", process
        )
        command = [
            "pytest",
            f"--bench={bench_path}",
            *([f"--near={near}"] if near is not None else []),
            f"--dictionary={dictionary(one)}",
            f"--deployment={dictionary(one).parent}",
            *transport,
            *pytest_args,
        ]
        return subprocess.run(command, cwd=ROOT, check=False).returncode


def run_gds(sticks: dict[str, Stick]) -> int:
    """Run an interactive GDS (web UI) on stick one until interrupted."""
    one = sticks["one"]
    with gds(wait_for_ports(one).control, dictionary(one), []) as (process, _):
        return process.wait()


# ----------------------------------------------------------------------
# Command line
# ----------------------------------------------------------------------


def _run(command: list[str], timeout_s: float | None) -> None:
    print("+", " ".join(command), flush=True)
    subprocess.run(command, check=True, timeout=timeout_s)


def _arguments(argv: list[str]) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument(
        "--bench",
        type=Path,
        default=Path(os.environ.get("BENCH", ROOT / "bench.toml")),
        help="bench file (default: $BENCH, else bench.toml)",
    )
    parser.add_argument(
        "--near",
        metavar="BUILD",
        help="make the stick with this CI build stick one (default: the bench file's roles)",
    )
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("build")
    install = commands.add_parser("install")
    install.add_argument(
        "source",
        type=Path,
        help="a directory of <name>-rust.elf, <name>-rust.uf2 and dictionary.json files",
    )
    commands.add_parser("gds")
    commands.add_parser("recover")
    for name in ("flash", "elf", "probe-args"):
        commands.add_parser(name).add_argument("role", choices=ROLES)
    port = commands.add_parser("port")
    port.add_argument("role", choices=ROLES)
    port.add_argument("interface", choices=("control", "data"))
    commands.add_parser("test").add_argument("pytest_args", nargs=argparse.REMAINDER)
    return parser.parse_args(argv)


def _stick_named(sticks: dict[str, Stick], role: str) -> Stick:
    if role not in sticks:
        raise BenchError(f"the bench has no stick {role}")
    return sticks[role]


def main(argv: list[str]) -> int:
    args = _arguments(argv)
    sticks = load(args.bench, args.near)
    match args.command:
        case "build":
            build_images(sticks)
        case "install":
            install_images(sticks, args.source)
        case "recover":
            recover(sticks)
        case "flash":
            flash_recovering(sticks, _stick_named(sticks, args.role))
        case "test":
            extra = (
                args.pytest_args[1:]
                if args.pytest_args[:1] == ["--"]
                else args.pytest_args
            )
            return run_tests(sticks, args.bench.resolve(), args.near, extra)
        case "gds":
            return run_gds(sticks)
        case "port":
            ports = wait_for_ports(_stick_named(sticks, args.role))
            print(ports.control if args.interface == "control" else ports.data)
        case "elf":
            print(_existing(elf(_stick_named(sticks, args.role))))
        case "probe-args":
            print(" ".join(probe_args(_stick_named(sticks, args.role))))
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except (
        BenchError,
        subprocess.CalledProcessError,
        subprocess.TimeoutExpired,
    ) as error:
        print(f"bench: {error}", file=sys.stderr)
        sys.exit(1)
