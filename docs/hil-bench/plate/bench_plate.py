"""Write the HIL bench plate as 1:1 SVGs (mm): a cutting template and a wiring view.

Cutting template: red hairlines are cuts (plate outline, clearance holes); blue
is engraving (board outlines, port labels). The wiring view adds the USB, SWD
and RF cables on top, for reference only; don't send it to the cutter.

Stick geometry comes from proveskit/proves-radio-stick (V2 and V3 KiCad files).
Pi 4 holes and power port are from its mechanical drawing; the Pi's USB
position is approximate.
"""

import sys
from pathlib import Path

CORNER_R = 3.0  # matches the Pi's own corner radius
CUT, ENGRAVE = "#ff0000", "#0000ff"
WIRES = {"USB": "#222222", "SWD": "#1a9850", "RF": "#e66101", "PWR": "#d7191c"}

# Clearance-hole diameters for each screw size.
CLEARANCE = {"M2": 2.4, "M2.5": 2.9}

# Boards: origin = outline top-left, x right, y down, unrotated.
STICK_SIZE = (80.50, 32.89)
STICK_HOLES = [(3.00, 16.45), (3.00, 27.70), (77.50, 2.70), (77.50, 27.70)]
STICK_V3 = {
    "size": STICK_SIZE,
    "holes": STICK_HOLES,
    "screw": "M2",
    "ports": {"SMA": (4.20, 4.31), "USB": (76.48, 14.59), "SWD": (61.00, 2.90)},
}
STICK_V2 = {
    "size": STICK_SIZE,
    "holes": STICK_HOLES,
    "screw": "M2",
    "ports": {"SMA": (4.20, 4.31), "USB": (76.48, 14.59), "SWD": (60.86, 22.82)},
}
# Pi 4 Model B, GPIO header along y = 0, USB/Ethernet edge at x = 85, USB-C
# power on the y = 56 edge 11.2 mm from the corner. Same holes as a Pi 5.
PI4 = {
    "size": (85.0, 56.0),
    "holes": [(3.5, 3.5), (61.5, 3.5), (3.5, 52.5), (61.5, 52.5)],
    "screw": "M2.5",
    "ports": {"USB": (85.0, 28.0), "PWR": (11.2, 56.0)},
}
# Raspberry Pi Debug Probe bare PCB (out of its case), from its mechanical
# drawing RP-008192: micro-USB on the x = 0 edge, the two JST-SH ports on the
# x = 32 edge. Which of the two is "D" isn't on the drawing.
PROBE = {
    "size": (32.0, 22.0),
    "holes": [(4.5, 2.5), (27.5, 2.5), (4.5, 19.5), (27.5, 19.5)],
    "screw": "M2",
    "ports": {"USB": (0.0, 11.0), "SWD": (32.0, 11.0)},
}

# Layout: one row, left to right probe 1, stick 1, probe 2, stick 2, Pi,
# bottoms aligned, every USB port facing down.
# - USB: each cable drops to its own bus below the row and runs right to the
#   Pi. The leftmost board takes the lowest bus and the Pi's rightmost port,
#   so no two USB cables cross.
# - Sticks are rotated 90 degrees: USB-C at the bottom, SMA at the top right.
#   Probes are rotated 270 degrees: micro-USB at the bottom, SWD at the top.
# - SWD: probe 2 reaches stick 2's SWD (left side) through the gap between
#   them. Stick 1's SWD is on its right side, so probe 1's cable goes over
#   stick 1 and down the gap on its right, crossing under the RF jumper.
# - The Pi's USB-C power port ends up on its left edge near the top, so the
#   gap between stick 2 and the Pi is wide enough for the plug and its bend,
#   and the power cable leaves over the top edge of the plate.
# The plate is exactly as tall as the Pi (its holes are 3.5 mm from the top
# and bottom edges); MARGIN pads only the left and right ends so the outer
# probe and Pi holes keep a few mm of material to the edge.
MARGIN = 3.0
GAP = 12.0
PI_GAP = 45.0
STICK_W, STICK_H = STICK_SIZE
PI_W, PI_H = PI4["size"]
PROBE_H, PROBE_W = PROBE["size"]  # standing upright
# The sticks' bottom holes are 3 mm from their edge and the Pi's are 3.5 mm;
# EDGE keeps enough material above and below them for the cutter and for screws.
EDGE = 3.0
BASE_Y = EDGE + PI_W  # bottom edge of every board
PLATE_W = 2 * MARGIN + 2 * PROBE_W + 2 * STICK_H + PI_H + 3 * GAP + PI_GAP
PLATE_H = EDGE + PI_W + EDGE
# The wiring view draws cables beyond the plate: RF and power above, the USB
# buses and the legend below.
WIRING_PAD_TOP, WIRING_PAD_BOTTOM = 25.0, 50.0
PROBE_ONE_X = MARGIN
STICK_ONE_X = PROBE_ONE_X + PROBE_W + GAP
PROBE_TWO_X = STICK_ONE_X + STICK_H + GAP
STICK_TWO_X = PROBE_TWO_X + PROBE_W + GAP
PI_X = STICK_TWO_X + STICK_H + PI_GAP

# (label, board, x, y, rotation in degrees clockwise: 0, 90, 180 or 270)
PLACEMENTS = {
    "probe one": ("probe 1", PROBE, PROBE_ONE_X, BASE_Y - PROBE_H, 270),
    "one": ("stick 1", STICK_V3, STICK_ONE_X, BASE_Y - STICK_W, 90),
    "probe two": ("probe 2", PROBE, PROBE_TWO_X, BASE_Y - PROBE_H, 270),
    "two": ("stick 2", STICK_V2, STICK_TWO_X, BASE_Y - STICK_W, 90),
    "pi": ("Pi", PI4, PI_X, BASE_Y - PI_W, 90),
}
# Engraved areas for parts without mounting holes.
PADS = {}


def rotated_size(board, rot):
    w, h = board["size"]
    return (h, w) if rot in (90, 270) else (w, h)


def to_plate(board, x, y, rot, px, py):
    w, h = board["size"]
    if rot == 0:
        return x + px, y + py
    if rot == 90:
        return x + h - py, y + px
    if rot == 180:
        return x + w - px, y + h - py
    if rot == 270:
        return x + py, y + w - px
    raise ValueError(f"unsupported rotation {rot}")


def port(key, name):
    _, board, x, y, rot = PLACEMENTS[key]
    return to_plate(board, x, y, rot, *board["ports"][name])


def board_svg(label, board, x, y, rot):
    w, h = rotated_size(board, rot)
    d = CLEARANCE[board["screw"]]
    parts = [
        (
            f'<rect x="{x:.2f}" y="{y:.2f}" width="{w:.2f}" height="{h:.2f}" '
            f'fill="none" stroke="{ENGRAVE}" stroke-width="0.2"/>'
        ),
        (
            f'<text x="{x + w / 2:.2f}" y="{y + h / 2:.2f}" font-size="4" '
            f'text-anchor="middle" fill="{ENGRAVE}">{label} ({board["screw"]})</text>'
        ),
    ]
    for px, py in board["holes"]:
        cx, cy = to_plate(board, x, y, rot, px, py)
        parts.append(
            f'<circle cx="{cx:.2f}" cy="{cy:.2f}" r="{d / 2:.2f}" '
            f'fill="none" stroke="{CUT}" stroke-width="0.1"/>'
        )
    for name, (px, py) in board["ports"].items():
        cx, cy = to_plate(board, x, y, rot, px, py)
        parts.append(
            f'<text x="{cx:.2f}" y="{cy + 1:.2f}" font-size="3" '
            f'text-anchor="middle" fill="{ENGRAVE}">{name}</text>'
        )
    return parts


def pad_svg(label, x, y, w, h):
    return [
        (
            f'<rect x="{x:.2f}" y="{y:.2f}" width="{w:.2f}" height="{h:.2f}" fill="none" '
            f'stroke="{ENGRAVE}" stroke-width="0.2" stroke-dasharray="2 1"/>'
        ),
        (
            f'<text x="{x + w / 2:.2f}" y="{y + h / 2 + 1.5:.2f}" font-size="4" '
            f'text-anchor="middle" fill="{ENGRAVE}">{label}</text>'
        ),
    ]


def wire(kind, points):
    path = " ".join(f"{x:.2f},{y:.2f}" for x, y in points)
    return (
        f'<polyline points="{path}" fill="none" stroke="{WIRES[kind]}" '
        'stroke-width="1.2" stroke-linejoin="round" stroke-opacity="0.8"/>'
    )


def wiring():
    """Cable routes: (kind, points). Orthogonal; only SWD 1 crosses RF."""
    pi_x, pi_y = port("pi", "USB")
    usb = [("probe one", 18.0), ("one", 6.0), ("probe two", -6.0), ("two", -18.0)]
    routes = []
    for depth, (key, offset) in enumerate(usb):
        bus_y = BASE_Y + 24.0 - 6.0 * depth
        x, y = port(key, "USB")
        routes.append(
            ("USB", [(x, y), (x, bus_y), (pi_x + offset, bus_y), (pi_x + offset, pi_y)])
        )

    probe_one_swd, probe_two_swd = port("probe one", "SWD"), port("probe two", "SWD")
    swd_one, swd_two = port("one", "SWD"), port("two", "SWD")
    sma_one, sma_two = port("one", "SMA"), port("two", "SMA")
    gap_one = STICK_ONE_X + STICK_H + GAP / 2
    gap_two = PROBE_TWO_X + PROBE_W + GAP / 2
    over_y = BASE_Y - STICK_W - 10.0
    rf_y = BASE_Y - STICK_W - 20.0
    routes += [
        (
            "SWD",
            [
                probe_one_swd,
                (probe_one_swd[0], over_y),
                (gap_one, over_y),
                (gap_one, swd_one[1]),
                swd_one,
            ],
        ),
        (
            "SWD",
            [
                probe_two_swd,
                (probe_two_swd[0], probe_two_swd[1] - 6),
                (gap_two, probe_two_swd[1] - 6),
                (gap_two, swd_two[1]),
                swd_two,
            ],
        ),
        ("RF", [sma_one, (sma_one[0], rf_y), (sma_two[0], rf_y), sma_two]),
    ]
    pwr = port("pi", "PWR")
    pwr_x = pwr[0] - PI_GAP / 2
    routes.append(("PWR", [pwr, (pwr_x, pwr[1]), (pwr_x, -WIRING_PAD_TOP)]))
    return routes


def legend():
    rows = [
        ("USB", "USB"),
        ("SWD", "SWD (probe D port to stick JST-SH)"),
        ("RF", "RF: 30 dB attenuator on each SMA, jumper between"),
        ("PWR", "Pi USB-C power, out over the top edge"),
    ]
    parts = []
    for i, (kind, text) in enumerate(rows):
        y = PLATE_H + WIRING_PAD_BOTTOM - 4.5 * len(rows) - 2.0 + i * 4.5
        parts += [
            (
                f'<line x1="{MARGIN}" y1="{y}" x2="{MARGIN + 8}" y2="{y}" '
                f'stroke="{WIRES[kind]}" stroke-width="1.2"/>'
            ),
            f'<text x="{MARGIN + 10}" y="{y + 1.2}" font-size="3.2">{text}</text>',
        ]
    return parts


def plate_svg(with_wiring):
    body = [
        (
            f'<rect x="0" y="0" width="{PLATE_W:.2f}" height="{PLATE_H:.2f}" rx="{CORNER_R}" '
            f'fill="none" stroke="{CUT}" stroke-width="0.1"/>'
        )
    ]
    for placement in PLACEMENTS.values():
        body += board_svg(*placement)
    for label, rect in PADS.items():
        body += pad_svg(label, *rect)
    if with_wiring:
        body += [wire(kind, points) for kind, points in wiring()] + legend()
    top, bottom = (WIRING_PAD_TOP, WIRING_PAD_BOTTOM) if with_wiring else (0.0, 0.0)
    height = PLATE_H + top + bottom
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" width="{PLATE_W:.2f}mm" '
        f'height="{height:.2f}mm" viewBox="0 {-top:.2f} {PLATE_W:.2f} {height:.2f}" '
        'font-family="sans-serif">\n' + "\n".join(body) + "\n</svg>\n"
    )


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit("usage: bench_plate.py CUT.svg WIRING.svg")
    Path(sys.argv[1]).write_text(plate_svg(with_wiring=False), encoding="utf-8")
    Path(sys.argv[2]).write_text(plate_svg(with_wiring=True), encoding="utf-8")
