//! What the door does by itself.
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
//! - Two settings for doors that are worked from afar: after a power cut it stays put until asked (`find_at_start` off),
//!   and while nobody can tell where the arm is it starts nothing by itself (`hands_off`); the button still works.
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
    /// Finds the open end by itself after a power-up.
    pub find_at_start: bool,
    // state, kept over a restart by the firmware
    pub hold: bool,
    /// The arm went up: the panel isn't moved until it is down and the button is pressed.
    pub stowed: bool,
    pub arm_up: bool,
    pub fault: Option<Fault>,
    /// Nobody can tell where the arm is, and the owner wants nothing to move by itself then.
    pub hands_off: bool,
    /// Why, for the log.
    pub note: &'static str,

    /// From then on it finds the open end by itself.
    start: Option<u32>,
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
            find_at_start: true,
            hold: false,
            stowed: false,
            arm_up: false,
            fault: None,
            hands_off: false,
            note: "",
            start: None,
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
        self.want = None;
        self.start = (!known && self.find_at_start).then(|| now.wrapping_add(BOOT_MS));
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
        self.start = None;
        self.want = up.then_some((Act::Stow, now));
        self.note = if up {
            "arm swung up: retracting it and keeping it there"
        } else {
            "arm down again: press the button to use the door"
        };
    }

    /// The accelerometer went quiet, or answers again. What already moves, or has to open again, goes on.
    pub fn set_hands_off(&mut self, on: bool) {
        if on != self.hands_off {
            self.hands_off = on;
            if on {
                self.close = None;
            }
            self.note = if on {
                "the arm's sensor doesn't answer: only the button moves the door"
            } else {
                "the arm's sensor answers again"
            };
        }
    }

    /// Setting up needs the arm on the panel: whatever it did before doesn't count any more.
    pub fn arm_fitted(&mut self) {
        self.start = None;
        (self.arm_up, self.stowed, self.want) = (false, false, None);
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
        if self.auto_open && door.present && !door.open && !self.stopped && !self.hands_off {
            self.dog_wants_out(now, door.known, arrived);
        }
        if let Some(at) = self.start {
            if door.known || !self.find_at_start || self.waiting() {
                self.start = None; // not needed, or something else finds it
            } else if since(now, at) <= i32::MAX as u32 && !self.hands_off {
                self.go_open(now, false);
            }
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
        let auto = self.auto_open && self.auto_close && !self.hold && self.fault.is_none() && !self.hands_off;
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
                self.start = None;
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
        self.start = None;
        self.want = Some((if known { Act::Open } else { Act::Home }, now));
        self.tries = 0;
    }

    fn set_fault(&mut self, fault: Fault) {
        self.fault = Some(fault);
        self.close = None;
        self.note = "staying open until it is cleared";
    }
}

/// Proofs, for the Kani model checker: they hold in every state these rules allow, at every time, whatever happens
/// next, not just in the states some test reaches. `cargo kani -p door-logic`
#[cfg(kani)]
mod proofs {
    use super::*;

    impl<const N: usize> Recent<N> {
        fn any() -> Self {
            let n = kani::any();
            kani::assume(n <= N);
            Self { at: kani::any(), n }
        }
    }

    fn any_act() -> Act {
        match kani::any::<u8>() % 5 {
            0 => Act::Home,
            1 => Act::Open,
            2 => Act::Close,
            3 => Act::Calibrate,
            _ => Act::Stow,
        }
    }

    fn any_end() -> Ended {
        match kani::any::<u8>() % 6 {
            0 => Ended::Done,
            1 => Ended::User,
            2 => Ended::Doorway { moved: kani::any() },
            3 => Ended::Blocked,
            4 => Ended::Failed,
            _ => Ended::Replaced,
        }
    }

    fn any_fault() -> Fault {
        match kani::any::<u8>() % 4 {
            0 => Fault::CouldNotOpen,
            1 => Fault::Oscillation,
            2 => Fault::InTheWay,
            _ => Fault::Cycling,
        }
    }

    fn any_door() -> DoorIn {
        DoorIn { now: kani::any(), known: kani::any(), open: kani::any(), clear: kani::any(), present: kani::any() }
    }

    /// What is true at all times: at the start, and after everything that can happen (`always`, below).
    fn sound(d: &DoorLogic) -> bool {
        // A close is never queued as a move: it has to wait for the doorway.
        !matches!(d.want, Some((Act::Close, _)))
            // With a fault, or the panel off the arm, no close is waiting.
            && !(d.close.is_some() && (d.fault.is_some() || d.stowed))
            && !(d.arm_up && !d.stowed)
            && !(d.stowed && d.tries > 0)
            && d.close.is_none_or(|c| c.need >= CLEAR_MS)
            && d.reversals.n <= 3 && d.solid.n <= 3 && d.cycles.n <= 10
            // After the last try there is no further one.
            && (d.tries < TRIES || d.tries == TRIES && !matches!(d.want, Some((Act::Home | Act::Open, _))))
    }

    /// Any state at all in which `sound` holds.
    fn any_logic() -> DoorLogic {
        let d = DoorLogic {
            auto_open: kani::any(),
            auto_close: kani::any(),
            hold_s: kani::any(),
            find_at_start: kani::any(),
            hold: kani::any(),
            stowed: kani::any(),
            arm_up: kani::any(),
            fault: kani::any::<bool>().then(any_fault),
            hands_off: kani::any(),
            note: "",
            start: kani::any(),
            want: kani::any::<bool>().then(|| (any_act(), kani::any())),
            close: kani::any::<bool>().then(|| WaitingClose { asked: kani::any(), need: kani::any() }),
            clear_since: kani::any(),
            open_since: kani::any(),
            reversals: Recent::any(),
            solid: Recent::any(),
            cycles: Recent::any(),
            tries: kani::any(),
            stopped: kani::any(),
            was_present: kani::any(),
            closing_auto: kani::any(),
            close_after_cal: kani::any(),
        };
        // As the settings allow (`Settings::changed`).
        kani::assume((3..=600).contains(&d.hold_s));
        kani::assume(sound(&d));
        d
    }

    /// Anything that can happen while nothing moves, or during a move.
    fn event(d: &mut DoorLogic) {
        let (now, known) = (kani::any(), kani::any());
        match kani::any::<u8>() % 8 {
            0 => d.begin(now, known),
            1 => d.open(now, known, kani::any()),
            2 => _ = d.close(now, known),
            3 => {
                // `Control` refuses it while stowed or with a fault.
                kani::assume(!d.stowed && d.fault.is_none());
                d.calibrate(now, kani::any());
            }
            4 => d.press(now, known, kani::any()),
            5 => d.arm(now, kani::any()),
            6 => d.set_hands_off(kani::any()),
            _ => d.clear_fault(),
        }
    }

    /// Nothing that can happen breaks `sound`, overflows or panics. With it, every proof below holds for ever.
    #[kani::proof]
    #[kani::unwind(12)]
    fn always() {
        assert!(sound(&DoorLogic::default()));
        let mut d = any_logic();
        let tries = d.tries;
        event(&mut d);
        assert!(sound(&d));
        assert!(d.tries <= tries, "only a move counts as a try");
    }

    /// The same for a move, with something happening during it.
    #[kani::proof]
    #[kani::unwind(12)]
    fn always_after_a_move() {
        let mut d = any_logic();
        let act = d.next(&any_door());
        assert!(sound(&d));
        let Some(act) = act else { return };
        if kani::any() {
            event(&mut d);
        }
        d.ended(act, any_end(), kani::any(), kani::any());
        assert!(sound(&d));
    }

    /// Never into a dog, never blind, never with a fault or with the panel off the arm.
    #[kani::proof]
    #[kani::unwind(12)]
    fn when_it_closes() {
        let mut d = any_logic();
        let door = any_door();
        if d.next(&door) == Some(Act::Close) {
            assert!(door.clear && door.known);
            assert!(d.fault.is_none() && !d.stowed && !d.arm_up);
            assert!(since(door.now, d.clear_since) >= CLEAR_MS, "clear for less than 3 s");
        }
    }

    /// An open is never refused and never waits, whatever the state: fault, stop, retry, close. Only with the arm
    /// swung up is there nothing to open with.
    #[kani::proof]
    #[kani::unwind(12)]
    fn an_open_always_opens() {
        let mut d = any_logic();
        kani::assume(!d.arm_up);
        let door = any_door();
        d.open(door.now, door.known, kani::any());
        let act = d.next(&door);
        assert_eq!(act, Some(if door.known { Act::Open } else { Act::Home }));
    }

    /// A dog that arrives at a shut door is let out at once: also with a fault, after a stop, and between two tries.
    #[kani::proof]
    #[kani::unwind(12)]
    fn never_locks_a_dog_out() {
        let mut d = any_logic();
        kani::assume(d.auto_open && !d.stowed && !d.was_present && !d.hands_off);
        kani::assume(!matches!(d.want, Some((Act::Calibrate | Act::Stow, _))));
        let mut door = any_door();
        (door.present, door.open) = (true, false);
        assert!(matches!(d.next(&door), Some(Act::Open | Act::Home)));
    }

    /// Without the arm's sensor, nothing starts that nobody asked for: no dog, no auto-close, no search after a power
    /// cut. The button still opens (`an_open_always_opens`).
    #[kani::proof]
    #[kani::unwind(12)]
    fn hands_off_starts_nothing() {
        let mut d = any_logic();
        kani::assume(d.want.is_none());
        d.set_hands_off(false);
        d.set_hands_off(true);
        assert_eq!(d.next(&any_door()), None);
    }

    /// Told to stay put after a power cut, it does, until there is a dog to let out.
    #[kani::proof]
    #[kani::unwind(12)]
    fn stays_put_after_a_power_cut() {
        let mut d = DoorLogic { find_at_start: false, auto_open: kani::any(), ..DoorLogic::default() };
        let mut door = any_door();
        d.begin(kani::any(), false);
        door.known = false;
        kani::assume(!(d.auto_open && door.present && !door.open));
        assert_eq!(d.next(&door), None);
        assert!(d.start.is_none() && !d.waiting());
    }

    /// With the arm off the panel, only the arm moves.
    #[kani::proof]
    #[kani::unwind(12)]
    fn stowed_moves_only_the_arm() {
        let mut d = any_logic();
        kani::assume(d.stowed);
        assert!(matches!(d.next(&any_door()), None | Some(Act::Stow)));
    }

    /// Not knowing where the panel is, it looks for the open end and nothing else.
    #[kani::proof]
    #[kani::unwind(12)]
    fn position_unknown() {
        let mut d = any_logic();
        let mut door = any_door();
        door.known = false;
        assert!(!matches!(d.next(&door), Some(Act::Open | Act::Close)));
    }

    /// A close that ends early always opens the door again, at once. Unless somebody stopped it there, or asked for
    /// something else.
    #[kani::proof]
    #[kani::unwind(12)]
    fn a_failed_close_opens() {
        let mut d = any_logic();
        kani::assume(!d.stowed);
        let how = any_end();
        kani::assume(matches!(how, Ended::Blocked | Ended::Failed | Ended::Doorway { moved: true }));
        let mut door = any_door();
        d.ended(Act::Close, how, door.now, door.known);
        door.open = false;
        assert!(matches!(d.next(&door), Some(Act::Open | Act::Home)));
    }

    /// Three reversals within 2 minutes are a fault, whatever came before.
    #[kani::proof]
    #[kani::unwind(12)]
    fn oscillating_is_a_fault() {
        let mut d = any_logic();
        kani::assume(!d.stowed);
        let start: u32 = kani::any();
        let (a, b): (u32, u32) = (kani::any(), kani::any());
        kani::assume(a <= b && b < REVERSAL_MS);
        for after in [0, a, b] {
            let how = any_end();
            kani::assume(matches!(how, Ended::Blocked | Ended::Failed | Ended::Doorway { moved: true }));
            d.ended(Act::Close, how, start.wrapping_add(after), kani::any());
        }
        assert!(d.fault.is_some() && d.close.is_none());
    }
}
