//! Hours of anything at all: dogs, people, things in the way, the button, requests, the arm, a loose wire, low supply,
//! restarts and power cuts, also in the middle of a move. Whatever happens, the rules of AGENTS.md have to hold. They
//! are checked every millisecond against where the simulated panel really is.
//!
//! A failure names its day; `DAY=<n> cargo test --test door` runs only that one, `DAYS=<n>` as many as you like.

use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

use door_logic::{
    board::{Board, Command, Dir},
    control::Control,
    door::Fault,
    settings::{Learned, Settings},
};

use crate::sim::*;

/// The last 5 cm of a close, where only the current stops it, and a little.
const LAST_5_CM: f32 = CLOSED - 1510.0 - 50.0;
/// Backing off from the open end while looking for it.
const AT_THE_END: f32 = 300.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Trouble {
    Dog,
    Heat,
    Block,
    NotReading,
    ArmUp,
    Button,
    Supply,
    DriverFault,
    LooseWire,
    Jam,
    Updating,
}
use Trouble::*;
const TROUBLES: [Trouble; 11] =
    [Dog, Heat, Block, NotReading, ArmUp, Button, Supply, DriverFault, LooseWire, Jam, Updating];

/// What happens to the door, and what must not.
struct World {
    rng: Rng,
    /// Real pictures of the doorway, through the real detector.
    eye: bool,
    now: BTreeMap<Trouble, u64>,
    next_us: u64,
    /// Nothing new happens any more.
    quiet: bool,
    power_cut: bool,
    /// Since when nothing has begun, ended or been asked for.
    calm_us: u64,
    last: &'static str,
    // How long each forbidden thing has gone on, ms.
    into_heat: u32,
    without_sensor: u32,
    with_arm_up: u32,
    under_the_button: u32,
    with_bad_power: u32,
    into_block: u32,
    pushing_hard: u32,
    awake: u32,
    closing_with_fault: u32,
    /// When closes began by themselves since somebody last did something.
    closes: Vec<u64>,
    was_closing: bool,
    count: BTreeMap<String, u32>,
}

impl World {
    fn new(seed: u64, eye: bool, us: u64) -> Self {
        let mut rng = Rng(seed);
        let next_us = us + rng.time(100.0, 60_000.0);
        World {
            rng,
            eye,
            now: BTreeMap::new(),
            next_us,
            quiet: false,
            power_cut: false,
            calm_us: us,
            last: "nothing",
            into_heat: 0,
            without_sensor: 0,
            with_arm_up: 0,
            under_the_button: 0,
            with_bad_power: 0,
            into_block: 0,
            pushing_hard: 0,
            awake: 0,
            closing_with_fault: 0,
            closes: Vec::new(),
            was_closing: false,
            count: BTreeMap::new(),
        }
    }

    fn count(&mut self, what: impl ToString) {
        *self.count.entry(what.to_string()).or_default() += 1;
    }

    fn set(&mut self, s: &mut Sim, what: Trouble, on: bool) {
        let rng = &mut self.rng;
        match what {
            Dog | Heat => {
                if on {
                    s.heat_from = if self.eye || rng.chance(2) { f32::MIN } else { rng.range(0.0, CLOSED) };
                }
                *(if what == Dog { &mut s.dog } else { &mut s.heat }) = on;
                if let Some(eye) = &mut s.eye {
                    let warm = if what == Dog { rng.range(2.0, 6.0) } else { 0.0 };
                    (eye.dog, eye.dog_at) = (if on { warm } else { 0.0 }, 8 * rng.below(6) as usize + 1);
                }
            }
            Block => {
                let at = rng.range(500.0, 13_000.0);
                s.block = (on && s.x < at - 100.0).then_some(at);
            }
            NotReading => s.reading = !on,
            ArmUp => s.arm_up = on,
            Button => s.pressed = on,
            Supply => s.supply = if on { 7_500 } else { 12_000 },
            DriverFault => s.fault = on,
            LooseWire => s.wire_off = on,
            Jam => s.jam = on,
            Updating => s.updating = on,
        }
    }

    fn happens(&mut self, s: &mut Sim) {
        self.calm_us = s.us;
        let kind = self.rng.below(100);
        let (what, lo, hi) = match kind {
            0..25 => (Dog, 300.0, 100_000.0),
            25..32 if !self.eye => (Heat, 300.0, 60_000.0),
            32..42 => (Block, 1000.0, 90_000.0),
            42..46 => (NotReading, 50.0, 30_000.0),
            46..49 => (ArmUp, 100.0, 60_000.0),
            49..63 => (Button, 10.0, 600.0),
            63 => (Button, 3_000.0, 12_000.0),
            64..67 => (Supply, 1.0, 20_000.0),
            67..69 => (DriverFault, 1.0, 10_000.0),
            69..71 => (LooseWire, 10.0, 60_000.0),
            71..73 => (Jam, 10.0, 60_000.0),
            73 => (Updating, 1000.0, 20_000.0),
            74..77 => {
                self.power_cut = self.rng.chance(2);
                s.cut = true;
                self.last = "a restart";
                self.count(if self.power_cut { "power cut" } else { "software restart" });
                return self.count(format!("restart with the motor {}", if s.awake { "on" } else { "off" }));
            }
            77..79 => {
                s.hang_at = Some(s.x);
                self.last = "it hangs";
                return self.count("a hang");
            }
            _ => {
                let command = match self.rng.below(24) {
                    0..7 => Command::Open,
                    7..17 => Command::Close,
                    17..19 => Command::Stop,
                    19..21 => Command::ClearFault,
                    21 => Command::Calibrate,
                    22 => Command::Relearn,
                    _ => {
                        let percent = self.rng.range(15.0, 100.0);
                        let hold = self.rng.range(3.0, 60.0);
                        Command::Settings(format!("{{\"open_percent\": {percent}, \"hold_s\": {hold}}}"))
                    }
                };
                let busy = s.status.as_ref().is_none_or(|s| s.calibrating) || s.hang_at.is_some();
                let alone = !busy && self.now.is_empty();
                self.last = if alone { command.name() } else { "a request with trouble" };
                self.closes.clear();
                self.count(format!("asked: {}", command.name()));
                return s.asked.push_back(command);
            }
        };
        let until = s.us + self.rng.time(lo, hi);
        if self.now.insert(what, until).is_none() {
            self.set(s, what, true);
            self.count(format!("{what:?}"));
        }
        self.last = "trouble";
        if what == Button {
            self.last = "button";
            self.closes.clear();
        }
    }

    fn every_ms(&mut self, s: &mut Sim) {
        if let Some(mut eye) = s.eye.take() {
            eye.look(s.us, s.reading, s.panel, &mut s.memory);
            s.eye = Some(eye);
        }
        for what in TROUBLES {
            if self.now.get(&what).is_some_and(|until| s.us >= *until) {
                self.now.remove(&what);
                self.set(s, what, false);
                self.calm_us = s.us;
            }
        }
        if !self.quiet && s.us >= self.next_us {
            self.happens(s);
            self.next_us = s.us + self.rng.time(100.0, 240_000.0);
        }
        self.look(s);
    }

    /// The rules.
    fn look(&mut self, s: &Sim) {
        // A hung program is the failsafe timer's matter.
        let driven = s.awake && s.duty > 0.0 && s.us - s.fed_us < 10_000;
        let closing = driven && s.dir == Dir::Close;
        let last = |what: &mut u32, on: bool, most: u32, rule: &str| {
            *what = if on { *what + 1 } else { 0 };
            assert!(*what <= most, "{rule} for {what} ms, at {:.0}, {:?}", s.x, self.now);
        };
        // Never into a dog: not where heat still counts. The real detector needs three pictures for it.
        let warm = (s.dog || s.heat) && s.x >= s.heat_from && s.reading && s.us >= s.warm_us;
        let first = if let Some(e) = &s.eye { e.doorway.first_close((s.us / 1000) as u32) } else { s.first_close };
        // It closes a few mm while it looks for the open end, to touch it twice.
        let touching = s.x < AT_THE_END || s.status.as_ref().is_none_or(|s| s.p.is_none());
        let counts = s.x < LAST_5_CM && !touching && !first;
        let quick = if s.eye.is_some() { 700 } else { 20 };
        last(&mut self.into_heat, closing && warm && counts, quick, "closing with somebody in the doorway");
        let blind = closing && !s.reading && s.x < LAST_5_CM && !touching;
        let quick = if s.eye.is_some() { 620 } else { 20 };
        last(&mut self.without_sensor, blind, quick, "closing without the sensor");
        last(&mut self.with_arm_up, closing && s.arm_up && !touching, 20, "closing with the arm swung up");
        last(&mut self.under_the_button, driven && s.pressed, 20, "moving with the button held");
        last(
            &mut self.with_bad_power,
            driven && (s.supply < 9000 || s.fault),
            40,
            "driving on a low supply or a fault",
        );
        // Into something solid: a short push, and never harder than the driver's own limit.
        let solid = closing && s.block.is_some_and(|b| s.x > b);
        last(&mut self.into_block, solid, 600, "pushing something solid");
        last(&mut self.pushing_hard, solid && s.ma() > 1050.0, 15, "pushing with over 1.05 A");
        last(&mut self.awake, s.awake, 60_000, "one move");
        assert!(s.unsteered_ms <= 401, "nobody steered for {} ms", s.unsteered_ms);

        let Some(status) = &s.status else { return };
        let fault = status.fault.is_some() && !touching;
        last(&mut self.closing_with_fault, closing && fault, 120, "closing with a fault latched");
        // Oscillation: at most 3 reversals in 2 minutes and 10 openings for a dog in 15, then it stays open.
        if closing && !self.was_closing && s.x > AT_THE_END.min(60.0) {
            self.closes.retain(|t| s.us - t < 900_000_000);
            self.closes.push(s.us);
            assert!(self.closes.len() <= 26, "{} closes in 15 minutes by itself", self.closes.len());
        }
        self.was_closing = closing;
        self.honest(s);
        self.settled(s);
    }

    /// What it reports is where the panel is, or that nobody knows.
    fn honest(&self, s: &Sim) {
        let status = s.status.as_ref().unwrap();
        if (s.us / 1000) as u32 != status.at_ms {
            return; // the panel may have moved since
        }
        let say = format!("reported {} ({}), at {:.0}", status.state, status.detail, s.x);
        if let Some(p) = status.p {
            assert!((p as f32 + CLOSED - s.x).abs() < 60.0, "p {p}, {say}");
        }
        match status.state {
            "closed" => assert!(s.x > CLOSED - 100.0, "{say}"),
            "open" => assert!(s.x < CLOSED * 0.86, "{say}"),
            "opening" | "closing" => assert!(status.dir.is_some(), "{say}"),
            state => assert_eq!(state, "unknown"),
        }
        assert!(status.engaged || status.state == "unknown", "the panel is off the arm: {say}");
    }

    /// A minute and a half after the last thing that happened, the door is where it should be.
    fn settled(&mut self, s: &Sim) {
        let bad = self.now.keys().any(|t| !matches!(t, Dog | Heat));
        let status = s.status.as_ref().unwrap();
        if bad || s.us - self.calm_us != 90_000_000 || s.us < s.warm_us + 90_000_000 || !status.engaged {
            return;
        }
        let open = s.x < CLOSED * 0.86;
        let say = format!("after {}: at {:.0}, {status:?}", self.last, s.x);
        let dog = s.dog && s.heat_from == f32::MIN;
        if dog && !matches!(self.last, "stop" | "button") {
            assert!(open, "a dog locked out {say}");
            self.count("settled: open for a dog");
        } else if self.last == "open" && !s.heat && !s.dog {
            assert!(open, "not opened when asked {say}");
            self.count("settled: open as asked");
        } else if status.fault.is_some() && self.last != "stop" {
            self.count("settled: a fault");
            let stuck = status.fault == Some(Fault::CouldNotOpen); // where it was when the last try failed
            assert!(open || stuck || s.x > CLOSED - 100.0, "{say}");
        } else if self.last == "close" && !s.dog && !s.heat && s.block.is_none() && !status.hold {
            assert!(s.x > CLOSED - 100.0, "not closed when asked {say}");
            self.count("settled: closed as asked");
        }
    }
}

/// `None` in flash = as it was when the day began.
struct Flash {
    settings: Settings,
    closed: Option<i32>,
    learned: Option<Learned>,
}

/// The board starts again: everything in RAM is gone.
fn restart(d: Door, flash: &mut Flash, world: &Rc<RefCell<World>>) -> Door {
    let mut s = d.board;
    let mut w = world.borrow_mut();
    if let Some(saved) = s.saved.pop() {
        flash.settings = saved;
    }
    flash.closed = s.saved_closed.take().or(flash.closed);
    flash.learned = s.saved_learned.take().or(flash.learned.take());
    (s.cut, s.awake, s.duty, s.v, s.hang_at) = (false, false, 0.0, 0.0, None);
    (s.status, s.panel) = (None, None);
    s.asked.clear();
    s.log.push(format!("{:8.2} ---- {}", s.us as f64 / 1e6, if w.power_cut { "power cut" } else { "restart" }));
    s.us += 1_500_000;
    s.zero = w.rng.below(100_000) as i32 - 50_000;
    if w.power_cut {
        s.memory.iter_mut().for_each(|m| *m = w.rng.next() as u32);
        s.warm_us = s.us + 90_000_000;
        s.first_close = true;
        w.last = "a power cut";
    }
    if let Some(eye) = &mut s.eye {
        eye.doorway = Default::default();
        if let Some((background, noise)) = door_logic::keep::load_background(&s.memory) {
            eye.doorway.restore(&background, &noise);
        }
    }
    (w.calm_us, w.awake) = (s.us, 0);
    w.closes.clear();
    let install = door_logic::control::Install { closed: flash.closed, learned: flash.learned.clone(), ..installed() };
    let kept = door_logic::keep::load(&s.memory);
    Control::new(s, install, flash.settings.clone(), kept)
}

fn one_day(day: u64, eye: bool, hours: u64) -> BTreeMap<String, u32> {
    let mut rng = Rng(day ^ 0xD09);
    let mut s = Sim::at(CLOSED);
    // Every fourth day the clocks start again from 0 during it.
    if rng.chance(4) {
        s.us = ((1u64 << 32) - rng.below(hours * 3_600_000)) * 1000;
    }
    s.warm_us = s.us + 90_000_000;
    s.first_close = true;
    s.stiff = rng.range(0.0, 60.0);
    s.eye = eye.then(|| Box::new(Eye::new(day, rng.range(5.0, 25.0))));
    let world = Rc::new(RefCell::new(World::new(day, eye, s.us)));
    let look = world.clone();
    s.every_ms = Some(Box::new(move |s| look.borrow_mut().every_ms(s)));
    let settings = Settings {
        auto_open: true,
        auto_close: !rng.chance(5),
        // Without it, a calibration takes something solid just short of the frame for the closed door.
        expected_travel: CLOSED as i32,
        ..Settings::default()
    };
    let mut flash = Flash { settings: settings.clone(), closed: installed().closed, learned: installed().learned };
    let d = Control::new(s, installed(), settings, None);
    let mut end = d.board.us + hours * 3_600_000_000;

    let mut go = |d: &mut Option<Door>, end: u64| {
        while d.as_ref().unwrap().board.us < end {
            let door = d.as_mut().unwrap();
            let whole = run(async {
                door.step().await;
                door.board.wait_ms(2).await;
            });
            if whole.is_none() {
                *d = Some(restart(d.take().unwrap(), &mut flash, &world));
            }
            // Only the end of the log is ever needed.
            let log = &mut d.as_mut().unwrap().board.log;
            if log.len() > 2000 {
                log.drain(..1000);
            }
        }
    };
    let mut door = Some(d);
    let failed = {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            go(&mut door, end);
            // Then peace returns: whatever happened, the door works again without anybody opening its case.
            world.borrow_mut().quiet = true;
            door.as_mut().unwrap().board.hang_at = None;
            end = door.as_ref().unwrap().board.us + 320_000_000;
            go(&mut door, end);
            for pressed in [true, false] {
                // The arm may have been up.
                let d = door.as_mut().unwrap();
                d.board.pressed = pressed && d.door.stowed;
                end = d.board.us + 200_000;
                go(&mut door, end);
            }
            door.as_mut().unwrap().board.asked.extend([Command::ClearFault, Command::Close]);
            end = door.as_ref().unwrap().board.us + 90_000_000;
            go(&mut door, end);
            let d = door.as_mut().unwrap();
            assert!(d.is_closed() && d.board.x > CLOSED - 100.0, "it doesn't close any more: {:?}", d.board.status);
            assert_eq!(d.door.fault, None);
        }));
        result.err()
    };
    if let Some(failed) = failed {
        if let Some(d) = &door {
            let log = &d.board.log;
            eprintln!("day {day}, real detector {eye}:\n{}", log[log.len().saturating_sub(60)..].join("\n"));
        }
        std::panic::resume_unwind(failed);
    }
    let mut count = std::mem::take(&mut world.borrow_mut().count);
    count.insert("hours".into(), hours as u32);
    count
}

fn days(days: std::ops::Range<u64>, eye: bool, hours: u64) -> BTreeMap<String, u32> {
    let only: Option<u64> = std::env::var("DAY").ok().and_then(|d| d.parse().ok());
    let many: Option<u64> = std::env::var("DAYS").ok().and_then(|d| d.parse().ok());
    let days = days.start..many.map_or(days.end, |n| days.start + n);
    if let Some(day) = only {
        return if days.contains(&day) { one_day(day, eye, hours) } else { BTreeMap::new() };
    }
    let next = std::sync::atomic::AtomicU64::new(days.start);
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let mut all = BTreeMap::new();
    std::thread::scope(|scope| {
        let work = || {
            let mut mine = Vec::new();
            loop {
                let day = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if !days.contains(&day) {
                    return mine;
                }
                mine.push(one_day(day, eye, hours));
            }
        };
        let threads: Vec<_> = (0..threads).map(|_| scope.spawn(work)).collect();
        for thread in threads {
            for (what, n) in thread.join().expect("a rule was broken").into_iter().flatten() {
                *all.entry(what).or_default() += n;
            }
        }
    });
    println!("{all:#?}");
    all
}

#[test]
fn random_days() {
    let all = days(0..50, false, 3);
    assert!(all.is_empty() || all.values().all(|n| *n >= 5), "something hardly ever happened: {all:#?}");
}

#[test]
fn random_days_with_the_real_detector() {
    let all = days(100_000..100_025, true, 3);
    assert!(all.is_empty() || all.contains_key("settled: open for a dog"));
}
