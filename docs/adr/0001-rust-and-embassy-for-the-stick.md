---
status: proposed
---
# Rust and Embassy for the stick firmware

The stick relays bytes and has one important command, and F Prime plus Zephyr
have cost us several bugs (CDC ACM truncation and suspend, the `ComQueue`
assert, a pinned STM32 patch) and slow builds. The spike (#74) tests Rust on
Embassy, where interrupt-driven async tasks replace an RTOS. The HIL suite is
the check, and the go or no-go decision is made at the end of the spike. The
satellites keep flying F Prime; only the ground stick changes.
