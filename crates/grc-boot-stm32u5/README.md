# grc-boot-stm32u5

`embassy-boot` + `embassy-usb-dfu` bootloader for the v3 STM32U575 GRC stick.

Lives in the first `112 KiB` of Bank 1 (`0x0800_0000`). Checks `TAMP_BKP0R` and
`TAMP_BKP1R` for the DFU magic word; on normal boot it runs `embassy-boot`
swap/rollback under `IWDG` and jumps to `ACTIVE` at `0x0802_0000`.
