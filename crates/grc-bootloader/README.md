# grc-bootloader

Shared bootloader policy, flash partition layouts, reset-surviving DFU magic
handshake, and USB DFU runner used by `grc-boot-rp2350` and `grc-boot-stm32u5`.

The default build is pure `no_std` with no hardware dependencies so every
layout invariant, vector-table check, and end-to-end `embassy-boot` swap,
verification, confirmation, and rollback sequence runs on the host with
`cargo nextest`.
