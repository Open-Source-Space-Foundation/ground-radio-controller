"""Write the HIL bench plate as an OpenSCAD model for 3D printing, with heat-set insert bosses.

The plate prints flat, bosses up. Each board hole becomes a boss with a blind
hole sized for a brass heat-set insert, so the boards screw straight down with
no separate standoffs. Board outlines and labels are engraved into the top
face as an assembly guide. OpenSCAD's y points up, so y is flipped from the
SVG's y-down layout.

Insert sizes follow the common "short" M2 and M2.5 inserts (Ruthex, CNC
Kitchen); check INSERTS against the datasheet of the inserts you buy.
"""

import sys
from pathlib import Path

from bench_plate import CORNER_R, PLACEMENTS, PLATE_H, PLATE_W, rotated_size, to_plate

PLATE_T = 4.0  # plate thickness; stiff enough over 25 cm in PLA or PETG
BOSS_H = 6.0  # board clearance above the plate (Pi GPIO pins, probe parts)
WALL = 1.6  # boss wall around the insert hole
ENGRAVE_D = 0.6  # engraving depth
OUTLINE_W = 0.8  # engraved board-outline line width
LABEL_SIZE = 4.5
# screw: (insert hole diameter, insert length)
INSERTS = {"M2": (3.2, 4.0), "M2.5": (3.6, 4.0)}
HOLE_EXTRA = 1.5  # depth beyond the insert, for plastic displaced when pressing


def holes():
    """(x, y, screw) of every board hole, y up."""
    return [
        (cx, PLATE_H - cy, board["screw"])
        for _, board, x, y, rot in PLACEMENTS.values()
        for cx, cy in (to_plate(board, x, y, rot, px, py) for px, py in board["holes"])
    ]


def outlines():
    """(label, x, y, w, h) of every board's footprint, y up, (x, y) its bottom-left."""
    return [
        (label, x, PLATE_H - y - h, w, h)
        for label, board, x, y, rot in PLACEMENTS.values()
        for w, h in [rotated_size(board, rot)]
    ]


def scad_text(label):
    # Labels come from the PLACEMENTS table, not from input; reject anything
    # that would break out of the OpenSCAD string literal anyway.
    if any(c in label for c in '"\\\n'):
        raise ValueError(f"label not safe for OpenSCAD: {label!r}")
    return f'"{label}"'


def engraving():
    lines = []
    for label, x, y, w, h in outlines():
        lines.append(
            f"translate([{x:.3f},{y:.3f}]) difference() {{ square([{w:.3f},{h:.3f}]); "
            f"translate([{OUTLINE_W},{OUTLINE_W}]) square([{w - 2 * OUTLINE_W:.3f},"
            f"{h - 2 * OUTLINE_W:.3f}]); }}"
        )
        lines.append(
            f"translate([{x + w / 2:.3f},{y + h / 2:.3f}]) rotate(90) "
            f'text({scad_text(label)}, size={LABEL_SIZE}, font="Liberation Sans:style=Bold", '
            'halign="center", valign="center");'
        )
    return lines


def model():
    bosses, bores = [], []
    for x, y, screw in holes():
        hole_d, insert_l = INSERTS[screw]
        depth = insert_l + HOLE_EXTRA
        bosses.append(
            f"translate([{x:.3f},{y:.3f},{PLATE_T}]) cylinder(h={BOSS_H}, d={hole_d + 2 * WALL:.2f});"
        )
        bores.append(
            f"translate([{x:.3f},{y:.3f},{PLATE_T + BOSS_H - depth:.3f}]) "
            f"cylinder(h={depth + 1:.3f}, d={hole_d});"
        )
    plate = (
        f"linear_extrude({PLATE_T}) offset(r={CORNER_R}) offset(delta=-{CORNER_R}) "
        f"square([{PLATE_W:.3f},{PLATE_H:.3f}]);"
    )
    engrave = (
        f"translate([0,0,{PLATE_T - ENGRAVE_D}]) linear_extrude({ENGRAVE_D + 1}) union() {{\n  "
        + "\n  ".join(engraving())
        + "\n}"
    )
    return "\n".join(
        [
            "$fn = 64;",
            "difference() {",
            "  union() {",
            "    " + plate,
            *("    " + b for b in bosses),
            "  }",
            *("  " + b for b in bores),
            "  " + engrave,
            "}",
            "",
        ]
    )


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit("usage: bench_plate_scad.py OUT.scad")
    Path(sys.argv[1]).write_text(model(), encoding="utf-8")
