---
status: accepted
---

# Unified signed A/B firmware updates with `embassy-boot` and USB DFU

Remote flashing currently reboots RP2350 sticks into ROM BOOTSEL (`picotool`
and UF2), which leaves the v3 (STM32U575) unsupported and provides no automatic
rollback if a broken image is flashed to a remote station.

Every stick will boot through a shared `embassy-boot` and `embassy-usb-dfu`
bootloader using two application slots (A/B, no Golden slot):

- **Entry:** The existing arm-then-trigger commands (`ARM_BOOTLOADER`,
  `TRIGGER_BOOTLOADER`) write a magic word to a reset-surviving register
  (watchdog scratch on RP2350, `TAMP_BKPxR` on STM32U575) and reset the chip.
  The bootloader sees and clears the magic, enters USB DFU mode, and reboots
  back to the active image if no upload starts within an idle timeout.
- **Transport in the bootloader:** USB DFU runs inside the bootloader rather
  than the live application, so all boards flash identically with `dfu-util`
  while normal-mode USB descriptors stay limited to the control and data ports.
- **Signed updates:** Images carry an appended 64-byte Ed25519 signature
  verified with `ed25519-salty` before the bootloader marks the DFU slot for
  swap. Per-board public keys also prevent flashing the wrong board's binary.
- **Host-gated rollback:** A swapped image runs as a trial boot guarded by a
  hardware watchdog and a confirmation deadline. The stick calls `mark_booted`
  only after the host confirms it over the control port; a crash, hang, or
  unconfirmed boot rolls back automatically to the previous slot.

## Considered options

- **MCUboot (as in `proves-core-reference`):** Fits Zephyr projects, but would
  reintroduce a C or Zephyr build path and per-chip flash HAL maintenance into
  a pure Rust/Embassy workspace while still requiring an update transport.
- **Per-chip ROM bootloaders (RP2350 BOOTSEL + STM32U575 system memory DFU):**
  Smallest diff and no flash partitioning, but gives no A/B rollback, no idle
  timeout out of bootloader mode, and different host tools per MCU family.
- **USB DFU inside the running app:** Erasing external QSPI sectors on RP2350
  stalls XIP and masks interrupts for tens of milliseconds, risking USB and
  radio faults, and exposes a DFU interface during normal operation.
- **A/B/Golden (three slots):** Adds custom copy-on-recovery logic outside
  stock `embassy-boot` and risks a never-updated Golden image drifting out of
  sync with the GDS dictionary.

## Consequences

- Flash on every board is partitioned into bootloader, state, active, and DFU
  slots, and application `memory.x` files link at the active slot offset.
- Initial provisioning of a blank stick still uses BOOTSEL or SWD once to load
  the bootloader and first image.
- `embassy-boot` verifies signatures in the updater before marking a swap, not
  on every cold boot; this authenticates USB updates without locking down SWD
  on the bench.
- CI and releases keep reproducible unsigned builds in Nix, using dev keys on
  PRs and the HIL bench and production signing keys in the release workflow.
  The production-keyed bootloaders are built in Nix from the committed
  `keys/prod/*.pub`, so the signing seeds reach only the stdlib signer and
  never a build script or proc macro.
