---
status: proposed
---
# `SET_FREQ` rejects frequencies outside the module's band

Today `SET_FREQ` accepts any U32 and hands it to the radio. The Rust stick
returns `VALIDATION_ERROR` for a frequency outside the radio module's band and
does not touch the radio. This is a deliberate behavior change from the F
Prime firmware. The range is a per-board constant, and the frequency still
resets to 437.4 MHz on reboot.
