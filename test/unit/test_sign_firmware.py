"""Unit tests for Ed25519 firmware signing and combined factory image builders."""

from __future__ import annotations

import importlib.util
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
