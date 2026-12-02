# HIL bench plate

One plate holds the whole hardware-in-the-loop bench in a row, every USB port
facing down. Left to right: probe 1, stick 1, probe 2, stick 2, and the
Raspberry Pi that runs CI. `test/README.md` covers what the bench is for and how
the tests use it; this page covers making the plate and mounting the boards.

![Wiring view](bench-wiring.png)

![The assembled bench, from above](bench-assembled.jpg)

The plate is 252.8 × 91 mm. Stick geometry comes from the KiCad files in
[proveskit/proves-radio-stick](https://github.com/proveskit/proves-radio-stick)
(V2 and V3), the probe holes from Raspberry Pi drawing RP-008192, and the Pi's
from its mechanical drawing.

## Bill of materials

Everything the bench needs. The plate rows are for the 3D-printed plate (option
1); the laser-cut plate (option 2) swaps the inserts for standoffs.

| Qty | Part | Notes | Cost (Dec 2026) |
| --- | --- | --- | --- |
| 1 | [Raspberry Pi 4 Model B, 2 GB](https://www.mouser.com/en/ProductDetail/Raspberry-Pi/SC01939?qs=T%252BzbugeAwjieYVS2HrrK%2FQ%3D%3D) (or Pi 5) and official USB-C supply | CI runner (Linux, Nix) | $67.50 (Pi only) |
| 1 | [microSD card, 64 GB](https://www.amazon.com/-/en/SANDISK-adaptador-velocidades-inteligentes-computadoras/dp/B0G8KLQ64L) | the Pi's disk | $21.99 |
| 2 | [Raspberry Pi Debug Probe](https://www.mouser.com/en/ProductDetail/Raspberry-Pi/SC0889?qs=amGC7iS6iy9zSCCLsPnjYw%3D%3D) | out of its case, so it screws down; its USB-A→micro-B cable goes to the Pi and its JST-SH cable is the SWD cable to the stick | $24.00 |
| 1 | Radio Stick V3 (STM32U575) | stick 1 | $98.00 |
| 1 | Radio Stick V2 (RP2350) | stick 2 | $40.00 |
| 2 | [Fixed attenuator, 30 dB](https://www.amazon.com/gp/aw/d/B0GHBT37BB), SMA male→female, 50 Ω, ≥ 2 W, DC to ≥ 1 GHz | one on each stick's SMA jack | $19.88 |
| 1 | [SMA male–male jumper](https://www.amazon.com/-/en/exgoofit-pulgadas-paquete-extensor-extensi%C3%B3n/dp/B0CNYW6FGF), 50 Ω (RG316) | joins the two attenuators | $6.99 |
| 2 | [USB-A→USB-C cable](https://www.mcmaster.com/4974T45/) | Pi to each stick | $14.98 |
| 1 | 3D-printed plate, PLA or PETG | [`plate/bench-plate.3mf`](plate/bench-plate.3mf) | not counted |
| 16 | [M2 heat-set insert](https://www.mcmaster.com/94459A120/), 4 mm long, for a 3.2 mm hole | sticks and probes | $9.91 (pack of 50) |
| 4 | [M2.5 heat-set insert](https://www.mcmaster.com/94459A768/), 4 mm long, for a 3.6 mm hole | Pi | $8.18 (pack of 25) |
| 16 | [M2 × 5 mm screw](https://www.mcmaster.com/94017A102/) | sticks and probes | $10.40 (pack of 50) |
| 4 | [M2.5 × 5 mm screw](https://www.mcmaster.com/94017A152/) | Pi | $12.78 (pack of 50) |

**Total, December 2026: $334.61**, counting whole packs of inserts and screws
and leaving out the Pi's power supply and the plate's filament.

A stick must never transmit into a bare antenna port or straight into the other
stick: keep at least 40 dB inline. The two 30 dB attenuators give 60 dB.

[A video of the assembly](https://youtu.be/f1936aF4IJw) shows the inserts being
set and the boards, SWD cables and RF jumper going on.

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
