"""Unit tests for Ed25519 firmware signing and combined factory image builders."""

from __future__ import annotations

import importlib.util
import struct
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parent.parent.parent


def _load_script(name: str):
    path = ROOT / "scripts" / name
    spec = importlib.util.spec_from_file_location(path.stem.replace("-", "_"), path)
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


@pytest.fixture(autouse=True)
def reset_sticks_between_tests():
    """Overrides the conftest fixture of the same name: no stick is used."""
    yield


def test_sign_matches_rust_salty_vector(tmp_path):
    """Matches the exact 64-byte signature verified by `embassy-boot` + `salty`
    in `crates/grc-bootloader/src/lib.rs`."""
    sf = _load_script("sign-firmware.py")
    in_bin = tmp_path / "fw.bin"
    out_bin = tmp_path / "fw.dfu.bin"
    in_bin.write_bytes(bytes([0x22] * 256))

    assert sf.main(["sign", "--dev", "v2", str(in_bin), str(out_bin)]) == 0
    signed = out_bin.read_bytes()
    assert len(signed) == 256 + 64
    expected_sig = bytes(
        [
            0xC2, 0x6D, 0x5B, 0xDE, 0x0A, 0xF8, 0x2D, 0xC9,
            0x3B, 0xA8, 0x19, 0x66, 0x60, 0xCB, 0x22, 0xA0,
            0xBD, 0xA1, 0x4F, 0x6A, 0x03, 0xC4, 0x06, 0xDC,
            0xB5, 0x67, 0x6A, 0x61, 0xED, 0x76, 0x2F, 0x52,
            0x24, 0xA5, 0x5A, 0x74, 0x99, 0xB8, 0xEE, 0x87,
            0x92, 0x78, 0x6A, 0xB1, 0x16, 0xE2, 0xD4, 0x75,
            0x94, 0x79, 0xB4, 0x6B, 0x65, 0x33, 0xEC, 0xD6,
            0x70, 0x65, 0xC9, 0xAF, 0xFA, 0xCB, 0x43, 0x08,
        ]
    )  # fmt: skip
    assert signed[256:] == expected_sig
    assert (
        sf.main(["verify", "--pubkey", str(ROOT / "keys/dev/v2.pub"), str(out_bin)])
        == 0
    )


def test_sign_pads_payload_and_rejects_tamper_or_wrong_board(tmp_path):
    sf = _load_script("sign-firmware.py")
    in_bin = tmp_path / "unaligned.bin"
    out_bin = tmp_path / "unaligned.dfu.bin"
    in_bin.write_bytes(b"hello")

    assert sf.main(["sign", "--dev", "v3", str(in_bin), str(out_bin)]) == 0
    signed = bytearray(out_bin.read_bytes())
    assert len(signed) == 16 + 64
    assert signed[5:16] == b"\xff" * 11
    assert (
        sf.main(["verify", "--pubkey", str(ROOT / "keys/dev/v3.pub"), str(out_bin)])
        == 0
    )
    assert (
        sf.main(["verify", "--pubkey", str(ROOT / "keys/dev/v2.pub"), str(out_bin)])
        == 1
    )

    signed[0] ^= 0x01
    tampered = tmp_path / "tampered.dfu.bin"
    tampered.write_bytes(bytes(signed))
    assert (
        sf.main(["verify", "--pubkey", str(ROOT / "keys/dev/v3.pub"), str(tampered)])
        == 1
    )


def test_make_factory_image_places_bootloader_state_and_app(tmp_path):
    mf = _load_script("make-factory-image.py")
    bl = tmp_path / "bl.bin"
    app = tmp_path / "app.bin"
    out = tmp_path / "factory.bin"
    bl.write_bytes(b"\xaa" * 16)
    app.write_bytes(b"\x55" * 32)

    assert (
        mf.main(
            [
                str(bl),
                str(app),
                str(out),
                "--state-offset",
                "0x100",
                "--active-offset",
                "0x200",
                "--active-size",
                "0x400",
            ]
        )
        == 0
    )
    data = out.read_bytes()
    assert len(data) == 0x200 + 32
    assert data[:16] == b"\xaa" * 16
    assert data[0x100:0x200] == b"\xff" * 0x100
    assert data[0x200:] == b"\x55" * 32


def test_sign_release_assets_fails_closed_when_keys_missing(tmp_path, monkeypatch):
    sra = _load_script("sign-release-assets.py")
    for board in ("V1", "V2", "V3", "V5E"):
        monkeypatch.delenv(f"GRC_SIGNING_KEY_{board}", raising=False)

    with pytest.raises(SystemExit, match="GRC_SIGNING_KEY_V2"):
        sra.main([str(tmp_path)])


# Logs the environment each signer child got, then runs the real signer.
# Python adds LC_CTYPE when the locale is C (PEP 538), and macOS adds
# __CF_USER_TEXT_ENCODING at process startup.
SPY = """import json, os, runpy, sys
with open(os.path.join(os.path.dirname(__file__), "envs.jsonl"), "a") as log:
    log.write(
        json.dumps(sorted(set(os.environ) - {{"LC_CTYPE", "__CF_USER_TEXT_ENCODING"}}))
        + "\\n"
    )
sys.argv = [{signer!r}] + sys.argv[1:]
runpy.run_path({signer!r}, run_name="__main__")
"""


def _make_uf2(payload: bytes, base_addr: int = 0x10000000) -> bytes:
    """Packs raw bytes into 256-byte UF2 blocks."""
    chunks = [payload[i : i + 256] for i in range(0, max(len(payload), 1), 256)]
    out = bytearray()
    for idx, chunk in enumerate(chunks):
        header = struct.pack(
            "<8I",
            0x0A324655,
            0x9E5D5157,
            0x2000,
            base_addr + idx * 256,
            len(chunk),
            idx,
            len(chunks),
            0xE48BFF59,
        )
        out += header + chunk + bytes(476 - len(chunk)) + struct.pack("<I", 0x0AB16F30)
    return bytes(out)


@pytest.fixture
def release(tmp_path, monkeypatch):
    """A repo tree with throwaway keys for a UF2 board (v2) and a non-UF2 one
    (v3), their staged assets, and the release signer pointed at both."""
    sf = _load_script("sign-firmware.py")
    sra = _load_script("sign-release-assets.py")
    root, assets = tmp_path / "repo", tmp_path / "assets"
    (root / "crates").mkdir(parents=True)
    (root / "crates" / "boards.toml").write_text(
        '[v2]\nrelease_name = "s2"\nuf2_family = "rp2350-arm-s"\n'
        '[v3]\nrelease_name = "s3"\n'
    )
    (assets / "prod").mkdir(parents=True)
    keys = {}
    for board, name in (("v2", "s2"), ("v3", "s3")):
        seed, dev_seed = bytes([len(board)] * 32), sf.dev_seed(board)
        keys[board] = sf.public_key_from_seed(seed)
        for tier, s in (("prod", seed), ("dev", dev_seed)):
            (root / "keys" / tier).mkdir(parents=True, exist_ok=True)
            (root / "keys" / tier / f"{board}.pub").write_bytes(
                sf.public_key_from_seed(s)
            )
        monkeypatch.setenv(f"GRC_SIGNING_KEY_{board.upper()}", seed.hex())
        (assets / f"{name}-rust.bin").write_bytes(b"\x42" * 100)
        (assets / f"{name}-rust-dev.dfu.bin").write_bytes(b"dev")
        dev_key = sf.public_key_from_seed(dev_seed)
        for file in (f"{name}-bootloader.elf", f"{name}-factory.bin"):
            (assets / file).write_bytes(b"dev" + dev_key)
            (assets / "prod" / file).write_bytes(b"prod" + keys[board])
        if board == "v2":
            (assets / f"{name}-factory.uf2").write_bytes(_make_uf2(b"dev" + dev_key))
            (assets / "prod" / f"{name}-factory.uf2").write_bytes(
                _make_uf2(b"prod" + keys[board])
            )
    spy = root / "spy.py"
    spy.write_text(SPY.format(signer=str(ROOT / "scripts" / "sign-firmware.py")))
    monkeypatch.setattr(sra, "ROOT", root)
    monkeypatch.setattr(sra, "SIGNER", spy)
    return sra, root, assets, keys


def test_sign_release_assets_signs_and_ships_prod_files(release):
    sra, _, assets, keys = release
    assert sra.main([str(assets)]) == 0

    assert not (assets / "prod").exists()
    assert not list(assets.glob("*-rust-dev.dfu.bin"))
    assert (assets / "s2-factory.uf2").read_bytes() == _make_uf2(b"prod" + keys["v2"])
    assert (assets / "s3-bootloader.elf").read_bytes() == b"prod" + keys["v3"]
    assert (assets / "s3-rust.dfu.bin").read_bytes()[:100] == b"\x42" * 100
    assert not any(var.startswith("GRC_SIGNING_KEY_") for var in sra.os.environ)


def test_sign_release_assets_gives_each_child_only_its_own_seed(release):
    sra, root, assets, _ = release
    sra.main([str(assets)])

    envs = (root / "envs.jsonl").read_text().splitlines()
    assert envs == [
        '["GRC_SIGNING_KEY_V2"]',
        '["GRC_SIGNING_KEY_V3"]',
        '["GRC_SIGNING_KEY_V2"]',
        "[]",
        '["GRC_SIGNING_KEY_V3"]',
        "[]",
    ]


def test_sign_release_assets_refuses_seed_not_matching_committed_key(
    release, monkeypatch
):
    sra, _, assets, _ = release
    monkeypatch.setenv("GRC_SIGNING_KEY_V3", bytes([9] * 32).hex())

    with pytest.raises(SystemExit, match="GRC_SIGNING_KEY_V3 does not match"):
        sra.main([str(assets)])
    assert not (assets / "s2-rust.dfu.bin").exists()


def test_sign_release_assets_refuses_dev_keyed_prod_file(release):
    sra, root, assets, keys = release
    dev = (root / "keys" / "dev" / "v3.pub").read_bytes()
    (assets / "prod" / "s3-factory.bin").write_bytes(keys["v3"] + dev)

    with pytest.raises(SystemExit, match="s3-factory.bin does not hold only"):
        sra.main([str(assets)])
    assert not (assets / "s2-rust.dfu.bin").exists()


def test_sign_release_assets_refuses_missing_prod_file(release):
    sra, _, assets, _ = release
    (assets / "prod" / "s2-factory.uf2").unlink()

    with pytest.raises(SystemExit, match="no production-keyed s2-factory.uf2"):
        sra.main([str(assets)])


def test_sign_release_assets_accepts_prod_key_spanning_uf2_block_boundary(release):
    sra, _, assets, keys = release
    uf2 = _make_uf2(b"\x00" * 240 + keys["v2"])
    assert keys["v2"] not in uf2
    (assets / "prod" / "s2-factory.uf2").write_bytes(uf2)

    assert sra.main([str(assets)]) == 0


def test_sign_release_assets_refuses_dev_key_spanning_uf2_block_boundary(release):
    sra, root, assets, keys = release
    dev = (root / "keys" / "dev" / "v2.pub").read_bytes()
    uf2 = _make_uf2(keys["v2"] + b"\x00" * 208 + dev)
    assert dev not in uf2
    (assets / "prod" / "s2-factory.uf2").write_bytes(uf2)

    with pytest.raises(SystemExit, match="s2-factory.uf2 does not hold only"):
        sra.main([str(assets)])
    assert not (assets / "s2-rust.dfu.bin").exists()
