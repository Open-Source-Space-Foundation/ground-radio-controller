"""Check a recorded GDS session: python research/gds_session_check.py [dir].

Reads `tc-from-gds.bin` (the TC frames the GDS wrote to the control port) and
`tm-from-stick.bin` (what the stick wrote back) from the directory, default
`research/bench/gds-session`, and verifies the frame checksums:

- TC frame: 5-byte header (SCID, VCID, frame length), data, then a CRC-16/CCITT
  (poly 0x1021, init 0xFFFF) over everything before it.
- TM frame: 1024 bytes ending in the same CRC-16, sent between runs of 0x44
  idle fill. A frame is found by trying each offset for a valid checksum.

Prints one line per TC frame and a TM summary; exits 1 on any bad checksum.
"""

import sys
from pathlib import Path

TM_FRAME_SIZE = 1024


def _table() -> list[int]:
    table = []
    for byte in range(256):
        crc = byte << 8
        for _ in range(8):
            crc = (
                ((crc << 1) ^ 0x1021) & 0xFFFF if crc & 0x8000 else (crc << 1) & 0xFFFF
            )
        table.append(crc)
    return table


TABLE = _table()


def crc16(data: bytes) -> int:
    crc = 0xFFFF
    for byte in data:
        crc = ((crc << 8) & 0xFFFF) ^ TABLE[(crc >> 8) ^ byte]
    return crc


def tc_frames(data: bytes) -> list[bytes]:
    frames, offset = [], 0
    while offset + 5 <= len(data):
        length = ((data[offset + 2] << 8 | data[offset + 3]) & 0x3FF) + 1
        frames.append(data[offset : offset + length])
        offset += length
    return frames


def tm_frames(data: bytes) -> list[int]:
    offsets, offset = [], 0
    while offset + TM_FRAME_SIZE <= len(data):
        frame = data[offset : offset + TM_FRAME_SIZE]
        if crc16(frame[:-2]) == int.from_bytes(frame[-2:], "big"):
            offsets.append(offset)
            offset += TM_FRAME_SIZE
        else:
            offset += 1
    return offsets


def main() -> int:
    root = (
        Path(sys.argv[1])
        if len(sys.argv) > 1
        else Path(__file__).parent / "bench/gds-session"
    )
    bad = 0
    for frame in tc_frames((root / "tc-from-gds.bin").read_bytes()):
        ok = crc16(frame[:-2]) == int.from_bytes(frame[-2:], "big")
        bad += not ok
        print(f"TC {len(frame):3d} bytes {frame[:8].hex()} {'ok' if ok else 'BAD CRC'}")
    tm = (root / "tm-from-stick.bin").read_bytes()
    offsets = tm_frames(tm)
    fill = tm.count(0x44)
    print(
        f"TM {len(offsets)} valid {TM_FRAME_SIZE}-byte frames in {len(tm)} bytes; 0x44 fill {fill}"
    )
    return 1 if bad or not offsets else 0


if __name__ == "__main__":
    sys.exit(main())
