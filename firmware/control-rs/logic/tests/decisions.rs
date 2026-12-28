//! What the door decides, one event at a time: asked every 10 ms, as the door's loop does.

use door_logic::door::{Act, DoorIn, DoorLogic, Ended, Fault};

const HOUR: u32 = 3_600_000;
const NOT_CLEAR: Ended = Ended::Doorway { moved: true };

struct World {
    d: DoorLogic,
    door: DoorIn,
    /// How long the last wait was, ms.
    took: u32,
}

impl World {
    /// Its clock wraps after 4 s.
    fn new(known: bool, open: bool) -> Self {
        let door = DoorIn { now: 0xFFFF_F000, known, open, clear: true, present: false };
        // Without these said, it opens for nobody and closes by itself.
        let mut d = DoorLogic::default();
        (d.auto_open, d.auto_close, d.hold_s) = (false, true, 15);
        Self { d, door, took: 0 }
    }
    fn open() -> Self {
        Self::new(true, true)
    }
    fn closed() -> Self {
        Self::new(true, false)
    }
    fn for_dogs(mut self) -> Self {
        self.d.auto_open = true;
        self
    }
    fn wait(&mut self, ms: u32) -> Option<Act> {
        self.took = 0;
        while self.took < ms {
            if let Some(act) = self.d.next(&self.door) {
                return Some(act);
            }
            self.took += 10;
            self.door.now = self.door.now.wrapping_add(10);
        }
        None
    }
    /// Nothing happens for an hour.
    fn stays(&mut self) -> bool {
        self.wait(HOUR).is_none()
    }
    fn end(&mut self, act: Act, how: Ended) {
        let moved = how != Ended::Doorway { moved: false };
        if act == Act::Close {
            self.door.open &= !moved;
        } else if how == Ended::Done {
            (self.door.known, self.door.open) = (true, true);
        }
        self.door.now = self.door.now.wrapping_add(if moved { 5000 } else { 10 });
        self.d.ended(act, how, self.door.now, self.door.known);
    }
    /// It wants this within so long, and that ends like this.
    fn does(&mut self, act: Act, within: u32, how: Ended) {
        assert_eq!(self.wait(within), Some(act));
        self.end(act, how);
    }
    fn press(&mut self) {
        self.d.press(self.door.now, self.door.known, self.door.open);
    }
    fn ask_open(&mut self) {
        self.d.open(self.door.now, self.door.known, true);
    }
    fn ask_close(&mut self) -> bool {
        self.d.close(self.door.now, self.door.known)
    }
    fn calibrate(&mut self, then_close: bool) {
        self.d.calibrate(self.door.now, then_close);
    }
    fn arm(&mut self, up: bool) {
        self.d.arm(self.door.now, up);
    }
    fn dog(&mut self, there: bool) {
        (self.door.present, self.door.clear) = (there, !there);
    }
    /// Pressed with the door open and the doorway clear: closing.
    fn closing(mut self) -> Self {
        self.wait(5000);
        self.press();
        assert_eq!(self.wait(10_000), Some(Act::Close));
        self
    }
}

#[test]
fn power_up() {
    let mut w = World::new(false, false);
    w.door.clear = false;
    w.d.begin(w.door.now, false);
    assert_eq!(w.wait(60_000), Some(Act::Home), "opening doesn't wait for the sensor");
    assert!((5000..5100).contains(&w.took));
    w.end(Act::Home, Ended::Done);
    w.door.clear = true;
    assert!(w.stays());

    let mut w = World::open();
    w.d.begin(w.door.now, true);
    assert!(w.stays());
}

#[test]
fn power_up_and_it_cant_open() {
    let mut w = World::new(false, false);
    w.d.begin(w.door.now, false);
    for _ in 0..3 {
        w.does(Act::Home, 60_000, Ended::Blocked);
    }
    assert!(w.wait(60_000).is_none());
    assert_eq!(w.d.fault, Some(Fault::CouldNotOpen));
    assert!(!w.ask_close());
    w.ask_open();
    w.does(Act::Home, 1000, Ended::Done); // an open is never refused
    w.press();
    assert!(w.d.fault.is_none() && w.stays());
}

#[test]
fn the_button() {
    let mut w = World::closed();
    w.press();
    assert_eq!(w.wait(1000), Some(Act::Open));

    let mut w = World::open().closing();
    w.end(Act::Close, Ended::Done);
    assert!(w.stays());

    let mut w = World::open();
    w.door.clear = false;
    w.press();
    assert!(w.wait(20_000).is_none());
    w.door.clear = true;
    assert!(w.wait(2900).is_none());
    w.door.clear = false;
    assert!(w.wait(1000).is_none(), "one more look starts the 3 s again");
    w.door.clear = true;
    assert!(w.wait(2900).is_none());
    assert_eq!(w.wait(200), Some(Act::Close));

    let mut w = World::open();
    w.door.clear = false;
    w.press();
    assert!(w.wait(301_000).is_none());
    w.door.clear = true;
    assert!(w.stays(), "it waited for 5 minutes only");

    let mut w = World::open();
    w.door.clear = false;
    w.press();
    w.wait(1000);
    w.press();
    w.door.clear = true;
    assert!(w.stays(), "pressed again: no close");
}

#[test]
fn a_close_that_ends_early() {
    for how in [Ended::Blocked, Ended::Failed] {
        let mut w = World::open().for_dogs().closing();
        w.end(Act::Close, how);
        w.door.clear = false;
        w.does(Act::Open, 100, Ended::Done); // at once, whatever the sensor says
        w.door.clear = true;
        assert!(w.d.hold && w.stays(), "and never closes again by itself");
    }

    let mut w = World::open().closing();
    w.door.clear = false;
    w.end(Act::Close, NOT_CLEAR);
    w.does(Act::Open, 100, Ended::Done);
    assert!(w.wait(60_000).is_none());
    w.door.clear = true;
    assert_eq!(w.wait(60_000), Some(Act::Close), "somebody asked for it: it tries again");
    assert!((14_900..15_100).contains(&w.took));

    let mut w = World::open().closing();
    w.end(Act::Close, Ended::Doorway { moved: false });
    assert!(w.wait(2900).is_none());
    assert_eq!(w.wait(200), Some(Act::Close));

    let mut w = World::open().closing();
    w.door.known = false;
    w.end(Act::Close, Ended::Failed);
    assert_eq!(w.wait(100), Some(Act::Home));

    let mut w = World::open().for_dogs().closing();
    w.end(Act::Close, Ended::User);
    assert!(w.stays());
    w.press();
    assert_eq!(w.wait(100), Some(Act::Open));
}

#[test]
fn back_and_forth_is_a_fault() {
    let mut w = World::open().closing();
    for n in 1..=3 {
        w.end(Act::Close, NOT_CLEAR);
        w.does(Act::Open, 100, Ended::Done);
        assert_eq!(w.wait(60_000), (n < 3).then_some(Act::Close));
    }
    assert!(w.d.fault.unwrap().text().starts_with("oscillation"));
    assert!(!w.ask_close());
    w.d.clear_fault();
    assert!(w.ask_close());

    // Asked again every minute against something solid.
    let mut w = World::open();
    w.wait(5000);
    for _ in 0..3 {
        assert!(w.ask_close());
        w.does(Act::Close, 60_000, Ended::Blocked);
        w.does(Act::Open, 100, Ended::Done);
        w.wait(60_000);
    }
    assert_eq!(w.d.fault, Some(Fault::InTheWay));
}

#[test]
fn a_dog() {
    let mut w = World::closed();
    w.dog(true);
    assert!(w.wait(60_000).is_none(), "not without auto-open");

    let mut w = World::closed().for_dogs();
    assert!(w.stays());
    w.dog(true);
    w.does(Act::Open, 10, Ended::Done);
    assert!(w.stays(), "open while the dog is there");
    w.dog(false);
    assert_eq!(w.wait(60_000), Some(Act::Close));
    assert!((14_900..15_100).contains(&w.took));
    w.dog(true);
    w.end(Act::Close, NOT_CLEAR);
    w.does(Act::Open, 100, Ended::Done);
    w.dog(false);
    w.does(Act::Close, 60_000, Ended::Done);
    assert!(w.stays());

    let mut w = World::closed().for_dogs();
    w.d.auto_close = false;
    w.dog(true);
    w.does(Act::Open, 100, Ended::Done);
    w.dog(false);
    assert!(w.stays(), "not without auto-close");

    let mut w = World::new(false, false).for_dogs();
    w.dog(true);
    assert_eq!(w.wait(100), Some(Act::Home));
}

#[test]
fn a_dog_and_an_open_that_ends_early() {
    let mut w = World::closed().for_dogs();
    w.dog(true);
    w.does(Act::Open, 100, Ended::User);
    assert!(w.stays(), "stopped by hand: not against that hand");
    w.dog(false);
    w.wait(100);
    w.dog(true);
    assert_eq!(w.wait(100), Some(Act::Open), "a new arrival");

    let mut w = World::closed().for_dogs();
    w.dog(true);
    for _ in 0..3 {
        w.does(Act::Open, 60_000, Ended::Blocked);
    }
    assert!(w.d.fault.is_some() && w.stays(), "it doesn't hammer");
    w.dog(false);
    w.wait(100);
    w.dog(true);
    assert_eq!(w.wait(100), Some(Act::Open), "but a new dog gets a try");
}

#[test]
fn opening_for_dogs_all_the_time_is_a_fault() {
    let mut w = World::closed().for_dogs();
    let mut n = 0;
    while w.d.fault.is_none() {
        n += 1;
        w.dog(true);
        w.does(Act::Open, 100, Ended::Done);
        w.dog(false);
        if w.wait(60_000) == Some(Act::Close) {
            w.end(Act::Close, Ended::Done);
        }
    }
    assert_eq!(n, 10);
    assert!(w.d.fault.unwrap().text().starts_with("cycling"));
    assert!(w.door.open && w.stays());
}

/// The close finishes; then the door opens fully if the dog is still there.
#[test]
fn a_dog_in_the_last_5_cm() {
    for stays in [true, false] {
        let mut w = World::open().for_dogs().closing();
        w.dog(true);
        w.end(Act::Close, Ended::Done);
        w.dog(stays);
        assert_eq!(w.wait(HOUR), stays.then_some(Act::Open));
        assert!(!stays || w.took < 100);
    }
}

#[test]
fn asked_from_the_network() {
    let mut w = World::closed().for_dogs();
    w.ask_open();
    w.does(Act::Open, 100, Ended::Done);
    assert!(w.stays(), "held open");
    assert!(w.ask_close());
    w.does(Act::Close, 10_000, Ended::Done);
    assert!(!w.d.hold);

    let mut w = World::open().closing();
    w.ask_open();
    w.end(Act::Close, Ended::Replaced);
    assert_eq!(w.wait(10), Some(Act::Open), "an open during a close");

    let mut w = World::new(false, false);
    w.ask_close();
    w.does(Act::Home, 100, Ended::Done);
    assert_eq!(w.wait(10_000), Some(Act::Close));

    let mut w = World::open();
    w.calibrate(true);
    w.does(Act::Calibrate, 100, Ended::Done);
    assert_eq!(w.wait(10_000), Some(Act::Close));

    let mut w = World::open();
    w.calibrate(false);
    w.wait(100);
    w.door.known = false;
    w.end(Act::Calibrate, Ended::Failed);
    assert_eq!(w.wait(100), Some(Act::Home));
}

#[test]
fn the_arm_swung_up() {
    let mut w = World::closed().for_dogs();
    w.wait(1000);
    w.arm(true);
    w.does(Act::Stow, 100, Ended::Done);
    w.dog(true);
    assert!(w.stays(), "no dog moves it");
    assert!(!w.ask_close());
    w.ask_open();
    assert!(w.d.stowed && w.stays(), "no command either");
    w.press();
    w.does(Act::Stow, 100, Ended::User);
    assert!(w.stays());
    w.arm(false);
    w.door.open = true;
    w.dog(false);
    assert!(w.d.stowed && !w.ask_close() && w.stays(), "down again: still nothing");
    w.press();
    assert!(!w.d.stowed && w.stays(), "in charge again, held where it is");
    w.press();
    assert_eq!(w.wait(10_000), Some(Act::Close));
}

#[test]
fn the_arm_at_awkward_moments() {
    let mut w = World::open();
    w.arm(true);
    w.does(Act::Stow, 100, Ended::Done);
    w.door.open = false;
    w.arm(false);
    w.ask_open();
    assert!(!w.d.stowed);
    assert_eq!(w.wait(100), Some(Act::Open), "an open also takes over");

    let mut w = World::open().closing();
    w.arm(true);
    w.end(Act::Close, Ended::Replaced);
    assert_eq!(w.wait(100), Some(Act::Stow));

    let mut w = World::open();
    w.arm(true);
    assert_eq!(w.wait(100), Some(Act::Stow));
    w.arm(false);
    w.end(Act::Stow, Ended::Replaced);
    assert!(w.stays() && w.d.stowed);

    let mut w = World::new(false, false);
    w.d.begin(w.door.now, false);
    w.arm(true);
    w.does(Act::Stow, 100, Ended::Blocked);
    w.door.known = false;
    w.arm(false);
    assert!(w.stays());
    w.press();
    assert_eq!(w.wait(100), Some(Act::Home));
}
