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
