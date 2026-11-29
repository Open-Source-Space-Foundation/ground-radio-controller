# HIL bench plate

One plate holds the whole hardware-in-the-loop bench in a row, every USB port
facing down. Left to right: probe 1, stick 1, probe 2, stick 2, and the
Raspberry Pi that runs CI. `test/README.md` covers what the bench is for and how
the tests use it; this page covers making the plate and mounting the boards.

![Wiring view](bench-wiring.png)

The plate is 252.8 × 91 mm. Stick geometry comes from the KiCad files in
[proveskit/proves-radio-stick](https://github.com/proveskit/proves-radio-stick)
(V2 and V3), the probe holes from Raspberry Pi drawing RP-008192, and the Pi's
from its mechanical drawing.

## Option 1: 3D print (recommended)

![3D print preview](bench-plate-3d.png)

Print [`plate/bench-plate.3mf`](plate/bench-plate.3mf) flat, bosses up. It
fits a 256 × 256 mm bed (Bambu Lab X1, P1 or A1, not the A1 mini). PLA or PETG
both work. The board outlines and labels are engraved into the top face as an
assembly guide.

Each board hole is a 6 mm boss with a blind hole for a brass heat-set insert,
so the boards screw straight down with no standoffs.

| Qty | Part |
| --- | --- |
| 16 | M2 heat-set insert, 4 mm long, for a 3.2 mm hole (sticks and probes) |
| 4 | M2.5 heat-set insert, 4 mm long, for a 3.6 mm hole (Pi) |
| 16 | M2 × 5 mm screw |
| 4 | M2.5 × 5 mm screw |

Check your inserts' datasheet for the recommended hole diameter. If it differs,
change `INSERTS` in `plate/bench_plate_scad.py` and regenerate.

To set an insert, rest it on the boss and press it in with a soldering iron at
about 220 °C (PLA) or 245 °C (PETG) until it sits flush. A heat-set tip keeps it
square; a conical tip works if you go slowly.

## Option 2: laser cut

Upload [`plate/bench-plate.dxf`](plate/bench-plate.dxf) (mm) to a cutting
service such as SendCutSend. It holds only cuts: the outline and clearance
holes (2.4 mm for M2, 2.9 mm for M2.5). Mount the boards on nylon standoffs, at
least 6 mm tall so the Pi's pins clear the plate: 16 M2 and 4 M2.5, with
screws.

![Cutting template](bench-plate.png)

[`plate/bench-plate.svg`](plate/bench-plate.svg) is the same template 1:1, with
the board outlines and labels in blue for a cutter that can engrave.

## Regenerating

Every file here is generated; don't edit them by hand. Change the scripts in
`plate/` (`bench_plate.py` holds the layout and board geometry) and run:

```sh
nix run .#bench-plate
```

The output is reproducible, so a rebuild changes a committed file only when its
geometry changed. The PNG images are re-rendered only when a source they show
changes (`images.sha256` records which), because rasterizers differ between
machines. A pre-commit hook runs the same command, so CI fails if a committed
file is stale.
