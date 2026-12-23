# grc-boot-rp2350

`embassy-boot` + `embassy-usb-dfu` bootloader for RP2350 GRC sticks
(`v1`, `v2`, `v5e`).

Lives in the first `112 KiB` of flash (`0x1000_0000`) with the RP2350
`IMAGE_DEF` block. Checks watchdog scratch registers 0 and 1 for the DFU magic
word; on normal boot it runs `embassy-boot` swap/rollback and jumps to `ACTIVE`
at `0x1002_0000`. Select the board key with `--no-default-features --features
board-v1|board-v2|board-v5e` (and optional `prod-keys` or `GRC_BOOT_PUBKEY`).
