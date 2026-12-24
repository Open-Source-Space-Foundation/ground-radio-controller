//! Fault recovery: the stack limit, the panic handler and the fault handler.
//!
//! Every fault ends in a reset. The stick has no debugger in the field, and a
//! reset brings the USB ports back (architecture sections 6.3 and 14.3). The
//! only part that differs between chips is the reset itself, so a board gives
//! [`crate::fault_handlers!`] its reset function and gets the handlers.

#[cfg(target_arch = "arm")]
unsafe extern "C" {
    /// The start of RAM, from the board's `memory.x`.
    static __grc_ram_start: u8;
}

/// Sets the main stack limit, so an overflow raises a stack-overflow fault at
/// the first push below the limit instead of corrupting memory. Call it first
/// in `main`. `flip-link` puts the stack at the bottom of RAM, so the start of
/// RAM is the lowest address the stack may reach.
#[cfg(target_arch = "arm")]
pub fn set_stack_limit() {
    // Only the address of the linker symbol is taken, never its value.
    let limit = core::ptr::addr_of!(__grc_ram_start) as u32;
    // SAFETY: writing MSPLIM has no memory effects, and the limit is the start
    // of RAM, below the stack pointer.
    unsafe {
        core::arch::asm!(
            "msr MSPLIM, {limit}",
            limit = in(reg) limit,
            options(nomem, nostack, preserves_flags)
        );
    }
}

/// Defines the panic handler and the hard fault vector, both ending in
/// `$reset`, a `fn() -> !` that resets the whole chip, USB controller
/// included, so the host sees the stick leave and come back.
///
/// The hard fault entry is assembly: a stack overflow leaves SP at the stack
/// limit, so any push in a Rust prologue would fault again and lock the core
/// up. The entry clears the limit, moves SP to the top of the stack (the old
/// stack no longer matters: the stick is about to reset) and only then calls
/// Rust.
#[macro_export]
macro_rules! fault_handlers {
    ($reset:path) => {
        /// Logs the panic over RTT, then resets. It does not wait for USB.
        #[panic_handler]
        fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
            defmt::error!("panic: {}", defmt::Display2Format(info));
            $reset()
        }

        /// The hard fault vector.
        ///
        /// # Safety
        ///
        /// Only the core calls it, as the hard fault exception.
        #[unsafe(export_name = "HardFault")]
        #[unsafe(naked)]
        unsafe extern "C" fn hard_fault() -> ! {
            core::arch::naked_asm!(
                "movs r0, #0",
                "msr MSPLIM, r0",
                "ldr r0, =_stack_start",
                "mov sp, r0",
                "b {handler}",
                handler = sym hard_fault_reset,
            )
        }

        /// Any hard fault, including a stack overflow, resets the stick.
        extern "C" fn hard_fault_reset() -> ! {
            defmt::error!("hard fault");
            $reset()
        }
    };
}

/// Recurses until the stack limit trips. For the `fault-test-overflow`
/// feature only.
#[cfg(feature = "fault-test-overflow")]
#[inline(never)]
#[allow(unconditional_recursion)] // the point of the test
pub fn overflow_stack(depth: u32) -> u32 {
    let pad = [depth as u8; 64];
    let next = overflow_stack(depth.wrapping_add(1));
    next.wrapping_add(u32::from(
        core::hint::black_box(pad).first().copied().unwrap_or(0),
    ))
}
