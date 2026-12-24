"""Unit tests for scripts/size-report.py."""

from __future__ import annotations

import importlib.util
import json
import sys
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parent.parent.parent


def _load_size_report():
    path = ROOT / "scripts" / "size-report.py"
    spec = importlib.util.spec_from_file_location("size_report", path)
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = mod
    spec.loader.exec_module(mod)
    return mod


@pytest.fixture(autouse=True)
def reset_sticks_between_tests():
    """Overrides the conftest fixture of the same name: no stick is used."""
    yield


SAMPLE_RP2350_SIZE = """\
grc-board-v2  :
section                size        addr
.vector_table           276   268566528
.start_block             60   268566804
.text                 89164   268566864
.bi_entries               0   268656028
.rodata               16832   268656032
.data                   168   537380280
.gnu.sgstubs              0   268673056
.bss                  13728   537380448
.uninit                1024   537394176
.end_block                0   268673056
.defmt                  129           0
.debug_info          741191           0
.comment                154           0
.ARM.attributes          58           0
Total               2536602
"""


def test_parse_and_classify_counts_data_twice_and_ignores_defmt():
    sr = _load_size_report()
    sections = sr.parse_size_output(SAMPLE_RP2350_SIZE)
    measured = sr.classify_sections(sections)

    assert measured.flash == 276 + 60 + 89164 + 16832 + 168
    assert measured.ram == 168 + 13728 + 1024


def test_parse_rejects_empty_output():
    sr = _load_size_report()
    with pytest.raises(ValueError, match="no sections"):
        sr.parse_size_output("grc-board-v2  :\nsection size addr\nTotal 0\n")


def test_evaluate_passes_within_budget_and_computes_deltas():
    sr = _load_size_report()
    budgets = sr.load_budgets({"v2": {"app": {"flash": 200_000, "ram": 32_000}}})
    baseline = {
        "schema_version": 1,
        "images": [{"board": "v2", "image": "app", "flash": 106_000, "ram": 15_000}],
    }
    reports = sr.evaluate_images(
        [("v2", "app", sr.ImageSize(flash=106_500, ram=14_920))],
        budgets,
        baseline_doc=baseline,
    )

    assert len(reports) == 1
    report = reports[0]
    assert report.ok is True
    assert report.flash_delta == 500
    assert report.ram_delta == -80
    assert sr.failure_messages(reports) == []

    md = sr.render_markdown(reports)
    assert "| v2 | app | 106,500 B | 200,000 B | 53.2% | +500 B |" in md
    assert "| 14,920 B | 32,000 B | 46.6% | -80 B | PASS |" in md


def test_evaluate_flags_flash_and_ram_over_budget():
    sr = _load_size_report()
    budgets = sr.load_budgets({"v2": {"bootloader": {"flash": 1000, "ram": 500}}})
    reports = sr.evaluate_images(
        [("v2", "bootloader", sr.ImageSize(flash=1250, ram=600))],
        budgets,
    )

    assert reports[0].ok is False
    assert reports[0].flash_ok is False
    assert reports[0].ram_ok is False
    failures = sr.failure_messages(reports)
    assert any("flash: 1,250 B exceeds budget 1,000 B (+250 B)" in m for m in failures)
    assert any("ram: 600 B exceeds budget 500 B (+100 B)" in m for m in failures)
    assert "| n/a |" in sr.render_markdown(reports)
    assert "| FAIL |" in sr.render_markdown(reports)


def test_merge_combines_sorted_reports_and_rejects_duplicates(tmp_path):
    sr = _load_size_report()
    v2_path = tmp_path / "v2.json"
    v1_path = tmp_path / "v1.json"
    out_json = tmp_path / "merged.json"
    out_md = tmp_path / "merged.md"

    v2_doc = {
        "schema_version": 1,
        "images": [
            {
                "board": "v2",
                "image": "app",
                "flash": 100,
                "ram": 20,
                "flash_budget": 200,
                "ram_budget": 50,
                "flash_delta": 0,
                "ram_delta": None,
                "flash_ok": True,
                "ram_ok": True,
            }
        ],
    }
    v1_doc = {
        "schema_version": 1,
        "images": [
            {
                "board": "v1",
                "image": "bootloader",
                "flash": 40,
                "ram": 10,
                "flash_budget": 100,
                "ram_budget": 50,
                "flash_delta": None,
                "ram_delta": None,
                "flash_ok": True,
                "ram_ok": True,
            }
        ],
    }
    v2_path.write_text(json.dumps(v2_doc), encoding="utf-8")
    v1_path.write_text(json.dumps(v1_doc), encoding="utf-8")

    assert (
        sr.main(
            [
                "merge",
                str(v2_path),
                str(v1_path),
                "--json-out",
                str(out_json),
                "--markdown-out",
                str(out_md),
            ]
        )
        == 0
    )
    merged = json.loads(out_json.read_text(encoding="utf-8"))
    assert [(e["board"], e["image"]) for e in merged["images"]] == [
        ("v1", "bootloader"),
        ("v2", "app"),
    ]
    assert "| v1 | bootloader |" in out_md.read_text(encoding="utf-8")

    with pytest.raises(ValueError, match="duplicate entry"):
        sr.merge_report_dicts([v2_doc, v2_doc])
