#!/usr/bin/env python3
"""Ed25519 firmware signer and verifier for GRC embassy-boot USB DFU images.

embassy-boot's `verify_and_mark_updated` (with `ed25519-salty` or
`ed25519-dalek`) computes SHA-512 over the firmware bytes and verifies an
RFC 8032 Ed25519 signature over that 64-byte digest. `embassy-usb-dfu` expects
the 64-byte signature concatenated directly to the end of the firmware binary.

Uses only the Python standard library (deterministic RFC 8032 Ed25519) so it
works identically inside the Nix sandbox, locally, and in GitHub Actions.

Usage:
    scripts/sign-firmware.py sign --dev v2 in.bin out.dfu.bin
    scripts/sign-firmware.py sign --key-env GRC_SIGNING_KEY_V2 in.bin out.dfu.bin
    scripts/sign-firmware.py verify --pubkey keys/dev/v2.pub out.dfu.bin
    scripts/sign-firmware.py pubkey --dev v2 keys/dev/v2.pub
    scripts/sign-firmware.py keygen
"""

from __future__ import annotations

import argparse
import hashlib
import os
import secrets
import sys
from pathlib import Path

# RFC 8032 Ed25519 curve parameters.
_Q = 2**255 - 19
_L = 2**252 + 27742317777372353535851937790883648493
_D = (-121665 * pow(121666, _Q - 2, _Q)) % _Q
_I = pow(2, (_Q - 1) // 4, _Q)

# Align firmware payload to 16 bytes (STM32U5 WRITE_SIZE) with erased-flash fill.
_ALIGN = 16
_SIGNATURE_LEN = 64
_KEY_LEN = 32


def _sha512(data: bytes) -> bytes:
    return hashlib.sha512(data).digest()


def _xrecover(y: int) -> int:
    xx = (y * y - 1) * pow(_D * y * y + 1, _Q - 2, _Q) % _Q
    x = pow(xx, (_Q + 3) // 8, _Q)
    if (x * x - xx) % _Q != 0:
        x = (x * _I) % _Q
    if x % 2 != 0:
        x = _Q - x
    return x


_BY = (4 * pow(5, _Q - 2, _Q)) % _Q
_BX = _xrecover(_BY)
_B = (_BX % _Q, _BY % _Q, 1, (_BX * _BY) % _Q)
_NEUTRAL = (0, 1, 1, 0)


def _point_add(
    p: tuple[int, int, int, int], q: tuple[int, int, int, int]
) -> tuple[int, int, int, int]:
    x1, y1, z1, t1 = p
    x2, y2, z2, t2 = q
    a = ((y1 - x1) * (y2 - x2)) % _Q
    b = ((y1 + x1) * (y2 + x2)) % _Q
    c = (2 * _D * t1 * t2) % _Q
    d = (2 * z1 * z2) % _Q
    e = (b - a) % _Q
    f = (d - c) % _Q
    g = (d + c) % _Q
    h = (b + a) % _Q
    return (
        (e * f) % _Q,
        (g * h) % _Q,
        (f * g) % _Q,
        (e * h) % _Q,
    )


def _scalar_mul(p: tuple[int, int, int, int], n: int) -> tuple[int, int, int, int]:
    acc = _NEUTRAL
    cur = p
    while n > 0:
        if n & 1:
            acc = _point_add(acc, cur)
        cur = _point_add(cur, cur)
        n >>= 1
    return acc


def _point_encode(p: tuple[int, int, int, int]) -> bytes:
    x, y, z, _ = p
    zi = pow(z, _Q - 2, _Q)
    x = (x * zi) % _Q
    y = (y * zi) % _Q
    encoded = y | ((x & 1) << 255)
    return encoded.to_bytes(32, "little")


def _point_decode(data: bytes) -> tuple[int, int, int, int] | None:
    if len(data) != 32:
        return None
    y = int.from_bytes(data, "little")
    sign = y >> 255
    y &= (1 << 255) - 1
    if y >= _Q:
        return None
    x = _xrecover(y)
    if (x * x * (_D * y * y + 1) - (y * y - 1)) % _Q != 0:
        return None
    if x == 0 and sign:
        return None
    if (x & 1) != sign:
        x = _Q - x
    return (x, y, 1, (x * y) % _Q)


def _clamp(seed: bytes) -> tuple[int, bytes]:
    digest = _sha512(seed)
    a = int.from_bytes(digest[:32], "little")
    a &= (1 << 254) - 8
    a |= 1 << 254
    return a, digest[32:]


def public_key_from_seed(seed: bytes) -> bytes:
    if len(seed) != _KEY_LEN:
        raise ValueError(f"seed must be {_KEY_LEN} bytes, got {len(seed)}")
    a, _ = _clamp(seed)
    return _point_encode(_scalar_mul(_B, a))


def ed25519_sign(seed: bytes, message: bytes) -> bytes:
    a, prefix = _clamp(seed)
    pub = _point_encode(_scalar_mul(_B, a))
    r = int.from_bytes(_sha512(prefix + message), "little") % _L
    r_enc = _point_encode(_scalar_mul(_B, r))
    k = int.from_bytes(_sha512(r_enc + pub + message), "little") % _L
    s = (r + k * a) % _L
    return r_enc + s.to_bytes(32, "little")


def ed25519_verify(pubkey: bytes, message: bytes, signature: bytes) -> bool:
    if len(pubkey) != _KEY_LEN or len(signature) != _SIGNATURE_LEN:
        return False
    a_pt = _point_decode(pubkey)
    r_pt = _point_decode(signature[:32])
    s = int.from_bytes(signature[32:], "little")
    if a_pt is None or r_pt is None or s >= _L:
        return False
    k = int.from_bytes(_sha512(signature[:32] + pubkey + message), "little") % _L
    lhs = _scalar_mul(_B, s)
    rhs = _point_add(r_pt, _scalar_mul(a_pt, k))
    return _point_encode(lhs) == _point_encode(rhs)


def dev_seed(board: str) -> bytes:
    """Deterministic non-production signing seed for local, PR, and HIL builds."""
    return hashlib.sha256(f"grc-dev-signing-key:{board}".encode()).digest()


def _parse_seed(raw: bytes) -> bytes:
    stripped = raw.strip()
    if len(raw) == _KEY_LEN:
        return raw
    try:
        decoded = bytes.fromhex(stripped.decode("ascii"))
    except (UnicodeDecodeError, ValueError) as exc:
        raise ValueError("signing key must be 32 raw bytes or 64 hex chars") from exc
    if len(decoded) != _KEY_LEN:
        raise ValueError(f"signing key must be {_KEY_LEN} bytes, got {len(decoded)}")
    return decoded


def _load_seed(args: argparse.Namespace) -> bytes:
    if args.dev is not None:
        return dev_seed(args.dev)
    if args.key_env is not None:
        value = os.environ.get(args.key_env)
        if not value:
            raise SystemExit(f"environment variable {args.key_env} is not set")
        return _parse_seed(value.encode("ascii"))
    if args.key_file is not None:
        return _parse_seed(Path(args.key_file).read_bytes())
    raise SystemExit("specify one of --dev, --key-env, or --key-file")


def _pad_firmware(payload: bytes) -> bytes:
    rem = len(payload) % _ALIGN
    if rem == 0:
        return payload
    return payload + (b"\xff" * (_ALIGN - rem))


def cmd_sign(args: argparse.Namespace) -> int:
    seed = _load_seed(args)
    payload = _pad_firmware(Path(args.input).read_bytes())
    digest = _sha512(payload)
    signature = ed25519_sign(seed, digest)
    out = Path(args.output)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_bytes(payload + signature)
    return 0


def cmd_verify(args: argparse.Namespace) -> int:
    pubkey = Path(args.pubkey).read_bytes()
    if len(pubkey) != _KEY_LEN:
        raise SystemExit(f"public key must be {_KEY_LEN} bytes, got {len(pubkey)}")
    data = Path(args.image).read_bytes()
    if len(data) <= _SIGNATURE_LEN:
        raise SystemExit("signed image is too short")
    payload, signature = data[:-_SIGNATURE_LEN], data[-_SIGNATURE_LEN:]
    if not ed25519_verify(pubkey, _sha512(payload), signature):
        print("signature verification FAILED", file=sys.stderr)
        return 1
    print(f"signature OK ({len(payload)} bytes firmware + {_SIGNATURE_LEN} bytes sig)")
    return 0


def cmd_pubkey(args: argparse.Namespace) -> int:
    seed = _load_seed(args)
    pub = public_key_from_seed(seed)
    if args.output:
        out = Path(args.output)
        out.parent.mkdir(parents=True, exist_ok=True)
        out.write_bytes(pub)
    else:
        print(pub.hex())
    return 0


def cmd_keygen(_args: argparse.Namespace) -> int:
    seed = secrets.token_bytes(_KEY_LEN)
    pub = public_key_from_seed(seed)
    print(f"seed_hex={seed.hex()}")
    print(f"pubkey_hex={pub.hex()}")
    return 0


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="cmd", required=True)

    def add_key_source(p: argparse.ArgumentParser) -> None:
        grp = p.add_mutually_exclusive_group(required=True)
        grp.add_argument(
            "--dev", metavar="BOARD", help="use deterministic dev key for board"
        )
        grp.add_argument(
            "--key-env", metavar="VAR", help="read 64-char hex seed from env var"
        )
        grp.add_argument(
            "--key-file", metavar="PATH", help="read 32-byte raw or hex seed file"
        )

    p_sign = sub.add_parser(
        "sign", help="pad firmware and append Ed25519(SHA-512) signature"
    )
    add_key_source(p_sign)
    p_sign.add_argument("input", help="unsigned .bin path")
    p_sign.add_argument("output", help="signed .dfu.bin path")
    p_sign.set_defaults(func=cmd_sign)

    p_verify = sub.add_parser(
        "verify", help="verify signed .dfu.bin against a 32-byte .pub key"
    )
    p_verify.add_argument("--pubkey", required=True, help="32-byte raw public key path")
    p_verify.add_argument("image", help="signed .dfu.bin path")
    p_verify.set_defaults(func=cmd_verify)

    p_pub = sub.add_parser(
        "pubkey", help="derive 32-byte raw public key from a signing seed"
    )
    add_key_source(p_pub)
    p_pub.add_argument(
        "output", nargs="?", help="optional output path (prints hex if omitted)"
    )
    p_pub.set_defaults(func=cmd_pubkey)

    p_gen = sub.add_parser(
        "keygen", help="generate a fresh random production Ed25519 keypair"
    )
    p_gen.set_defaults(func=cmd_keygen)

    args = parser.parse_args(argv)
    return args.func(args)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
