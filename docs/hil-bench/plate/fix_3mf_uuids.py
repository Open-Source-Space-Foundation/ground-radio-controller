"""Rewrite an OpenSCAD 3MF in place with fixed UUIDs, so it is reproducible.

OpenSCAD gives the object and the build a fresh random UUID on every export;
everything else in the file already depends only on the model. The UUIDs here
are numbered in order of appearance, which slicers accept as long as each one
is unique within the file.
"""

import re
import sys
import zipfile
from pathlib import Path

UUID = re.compile(rb'p:UUID="[0-9a-f-]{36}"')


def fixed_uuids(xml):
    count = iter(range(1, len(UUID.findall(xml)) + 1))
    return UUID.sub(
        lambda _: b'p:UUID="00000000-0000-4000-8000-%012d"' % next(count), xml
    )


def rewrite(path):
    with zipfile.ZipFile(path) as zin:
        entries = [(info.filename, zin.read(info)) for info in zin.infolist()]
    with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as zout:
        for name, data in entries:
            body = fixed_uuids(data) if name.endswith(".model") else data
            # A fixed date, so the archive bytes don't depend on when it was written.
            zout.writestr(
                zipfile.ZipInfo(name, date_time=(1980, 1, 1, 0, 0, 0)),
                body,
                compress_type=zipfile.ZIP_DEFLATED,
            )


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit("usage: fix_3mf_uuids.py FILE.3mf")
    rewrite(Path(sys.argv[1]))
