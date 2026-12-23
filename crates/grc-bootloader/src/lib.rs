//! Shared bootloader policy, DFU magic handshake, partition layouts, and USB
//! DFU runner for every GRC stick.
#![cfg_attr(not(test), no_std)]

pub mod layout;

#[cfg(feature = "usb-dfu")]
pub mod dfu;

/// USB vendor id used in DFU mode (matches runtime `0x0028`).
pub const DFU_VID: u16 = 0x0028;

/// USB product id used in DFU mode (distinct from runtime `0x000F` per USB DFU 1.1).
pub const DFU_PID: u16 = 0x0010;

/// USB manufacturer string in DFU mode.
pub const DFU_MANUFACTURER: &str = "F Prime";

/// USB product string in DFU mode.
pub const DFU_PRODUCT: &str = "Ground Radio Controller DFU";

/// First magic word written to a reset-surviving register to enter DFU mode (`"GRCD"`).
pub const DFU_MAGIC_0: u32 = 0x4752_4344;

/// Second magic word (bitwise inverse of [`DFU_MAGIC_0`]) to reject random power-on values.
pub const DFU_MAGIC_1: u32 = !DFU_MAGIC_0;

/// Seconds of inactivity in DFU mode before rebooting back to the active app.
pub const DFU_IDLE_TIMEOUT_S: u64 = 90;

/// Hardware watchdog timeout armed across boot and normal operation, in seconds.
/// Kept below RP2350's 16.7 s hardware ceiling.
pub const WATCHDOG_TIMEOUT_S: u64 = 10;

/// How often the running app feeds the hardware watchdog, in seconds.
pub const WATCHDOG_FEED_INTERVAL_S: u64 = 2;

/// Seconds a newly swapped trial boot waits for host confirmation before
/// resetting so the bootloader rolls back to the previous slot.
pub const TRIAL_CONFIRM_TIMEOUT_S: u64 = 60;

/// Returns whether a pair of reset-surviving register values requests DFU mode.
#[must_use]
pub const fn is_dfu_magic(word0: u32, word1: u32) -> bool {
    word0 == DFU_MAGIC_0 && word1 == DFU_MAGIC_1
}

/// Checks whether the first two words of an `ACTIVE` partition look like a
/// valid ARMv8-M vector table (initial stack pointer inside RAM and a Thumb
/// reset vector inside the active flash slot).
#[must_use]
pub const fn is_valid_vector_table(
    initial_sp: u32,
    reset_vector: u32,
    ram_range: (u32, u32),
    active_range: (u32, u32),
) -> bool {
    let sp_ok =
        initial_sp > ram_range.0 && initial_sp <= ram_range.1 && initial_sp.is_multiple_of(4);
    let pc = reset_vector & !1;
    let thumb = (reset_vector & 1) == 1;
    let pc_ok = thumb && pc >= active_range.0 && pc < active_range.1;
    sp_ok && pc_ok
}

/// Disables SysTick, disables and clears every NVIC interrupt, clears `MSPLIM`
/// to zero, and leaves `PRIMASK` unmasked (`cpsie i`) before jumping into the
/// active application.
///
/// Clearing `MSPLIM` is required on Cortex-M33 with `flip-link`: if the
/// bootloader set `MSPLIM` above the app's stack pointer, `bootload` would
/// raise an immediate stack-overflow fault before the app's reset handler runs.
/// Re-enabling `PRIMASK` after disabling all NVIC/SysTick sources is required
/// because ARM Cortex-M reset defaults to `PRIMASK = 0` and `cortex-m-rt` does
/// not execute `cpsie i` on startup.
///
/// # Safety
///
/// Must only be called immediately before handing control to the application
/// reset vector.
#[cfg(all(feature = "usb-dfu", target_arch = "arm"))]
pub unsafe fn prepare_for_app_jump() {
    // SAFETY: Standard Cortex-M33 SCS register addresses. Interrupts are masked
    // while SysTick and NVIC sources are disabled and cleared, then PRIMASK is
    // restored to 0 (normal reset state) with all IRQ sources still disabled.
    unsafe {
        const SYST_CSR: *mut u32 = 0xE000_E010 as *mut u32;
        const NVIC_ICER0: *mut u32 = 0xE000_E180 as *mut u32;
        const NVIC_ICPR0: *mut u32 = 0xE000_E280 as *mut u32;
        core::arch::asm!("cpsid i", options(nomem, nostack));
        core::ptr::write_volatile(SYST_CSR, 0);
        for i in 0..16_usize {
            core::ptr::write_volatile(NVIC_ICER0.add(i), 0xFFFF_FFFF);
            core::ptr::write_volatile(NVIC_ICPR0.add(i), 0xFFFF_FFFF);
        }
        core::arch::asm!(
            "movs r0, #0",
            "msr MSPLIM, r0",
            "dsb",
            "isb",
            "cpsie i",
            out("r0") _,
            options(nomem, nostack)
        );
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use core::cell::RefCell;
    use embassy_boot::{
        AlignedBuffer, BlockingFirmwareUpdater, BootLoader, BootLoaderConfig,
        FirmwareUpdaterConfig, State,
    };
    use embassy_embedded_hal::flash::partition::BlockingPartition;
    use embassy_sync::blocking_mutex::Mutex;
    use embassy_sync::blocking_mutex::raw::NoopRawMutex;
    use embedded_storage::nor_flash::{
        ErrorType, NorFlash, NorFlashError, NorFlashErrorKind, ReadNorFlash,
    };

    #[derive(Debug)]
    struct FlashErr(NorFlashErrorKind);
    impl NorFlashError for FlashErr {
        fn kind(&self) -> NorFlashErrorKind {
            self.0
        }
    }

    struct MemFlash<const SIZE: usize, const ERASE: usize, const WRITE: usize> {
        mem: [u8; SIZE],
    }

    impl<const SIZE: usize, const ERASE: usize, const WRITE: usize> MemFlash<SIZE, ERASE, WRITE> {
        fn new(fill: u8) -> Self {
            Self { mem: [fill; SIZE] }
        }
    }

    impl<const SIZE: usize, const ERASE: usize, const WRITE: usize> ErrorType
        for MemFlash<SIZE, ERASE, WRITE>
    {
        type Error = FlashErr;
    }

    impl<const SIZE: usize, const ERASE: usize, const WRITE: usize> ReadNorFlash
        for MemFlash<SIZE, ERASE, WRITE>
    {
        const READ_SIZE: usize = 1;
        fn read(&mut self, offset: u32, bytes: &mut [u8]) -> Result<(), Self::Error> {
            let start = offset as usize;
            let end = start + bytes.len();
            if end > SIZE {
                return Err(FlashErr(NorFlashErrorKind::OutOfBounds));
            }
            bytes.copy_from_slice(&self.mem[start..end]);
            Ok(())
        }
        fn capacity(&self) -> usize {
            SIZE
        }
    }

    impl<const SIZE: usize, const ERASE: usize, const WRITE: usize> NorFlash
        for MemFlash<SIZE, ERASE, WRITE>
    {
        const WRITE_SIZE: usize = WRITE;
        const ERASE_SIZE: usize = ERASE;
        fn erase(&mut self, from: u32, to: u32) -> Result<(), Self::Error> {
            let (from, to) = (from as usize, to as usize);
            if from > to || to > SIZE {
                return Err(FlashErr(NorFlashErrorKind::OutOfBounds));
            }
            if !from.is_multiple_of(ERASE) || !to.is_multiple_of(ERASE) {
                return Err(FlashErr(NorFlashErrorKind::NotAligned));
            }
            self.mem[from..to].fill(0xFF);
            Ok(())
        }
        fn write(&mut self, offset: u32, bytes: &[u8]) -> Result<(), Self::Error> {
            let start = offset as usize;
            let end = start + bytes.len();
            if end > SIZE {
                return Err(FlashErr(NorFlashErrorKind::OutOfBounds));
            }
            if !start.is_multiple_of(WRITE) || !bytes.len().is_multiple_of(WRITE) {
                return Err(FlashErr(NorFlashErrorKind::NotAligned));
            }
            self.mem[start..end].copy_from_slice(bytes);
            Ok(())
        }
    }

    #[test]
    fn dfu_magic_requires_both_words() {
        assert!(is_dfu_magic(DFU_MAGIC_0, DFU_MAGIC_1));
        assert!(!is_dfu_magic(0, 0));
        assert!(!is_dfu_magic(0xFFFF_FFFF, 0xFFFF_FFFF));
        assert!(!is_dfu_magic(DFU_MAGIC_0, 0));
        assert!(!is_dfu_magic(0, DFU_MAGIC_1));
    }

    #[test]
    fn vector_table_check_accepts_valid_and_rejects_erased() {
        let ram = layout::STM32U5.ram_range;
        let active = layout::STM32U5.active_range();
        assert!(!is_valid_vector_table(
            0xFFFF_FFFF,
            0xFFFF_FFFF,
            ram,
            active
        ));
        assert!(!is_valid_vector_table(0, 0, ram, active));
        assert!(!is_valid_vector_table(0x2001_0000, active.0, ram, active)); // missing Thumb bit
        assert!(is_valid_vector_table(
            0x2001_0000,
            active.0 + 0x101,
            ram,
            active
        ));
        assert!(is_valid_vector_table(ram.1, active.0 + 0x201, ram, active));
    }

    #[test]
    fn embassy_boot_verifies_python_signed_image_swaps_and_rolls_back() {
        // Test layout modeled on STM32U5 (8 KiB pages, 16 B write) scaled to 3 active pages.
        const PAGE: usize = 8192;
        const WRITE: usize = 16;
        const STATE_OFF: u32 = 0;
        const STATE_LEN: u32 = PAGE as u32;
        const ACTIVE_OFF: u32 = PAGE as u32;
        const ACTIVE_LEN: u32 = (3 * PAGE) as u32;
        const DFU_OFF: u32 = ACTIVE_OFF + ACTIVE_LEN;
        const DFU_LEN: u32 = ACTIVE_LEN + PAGE as u32;
        const TOTAL: usize = (DFU_OFF + DFU_LEN) as usize;

        let flash =
            Mutex::<NoopRawMutex, _>::new(RefCell::new(MemFlash::<TOTAL, PAGE, WRITE>::new(0xFF)));

        // Seed ACTIVE with "old firmware" (all 0x11).
        let old_fw = [0x11_u8; 256];
        {
            let mut active = BlockingPartition::new(&flash, ACTIVE_OFF, ACTIVE_LEN);
            embedded_storage::nor_flash::NorFlash::erase(&mut active, 0, PAGE as u32).unwrap();
            embedded_storage::nor_flash::NorFlash::write(&mut active, 0, &old_fw).unwrap();
        }

        // Signed by `scripts/sign-firmware.py sign --dev v2` over [0x22; 256]
        // (verified for exact parity in test/unit/test_sign_firmware.py).
        let new_fw = [0x22_u8; 256];
        const SIG: [u8; 64] = [
            0xC2, 0x6D, 0x5B, 0xDE, 0x0A, 0xF8, 0x2D, 0xC9, 0x3B, 0xA8, 0x19, 0x66, 0x60, 0xCB,
            0x22, 0xA0, 0xBD, 0xA1, 0x4F, 0x6A, 0x03, 0xC4, 0x06, 0xDC, 0xB5, 0x67, 0x6A, 0x61,
            0xED, 0x76, 0x2F, 0x52, 0x24, 0xA5, 0x5A, 0x74, 0x99, 0xB8, 0xEE, 0x87, 0x92, 0x78,
            0x6A, 0xB1, 0x16, 0xE2, 0xD4, 0x75, 0x94, 0x79, 0xB4, 0x6B, 0x65, 0x33, 0xEC, 0xD6,
            0x70, 0x65, 0xC9, 0xAF, 0xFA, 0xCB, 0x43, 0x08,
        ];
        let mut signed = [0_u8; 320];
        signed[..256].copy_from_slice(&new_fw);
        signed[256..].copy_from_slice(&SIG);

        assert_eq!(signed.len(), new_fw.len() + 64);
        let pubkey: &[u8; 32] = include_bytes!("../../../keys/dev/v2.pub");
        let wrong_pubkey: &[u8; 32] = include_bytes!("../../../keys/dev/v3.pub");

        // Write signed image into DFU and verify with embassy-boot's ed25519-salty backend.
        let mut aligned = [0_u8; WRITE];
        let mut updater = BlockingFirmwareUpdater::new(
            FirmwareUpdaterConfig {
                dfu: BlockingPartition::new(&flash, DFU_OFF, DFU_LEN),
                state: BlockingPartition::new(&flash, STATE_OFF, STATE_LEN),
            },
            &mut aligned,
        );
        updater.write_firmware(0, &signed).unwrap();

        let mut sig = [0_u8; 64];
        let update_len = (signed.len() - 64) as u32;
        updater.read_dfu(update_len, &mut sig).unwrap();

        // Wrong board key must be rejected.
        assert!(
            updater
                .verify_and_mark_updated(wrong_pubkey, &sig, update_len)
                .is_err()
        );

        // Matching board key succeeds and marks SWAP.
        updater
            .verify_and_mark_updated(pubkey, &sig, update_len)
            .unwrap();
        assert_eq!(updater.get_state().unwrap(), State::Swap);

        // First boot swaps DFU into ACTIVE and leaves state as Swap (trial boot).
        let mut buf = AlignedBuffer([0_u8; PAGE]);
        let mut loader = BootLoader::new(BootLoaderConfig {
            active: BlockingPartition::new(&flash, ACTIVE_OFF, ACTIVE_LEN),
            dfu: BlockingPartition::new(&flash, DFU_OFF, DFU_LEN),
            state: BlockingPartition::new(&flash, STATE_OFF, STATE_LEN),
        });
        assert_eq!(loader.prepare_boot(buf.as_mut()).unwrap(), State::Swap);

        let mut got = [0_u8; 256];
        embedded_storage::nor_flash::ReadNorFlash::read(
            &mut BlockingPartition::new(&flash, ACTIVE_OFF, ACTIVE_LEN),
            0,
            &mut got,
        )
        .unwrap();
        assert_eq!(got, new_fw);

        // Second boot without calling mark_booted() rolls back to old_fw and marks Revert.
        assert_eq!(loader.prepare_boot(buf.as_mut()).unwrap(), State::Swap);
        embedded_storage::nor_flash::ReadNorFlash::read(
            &mut BlockingPartition::new(&flash, ACTIVE_OFF, ACTIVE_LEN),
            0,
            &mut got,
        )
        .unwrap();
        assert_eq!(got, old_fw);
        assert_eq!(loader.read_state(buf.as_mut()).unwrap(), State::Revert);
    }
}
