#!/usr/bin/env python3
"""Signs the staged release firmware and puts the production-keyed bootloaders
in place.

Requires `GRC_SIGNING_KEY_<BOARD>` in the environment for every board in
`crates/boards.toml` and fails closed if any key is missing, so tagged releases
never silently ship dev-keyed images. For each board:

1. Derives the 32-byte Ed25519 public key and asserts it matches the committed
   `keys/prod/<board>.pub`, the key the release's bootloader was built for.
2. Signs `<dir>/<release_name>-rust.bin` into `<release_name>-rust.dfu.bin`
   and verifies the signature.
3. Moves `<dir>/prod/<release_name>-bootloader.elf` and `-factory.*` (built by
   Nix from `keys/prod/<board>.pub`, see scripts/stage-rust-firmware.py) over
   the dev-keyed files of the same names.
4. Removes `<release_name>-rust-dev.dfu.bin` so production releases do not mix
   dev-signed and production-signed DFU images.

The script builds nothing and uses only the Python standard library. Each
seed is taken out of the environment at start and handed only to the
`sign-firmware.py` call that needs it, so no other process ever sees one.
Run it with a plain `python3`, not inside `nix develop`, whose shell hook
installs packages.

    scripts/sign-release-assets.py <release-assets-dir>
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
SIGNER = ROOT / "scripts" / "sign-firmware.py"


def _signer(*args: str, key: tuple[str, str] | None = None) -> None:
    """Runs sign-firmware.py with an environment that holds `key` and nothing else."""
    env = dict([key]) if key else {}
    subprocess.run([sys.executable, str(SIGNER), *args], check=True, cwd=ROOT, env=env)


def sign_board(board: str, info: dict, assets: Path, key: tuple[str, str]) -> None:
    name = info["release_name"]
    app_bin = assets / f"{name}-rust.bin"
    dfu_out = assets / f"{name}-rust.dfu.bin"
    committed = ROOT / "keys" / "prod" / f"{board}.pub"
    prod_files = [f"{name}-bootloader.elf", f"{name}-factory.bin"]
    if "uf2_family" in info:
        prod_files.append(f"{name}-factory.uf2")
    missing = [f for f in prod_files if not (assets / "prod" / f).is_file()]
    if missing:
        raise SystemExit(f"no production-keyed {', '.join(missing)} in {assets}/prod")

    with tempfile.TemporaryDirectory(prefix=f"grc-prod-{board}-") as tmp:
        pub_path = Path(tmp) / f"{board}.pub"
        _signer("pubkey", "--key-env", key[0], str(pub_path), key=key)
        if not committed.is_file() or committed.read_bytes() != pub_path.read_bytes():
            raise SystemExit(
                f"{key[0]} does not match committed {committed.relative_to(ROOT)}"
            )

    _signer("sign", "--key-env", key[0], str(app_bin), str(dfu_out), key=key)
    _signer("verify", "--pubkey", str(committed), str(dfu_out))

    for file in prod_files:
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
        sign_board(board, info, assets, keys[board])
    (assets / "prod").rmdir()
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
