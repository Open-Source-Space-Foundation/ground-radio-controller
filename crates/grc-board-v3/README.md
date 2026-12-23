# grc-board-v3

The v3 stick firmware (STM32U575, SX1268): pins, USB, Embassy tasks, and panic
handler. What it shares with the v2 is in `grc-board`. Build it with
`make rust-build`. Needs `GRC_VERSION` (the Makefile and the flake set it).

Differences from the v2: the USB serial is the 96-bit UID, DFU handoff uses
`TAMP_BKP0R`/`TAMP_BKP1R` with `SYSRESETREQ`, and the hardware watchdog is
STM32 `IWDG`.
