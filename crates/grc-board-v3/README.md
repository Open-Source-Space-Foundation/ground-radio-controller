# grc-board-v3

The v3 stick firmware (STM32U575, SX1262): pins, USB, Embassy tasks, panic
handler. What it shares with the v2 is in `grc-board`. Build it with
`make rust-build-v3`. Needs `GRC_VERSION` (the Makefile and the flake set it).

Differences from the v2: no remote bootloader entry (`TRIGGER_BOOTLOADER`
reports `BootloaderUnsupported`, as the Zephyr v3 does), the USB serial is the
96-bit UID, and the chip resets with `SYSRESETREQ`.
