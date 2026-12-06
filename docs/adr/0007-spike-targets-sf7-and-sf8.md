---
status: proposed
---

# The spike targets both SF7 and SF8

The spreading factor is a setting, not a constant, and the spike is
measured at both SF7 and SF8.

The CI images, which the bench tests flash, run SF8, the committed default
in the `lib/fprime-zephyr` submodule. The local builds behind the 607 B/s
baseline run SF7. Both are in use, and a stick that can only do one would
not talk to the other's peers. The SX126x and `lora-phy` support both, and
P2 measured the same per-frame overhead at each.

The cost is a second baseline: the Zephyr rate at SF8 has to be measured the
same way as the SF7 one before the port can be compared with it.
