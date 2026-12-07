---
status: accepted
---

# The spreading factor is set at run time

A stick boots at SF8, the default of the Zephyr firmware it replaces, and
`SET_SPREADING_FACTOR` changes it to SF7 or back. It is not a build setting,
so an operator never reflashes a stick to change it.

Both are in use: the SF8 default talks to the Zephyr sticks in the field, and
SF7 gives the higher rate the benchmarks measured. The SX126x and SX127x
drivers support both, and the per-frame overhead is the same at each.

Both sticks of a link must use the same one, or neither hears the other. The
setting is not saved: a reboot returns to SF8. Only 7 and 8 are accepted,
because the timeouts and the queue sizes were checked for those two.
