//! The memory: the PSRAM next to the chip as overflow, and how close the fast memory inside it came to running out.

use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

use allocator_api2::vec::Vec;
use embassy_futures::yield_now;
use esp_alloc::{ExternalMemory, MemoryCapability};
use esp_hal::{
    peripherals::PSRAM,
    psram::{Psram, PsramConfig},
};

/// 8 MB, slower, and out of reach while flash is used. The heap only turns to it when the fast memory is full, and the
/// Wi-Fi driver never does. Before anything else runs: it changes the clocks of the flash too. Its size, 0 = there is none.
pub fn start_psram(psram: PSRAM<'static>) -> usize {
    let psram = Psram::new(psram, PsramConfig::default());
    let size = psram.raw_parts().1;
    if size > 0 {
        esp_alloc::psram_allocator!(&psram);
    }
    size
}

/// What is free of the fast memory.
pub fn free() -> usize {
    esp_alloc::HEAP.free_caps(MemoryCapability::Internal.into())
}

pub fn free_psram() -> usize {
    esp_alloc::HEAP.free_caps(MemoryCapability::External.into())
}

/// Writes all of the free PSRAM and reads it back, while everything else goes on: how much was right, and wrong.
pub async fn test_psram() -> (usize, usize) {
    const WORDS: usize = 4096;
    let mut blocks = Vec::new_in(ExternalMemory);
    while free_psram() > 64 * 1024 {
        let mut block = Vec::new_in(ExternalMemory);
        if block.try_reserve_exact(WORDS).is_err() {
            break;
        }
        let n = blocks.len() * WORDS;
        block.extend((n..n + WORDS).map(|i| (i as u32).wrapping_mul(0x9E37_79B9)));
        blocks.push(block);
        yield_now().await;
    }
    let (mut right, mut wrong) = (0, 0);
    for (n, block) in blocks.iter().enumerate() {
        for (i, word) in block.iter().enumerate() {
            let good = *word == ((n * WORDS + i) as u32).wrapping_mul(0x9E37_79B9);
            *(if good { &mut right } else { &mut wrong }) += 4;
        }
        yield_now().await;
    }
    (right, wrong)
}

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
    LEAST.fetch_min(free() as u32, Relaxed);
}

/// The least that was free at any look since the start.
pub fn least() -> u32 {
    LEAST.load(Relaxed)
}
