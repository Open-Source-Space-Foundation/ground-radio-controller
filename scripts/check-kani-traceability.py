#!/usr/bin/env python3
"""Fail when a Kani proof is not traced to its source document.

Every `#[kani::proof]` under crates/ needs a `/// Source:` doc comment line,
and a row in docs/verification/kani-traceability.md whose first cell is
`path::name`. A row for a proof that no longer exists also fails.
"""

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TABLE = ROOT / "docs" / "verification" / "kani-traceability.md"
FN = re.compile(r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+(\w+)")
ROW = re.compile(r"^\|\s*`([^`]+\.rs::\w+)`\s*\|")


def proofs():
    """Yield (path::name, has_source) for every Kani proof in the crates."""
    for path in sorted((ROOT / "crates").rglob("*.rs")):
        lines = path.read_text().splitlines()
        rel = path.relative_to(ROOT).as_posix()
        for i, line in enumerate(lines):
            if line.strip() != "#[kani::proof]":
                continue
            docs = []
            j = i - 1
            while j >= 0 and lines[j].strip().startswith(("///", "#[")):
                docs.append(lines[j].strip())
                j -= 1
            name = next((m.group(1) for m in map(FN.match, lines[i + 1 :]) if m), None)
            has_source = any(d.startswith("/// Source:") for d in docs)
            yield f"{rel}::{name}", has_source


def main():
    rows = set()
    if TABLE.exists():
        for line in TABLE.read_text().splitlines():
            m = ROW.match(line)
            if m:
                rows.add(m.group(1))
    errors = []
    found = set()
    for proof, has_source in proofs():
        found.add(proof)
        if not has_source:
            errors.append(f"{proof}: no `/// Source:` line in its doc comment")
        if proof not in rows:
            errors.append(f"{proof}: no row in {TABLE.relative_to(ROOT)}")
    for stale in sorted(rows - found):
        errors.append(f"{stale}: row in the table but no such Kani proof")
    for error in errors:
        print(error, file=sys.stderr)
    if errors:
        return 1
    print(f"{len(found)} Kani proofs traced")
    return 0


if __name__ == "__main__":
    sys.exit(main())
