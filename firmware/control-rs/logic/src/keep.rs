//! What survives a software restart (an update, a crash), not a power cut: the door's place and state, and what the
//! empty doorway looks like. As words of memory that holds anything at all after a power cut.

use crate::{Pixels, board::Kept, door::Fault};

const MAGIC: u32 = 0x5257_4B31;
/// magic, sum, flags, position, fault; then background and noise.
const HEAD: usize = 5;
pub const WORDS: usize = HEAD + 128;
const POSITION: u32 = 1;
const HOLD: u32 = 2;
const STOWED: u32 = 4;
const BACKGROUND: u32 = 8;
const FAULTS: [Fault; 4] = [Fault::CouldNotOpen, Fault::Oscillation, Fault::InTheWay, Fault::Cycling];

pub type Memory = [u32; WORDS];

fn sum(m: &Memory) -> u32 {
    m[2..].iter().fold(0x811C_9DC5, |h, w| (h ^ w).wrapping_mul(0x0100_0193))
}

fn valid(m: &Memory) -> bool {
    m[0] == MAGIC && m[1] == sum(m)
}

/// Makes a change and seals it again. Interrupted halfway, nothing counts.
fn change(m: &mut Memory, f: impl FnOnce(&mut Memory)) {
    if !valid(m) {
        *m = [0; WORDS];
    }
    m[0] = 0;
    f(m);
    m[1] = sum(m);
    m[0] = MAGIC;
}

pub fn load(m: &Memory) -> Option<Kept> {
    valid(m).then(|| Kept {
        pos: (m[2] & POSITION != 0).then_some(m[3] as i32),
        hold: m[2] & HOLD != 0,
        stowed: m[2] & STOWED != 0,
        fault: (m[4] as usize).checked_sub(1).and_then(|i| FAULTS.get(i).copied()),
    })
}

/// `None`: the door is about to move, so its place is no longer known. The rest stays.
pub fn save(m: &mut Memory, kept: Option<Kept>) {
    change(m, |m| {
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

/// The empty doorway and its noise.
pub fn load_background(m: &Memory) -> Option<(Pixels, Pixels)> {
    (valid(m) && m[2] & BACKGROUND != 0).then(|| {
        let from = |at: usize| core::array::from_fn(|i| f32::from_bits(m[at + i]));
        (from(HEAD), from(HEAD + 64))
    })
}

pub fn save_background(m: &mut Memory, background: &Pixels, noise: &Pixels) {
    change(m, |m| {
        for (word, v) in m[HEAD..].iter_mut().zip(background.iter().chain(noise)) {
            *word = v.to_bits();
        }
        m[2] |= BACKGROUND;
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOME: Kept = Kept { pos: Some(-7), hold: true, stowed: false, fault: Some(Fault::InTheWay) };

    fn filled() -> Memory {
        let mut m = [0xDEAD_BEEF; WORDS];
        save(&mut m, Some(SOME));
        save_background(&mut m, &[17.25; 64], &[0.07; 64]);
        m
    }

    #[test]
    fn everything_comes_back() {
        for fault in FAULTS.map(Some).into_iter().chain([None]) {
            for bits in 0..8 {
                let kept =
                    Kept { pos: (bits & 1 != 0).then_some(13_424), hold: bits & 2 != 0, stowed: bits & 4 != 0, fault };
                let mut m = filled();
                save(&mut m, Some(kept));
                assert_eq!(load(&m), Some(kept));
                assert_eq!(load_background(&m), Some(([17.25; 64], [0.07; 64])), "saved apart from the rest");
            }
        }
    }

    #[test]
    fn a_move_forgets_only_the_place() {
        let mut m = filled();
        save(&mut m, None);
        assert_eq!(load(&m), Some(Kept { pos: None, ..SOME }));
        assert!(load_background(&m).is_some());
    }

    /// A restart in the middle of a write, or memory that lost a bit: better nothing than a wrong place.
    #[test]
    fn one_wrong_bit_and_nothing_counts() {
        let good = filled();
        for bit in 0..WORDS * 32 {
            let mut m = good;
            m[bit / 32] ^= 1 << (bit % 32);
            assert_eq!((load(&m), load_background(&m)), (None, None), "bit {bit}");
        }
    }

    #[test]
    fn after_a_power_cut() {
        for start in [[0; WORDS], [u32::MAX; WORDS], core::array::from_fn(|i| (i as u32).wrapping_mul(2_654_435_761))] {
            assert_eq!((load(&start), load_background(&start)), (None, None));
            let mut m = start;
            save(&mut m, None);
            assert_eq!(load(&m), Some(Kept::default()), "nothing of what was there");
            assert_eq!(load_background(&m), None);
        }
    }
}
