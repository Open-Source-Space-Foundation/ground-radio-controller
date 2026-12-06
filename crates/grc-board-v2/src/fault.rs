//! Fault recovery: the stack limit, the panic handler and the fault handler.
//!
//! Every fault ends in a reset. The stick has no debugger in the field, and a
//! reset brings the USB ports back (architecture sections 6.3 and 14.3).

use core::panic::PanicInfo;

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

/// Resets the whole chip, USB controller included, so the host sees the stick
/// leave and come back. `SYSRESETREQ` resets only the cores on the RP2350 and
/// leaves the USB pull-up on, so the host would never notice.
pub(crate) fn reset() -> ! {
    // SAFETY: the stick is about to reset, so nothing else uses the watchdog
    // afterwards, and the panic and fault paths never return to code that does.
    let watchdog = unsafe { embassy_rp::peripherals::WATCHDOG::steal() };
    embassy_rp::watchdog::Watchdog::new(watchdog).trigger_reset();
    loop {
        cortex_m::asm::wfe();
    }
}

/// Logs the panic over RTT, then resets. It does not wait for USB.
#[panic_handler]
fn panic(info: &PanicInfo<'_>) -> ! {
    defmt::error!("panic: {}", defmt::Display2Format(info));
    reset()
}

// The hard fault entry, in assembly. A stack overflow leaves SP at the stack
// limit, so any push in a Rust prologue would fault again and lock the core up.
// The entry clears the limit, moves SP to the top of the stack (the contents of
// the old stack no longer matter: the stick is about to reset) and only then
// calls Rust. It is the vector table's `HardFault` entry itself.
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
    reset()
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
