//! How close the memory came to running out.

use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

const PAINT: u32 = 0x5AFE_57AC;
/// Left alone: the guard at the end of the stack, and what this function itself uses.
const MARGIN: usize = 1024;

unsafe extern "C" {
    static mut _stack_end_cpu0: u32;
}

static LEAST: AtomicU32 = AtomicU32::new(u32::MAX);

/// Fills the unused part of the main stack, so that [`stack_never_used`] can tell. Before anything else runs.
#[inline(never)]
pub fn paint_stack() {
    let sp: usize;
    // SAFETY: only reads the register.
    unsafe { core::arch::asm!("mv {}, sp", out(reg) sp, options(nomem, nostack)) };
    let top = sp - MARGIN;
    let mut at = &raw mut _stack_end_cpu0 as usize + MARGIN;
    while at < top {
        // SAFETY: below everything that is on this stack now, above its guard, and nothing else is there.
        unsafe { (at as *mut u32).write_volatile(PAINT) };
        at += 4;
    }
}

/// Bytes of the main stack that nothing has touched since the start.
pub fn stack_never_used() -> usize {
    let from = &raw mut _stack_end_cpu0 as usize + MARGIN;
    // SAFETY: only reads, inside the stack.
    MARGIN + (0..).take_while(|i| unsafe { ((from + i * 4) as *const u32).read_volatile() } == PAINT).count() * 4
}

/// Called often. The network's buffers come and go within milliseconds.
pub fn look() {
    LEAST.fetch_min(esp_alloc::HEAP.free() as u32, Relaxed);
}

/// The least that was free at any look since the start.
pub fn least() -> u32 {
    LEAST.load(Relaxed)
}
