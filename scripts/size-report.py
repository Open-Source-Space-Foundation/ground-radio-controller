#!/usr/bin/env python3
"""Measure firmware and bootloader ELF flash/RAM sizes against size-budget.toml.

Runs `rust-size -A` (or `--size-tool`), classifies ELF sections into flash and
RAM usage (ignoring non-loadable sections such as `.defmt` and `.debug_*` at
address 0, and counting `.data` in both flash and RAM), checks per-board
budgets, computes optional deltas against a baseline JSON report from `main`,
and emits JSON and/or Markdown output.

Uses only the Python standard library so CI can run it without `fprime-venv`.

Usage:
    scripts/size-report.py check --budget size-budget.toml \\
        --board v2 --app-elf grc-board-v2.elf --bootloader-elf bootloader.elf \\
        [--baseline main-size-report.json] [--json-out v2.json] [--markdown-out v2.md]

    scripts/size-report.py check --budget size-budget.toml \\
        --elf v1:app=v1.elf --elf v1:bootloader=v1-bl.elf \\
        --elf v2:app=v2.elf --elf v2:bootloader=v2-bl.elf

    scripts/size-report.py merge report-v1.json report-v2.json \\
        [--json-out size-report.json] [--markdown-out size-report.md]
"""

from __future__ import annotations

import argparse
import json
import subprocess
import sys
from collections.abc import Mapping, Sequence
from dataclasses import dataclass
from pathlib import Path

import tomllib

SCHEMA_VERSION = 1
VALID_IMAGES = frozenset({"app", "bootloader"})

# Sections linked into flash (XIP / internal flash). `.data` is handled
# separately because it occupies both flash (LMA init image) and RAM.
FLASH_SECTIONS = frozenset(
    {
        ".vector_table",
        ".start_block",
        ".text",
        ".bi_entries",
        ".rodata",
        ".gnu.sgstubs",
        ".end_block",
    }
)
RAM_SECTIONS = frozenset({".bss", ".uninit"})

# Fallback Cortex-M address windows for any loadable section not named above.
_FLASH_START = 0x0800_0000
_FLASH_END = 0x2000_0000
_RAM_START = 0x2000_0000
_RAM_END = 0x4000_0000


@dataclass(frozen=True)
class Section:
    name: str
    size: int
    addr: int


@dataclass(frozen=True)
class ImageSize:
    flash: int
    ram: int


@dataclass(frozen=True)
class Budget:
    flash: int
    ram: int


@dataclass(frozen=True)
class ImageReport:
    board: str
    image: str
    flash: int
    ram: int
    flash_budget: int
    ram_budget: int
    flash_delta: int | None
    ram_delta: int | None

    @property
    def flash_ok(self) -> bool:
        return self.flash <= self.flash_budget

    @property
    def ram_ok(self) -> bool:
        return self.ram <= self.ram_budget

    @property
    def ok(self) -> bool:
        return self.flash_ok and self.ram_ok

    def to_dict(self) -> dict[str, object]:
        return {
            "board": self.board,
            "image": self.image,
            "flash": self.flash,
            "ram": self.ram,
            "flash_budget": self.flash_budget,
            "ram_budget": self.ram_budget,
            "flash_delta": self.flash_delta,
            "ram_delta": self.ram_delta,
            "flash_ok": self.flash_ok,
            "ram_ok": self.ram_ok,
        }


def _is_positive_int(value: object) -> bool:
    return not isinstance(value, bool) and isinstance(value, int) and value > 0


def _is_non_negative_int(value: object) -> bool:
    return not isinstance(value, bool) and isinstance(value, int) and value >= 0


def _parse_int(token: str, line: str) -> int:
    try:
        return int(token, 0)
    except ValueError as err:
        raise ValueError(f"invalid integer {token!r} in size line: {line!r}") from err


def parse_size_output(output: str) -> list[Section]:
    """Parse SysV-format output from `rust-size -A` or `arm-none-eabi-size -A`."""
    sections: list[Section] = []
    for raw_line in output.splitlines():
        line = raw_line.strip()
        if not line or line.endswith(":"):
            continue
        parts = line.split()
        if parts[0] == "section" and len(parts) >= 3 and parts[1] == "size":
            continue
        if parts[0] == "Total" and len(parts) == 2:
            continue
        if len(parts) != 3:
            raise ValueError(f"unexpected line in size output: {raw_line!r}")
        size = _parse_int(parts[1], raw_line)
        addr = _parse_int(parts[2], raw_line)
        if size < 0 or addr < 0:
            raise ValueError(f"negative size or address in size line: {raw_line!r}")
        sections.append(Section(name=parts[0], size=size, addr=addr))
    if not sections:
        raise ValueError("no sections found in size output")
    return sections


def classify_sections(sections: Sequence[Section]) -> ImageSize:
    """Sum flash and RAM bytes from parsed ELF sections.

    `.data` counts toward both flash (load address copy) and RAM (runtime copy).
    Non-loadable metadata/debug sections (`.defmt`, `.debug_*`, etc.) live at
    address 0 and are ignored.
    """
    flash = 0
    ram = 0
    for sec in sections:
        if sec.name == ".data":
            flash += sec.size
            ram += sec.size
        elif sec.name in FLASH_SECTIONS:
            flash += sec.size
        elif sec.name in RAM_SECTIONS:
            ram += sec.size
        elif sec.addr == 0 or sec.size == 0:
            continue
        elif _RAM_START <= sec.addr < _RAM_END:
            ram += sec.size
        elif _FLASH_START <= sec.addr < _FLASH_END:
            flash += sec.size
        else:
            raise ValueError(
                f"unclassified non-empty section {sec.name!r} "
                f"(size={sec.size}, addr={sec.addr:#x})"
            )
    return ImageSize(flash=flash, ram=ram)


def load_budgets(data: Mapping[str, object]) -> dict[str, dict[str, Budget]]:
    """Validate parsed TOML budget data into `{board: {image: Budget}}`."""
    budgets: dict[str, dict[str, Budget]] = {}
    for board, board_table in data.items():
        if not isinstance(board_table, Mapping):
            raise TypeError(f"budget entry for board {board!r} must be a table")
        board_budgets: dict[str, Budget] = {}
        for image, image_table in board_table.items():
            if image not in VALID_IMAGES:
                raise ValueError(
                    f"unknown image {image!r} for board {board!r}; "
                    f"expected one of {sorted(VALID_IMAGES)}"
                )
            if not isinstance(image_table, Mapping):
                raise TypeError(f"budget for {board}.{image} must be a table")
            flash = image_table.get("flash")
            ram = image_table.get("ram")
            if not _is_positive_int(flash) or not _is_positive_int(ram):
                raise ValueError(
                    f"budget for {board}.{image} requires positive integer flash and ram"
                )
            assert isinstance(flash, int) and isinstance(ram, int)
            board_budgets[image] = Budget(flash=flash, ram=ram)
        budgets[board] = board_budgets
    return budgets


def _validate_report_doc(doc: object, source: str) -> list[dict[str, object]]:
    if not isinstance(doc, Mapping):
        raise TypeError(f"{source}: report must be a JSON object")
    if doc.get("schema_version") != SCHEMA_VERSION:
        raise ValueError(
            f"{source}: unsupported schema_version {doc.get('schema_version')!r}"
        )
    images = doc.get("images")
    if not isinstance(images, list):
        raise TypeError(f"{source}: 'images' must be a list")
    return images


def _extract_baseline(doc: Mapping[str, object]) -> dict[tuple[str, str], ImageSize]:
    images = _validate_report_doc(doc, "baseline")
    baseline: dict[tuple[str, str], ImageSize] = {}
    for entry in images:
        if not isinstance(entry, Mapping):
            raise TypeError("baseline image entry must be an object")
        board = entry.get("board")
        image = entry.get("image")
        flash = entry.get("flash")
        ram = entry.get("ram")
        if not isinstance(board, str) or not isinstance(image, str):
            raise TypeError("baseline entry requires string board and image")
        if not _is_non_negative_int(flash) or not _is_non_negative_int(ram):
            raise ValueError(
                f"baseline entry {board}.{image} requires non-negative integer flash and ram"
            )
        assert isinstance(flash, int) and isinstance(ram, int)
        key = (board, image)
        if key in baseline:
            raise ValueError(f"duplicate baseline entry for {board}.{image}")
        baseline[key] = ImageSize(flash=flash, ram=ram)
    return baseline


def evaluate_images(
    measurements: Sequence[tuple[str, str, ImageSize]],
    budgets: Mapping[str, Mapping[str, Budget]],
    baseline_doc: Mapping[str, object] | None = None,
) -> list[ImageReport]:
    """Compare measured sizes against budgets and an optional baseline report."""
    baseline = _extract_baseline(baseline_doc) if baseline_doc is not None else {}
    reports: list[ImageReport] = []
    seen: set[tuple[str, str]] = set()
    for board, image, size in measurements:
        key = (board, image)
        if key in seen:
            raise ValueError(f"duplicate measurement for {board}.{image}")
        seen.add(key)
        board_budgets = budgets.get(board)
        if board_budgets is None or image not in board_budgets:
            raise ValueError(f"no budget configured for {board}.{image}")
        budget = board_budgets[image]
        base = baseline.get(key)
        reports.append(
            ImageReport(
                board=board,
                image=image,
                flash=size.flash,
                ram=size.ram,
                flash_budget=budget.flash,
                ram_budget=budget.ram,
                flash_delta=None if base is None else size.flash - base.flash,
                ram_delta=None if base is None else size.ram - base.ram,
            )
        )
    return sorted(reports, key=lambda r: (r.board, r.image))


def report_to_dict(reports: Sequence[ImageReport]) -> dict[str, object]:
    """Serialize evaluated image reports to the JSON schema dict."""
    return {
        "schema_version": SCHEMA_VERSION,
        "images": [report.to_dict() for report in reports],
    }


def _dict_to_report(entry: object, source: str) -> ImageReport:
    if not isinstance(entry, Mapping):
        raise TypeError(f"{source}: image entry must be an object")
    board = entry.get("board")
    image = entry.get("image")
    flash = entry.get("flash")
    ram = entry.get("ram")
    flash_budget = entry.get("flash_budget")
    ram_budget = entry.get("ram_budget")
    flash_delta = entry.get("flash_delta")
    ram_delta = entry.get("ram_delta")
    if not isinstance(board, str) or not isinstance(image, str):
        raise TypeError(f"{source}: entry requires string board and image")
    if not (_is_non_negative_int(flash) and _is_non_negative_int(ram)):
        raise ValueError(f"{source}: {board}.{image} requires non-negative flash/ram")
    if not (_is_positive_int(flash_budget) and _is_positive_int(ram_budget)):
        raise ValueError(f"{source}: {board}.{image} requires positive budgets")
    for label, delta in (("flash_delta", flash_delta), ("ram_delta", ram_delta)):
        if delta is not None and (
            isinstance(delta, bool) or not isinstance(delta, int)
        ):
            raise ValueError(f"{source}: {board}.{image} invalid {label}")
    assert (
        isinstance(flash, int)
        and isinstance(ram, int)
        and isinstance(flash_budget, int)
        and isinstance(ram_budget, int)
        and (flash_delta is None or isinstance(flash_delta, int))
        and (ram_delta is None or isinstance(ram_delta, int))
    )
    return ImageReport(
        board=board,
        image=image,
        flash=flash,
        ram=ram,
        flash_budget=flash_budget,
        ram_budget=ram_budget,
        flash_delta=flash_delta,
        ram_delta=ram_delta,
    )


def merge_report_dicts(docs: Sequence[Mapping[str, object]]) -> list[ImageReport]:
    """Merge multiple JSON report dicts, rejecting duplicate (board, image) keys."""
    merged: dict[tuple[str, str], ImageReport] = {}
    for index, doc in enumerate(docs):
        source = f"report[{index}]"
        for entry in _validate_report_doc(doc, source):
            report = _dict_to_report(entry, source)
            key = (report.board, report.image)
            if key in merged:
                raise ValueError(f"duplicate entry for {report.board}.{report.image}")
            merged[key] = report
    return sorted(merged.values(), key=lambda r: (r.board, r.image))


def _fmt_bytes(value: int) -> str:
    return f"{value:,} B"


def _fmt_pct(actual: int, budget: int) -> str:
    return f"{(actual / budget) * 100:.1f}%"


def _fmt_delta(delta: int | None) -> str:
    if delta is None:
        return "n/a"
    if delta == 0:
        return "0 B"
    return f"{delta:+,} B"


def render_markdown(reports: Sequence[ImageReport]) -> str:
    """Render a Markdown table summarizing flash and RAM usage against budgets."""
    lines = [
        "| Board | Image | Flash | Budget | % | Δ main | RAM | Budget | % | Δ main | Status |",
        "| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |",
    ]
    for report in reports:
        status = "PASS" if report.ok else "FAIL"
        lines.append(
            f"| {report.board} | {report.image} "
            f"| {_fmt_bytes(report.flash)} | {_fmt_bytes(report.flash_budget)} "
            f"| {_fmt_pct(report.flash, report.flash_budget)} | {_fmt_delta(report.flash_delta)} "
            f"| {_fmt_bytes(report.ram)} | {_fmt_bytes(report.ram_budget)} "
            f"| {_fmt_pct(report.ram, report.ram_budget)} | {_fmt_delta(report.ram_delta)} "
            f"| {status} |"
        )
    return "\n".join(lines) + "\n"


def failure_messages(reports: Sequence[ImageReport]) -> list[str]:
    """Return human-readable error messages for every over-budget dimension."""
    messages: list[str] = []
    for report in reports:
        if not report.flash_ok:
            over = report.flash - report.flash_budget
            messages.append(
                f"FAIL {report.board} {report.image} flash: "
                f"{report.flash:,} B exceeds budget {report.flash_budget:,} B (+{over:,} B)"
            )
        if not report.ram_ok:
            over = report.ram - report.ram_budget
            messages.append(
                f"FAIL {report.board} {report.image} ram: "
                f"{report.ram:,} B exceeds budget {report.ram_budget:,} B (+{over:,} B)"
            )
    return messages


def _parse_elf_spec(spec: str) -> tuple[str, str, Path]:
    if "=" not in spec or ":" not in spec.split("=", 1)[0]:
        raise ValueError(f"invalid --elf spec {spec!r}; expected BOARD:IMAGE=PATH")
    target, path_str = spec.split("=", 1)
    board, image = target.split(":", 1)
    if not board or image not in VALID_IMAGES or not path_str:
        raise ValueError(
            f"invalid --elf spec {spec!r}; IMAGE must be one of {sorted(VALID_IMAGES)}"
        )
    return board, image, Path(path_str)


def _measure_elf(elf_path: Path, size_tool: str) -> ImageSize:
    result = subprocess.run(
        [size_tool, "-A", str(elf_path)],
        check=True,
        capture_output=True,
        text=True,
    )
    return classify_sections(parse_size_output(result.stdout))


def _write_outputs(
    reports: Sequence[ImageReport],
    json_out: Path | None,
    markdown_out: Path | None,
) -> None:
    if json_out is not None:
        json_out.parent.mkdir(parents=True, exist_ok=True)
        json_out.write_text(
            json.dumps(report_to_dict(reports), indent=2) + "\n",
            encoding="utf-8",
        )
    markdown = render_markdown(reports)
    if markdown_out is not None:
        markdown_out.parent.mkdir(parents=True, exist_ok=True)
        markdown_out.write_text(markdown, encoding="utf-8")
    else:
        sys.stdout.write(markdown)


def _cmd_check(args: argparse.Namespace) -> int:
    elf_inputs: list[tuple[str, str, Path]] = []
    if args.board:
        if args.app_elf is not None:
            elf_inputs.append((args.board, "app", args.app_elf))
        if args.bootloader_elf is not None:
            elf_inputs.append((args.board, "bootloader", args.bootloader_elf))
        if args.app_elf is None and args.bootloader_elf is None:
            print(
                "error: --board requires --app-elf and/or --bootloader-elf",
                file=sys.stderr,
            )
            return 2
    elif args.app_elf is not None or args.bootloader_elf is not None:
        print(
            "error: --app-elf and --bootloader-elf require --board",
            file=sys.stderr,
        )
        return 2

    for spec in args.elf:
        elf_inputs.append(_parse_elf_spec(spec))

    if not elf_inputs:
        print("error: no ELF files specified", file=sys.stderr)
        return 2

    with args.budget.open("rb") as file:
        budgets = load_budgets(tomllib.load(file))

    baseline_doc = None
    if args.baseline is not None:
        baseline_doc = json.loads(args.baseline.read_text(encoding="utf-8"))

    measurements = [
        (board, image, _measure_elf(path, args.size_tool))
        for board, image, path in elf_inputs
    ]
    reports = evaluate_images(measurements, budgets, baseline_doc=baseline_doc)
    _write_outputs(reports, args.json_out, args.markdown_out)

    failures = failure_messages(reports)
    for message in failures:
        print(message, file=sys.stderr)
    return 1 if failures else 0


def _cmd_merge(args: argparse.Namespace) -> int:
    docs = [json.loads(path.read_text(encoding="utf-8")) for path in args.reports]
    reports = merge_report_dicts(docs)
    _write_outputs(reports, args.json_out, args.markdown_out)
    failures = failure_messages(reports)
    for message in failures:
        print(message, file=sys.stderr)
    return 1 if failures else 0


def _build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description=__doc__)
    subparsers = parser.add_subparsers(dest="command", required=True)

    check = subparsers.add_parser("check", help="Check ELF sizes against budgets")
    check.add_argument(
        "--budget",
        type=Path,
        default=Path("size-budget.toml"),
        help="Path to budget TOML",
    )
    check.add_argument("--board", help="Board name for --app-elf / --bootloader-elf")
    check.add_argument("--app-elf", type=Path, help="Path to application ELF")
    check.add_argument("--bootloader-elf", type=Path, help="Path to bootloader ELF")
    check.add_argument(
        "--elf",
        action="append",
        default=[],
        metavar="BOARD:IMAGE=PATH",
        help="Additional ELF to measure (repeatable)",
    )
    check.add_argument(
        "--baseline", type=Path, help="Optional baseline JSON report for deltas"
    )
    check.add_argument("--json-out", type=Path, help="Write JSON report to this path")
    check.add_argument(
        "--markdown-out", type=Path, help="Write Markdown table to this path"
    )
    check.add_argument(
        "--size-tool",
        default="rust-size",
        help="Size tool executable supporting -A (default: rust-size)",
    )
    check.set_defaults(handler=_cmd_check)

    merge = subparsers.add_parser("merge", help="Merge per-board JSON size reports")
    merge.add_argument(
        "reports", nargs="+", type=Path, help="JSON report files to merge"
    )
    merge.add_argument("--json-out", type=Path, help="Write merged JSON to this path")
    merge.add_argument(
        "--markdown-out", type=Path, help="Write merged Markdown table to this path"
    )
    merge.set_defaults(handler=_cmd_merge)

    return parser


def main(argv: list[str] | None = None) -> int:
    parser = _build_parser()
    args = parser.parse_args(argv)
    try:
        return args.handler(args)
    except (
        OSError,
        TypeError,
        ValueError,
        subprocess.CalledProcessError,
        tomllib.TOMLDecodeError,
    ) as err:
        print(f"error: {err}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
