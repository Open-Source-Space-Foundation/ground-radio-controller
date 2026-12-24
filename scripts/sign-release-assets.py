#!/usr/bin/env python3
"""Signs the staged release firmware and puts the production-keyed bootloaders
in place.

Requires `GRC_SIGNING_KEY_<BOARD>` in the environment for every board in
`crates/boards.toml` and fails closed if any key is missing, so tagged releases
never silently ship dev-keyed images. It first checks every board, and changes
nothing unless all pass:

1. The seed's Ed25519 public key matches the committed `keys/prod/<board>.pub`.
2. `<dir>/prod/<release_name>-bootloader.elf` and `-factory.*` (built by Nix,
   see scripts/stage-rust-firmware.py) each hold that public key and not
   `keys/dev/<board>.pub`.

Then, for each board, it signs `<dir>/<release_name>-rust.bin` into
`<release_name>-rust.dfu.bin`, verifies the signature, moves the `prod/` files
over the dev-keyed files of the same names, and removes
`<release_name>-rust-dev.dfu.bin`, so a release never mixes dev-signed and
production-signed images.

The script builds nothing and uses only the Python standard library. Each
seed is taken out of the environment at start and handed only to the
`sign-firmware.py` call that needs it, so no other process ever sees one. Run
it as `python3 -I -S`, not inside `nix develop`, whose shell hook installs
packages.

    python3 -I -S scripts/sign-release-assets.py <release-assets-dir>
"""

from __future__ import annotations

import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

import tomllib

ROOT = Path(__file__).resolve().parent.parent
SIGNER = Path(__file__).resolve().parent / "sign-firmware.py"


def _signer(*args: str, key: tuple[str, str] | None = None) -> None:
    """Runs sign-firmware.py isolated, with an environment that holds `key` and nothing else."""
    env = dict([key]) if key else {}
    subprocess.run(
        [sys.executable, "-I", "-S", str(SIGNER), *args], check=True, cwd=ROOT, env=env
    )


def _prod_files(info: dict) -> list[str]:
    name = info["release_name"]
    files = [f"{name}-bootloader.elf", f"{name}-factory.bin"]
    if "uf2_family" in info:
        files.append(f"{name}-factory.uf2")
    return files


def check_board(board: str, info: dict, assets: Path, key: tuple[str, str]) -> None:
    """Fails unless the seed, the committed prod key and the prod files agree."""
    prod_pub = ROOT / "keys" / "prod" / f"{board}.pub"
    dev_pub = (ROOT / "keys" / "dev" / f"{board}.pub").read_bytes()
    with tempfile.TemporaryDirectory(prefix=f"grc-prod-{board}-") as tmp:
        derived = Path(tmp) / f"{board}.pub"
        _signer("pubkey", "--key-env", key[0], str(derived), key=key)
        if not prod_pub.is_file() or prod_pub.read_bytes() != derived.read_bytes():
            raise SystemExit(
                f"{key[0]} does not match committed {prod_pub.relative_to(ROOT)}"
            )
    for file in _prod_files(info):
        path = assets / "prod" / file
        if not path.is_file():
            raise SystemExit(f"no production-keyed {file} in {assets}/prod")
        data = path.read_bytes()
        if prod_pub.read_bytes() not in data or dev_pub in data:
            raise SystemExit(f"{path} does not hold only the production key of {board}")


def sign_board(board: str, info: dict, assets: Path, key: tuple[str, str]) -> None:
    name = info["release_name"]
    dfu_out = assets / f"{name}-rust.dfu.bin"
    _signer(
        "sign",
        "--key-env",
        key[0],
        str(assets / f"{name}-rust.bin"),
        str(dfu_out),
        key=key,
    )
    _signer(
        "verify", "--pubkey", str(ROOT / "keys" / "prod" / f"{board}.pub"), str(dfu_out)
    )
    for file in _prod_files(info):
        shutil.move(assets / "prod" / file, assets / file)
    (assets / f"{name}-rust-dev.dfu.bin").unlink(missing_ok=True)
    print(f"signed production release assets for {board} ({name})", flush=True)


def main(argv: list[str]) -> int:
    if len(argv) != 1:
        print(f"usage: {sys.argv[0]} <release-assets-dir>", file=sys.stderr)
        return 2
    assets = Path(argv[0])
    with (ROOT / "crates" / "boards.toml").open("rb") as file:
        boards = tomllib.load(file)
    keys = {
        board: (var, os.environ.pop(var, ""))
        for board in boards
        for var in [f"GRC_SIGNING_KEY_{board.upper()}"]
    }
    missing = [var for var, seed in keys.values() if not seed]
    if missing:
        raise SystemExit(
            "refusing to cut release without production signing keys: "
            + ", ".join(missing)
        )
    for board, info in boards.items():
        check_board(board, info, assets, keys[board])
    for board, info in boards.items():
        sign_board(board, info, assets, keys[board])
    (assets / "prod").rmdir()
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
