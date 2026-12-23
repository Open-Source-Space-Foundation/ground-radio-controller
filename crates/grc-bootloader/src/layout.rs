//! Flash partition layouts for every supported GRC microcontroller family.
//!
//! Each layout is checked at compile time against every `embassy-boot`
//! invariant: page alignment, `DFU >= ACTIVE + ERASE_SIZE`, and enough `STATE`
//! words to record `2 + 4 * active_pages` swap and revert markers.

/// Flash partition map for one microcontroller family (0-based offsets from flash base).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FlashLayout {
    /// Memory-mapped base address of flash (`0x1000_0000` on RP2350, `0x0800_0000` on STM32U5).
    pub flash_base: u32,
    /// Total flash capacity seen by the chip flash driver, in bytes.
    pub flash_size: usize,
    /// Minimum flash erase granularity, in bytes.
    pub erase_size: u32,
    /// Minimum flash program granularity, in bytes.
    pub write_size: u32,
    /// Bootloader partition size starting at offset 0, in bytes.
    pub bootloader_size: u32,
    /// Offset of the `BOOTLOADER_STATE` partition from `flash_base`.
    pub state_offset: u32,
    /// Size of the `BOOTLOADER_STATE` partition, in bytes.
    pub state_size: u32,
    /// Offset of the `ACTIVE` application partition from `flash_base`.
    pub active_offset: u32,
    /// Size of the `ACTIVE` application partition, in bytes.
    pub active_size: u32,
    /// Offset of the `DFU` staging partition from `flash_base`.
    pub dfu_offset: u32,
    /// Size of the `DFU` staging partition, in bytes.
    pub dfu_size: u32,
    /// Valid RAM address range `[start, end]` for checking an app's initial stack pointer.
    pub ram_range: (u32, u32),
}

impl FlashLayout {
    /// Absolute memory-mapped start address of the `ACTIVE` partition.
    #[must_use]
    pub const fn active_addr(&self) -> u32 {
        self.flash_base + self.active_offset
    }

    /// Absolute memory-mapped `[start, end)` range of the `ACTIVE` partition.
    #[must_use]
    pub const fn active_range(&self) -> (u32, u32) {
        (self.active_addr(), self.active_addr() + self.active_size)
    }

    /// Asserts every `embassy-boot` alignment, non-overlap, and capacity invariant.
    pub const fn assert_valid(&self) {
        assert!(self.erase_size > 0 && self.write_size > 0);
        assert!(self.erase_size.is_multiple_of(self.write_size));
        assert!(self.bootloader_size.is_multiple_of(self.erase_size));
        assert!(self.state_offset.is_multiple_of(self.erase_size));
        assert!(self.state_size.is_multiple_of(self.erase_size));
        assert!(self.active_offset.is_multiple_of(self.erase_size));
        assert!(self.active_size.is_multiple_of(self.erase_size));
        assert!(self.dfu_offset.is_multiple_of(self.erase_size));
        assert!(self.dfu_size.is_multiple_of(self.erase_size));
        assert!(self.bootloader_size <= self.state_offset);
        assert!(self.state_offset + self.state_size <= self.active_offset);
        assert!(self.active_offset + self.active_size <= self.dfu_offset);
        assert!((self.dfu_offset + self.dfu_size) as usize <= self.flash_size);
        // embassy-boot requires DFU >= ACTIVE + 1 erase page.
        assert!(self.dfu_size >= self.active_size + self.erase_size);
        // embassy-boot state partition invariant: 2 + 4 * pages <= state_size / write_size.
        let pages = self.active_size / self.erase_size;
        assert!(2 + 4 * pages <= self.state_size / self.write_size);
    }
}

/// Partition map for RP2350 sticks (v1, v2, v5e): 16 MiB QSPI flash, 4 KiB erase.
///
/// Mirrors `crates/grc-boot-rp2350/memory.x` and `crates/grc-rp2350/memory.x`.
pub const RP2350: FlashLayout = FlashLayout {
    flash_base: 0x1000_0000,
    flash_size: 16 * 1024 * 1024,
    erase_size: 4 * 1024,
    write_size: 1,
    bootloader_size: 112 * 1024,
    state_offset: 112 * 1024,
    state_size: 16 * 1024,
    active_offset: 128 * 1024,
    active_size: 512 * 1024,
    dfu_offset: 640 * 1024,
    dfu_size: 516 * 1024,
    ram_range: (0x2000_0000, 0x2008_2000),
};

/// Partition map for STM32U575 sticks (v3): 2 MiB dual-bank flash, 8 KiB erase, 16 B write.
///
/// Bootloader, state, and active reside in Bank 1 (`0x0800_0000..0x0810_0000`);
/// DFU starts cleanly at Bank 2 (`0x0810_0000`). Mirrors
/// `crates/grc-boot-stm32u5/memory.x` and `crates/grc-board-v3/memory.x`.
pub const STM32U5: FlashLayout = FlashLayout {
    flash_base: 0x0800_0000,
    flash_size: 2 * 1024 * 1024,
    erase_size: 8 * 1024,
    write_size: 16,
    bootloader_size: 112 * 1024,
    state_offset: 112 * 1024,
    state_size: 16 * 1024,
    active_offset: 128 * 1024,
    active_size: 512 * 1024,
    dfu_offset: 1024 * 1024,
    dfu_size: 520 * 1024,
    ram_range: (0x2000_0000, 0x200C_0000),
};

const _: () = {
    RP2350.assert_valid();
    STM32U5.assert_valid();
};
