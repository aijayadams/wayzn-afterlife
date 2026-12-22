//! What the door does by itself. (`door.h`)
//!
//! It finds its position after a power-up, answers the button and Home Assistant, opens for a dog and closes after it,
//! and reacts when a move ends early. It only decides; the firmware makes the moves and reports back.
//!
//! - Opening always wins, and is never refused. Position unknown: touch the open end (3 tries), never the closed one.
//! - A close waits until the doorway has been clear for 3 s (gives up after 5 min).
//! - Auto: open when the detector says a dog wants out; close once clear for `hold_s`, unless the door is held open
//!   (opened from Home Assistant, or its last close met something).
//! - A close that meets heat opens again, and a requested one tries again once clear for `hold_s`. A close that meets
//!   something solid opens again and is held open until someone asks for a close.
//! - The arm swung up off the panel: retract it once and keep it there. Once it is down again it waits for the button
//!   (or an open): hands are at the arm, and Home Assistant may ask for a close by itself.
//! - 3 of those in 2 minutes (or 3 solid ones in 10), or 10 openings for a dog in 15: a fault. The door opens, stays
//!   open and won't close until the fault is cleared (Home Assistant, or a press of the button).
//! - A stop leaves the door where it is until asked again, or a dog newly arrives.

use crate::since;

const BOOT_MS: u32 = 5_000;
const RETRY_MS: u32 = 10_000;
const CLEAR_MS: u32 = 3_000;
const PENDING_MS: u32 = 300_000;
const REVERSAL_MS: u32 = 120_000;
const SOLID_MS: u32 = 600_000;
const CYCLE_MS: u32 = 900_000;
const TRIES: u8 = 3;

/// A move the firmware should make.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    /// Find the open end.
    Home,
    Open,
    Close,
    Calibrate,
    /// Retract the arm, off the panel.
    Stow,
}

/// How a move ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    Done,
    /// Stopped by somebody.
    User,
    /// The doorway wasn't clear. moved: false = refused at the start, which is not a reversal.
    Doorway {
        moved: bool,
    },
    Blocked,
    Failed,
    /// A new request came in during it, already told to the logic.
    Replaced,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    CouldNotOpen,
    Oscillation,
    InTheWay,
    Cycling,
}

impl Fault {
    /// As the API reports it.
    pub const fn text(self) -> &'static str {
        match self {
            Fault::CouldNotOpen => "could not open",
            Fault::Oscillation => "oscillation: 3 reversals in 2 min",
            Fault::InTheWay => "something is in the way: 3 closes stopped in 10 min",
            Fault::Cycling => "cycling: 10 openings for a dog in 15 min",
        }
    }
}

/// The door as it is now.
#[derive(Clone, Copy, Debug)]
pub struct DoorIn {
    pub now: u32,
    /// Position known.
    pub known: bool,
    /// At the open position, or further.
    pub open: bool,
    /// The doorway, for closing.
    pub clear: bool,
    /// A dog wants out.
    pub present: bool,
}

/// The last N times something happened.
#[derive(Clone, Debug)]
struct Recent<const N: usize> {
    at: [u32; N],
    n: usize,
}

impl<const N: usize> Recent<N> {
    const NEVER: Self = Self { at: [0; N], n: 0 };

    /// Remembers this moment. True if it is the N-th within `ms`.
    fn count(&mut self, now: u32, ms: u32) -> bool {
        let mut kept = 0;
        for i in 0..self.n {
            if since(now, self.at[i]) < ms {
                self.at[kept] = self.at[i];
                kept += 1;
            }
        }
        if kept == N {
            self.at.copy_within(1.., 0);
            kept -= 1;
        }
        self.at[kept] = now;
        self.n = kept + 1;
        self.n == N
    }
}

/// A close somebody asked for, waiting for the doorway.
#[derive(Clone, Copy, Debug)]
struct WaitingClose {
    asked: u32,
    /// How long the doorway must have been clear.
    need: u32,
}

#[derive(Clone, Debug)]
pub struct DoorLogic {
    // settings
    pub auto_open: bool,
    pub auto_close: bool,
    pub hold_s: u32,
    // state, kept over a restart by the firmware
    pub hold: bool,
    /// The arm went up: the panel isn't moved until it is down and the button is pressed.
    pub stowed: bool,
    pub arm_up: bool,
    pub fault: Option<Fault>,
    /// Why, for the log.
    pub note: &'static str,

    /// The next move, and not before when.
    want: Option<(Act, u32)>,
    close: Option<WaitingClose>,
    clear_since: u32,
    open_since: u32,
    reversals: Recent<3>,
    solid: Recent<3>,
    cycles: Recent<10>,
    tries: u8,
    stopped: bool,
    was_present: bool,
    closing_auto: bool,
    close_after_cal: bool,
}

impl Default for DoorLogic {
    fn default() -> Self {
        Self {
            auto_open: false,
            auto_close: true,
            hold_s: 15,
            hold: false,
            stowed: false,
            arm_up: false,
            fault: None,
            note: "",
            want: None,
            close: None,
            clear_since: 0,
            open_since: 0,
            reversals: Recent::NEVER,
            solid: Recent::NEVER,
            cycles: Recent::NEVER,
            tries: 0,
            stopped: false,
            was_present: false,
            closing_auto: false,
            close_after_cal: false,
        }
    }
}

impl DoorLogic {
    pub fn begin(&mut self, now: u32, known: bool) {
        self.want = (!known).then_some((Act::Home, now.wrapping_add(BOOT_MS)));
        self.tries = 0;
        self.clear_since = now;
        self.open_since = now;
    }

    /// Somebody asked: also ends a waiting close.
    pub fn open(&mut self, now: u32, known: bool, held: bool) {
        if self.arm_up {
            self.note = "the arm is swung up: nothing to open";
            return;
        }
        self.stowed = false;
        self.close = None;
        self.stopped = false;
        self.hold = held;
        self.go_open(now, known);
        self.note = if known { "open asked for" } else { "open asked for, position unknown: finding the open end" };
    }

    /// False = refused, see `note`. Whether the sensor works is the caller's to check.
    pub fn close(&mut self, now: u32, known: bool) -> bool {
        if self.stowed {
            self.note =
                if self.arm_up { "the arm is swung up" } else { "the arm was swung up: press the button first" };
            return false;
        }
        if self.fault.is_some() {
            self.note = "a fault is latched: clear it first";
            return false;
        }
        self.hold = false;
        self.stopped = false;
        if matches!(self.want, Some((Act::Open, _))) {
            self.want = None; // an open waiting for its next try
        }
        self.close = Some(WaitingClose { asked: now, need: CLEAR_MS });
        if !known && self.want.is_none() {
            self.go_open(now, false);
        }
        self.note = if known {
            "will close once the doorway has been clear for 3 s"
        } else {
            "will find the open end, then close"
        };
        true
    }

    pub fn calibrate(&mut self, now: u32, then_close: bool) {
        self.want = Some((Act::Calibrate, now));
        self.close_after_cal = then_close;
        self.close = None;
        self.stopped = false;
        self.hold = false;
        self.note = "calibrating";
    }

    /// The button.
    pub fn press(&mut self, now: u32, known: bool, is_open: bool) {
        let at_open = known && is_open;
        if self.arm_up {
            self.want = Some((Act::Stow, now));
            self.note = "arm swung up: retracting it again";
        } else if self.stowed {
            // Only takes over again: the next press moves the door.
            self.stowed = false;
            self.hold = true;
            self.want = (!known).then_some((Act::Home, now));
            self.note = "arm back on the panel: in charge again, staying put until asked";
        } else if self.fault.is_some() {
            self.clear_fault();
            if !at_open {
                self.open(now, known, false);
            }
            self.note = "fault cleared by the button";
        } else if self.close.take().is_some() {
            self.hold = true;
            if !at_open {
                self.go_open(now, known);
            }
            self.note = "close cancelled, staying open";
        } else if at_open {
            self.close(now, known);
        } else {
            self.open(now, known, false);
        }
    }

    /// The arm went up or came down.
    pub fn arm(&mut self, now: u32, up: bool) {
        if up == self.arm_up {
            return;
        }
        self.arm_up = up;
        self.stowed = true;
        self.close = None;
        self.stopped = false;
        self.hold = true;
        self.tries = 0;
        self.want = up.then_some((Act::Stow, now));
        self.note = if up {
            "arm swung up: retracting it and keeping it there"
        } else {
            "arm down again: press the button to use the door"
        };
    }

    pub fn clear_fault(&mut self) {
        self.fault = None;
        self.reversals = Recent::NEVER;
        self.solid = Recent::NEVER;
        self.cycles = Recent::NEVER;
        self.tries = 0;
    }

    pub fn waiting_to_close(&self) -> bool {
        self.close.is_some()
    }

    pub fn waiting(&self) -> bool {
        self.close.is_some() || self.want.is_some()
    }

    /// Call often while nothing moves. `Some`: make that move now, then call `ended`.
    pub fn next(&mut self, door: &DoorIn) -> Option<Act> {
        let now = door.now;
        if !door.clear {
            self.clear_since = now;
        }
        if !door.open || !door.known {
            self.open_since = now;
        }
        let arrived = door.present && !self.was_present;
        self.was_present = door.present;
        if self.stowed {
            return self.want.take_if(|(act, _)| *act == Act::Stow).map(|(act, _)| act);
        }
        if arrived {
            self.stopped = false;
        }
        if self.auto_open && door.present && !door.open && !self.stopped {
            self.dog_wants_out(now, door.known, arrived);
        }
        if let Some((act, at)) = self.want {
            if since(now, at) > i32::MAX as u32 {
                return None; // not yet
            }
            self.want = None;
            return Some(if act == Act::Open && !door.known { Act::Home } else { act });
        }
        let clear_for = since(now, self.clear_since);
        if let Some(close) = self.close {
            if since(now, close.asked) >= PENDING_MS {
                self.close = None;
                self.note = "not closing: doorway not clear for 5 minutes";
            } else if !door.known {
                self.go_open(now, false);
            } else if clear_for >= close.need {
                self.closing_auto = false;
                return Some(Act::Close);
            }
            return None;
        }
        let hold_ms = self.hold_s.wrapping_mul(1000);
        let auto = self.auto_open && self.auto_close && !self.hold && self.fault.is_none();
        if auto && door.known && door.open && clear_for >= hold_ms && since(now, self.open_since) >= hold_ms {
            self.closing_auto = true;
            self.note = "doorway clear, closing";
            return Some(Act::Close);
        }
        None
    }

    fn dog_wants_out(&mut self, now: u32, known: bool, arrived: bool) {
        match &mut self.want {
            None if self.fault.is_none() || arrived => {
                self.go_open(now, known);
                self.note = "a dog wants out";
                if self.cycles.count(now, CYCLE_MS) {
                    self.set_fault(Fault::Cycling);
                }
            }
            // Don't make it wait for the next try.
            Some((act, at)) if arrived && *act != Act::Calibrate => *at = now,
            _ => {}
        }
    }

    pub fn ended(&mut self, act: Act, how: Ended, now: u32, known: bool) {
        self.note = "";
        self.clear_since = now;
        self.open_since = now;
        if how == Ended::Replaced {
            return;
        }
        if act == Act::Stow {
            self.note = if how == Ended::Done {
                "arm retracted and stowed"
            } else {
                "the arm did not retract fully: press the button to try again"
            };
            return;
        }
        if self.stowed {
            return;
        }
        match (act, how) {
            (_, Ended::User) => {
                self.want = None;
                self.close = None;
                self.stopped = true;
                self.note = "stopped";
            }
            (_, Ended::Done) => {
                self.tries = 0;
                if act == Act::Close {
                    self.close = None;
                    self.hold = false;
                }
                if act == Act::Calibrate && self.close_after_cal {
                    self.close(now, known);
                }
            }
            (Act::Close, Ended::Doorway { moved: false }) => {} // still waiting
            (Act::Close, _) => self.close_failed(how, now, known),
            (Act::Calibrate, _) => {
                self.go_open(now, known);
                self.note = "the calibration did not finish: opening";
            }
            _ => {
                self.tries += 1;
                if self.tries >= TRIES {
                    self.set_fault(Fault::CouldNotOpen);
                    return;
                }
                self.want = Some((if known { Act::Open } else { Act::Home }, now.wrapping_add(RETRY_MS)));
                self.note = "did not finish opening: trying again in 10 s";
            }
        }
    }

    fn close_failed(&mut self, how: Ended, now: u32, known: bool) {
        let heat = matches!(how, Ended::Doorway { .. });
        self.go_open(now, known);
        if heat {
            if let Some(close) = &mut self.close
                && !self.closing_auto
            {
                close.need = self.hold_s.wrapping_mul(1000).max(CLEAR_MS);
            }
            self.note = "doorway not clear: opening again";
        } else {
            self.close = None;
            self.hold = true;
            self.note = if how == Ended::Blocked {
                "something in the way: opening again, and staying open"
            } else {
                "the close failed: opening, and staying open"
            };
        }
        if self.reversals.count(now, REVERSAL_MS) {
            self.set_fault(Fault::Oscillation);
        } else if !heat && self.solid.count(now, SOLID_MS) {
            self.set_fault(Fault::InTheWay);
        }
    }

    fn go_open(&mut self, now: u32, known: bool) {
        self.want = Some((if known { Act::Open } else { Act::Home }, now));
        self.tries = 0;
    }

    fn set_fault(&mut self, fault: Fault) {
        self.fault = Some(fault);
        self.close = None;
        self.note = "staying open until it is cleared";
    }
}
