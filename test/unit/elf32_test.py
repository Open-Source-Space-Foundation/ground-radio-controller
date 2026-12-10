"""Unit tests for ELF32 firmware version and SWD symbol lookup."""

import struct
from pathlib import Path

import bench
import pytest


@pytest.fixture(autouse=True)
def reset_sticks_between_tests():
    """Overrides the conftest fixture of the same name: no stick is used."""
    yield


def _build_elf32(
    sections: list[tuple[bytes, bytes, int]],
    symbols: list[tuple[str, int, int, int]] = (),
    endian: str = "<",
) -> bytes:
    """Build a minimal ELF32 binary with optional PROGBITS sections and `.symtab`.

    Each entry in `sections` is `(name, payload, sh_addr)`.
    Each entry in `symbols` is `(name, st_value, st_size, st_shndx)`.
    """
    shstrtab = bytearray(b"\x00")
    body = bytearray(52)
    shdrs: list[bytes] = [b"\x00" * 40]  # SHT_NULL

    def add_section(
        name: bytes,
        payload: bytes,
        sh_type: int,
        sh_addr: int = 0,
        sh_link: int = 0,
        sh_entsize: int = 0,
    ) -> int:
        name_off = len(shstrtab)
        shstrtab.extend(name + b"\x00")
        offset = len(body)
        body.extend(payload)
        shdrs.append(
            struct.pack(
                f"{endian}10I",
                name_off,
                sh_type,
                0,
                sh_addr,
                offset,
                len(payload),
                sh_link,
                0,
                1,
                sh_entsize,
            )
        )
        return len(shdrs) - 1

    for name, payload, addr in sections:
        add_section(name, payload, sh_type=1, sh_addr=addr)  # SHT_PROGBITS

    if symbols:
        strtab = bytearray(b"\x00")
        symtab = bytearray(struct.pack(f"{endian}IIIBBH", 0, 0, 0, 0, 0, 0))
        for sym_name, value, size, shndx in symbols:
            sym_off = len(strtab)
            strtab.extend(sym_name.encode("utf-8") + b"\x00")
            symtab.extend(
                struct.pack(f"{endian}IIIBBH", sym_off, value, size, 0x11, 0, shndx)
            )
        strtab_idx = add_section(b".strtab", bytes(strtab), sh_type=3)
        add_section(
            b".symtab",
            bytes(symtab),
            sh_type=2,
            sh_link=strtab_idx,
            sh_entsize=16,
        )

    shstrtab_name_off = len(shstrtab)
    shstrtab.extend(b".shstrtab\x00")
    shstrtab_off = len(body)
    body.extend(shstrtab)
    shdrs.append(
        struct.pack(
            f"{endian}10I",
            shstrtab_name_off,
            3,  # SHT_STRTAB
            0,
            0,
            shstrtab_off,
            len(shstrtab),
            0,
            0,
            1,
            0,
        )
    )
    shstrndx = len(shdrs) - 1
    shoff = len(body)
    for shdr in shdrs:
        body.extend(shdr)

    ei_data = 1 if endian == "<" else 2
    e_ident = bytes([0x7F, ord("E"), ord("L"), ord("F"), 1, ei_data, 1]) + b"\x00" * 9
    body[:52] = e_ident + struct.pack(
        f"{endian}HHIIIIIHHHHHH",
        2,  # ET_EXEC
        40,  # EM_ARM
        1,  # EV_CURRENT
        0,
        0,
        shoff,
        0,
        52,
        0,
        0,
        40,
        len(shdrs),
        shstrndx,
    )
    return bytes(body)


def test_reads_grc_version_section_from_elf32(tmp_path: Path):
    expected = "0123456789abcdef0123456789abcdef01234567-dirty"
    elf = tmp_path / "firmware.elf"
    elf.write_bytes(
        _build_elf32(
            [
                (b".text", b"\x00\xbf", 0),
                (b".rodata.grc_version", expected.encode("utf-8"), 0),
            ]
        )
    )
    assert bench.firmware_version(elf) == expected


def test_reads_grc_version_symbol_merged_into_rodata(tmp_path: Path):
    expected = "5892547fecb31611bfb9adf866adf7ed766249e2"
    rodata_addr = 0x0801_0000
    prefix = b"\xde\xad\xbe\xef"
    rodata = prefix + expected.encode("utf-8") + b"\x00\xff"
    elf = tmp_path / "firmware.elf"
    elf.write_bytes(
        _build_elf32(
            [(b".rodata", rodata, rodata_addr)],
            symbols=[
                ("GRC_FIRMWARE_VERSION", rodata_addr + len(prefix), len(expected), 1)
            ],
        )
    )
    assert bench.firmware_version(elf) == expected


def test_fails_when_grc_version_section_is_missing(tmp_path: Path):
    elf = tmp_path / "firmware.elf"
    elf.write_bytes(_build_elf32([(b".text", b"\x00\xbf", 0)]))
    with pytest.raises(bench.BenchError, match=r"\.rodata\.grc_version"):
        bench.firmware_version(elf)


def test_fails_on_non_elf_file(tmp_path: Path):
    bad = tmp_path / "not.elf"
    bad.write_bytes(b"not an elf binary")
    with pytest.raises(bench.BenchError, match="32-bit ELF"):
        bench.firmware_version(bad)


def test_symbol_address_finds_defined_symbol(tmp_path: Path):
    elf = tmp_path / "firmware.elf"
    elf.write_bytes(
        _build_elf32(
            [(b".bss", b"\x00" * 16, 0x2000_0000)],
            symbols=[
                ("OTHER_SYM", 0x2000_0000, 4, 1),
                ("GRC_INJECT_TX_TIMEOUT", 0x2000_1234, 4, 1),
            ],
        )
    )
    assert bench.symbol_address(elf, "GRC_INJECT_TX_TIMEOUT") == 0x2000_1234


def test_symbol_address_ignores_undefined_and_raises_when_missing(tmp_path: Path):
    elf = tmp_path / "firmware.elf"
    elf.write_bytes(
        _build_elf32(
            [(b".bss", b"\x00" * 16, 0x2000_0000)],
            symbols=[("GRC_INJECT_TX_TIMEOUT", 0x2000_1234, 4, 0)],
        )
    )
    with pytest.raises(bench.BenchError, match="GRC_INJECT_TX_TIMEOUT"):
        bench.symbol_address(elf, "GRC_INJECT_TX_TIMEOUT")


def test_symbol_address_rejects_non_elf_file(tmp_path: Path):
    bad = tmp_path / "not-an-elf.bin"
    bad.write_bytes(b"not an elf")
    with pytest.raises(bench.BenchError, match="ELF32"):
        bench.symbol_address(bad, "GRC_INJECT_TX_TIMEOUT")
