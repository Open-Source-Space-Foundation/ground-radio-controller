"""firmware_version reads .rodata.grc_version from an ELF32 firmware image."""

import struct
from pathlib import Path

import bench
import pytest


@pytest.fixture(autouse=True)
def reset_sticks_between_tests():
    """Overrides the conftest fixture of the same name: no stick is used."""
    yield


def _minimal_elf32(sections: list[tuple[bytes, bytes]], endian: str = "<") -> bytes:
    """Build a minimal valid ELF32 with the given (name, payload) sections."""
    shstrtab = bytearray(b"\x00")
    entries: list[tuple[int, bytes]] = []
    for name, payload in sections:
        name_offset = len(shstrtab)
        shstrtab.extend(name + b"\x00")
        entries.append((name_offset, payload))
    shstrtab_name_offset = len(shstrtab)
    shstrtab.extend(b".shstrtab\x00")
    entries.append((shstrtab_name_offset, bytes(shstrtab)))

    body = bytearray(52)
    shdrs: list[bytes] = [b"\x00" * 40]  # SHT_NULL
    for name_offset, payload in entries:
        offset = len(body)
        body.extend(payload)
        shdrs.append(
            struct.pack(
                f"{endian}IIIIIIIIII",
                name_offset,  # sh_name
                1,  # sh_type = SHT_PROGBITS
                0,  # sh_flags
                0,  # sh_addr
                offset,  # sh_offset
                len(payload),  # sh_size
                0,  # sh_link
                0,  # sh_info
                1,  # sh_addralign
                0,  # sh_entsize
            )
        )

    shoff = len(body)
    for shdr in shdrs:
        body.extend(shdr)

    ei_data = 1 if endian == "<" else 2
    e_ident = bytes([0x7F, ord("E"), ord("L"), ord("F"), 1, ei_data, 1]) + b"\x00" * 9
    header = e_ident + struct.pack(
        f"{endian}HHIIIIIHHHHHH",
        2,  # e_type = ET_EXEC
        40,  # e_machine = EM_ARM
        1,  # e_version
        0,  # e_entry
        0,  # e_phoff
        shoff,  # e_shoff
        0,  # e_flags
        52,  # e_ehsize
        0,  # e_phentsize
        0,  # e_phnum
        40,  # e_shentsize
        len(shdrs),  # e_shnum
        len(shdrs) - 1,  # e_shstrndx (.shstrtab)
    )
    body[:52] = header
    return bytes(body)


def test_reads_grc_version_section_from_elf32(tmp_path: Path):
    expected = "0123456789abcdef0123456789abcdef01234567-dirty"
    elf = tmp_path / "firmware.elf"
    elf.write_bytes(
        _minimal_elf32(
            [
                (b".text", b"\x00\xbf"),
                (b".rodata.grc_version", expected.encode("utf-8")),
            ]
        )
    )

    assert bench.firmware_version(elf) == expected


def test_reads_grc_version_symbol_merged_into_rodata(tmp_path: Path):
    expected = "5892547fecb31611bfb9adf866adf7ed766249e2"
    rodata_addr = 0x0801_0000
    prefix = b"\xde\xad\xbe\xef"
    rodata = prefix + expected.encode("utf-8") + b"\x00\xff"
    strtab = b"\x00GRC_FIRMWARE_VERSION\x00"
    symtab = struct.pack("<IIIBBH", 0, 0, 0, 0, 0, 0) + struct.pack(
        "<IIIBBH", 1, rodata_addr + len(prefix), len(expected), 0x11, 0, 1
    )
    shstrtab = b"\x00.rodata\x00.strtab\x00.symtab\x00.shstrtab\x00"

    body = bytearray(52)
    off_rodata = len(body)
    body.extend(rodata)
    off_strtab = len(body)
    body.extend(strtab)
    off_symtab = len(body)
    body.extend(symtab)
    off_shstrtab = len(body)
    body.extend(shstrtab)
    shoff = len(body)

    shdrs = [
        b"\x00" * 40,
        struct.pack("<10I", 1, 1, 2, rodata_addr, off_rodata, len(rodata), 0, 0, 4, 0),
        struct.pack("<10I", 9, 3, 0, 0, off_strtab, len(strtab), 0, 0, 1, 0),
        struct.pack("<10I", 17, 2, 0, 0, off_symtab, len(symtab), 2, 1, 4, 16),
        struct.pack("<10I", 25, 3, 0, 0, off_shstrtab, len(shstrtab), 0, 0, 1, 0),
    ]
    for shdr in shdrs:
        body.extend(shdr)
    e_ident = bytes([0x7F, ord("E"), ord("L"), ord("F"), 1, 1, 1]) + b"\x00" * 9
    body[:52] = e_ident + struct.pack(
        "<HHIIIIIHHHHHH", 2, 40, 1, 0, 0, shoff, 0, 52, 0, 0, 40, len(shdrs), 4
    )

    elf = tmp_path / "firmware.elf"
    elf.write_bytes(bytes(body))
    assert bench.firmware_version(elf) == expected


def test_fails_when_grc_version_section_is_missing(tmp_path: Path):
    elf = tmp_path / "firmware.elf"
    elf.write_bytes(_minimal_elf32([(b".text", b"\x00\xbf")]))

    with pytest.raises(bench.BenchError, match=r"\.rodata\.grc_version"):
        bench.firmware_version(elf)


def test_fails_on_non_elf_file(tmp_path: Path):
    bad = tmp_path / "not.elf"
    bad.write_bytes(b"not an elf binary")

    with pytest.raises(bench.BenchError, match="32-bit ELF"):
        bench.firmware_version(bad)
