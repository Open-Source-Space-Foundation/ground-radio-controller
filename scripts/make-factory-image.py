#!/usr/bin/env python3
"""Builds a combined factory flash image (bootloader + erased state + active app).

Flashing this image once at `flash_base` provisions the bootloader, leaves the
`BOOTLOADER_STATE` partition erased (`0xFF`, `State::Boot`), and places the
application at `active_offset`.

    scripts/make-factory-image.py <bootloader.bin> <app.bin> <factory.bin> \
        [--state-offset 0x1c000] [--active-offset 0x20000] [--active-size 0x80000]
"""

from __future__ import annotations

import argparse
import sys
from pathlib import Path


def build_factory(
    bootloader: bytes,
    app: bytes,
    state_offset: int,
    active_offset: int,
    active_size: int,
) -> bytes:
    if len(bootloader) > state_offset:
        raise ValueError(
            f"bootloader ({len(bootloader)} bytes) exceeds bootloader slot ({state_offset} bytes)"
        )
    if len(app) > active_size:
        raise ValueError(
            f"application ({len(app)} bytes) exceeds active slot ({active_size} bytes)"
        )
    if active_offset < state_offset:
        raise ValueError("active_offset must be >= state_offset")
    out = bytearray(b"\xff" * (active_offset + len(app)))
    out[: len(bootloader)] = bootloader
    out[active_offset : active_offset + len(app)] = app
    return bytes(out)


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bootloader", help="raw bootloader .bin")
    parser.add_argument("app", help="raw application .bin")
    parser.add_argument("output", help="combined factory .bin")
    parser.add_argument(
        "--state-offset",
        type=lambda s: int(s, 0),
        default=0x1C000,
        help="byte offset of BOOTLOADER_STATE (default 0x1c000)",
    )
    parser.add_argument(
        "--active-offset",
        type=lambda s: int(s, 0),
        default=0x20000,
        help="byte offset of ACTIVE slot (default 0x20000)",
    )
    parser.add_argument(
        "--active-size",
        type=lambda s: int(s, 0),
        default=0x80000,
        help="maximum size of ACTIVE slot (default 0x80000)",
    )
    args = parser.parse_args(argv)
    combined = build_factory(
        Path(args.bootloader).read_bytes(),
        Path(args.app).read_bytes(),
        args.state_offset,
        args.active_offset,
        args.active_size,
    )
    out = Path(args.output)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_bytes(combined)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
