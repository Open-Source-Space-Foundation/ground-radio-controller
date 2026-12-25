#!/usr/bin/env python3
"""Builds the Rust firmware of every stick, or of the boards named, with Nix
and copies it into a directory under the names a release carries:
`<name>-rust.elf`, `<name>-rust.bin`, `<name>-rust-dev.dfu.bin`,
`<name>-bootloader.elf`, `<name>-factory.bin`, `<name>-factory.uf2` (RP2350),
and one `dictionary.json`. Those bootloaders and factory images take
dev-signed DFU images; `prod/` holds the same three files built for
`keys/prod/<board>.pub`, which the release ships in their place. CI builds it
once, and the bench, the reproducibility check and the release all use these
files.

    scripts/stage-rust-firmware.py <directory> [board ...]
"""

import shutil
import subprocess
import sys
from pathlib import Path

import tomllib

ROOT = Path(__file__).resolve().parent.parent


def nix_build(package: str) -> Path:
    command = ["nix", "build", f".#{package}", "--no-link", "--print-out-paths"]
    return Path(
        subprocess.run(
            command, check=True, stdout=subprocess.PIPE, text=True, cwd=ROOT
        ).stdout.strip()
    )


def stage(boards: dict[str, dict], target: Path) -> None:
    prod = target / "prod"
    prod.mkdir(parents=True, exist_ok=True)
    for board, info in boards.items():
        out = nix_build(f"firmware-{board}")
        release = nix_build(f"release-{board}")
        name, crate = info["release_name"], info["crate"]
        # Store files are read-only, so each copy is written over a fresh file.
        shutil.copyfile(out / f"{crate}.elf", target / f"{name}-rust.elf")
        shutil.copyfile(out / f"{crate}.bin", target / f"{name}-rust.bin")
        shutil.copyfile(out / f"{crate}.dfu.bin", target / f"{name}-rust-dev.dfu.bin")
        shutil.copyfile(out / "bootloader.elf", target / f"{name}-bootloader.elf")
        shutil.copyfile(out / "factory.bin", target / f"{name}-factory.bin")
        if "uf2_family" in info:
            shutil.copyfile(out / "factory.uf2", target / f"{name}-factory.uf2")
        shutil.copyfile(release / "bootloader.elf", prod / f"{name}-bootloader.elf")
        shutil.copyfile(release / "factory.bin", prod / f"{name}-factory.bin")
        if "uf2_family" in info:
            shutil.copyfile(release / "factory.uf2", prod / f"{name}-factory.uf2")
        # The same for every board.
        shutil.copyfile(out / "dictionary.json", target / "dictionary.json")


def main(argv: list[str]) -> int:
    if not argv:
        print(f"usage: {sys.argv[0]} <directory> [board ...]", file=sys.stderr)
        return 2
    with (ROOT / "crates" / "boards.toml").open("rb") as file:
        boards = tomllib.load(file)
    wanted = argv[1:] or list(boards)
    unknown = [board for board in wanted if board not in boards]
    if unknown:
        print(f"no such board {unknown}; boards are {list(boards)}", file=sys.stderr)
        return 2
    stage({board: boards[board] for board in wanted}, Path(argv[0]))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
