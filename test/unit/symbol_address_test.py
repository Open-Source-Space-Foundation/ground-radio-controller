"""ELF32 symbol lookup for SWD fault-injection hooks."""

import struct
from pathlib import Path

import bench
import pytest


@pytest.fixture(autouse=True)
def reset_sticks_between_tests():
    """Overrides the conftest fixture of the same name: no stick is used."""
    yield


def _build_elf32(symbols: list[tuple[str, int, int]], endian: str = "<") -> bytes:
    """Build a minimal ELF32 binary with a `.strtab` and `.symtab`."""
    strtab = bytearray(b"\x00")
    symtab = bytearray(struct.pack(f"{endian}IIIBBH", 0, 0, 0, 0, 0, 0))
    for name, value, shndx in symbols:
        name_off = len(strtab)
        strtab.extend(name.encode("utf-8") + b"\x00")
        symtab.extend(
            struct.pack(f"{endian}IIIBBH", name_off, value, 4, 0x11, 0, shndx)
        )

    ehdr_size = 52
    shdr_size = 40
    strtab_off = ehdr_size
    symtab_off = strtab_off + len(strtab)
    shoff = symtab_off + len(symtab)

    ei_data = 1 if endian == "<" else 2
    e_ident = b"\x7fELF" + bytes([1, ei_data, 1]) + b"\x00" * 9
    ehdr = struct.pack(
        f"{endian}16sHHIIIIIHHHHHH",
        e_ident,
        2,  # ET_EXEC
        40,  # EM_ARM
        1,  # EV_CURRENT
        0,
        0,
        shoff,
        0,
        ehdr_size,
        0,
        0,
        shdr_size,
        3,  # null + strtab + symtab
        1,
    )
    sh_null = struct.pack(f"{endian}10I", 0, 0, 0, 0, 0, 0, 0, 0, 0, 0)
    sh_strtab = struct.pack(
        f"{endian}10I", 0, 3, 0, 0, strtab_off, len(strtab), 0, 0, 1, 0
    )
    sh_symtab = struct.pack(
        f"{endian}10I", 0, 2, 0, 0, symtab_off, len(symtab), 1, 1, 4, 16
    )
    return ehdr + bytes(strtab) + bytes(symtab) + sh_null + sh_strtab + sh_symtab


def test_symbol_address_finds_defined_symbol(tmp_path: Path):
    elf = tmp_path / "firmware.elf"
    elf.write_bytes(
        _build_elf32(
            [
                ("OTHER_SYM", 0x2000_0000, 1),
                ("GRC_INJECT_TX_TIMEOUT", 0x2000_1234, 1),
            ]
        )
    )

    assert bench.symbol_address(elf, "GRC_INJECT_TX_TIMEOUT") == 0x2000_1234


def test_symbol_address_ignores_undefined_and_raises_when_missing(tmp_path: Path):
    elf = tmp_path / "firmware.elf"
    elf.write_bytes(_build_elf32([("GRC_INJECT_TX_TIMEOUT", 0x2000_1234, 0)]))

    with pytest.raises(bench.BenchError, match="GRC_INJECT_TX_TIMEOUT"):
        bench.symbol_address(elf, "GRC_INJECT_TX_TIMEOUT")


def test_symbol_address_rejects_non_elf_file(tmp_path: Path):
    bad = tmp_path / "not-an-elf.bin"
    bad.write_bytes(b"not an elf")

    with pytest.raises(bench.BenchError, match="ELF32"):
        bench.symbol_address(bad, "GRC_INJECT_TX_TIMEOUT")
