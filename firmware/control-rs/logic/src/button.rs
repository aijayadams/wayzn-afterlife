//! The door's button while nothing moves.

use crate::since;

const DEBOUNCE_MS: u32 = 30;
/// Held this long: the door can be claimed again.
pub const CLAIM_MS: u32 = 5_000;
/// Held this long: factory reset.
pub const RESET_MS: u32 = 15_000;
/// A press for the door is shorter than this.
const PRESS_MS: u32 = 3_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Press,
    /// Let go after so many ms, [`CLAIM_MS`] or more.
    Held(u32),
}

#[derive(Clone, Debug, Default)]
pub struct Button {
    down: bool,
    same: u32,
    since: u32,
    /// This press stopped a move: letting go asks for nothing.
    stopper: bool,
}

impl Button {
    /// After a move, during which the move itself watched the button.
    pub fn after_move(&mut self, down: bool, now: u32) {
        *self = Self { down, same: now, since: now, stopper: down };
    }

    /// Often. `Some` when the button is let go.
    pub fn poll(&mut self, down: bool, now: u32) -> Option<Event> {
        if down == self.down {
            self.same = now;
            return None;
        }
        if since(now, self.same) < DEBOUNCE_MS {
            return None;
        }
        self.down = down;
        self.same = now;
        if down {
            self.since = now;
            return None;
        }
        let held = since(now, self.since);
        let stopper = core::mem::take(&mut self.stopper);
        if held >= CLAIM_MS { Some(Event::Held(held)) } else { (!stopper && held < PRESS_MS).then_some(Event::Press) }
    }

    /// How long it has been held, 0 = it isn't.
    pub fn held_for(&self, now: u32) -> u32 {
        if self.down { since(now, self.since) } else { 0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pressed for so long, asked every 10 ms. The button's times start at a point where the clock wraps.
    fn held(b: &mut Button, ms: u32) -> Option<Event> {
        let start = u32::MAX - 1000;
        let at = |t: u32| start.wrapping_add(t);
        assert_eq!(b.poll(false, at(0)), None);
        for t in (10..=ms).step_by(10) {
            assert_eq!(b.poll(true, at(t)), None, "nothing until it is let go");
        }
        (10..=100).step_by(10).find_map(|t| b.poll(false, at(ms + t)))
    }

    #[test]
    fn short_long_and_very_long() {
        let b = || Button::default();
        assert_eq!(held(&mut b(), 20), None, "a contact that bounces");
        assert_eq!(held(&mut b(), 60), Some(Event::Press));
        assert_eq!(held(&mut b(), 2950), Some(Event::Press));
        assert_eq!(held(&mut b(), 3100), None, "too long for the door, too short for anything else");
        assert_eq!(held(&mut b(), 4900), None);
        assert!(matches!(held(&mut b(), 5100), Some(Event::Held(CLAIM_MS..RESET_MS))));
        assert!(matches!(held(&mut b(), 15100), Some(Event::Held(RESET_MS..))));
    }

    #[test]
    fn a_press_that_stopped_a_move() {
        let mut b = Button::default();
        b.after_move(true, 1000);
        assert_eq!((1010..1500).step_by(10).find_map(|t| b.poll(false, t)), None);
        assert_eq!(b.held_for(1500), 0);
        b.poll(false, 2000);
        assert_eq!((2010..2100).step_by(10).find_map(|t| b.poll(true, t)), None);
        assert!(b.held_for(2100) > 0);
        assert_eq!((2110..2200).step_by(10).find_map(|t| b.poll(false, t)), Some(Event::Press), "the next one counts");
    }
}

#[cfg(kani)]
mod proofs {
    use super::*;

    /// From any state: a press is only ever a short one that stopped nothing, and only when let go.
    #[kani::proof]
    fn what_counts_as_a_press() {
        let mut b = Button { down: kani::any(), same: kani::any(), since: kani::any(), stopper: kani::any() };
        let (before, down, now) = (b.clone(), kani::any(), kani::any());
        let event = b.poll(down, now);
        let held = since(now, before.since);
        match event {
            None => {}
            Some(e) => {
                assert!(before.down && !down && since(now, before.same) >= DEBOUNCE_MS);
                match e {
                    Event::Press => assert!(held < PRESS_MS && !before.stopper),
                    Event::Held(ms) => assert!(ms == held && ms >= CLAIM_MS),
                }
            }
        }
    }
}
