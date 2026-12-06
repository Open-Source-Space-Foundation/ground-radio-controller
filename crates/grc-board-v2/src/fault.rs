//! Fault recovery: the stack limit, the panic handler and the fault handler.
//!
//! Every fault ends in a reset. The stick has no debugger in the field, and a
//! reset brings the USB ports back (architecture sections 6.3 and 14.3).

use core::panic::PanicInfo;
use cortex_m_rt::exception;

/// Start of RAM. `flip-link` puts the stack at the bottom, so this is the
/// lowest address the stack may reach.
const STACK_LIMIT: u32 = 0x2000_0000;

/// Sets the main stack limit. Call it first in `main`: `embassy-rp` already
/// owns cortex-m-rt's `__pre_init` hook, so this runs just after RAM is
/// initialized instead. An overflow then raises a stack-overflow fault at the
/// first push below the limit instead of corrupting memory.
pub(crate) fn set_stack_limit() {
    // SAFETY: writing MSPLIM has no memory effects, and STACK_LIMIT is the
    // start of RAM, below the stack pointer.
    unsafe {
        core::arch::asm!(
            "msr MSPLIM, {limit}",
            limit = in(reg) STACK_LIMIT,
            options(nomem, nostack, preserves_flags)
        );
    }
}

/// Logs the panic over RTT, then resets. It does not wait for USB.
#[panic_handler]
fn panic(info: &PanicInfo<'_>) -> ! {
    defmt::error!("panic: {}", defmt::Display2Format(info));
    cortex_m::peripheral::SCB::sys_reset()
}

/// Any hard fault, including a stack overflow, resets the stick.
#[exception]
unsafe fn HardFault(_frame: &cortex_m_rt::ExceptionFrame) -> ! {
    defmt::error!("hard fault");
    cortex_m::peripheral::SCB::sys_reset()
}

/// Recurses until the stack limit trips. For the `fault-test-overflow`
/// feature only.
#[cfg(feature = "fault-test-overflow")]
#[inline(never)]
#[allow(unconditional_recursion)] // the point of the test
pub(crate) fn overflow_stack(depth: u32) -> u32 {
    let pad = [depth as u8; 64];
    let next = overflow_stack(depth.wrapping_add(1));
    next.wrapping_add(u32::from(core::hint::black_box(pad)[0]))
}
