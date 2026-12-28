//! What survives a software restart (an update, a crash), not a power cut: the door's place and state, and what the
//! empty doorway looks like. In RTC memory; what is in it is `door_logic::keep`'s.

use alloc::{string::String, vec::Vec};
use core::fmt::{self, Write};

use door_logic::{
    Pixels,
    board::Kept,
    keep::{self, Memory, WORDS},
};
use esp_hal::ram;

#[ram(unstable(rtc_fast, persistent))]
static mut MEMORY: [u32; ALL] = [0; ALL];
const ALL: usize = OTHER + WORDS + CRASH;
/// The last crash, in words: a mark, how long the text is, and the text.
const CRASH: usize = 2 + 60;
const CRASHED: u32 = 0x4352_5331;
/// The start of it: the firmware up to 2026.12.28 written in C++ kept the same things there.
const OTHER: usize = 256;

/// The door may move from here on, so what the C++ firmware knew about its place is no longer true. A build that can't
/// move it leaves that alone: after a trial the C++ firmware goes on where it was.
pub fn may_move() {
    if cfg!(feature = "motor") {
        all(|m| m[..OTHER].fill(0));
    }
}

fn all<T>(f: impl FnOnce(&mut [u32; ALL]) -> T) -> T {
    let memory = &raw mut MEMORY;
    // SAFETY: the only reference to it, and no interrupt comes in between.
    critical_section::with(|_| f(unsafe { &mut *memory }))
}

fn memory<T>(f: impl FnOnce(&mut Memory) -> T) -> T {
    all(|m| f(m[OTHER..].first_chunk_mut().unwrap()))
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

/// For the panic handler: the text goes straight to memory, word by word.
struct Note<'a>(&'a mut [u32], usize);

impl Write for Note<'_> {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for b in s.bytes().filter(|b| (b' '..=b'~').contains(b)) {
            let Some(word) = self.0.get_mut(self.1 / 4) else { break };
            let shift = 8 * (self.1 % 4);
            *word = *word & !(0xFF << shift) | (b as u32) << shift;
            self.1 += 1;
        }
        Ok(())
    }
}

pub fn note_crash(what: fmt::Arguments) {
    all(|m| {
        let [mark, len, text @ ..] = &mut m[OTHER + WORDS..] else { return };
        *mark = 0;
        let mut note = Note(text, 0);
        let _ = note.write_fmt(what);
        *len = note.1 as u32;
        *mark = CRASHED;
    });
}

/// Why it restarted, if it crashed. Told once.
pub fn last_crash() -> Option<String> {
    all(|m| {
        let [mark, len, text @ ..] = &mut m[OTHER + WORDS..] else { return None };
        if core::mem::take(mark) != CRASHED {
            return None;
        }
        let bytes: Vec<u8> = text.iter().flat_map(|w| w.to_le_bytes()).take(*len as usize).collect();
        Some(String::from_utf8_lossy(&bytes).into_owned())
    })
}
