"""Write the HIL bench plate's cut geometry as a DXF (mm) for a laser-cutting service.

Only cuts go in: the plate outline and the clearance holes. Services cut every
line in the file, so the engraved board outlines and labels stay in the SVG.
DXF y points up, so y is flipped from the SVG's y-down layout.
"""

import math
import sys
from pathlib import Path

import ezdxf
from bench_plate import CLEARANCE, CORNER_R, PLACEMENTS, PLATE_H, PLATE_W, to_plate

# Bulge for a 90-degree arc between two polyline vertices: tan(90° / 4), written
# as sqrt(2) - 1 because sqrt is correctly rounded on every platform and tan isn't
# (macOS and glibc differ in the last bit).
QUARTER_BULGE = math.sqrt(2) - 1


def outline_points(w, h, r):
    """Rounded rectangle as (x, y, bulge) vertices, counterclockwise from bottom-left."""
    return [
        (r, 0, 0),
        (w - r, 0, QUARTER_BULGE),
        (w, r, 0),
        (w, h - r, QUARTER_BULGE),
        (w - r, h, 0),
        (r, h, QUARTER_BULGE),
        (0, h - r, 0),
        (0, r, QUARTER_BULGE),
    ]


def holes():
    """(x, y, diameter) of every clearance hole, in DXF coordinates."""
    return [
        (cx, PLATE_H - cy, CLEARANCE[board["screw"]])
        for _, board, x, y, rot in PLACEMENTS.values()
        for cx, cy in (to_plate(board, x, y, rot, px, py) for px, py in board["holes"])
    ]


def plate_dxf():
    doc = ezdxf.new("R2010", units=ezdxf.units.MM)
    msp = doc.modelspace()
    msp.add_lwpolyline(
        outline_points(PLATE_W, PLATE_H, CORNER_R), format="xyb", close=True
    )
    for cx, cy, d in holes():
        msp.add_circle((cx, cy), d / 2)
    return doc


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit("usage: bench_plate_dxf.py OUT.dxf")
    # Fixed timestamps and GUIDs, so regenerating the committed file changes it
    # only when the geometry does.
    ezdxf.options.write_fixed_meta_data_for_testing = True
    plate_dxf().saveas(Path(sys.argv[1]))
