"""Minimal ELF32 reader for firmware version strings and SWD symbol addresses."""

import struct
from pathlib import Path

_ELF_MAGIC = b"\x7fELF"
_ELFCLASS32 = 1
_ELFDATA2LSB = 1
_ELFDATA2MSB = 2
_SHT_SYMTAB = 2
_SHN_UNDEF = 0
_ELF32_EHDR_SIZE = 52
_ELF32_SHDR_SIZE = 40
_ELF32_SYM_SIZE = 16


class ElfError(RuntimeError):
    """Raised when an ELF32 firmware image cannot be parsed or lacks a symbol."""


def _read_elf32(
    elf_path: Path,
) -> tuple[bytes, str, list[tuple[int, ...]], int]:
    try:
        data = elf_path.read_bytes()
    except OSError as error:
        raise ElfError(f"cannot read ELF {elf_path}: {error.strerror}") from error
    if len(data) < _ELF32_EHDR_SIZE or data[:4] != _ELF_MAGIC or data[4] != _ELFCLASS32:
        raise ElfError(f"{elf_path} is not a valid 32-bit ELF (ELF32) file")
    endian = {_ELFDATA2LSB: "<", _ELFDATA2MSB: ">"}.get(data[5])
    if endian is None:
        raise ElfError(f"{elf_path} has unknown ELF endianness {data[5]}")
    _, _, _, _, _, _, e_shoff, _, _, _, _, e_shentsize, e_shnum, e_shstrndx = (
        struct.unpack_from(f"{endian}16sHHIIIIIHHHHHH", data, 0)
    )
    if (
        e_shoff == 0
        or e_shnum == 0
        or e_shentsize < _ELF32_SHDR_SIZE
        or e_shoff + e_shnum * e_shentsize > len(data)
    ):
        raise ElfError(f"{elf_path} has an invalid ELF section header table")
    sections = [
        struct.unpack_from(f"{endian}10I", data, e_shoff + index * e_shentsize)
        for index in range(e_shnum)
    ]
    return data, endian, sections, e_shstrndx


def _find_symbol(
    data: bytes,
    endian: str,
    sections: list[tuple[int, ...]],
    name: bytes,
    elf_path: Path,
) -> tuple[int, int, int] | None:
    """Return `(st_value, st_size, st_shndx)` for a defined `.symtab` symbol."""
    for _, sh_type, _, _, sh_offset, sh_size, sh_link, _, _, sh_entsize in sections:
        if sh_type != _SHT_SYMTAB:
            continue
        entsize = sh_entsize or _ELF32_SYM_SIZE
        if entsize < _ELF32_SYM_SIZE or sh_link >= len(sections):
            continue
        _, _, _, _, str_off, str_size, _, _, _, _ = sections[sh_link]
        if sh_offset + sh_size > len(data) or str_off + str_size > len(data):
            raise ElfError(f"{elf_path} symbol or string table is truncated")
        strtab = data[str_off : str_off + str_size]
        for off in range(sh_offset, sh_offset + sh_size - _ELF32_SYM_SIZE + 1, entsize):
            st_name, st_value, st_size, _, _, st_shndx = struct.unpack_from(
                f"{endian}IIIBBH", data, off
            )
            if st_shndx == _SHN_UNDEF or st_shndx >= len(sections):
                continue
            if st_name >= len(strtab):
                continue
            sym_name = strtab[st_name:].split(b"\x00", 1)[0]
            if sym_name == name:
                return st_value, st_size, st_shndx
    return None


def firmware_version(elf_path: Path) -> str:
    """The commit hash embedded in an ELF32 firmware image's version symbol or section."""
    data, endian, sections, shstrndx = _read_elf32(elf_path)
    if shstrndx >= len(sections):
        raise ElfError(f"{elf_path} has an invalid .shstrtab section index")
    _, _, _, _, str_off, str_size, _, _, _, _ = sections[shstrndx]
    if str_off + str_size > len(data):
        raise ElfError(f"{elf_path} has an out-of-bounds .shstrtab section")
    shstrtab = data[str_off : str_off + str_size]

    for sh_name, _, _, _, sh_offset, sh_size, _, _, _, _ in sections:
        if sh_name >= len(shstrtab):
            continue
        if shstrtab[sh_name:].split(b"\x00", 1)[0] == b".rodata.grc_version":
            if sh_offset + sh_size > len(data) or sh_size == 0:
                raise ElfError(f"{elf_path} has an invalid .rodata.grc_version section")
            return data[sh_offset : sh_offset + sh_size].rstrip(b"\x00").decode("utf-8")

    # cortex-m-rt's link.x merges .rodata.* into .rodata, so locate the
    # unmangled GRC_FIRMWARE_VERSION symbol in .symtab and read its slice.
    found = _find_symbol(data, endian, sections, b"GRC_FIRMWARE_VERSION", elf_path)
    if found is None or found[1] == 0:
        raise ElfError(
            f"{elf_path} has no .rodata.grc_version section or GRC_FIRMWARE_VERSION symbol"
        )
    st_value, st_size, st_shndx = found
    _, _, _, sec_addr, sec_off, sec_size, _, _, _, _ = sections[st_shndx]
    rel = st_value - sec_addr
    if rel < 0 or rel + st_size > sec_size or sec_off + rel + st_size > len(data):
        raise ElfError(f"{elf_path} has an out-of-bounds GRC_FIRMWARE_VERSION symbol")
    start = sec_off + rel
    return data[start : start + st_size].rstrip(b"\x00").decode("utf-8")


def symbol_address(elf_path: Path, name: str) -> int:
    """Address of the defined symbol `name` in an ELF32 binary's `.symtab`."""
    data, endian, sections, _ = _read_elf32(elf_path)
    found = _find_symbol(data, endian, sections, name.encode("utf-8"), elf_path)
    if found is None:
        raise ElfError(f"symbol {name!r} not found in {elf_path}")
    return found[0]
