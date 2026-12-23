#!/usr/bin/env python3
"""Signs staged release firmware and rebuilds production-keyed bootloaders.

Requires `GRC_SIGNING_KEY_<BOARD>` in the environment for every board in
`crates/boards.toml` and fails closed if any key is missing, so tagged releases
never silently ship dev-keyed images. For each board:

1. Derives the 32-byte Ed25519 public key (and asserts it matches
   `keys/prod/<board>.pub` when that file exists).
2. Signs `<dir>/<release_name>-rust.bin` into `<release_name>-rust.dfu.bin`
   and verifies the signature.
3. Rebuilds the board's bootloader with `GRC_BOOT_PUBKEY` pointing at the
   production public key, updates `<release_name>-bootloader.elf`, and rebuilds
   `<release_name>-factory.bin` (and `<release_name>-factory.uf2` on RP2350).
4. Removes `<release_name>-rust-dev.dfu.bin` so production releases do not mix
   dev-signed and production-signed DFU images.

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
TARGET = "thumbv8m.main-none-eabihf"
LINK_FLAGS = "-C linker=flip-link -C link-arg=--nmagic -C link-arg=-Tlink.x -C link-arg=-Tdefmt.x"


def _run(cmd: list[str], *, env: dict[str, str] | None = None) -> None:
    subprocess.run(cmd, check=True, cwd=ROOT, env=env)


def sign_board(board: str, info: dict, assets: Path, key_var: str) -> None:
    name = info["release_name"]
    app_bin = assets / f"{name}-rust.bin"
    dfu_out = assets / f"{name}-rust.dfu.bin"
    dev_dfu = assets / f"{name}-rust-dev.dfu.bin"

    with tempfile.TemporaryDirectory(prefix=f"grc-prod-{board}-") as tmp:
        tmp_dir = Path(tmp)
        pub_path = tmp_dir / f"{board}.pub"
        _run(
            [
                sys.executable,
                str(ROOT / "scripts/sign-firmware.py"),
                "pubkey",
                "--key-env",
                key_var,
                str(pub_path),
            ]
        )

        committed = ROOT / "keys" / "prod" / f"{board}.pub"
        if committed.is_file() and committed.read_bytes() != pub_path.read_bytes():
            raise SystemExit(
                f"{key_var} does not match committed {committed.relative_to(ROOT)}"
            )

        _run(
            [
                sys.executable,
                str(ROOT / "scripts/sign-firmware.py"),
                "sign",
                "--key-env",
                key_var,
                str(app_bin),
                str(dfu_out),
            ]
        )
        _run(
            [
                sys.executable,
                str(ROOT / "scripts/sign-firmware.py"),
                "verify",
                "--pubkey",
                str(pub_path),
                str(dfu_out),
            ]
        )

        # Rebuild the bootloader with the production public key so factory
        # images accept production-signed DFU updates.
        bl_crate = info["bootloader_crate"]
        cargo_cmd = [
            "cargo",
            "build",
            "--release",
            "--locked",
            "-p",
            bl_crate,
            "--target",
            TARGET,
        ]
        if "bootloader_features" in info:
            cargo_cmd += [
                "--no-default-features",
                "--features",
                info["bootloader_features"],
            ]
        env = os.environ.copy()
        env["GRC_BOOT_PUBKEY"] = str(pub_path)
        env["CARGO_TARGET_THUMBV8M_MAIN_NONE_EABIHF_RUSTFLAGS"] = (
            f"{LINK_FLAGS} --remap-path-prefix={ROOT}=/src"
        )
        _run(cargo_cmd, env=env)

        bl_elf = ROOT / "target" / TARGET / "release" / bl_crate
        bl_bin = tmp_dir / "bootloader.bin"
        _run(["arm-none-eabi-objcopy", "-O", "binary", str(bl_elf), str(bl_bin)])
        shutil.copyfile(bl_elf, assets / f"{name}-bootloader.elf")

        factory_bin = assets / f"{name}-factory.bin"
        _run(
            [
                sys.executable,
                str(ROOT / "scripts/make-factory-image.py"),
                str(bl_bin),
                str(app_bin),
                str(factory_bin),
                "--active-offset",
                info["active_offset"],
            ]
        )
        if "uf2_family" in info:
            _run(
                [
                    "picotool",
                    "uf2",
                    "convert",
                    str(factory_bin),
                    "-t",
                    "bin",
                    str(assets / f"{name}-factory.uf2"),
                    "-o",
                    info["flash_base"],
                    "--family",
                    info["uf2_family"],
                ]
            )
        if dev_dfu.exists():
            dev_dfu.unlink()
        print(f"signed production release assets for {board} ({name})", flush=True)


def main(argv: list[str]) -> int:
    if len(argv) != 1:
        print(f"usage: {sys.argv[0]} <release-assets-dir>", file=sys.stderr)
        return 2
    assets = Path(argv[0])
    with (ROOT / "crates" / "boards.toml").open("rb") as file:
        boards = tomllib.load(file)
    missing = [
        f"GRC_SIGNING_KEY_{board.upper()}"
        for board in boards
        if not os.environ.get(f"GRC_SIGNING_KEY_{board.upper()}")
    ]
    if missing:
        raise SystemExit(
            "refusing to cut release without production signing keys: "
            + ", ".join(missing)
        )
    for board, info in boards.items():
        sign_board(board, info, assets, f"GRC_SIGNING_KEY_{board.upper()}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
