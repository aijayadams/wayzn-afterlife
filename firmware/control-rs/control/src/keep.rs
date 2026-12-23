//! What survives a software restart (an update, a crash), not a power cut: the door's place and state, and what the
//! empty doorway looks like. In RTC memory.

use door_logic::{Pixels, board::Kept, door::Fault};
use esp_hal::ram;

const MAGIC: u32 = 0x5257_4B31;
/// magic, sum, flags, position, fault; then background and noise.
const HEAD: usize = 5;
const WORDS: usize = HEAD + 128;
const POSITION: u32 = 1;
const HOLD: u32 = 2;
const STOWED: u32 = 4;
const BACKGROUND: u32 = 8;
const FAULTS: [Fault; 4] = [Fault::CouldNotOpen, Fault::Oscillation, Fault::InTheWay, Fault::Cycling];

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

fn memory<T>(f: impl FnOnce(&mut [u32; WORDS]) -> T) -> T {
    all(|m| f(m.last_chunk_mut().unwrap()))
}

fn sum(m: &[u32; WORDS]) -> u32 {
    m[2..].iter().fold(0x811C_9DC5, |h, w| (h ^ w).wrapping_mul(0x0100_0193))
}

fn valid(m: &[u32; WORDS]) -> bool {
    m[0] == MAGIC && m[1] == sum(m)
}

/// Makes a change and seals it again. Interrupted halfway, nothing counts.
fn change(f: impl FnOnce(&mut [u32; WORDS])) {
    memory(|m| {
        if !valid(m) {
            *m = [0; WORDS];
        }
        m[0] = 0;
        f(m);
        m[1] = sum(m);
        m[0] = MAGIC;
    });
}

pub fn load() -> Option<Kept> {
    memory(|m| {
        valid(m).then(|| Kept {
            pos: (m[2] & POSITION != 0).then_some(m[3] as i32),
            hold: m[2] & HOLD != 0,
            stowed: m[2] & STOWED != 0,
            fault: (m[4] as usize).checked_sub(1).and_then(|i| FAULTS.get(i).copied()),
        })
    })
}

/// `None`: the door is about to move, so its place is no longer known.
pub fn save(kept: Option<Kept>) {
    change(|m| {
        let Some(kept) = kept else {
            m[2] &= !POSITION;
            return;
        };
        m[2] = m[2] & BACKGROUND
            | if kept.pos.is_some() { POSITION } else { 0 }
            | if kept.hold { HOLD } else { 0 }
            | if kept.stowed { STOWED } else { 0 };
        m[3] = kept.pos.unwrap_or(0) as u32;
        m[4] = FAULTS.iter().position(|f| Some(*f) == kept.fault).map_or(0, |i| i as u32 + 1);
    });
}

pub fn load_background() -> Option<(Pixels, Pixels)> {
    memory(|m| {
        (valid(m) && m[2] & BACKGROUND != 0).then(|| {
            let from = |at: usize| core::array::from_fn(|i| f32::from_bits(m[at + i]));
            (from(HEAD), from(HEAD + 64))
        })
    })
}

pub fn save_background(background: &Pixels, noise: &Pixels) {
    change(|m| {
        for (word, v) in m[HEAD..].iter_mut().zip(background.iter().chain(noise)) {
            *word = v.to_bits();
        }
        m[2] |= BACKGROUND;
    });
}
