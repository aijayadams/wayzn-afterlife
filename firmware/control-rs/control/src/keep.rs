//! What survives a software restart (an update, a crash), not a power cut: the door's place and state, and what the
//! empty doorway looks like. In RTC memory; what is in it is `door_logic::keep`'s.

use door_logic::{
    Pixels,
    board::Kept,
    keep::{self, Memory, WORDS},
};
use esp_hal::ram;

#[ram(unstable(rtc_fast, persistent))]
static mut MEMORY: [u32; OTHER + WORDS] = [0; OTHER + WORDS];
/// The start of it: the C++ firmware keeps the same things there, for its own restarts.
const OTHER: usize = 256;

/// The door may move from here on, so what the C++ firmware knew about its place is no longer true. A build that can't
/// move it leaves that alone: after a trial the C++ firmware goes on where it was.
pub fn may_move() {
    if cfg!(feature = "motor") {
        all(|m| m[..OTHER].fill(0));
    }
}

fn all<T>(f: impl FnOnce(&mut [u32; OTHER + WORDS]) -> T) -> T {
    let memory = &raw mut MEMORY;
    // SAFETY: the only reference to it, and no interrupt comes in between.
    critical_section::with(|_| f(unsafe { &mut *memory }))
}

fn memory<T>(f: impl FnOnce(&mut Memory) -> T) -> T {
    all(|m| f(m.last_chunk_mut().unwrap()))
}

pub fn load() -> Option<Kept> {
    memory(|m| keep::load(m))
}

/// `None`: the door is about to move, so its place is no longer known.
pub fn save(kept: Option<Kept>) {
    memory(|m| keep::save(m, kept));
}

pub fn load_background() -> Option<(Pixels, Pixels)> {
    memory(|m| keep::load_background(m))
}

pub fn save_background(background: &Pixels, noise: &Pixels) {
    memory(|m| keep::save_background(m, background, noise));
}
