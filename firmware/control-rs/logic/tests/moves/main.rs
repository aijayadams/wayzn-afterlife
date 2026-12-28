//! One move at a time: against a simulated drive, and what stops the moves recorded on a real door.

mod loads;

use door_logic::motion::{Leg, LegConfig, LegControl, LoadWatch, Normal};
use loads::{MORNING, RUNS, Run};

/// Speed follows duty with a lag; current is friction plus what it takes to accelerate, or to push. Fitted to the real
/// drive's runs without a load.
#[derive(Clone)]
struct Drive {
    pos: f64,
    v: f64,
    ma: f64,
    /// The end switch opens.
    end_at: f64,
    /// Something solid.
    wall_at: f64,
    drag: (f64, f64),
    /// From, to, mA.
    push: (f64, f64, f64),
    gain: f64,
    wire_off: bool,
    noise: u64,
}

impl Default for Drive {
    fn default() -> Self {
        let never = f64::MAX;
        Self {
            pos: 0.0,
            v: 0.0,
            ma: 0.0,
            end_at: never,
            wall_at: never,
            drag: (never, 0.0),
            push: (never, never, 0.0),
            gain: 17.5,
            wire_off: false,
            noise: 1,
        }
    }
}

impl Drive {
    fn step(&mut self, duty: f64, dt: f64) {
        let cut = self.wire_off || self.pos >= self.end_at;
        let drag = if self.pos >= self.drag.0 { self.drag.1 } else { 0.0 };
        let push = if (self.push.0..self.push.1).contains(&self.pos) { self.push.2 } else { 0.0 };
        let load = drag + push;
        let turns = if cut { 0.0 } else { (duty - 10.5).max(0.0) * self.gain };
        let to = (turns - load * 1.5).max(0.0);
        self.v += (to - self.v) * dt / if cut { 0.01 } else { 0.05 };
        if self.pos >= self.wall_at {
            self.v = 0.0;
        }
        self.pos += self.v * dt;
        self.ma = if cut || duty <= 0.0 { 0.0 } else { (220.0 + load + (duty - 10.5 - self.v / 17.5) * 12.0).max(0.0) };
        // The real readings swing about this much.
        self.noise = self.noise * 48271 % 0x7FFF_FFFF;
        self.ma *= 1.0 + 0.6 * ((self.noise % 200) as f64 / 100.0 - 1.0);
    }
}

#[derive(Debug)]
struct Out {
    leg: Leg,
    pos: f64,
    s: f64,
    fastest: f64,
    /// The average current after the first second: how the door learns its normal.
    normal: f32,
}

impl Out {
    fn blocked(&self) -> bool {
        matches!(self.leg, Leg::Blocked(_))
    }
}

fn run(mut drive: Drive, goal: i32, cfg: LegConfig, normal: Option<Normal>) -> Out {
    let mut leg = LegControl::new(cfg, goal);
    let mut us = 0xFFFF_F000u32; // wraps during the run
    let (mut s, mut fastest, mut sum, mut n) = (0.0, 0.0f64, 0.0, 0);
    let ended = loop {
        assert!(s < 120.0, "it never ended");
        let is = leg.step(us, drive.pos.floor() as i32, drive.ma as f32, normal);
        if is != Leg::Running {
            break is;
        }
        if s > 1.0 {
            (sum, n) = (sum + leg.smooth_ma, n + 1);
        }
        drive.step(leg.duty.into(), 0.0012);
        (us, s) = (us.wrapping_add(1200), s + 0.0012);
        fastest = fastest.max(drive.v);
    };
    for _ in 0..100 {
        drive.v *= 0.9; // the brake
        drive.pos += drive.v * 0.0012;
    }
    Out { leg: ended, pos: drive.pos, s, fastest, normal: sum / n.max(1) as f32 }
}

fn plain(drive: Drive, goal: i32) -> Out {
    run(drive, goal, LegConfig::default(), None)
}

#[test]
fn free_moves() {
    for goal in [100, 1000, 6000, 13_500] {
        let o = plain(Drive::default(), goal);
        assert!(o.leg == Leg::Arrived && (o.pos - goal as f64).abs() < 12.0 && o.fastest < 1000.0, "{goal}: {o:?}");
    }
    // A stiffer or an easier drive than measured.
    for gain in [13.0, 22.0] {
        let o = plain(Drive { gain, ..Drive::default() }, 6000);
        assert!(o.leg == Leg::Arrived && (o.pos - 6000.0).abs() < 15.0 && o.fastest < 1050.0, "{gain}: {o:?}");
    }
}

#[test]
fn ends_and_a_loose_wire() {
    let o = plain(Drive { end_at: 5000.0, ..Drive::default() }, 15_000);
    assert!(o.leg == Leg::End && (o.pos - 5000.0).abs() < 30.0, "{o:?}");
    let o = plain(Drive { end_at: 0.0, ..Drive::default() }, 15_000);
    assert!(o.leg == Leg::End && o.pos < 5.0 && o.s < 1.0, "already there: {o:?}");
    let o = plain(Drive { wire_off: true, ..Drive::default() }, 150);
    assert!(o.leg == Leg::End && o.pos < 5.0 && o.s < 1.0, "a loose wire: {o:?}");
    let slow = LegConfig { speed: 250.0, ..LegConfig::default() };
    let o = run(Drive { end_at: 200.0, ..Drive::default() }, 400, slow, None);
    assert_eq!(o.leg, Leg::End, "a slow touch");
}

#[test]
fn something_in_the_way_without_a_learned_current() {
    let o = plain(Drive { wall_at: 3000.0, ..Drive::default() }, 6000);
    assert!(o.blocked() && o.pos < 3005.0, "{o:?}");
    let o = plain(Drive { wall_at: 0.0, ..Drive::default() }, 6000);
    assert!(o.blocked() && o.s < 1.0, "from the start: {o:?}");
    let o = plain(Drive { drag: (3000.0, 350.0), ..Drive::default() }, 9000);
    assert!(o.blocked() && o.pos < 3400.0, "heavy drag: {o:?}");
    assert_eq!(plain(Drive { drag: (0.0, 80.0), ..Drive::default() }, 6000).leg, Leg::Arrived, "a light panel");
    let cfg = LegConfig { limit_ma: 700.0, fast_ma: 1000.0, ..LegConfig::default() };
    let panel = Drive { drag: (0.0, 180.0), ..Drive::default() };
    assert_eq!(run(panel.clone(), 6000, cfg, None).leg, Leg::Arrived, "a real panel's load");
    let o = run(Drive { wall_at: 3000.0, ..panel }, 6000, cfg, None);
    assert!(o.blocked() && o.s < 5.0, "{o:?}");
}

fn door() -> LegConfig {
    LegConfig { limit_ma: 850.0, fast_ma: 1050.0, ..LegConfig::default() }
}

fn panel() -> Drive {
    Drive { drag: (0.0, 100.0), ..Drive::default() }
}

/// Learned the way the door does it.
fn learned(margin_ma: f32) -> Option<Normal> {
    Some(Normal { ma: run(panel(), 13_000, door(), None).normal, margin_ma })
}

#[test]
fn something_in_the_way_of_a_close() {
    let normal = learned(90.0);
    assert_eq!(run(panel(), 13_000, door(), normal).leg, Leg::Arrived);
    let o = run(Drive { wall_at: 3000.0, ..panel() }, 6000, door(), normal);
    assert!(o.blocked() && (2990.0..3005.0).contains(&o.pos), "{o:?}");
    let soft = Drive { push: (3000.0, f64::MAX, 110.0), ..panel() };
    assert_eq!(run(soft.clone(), 9000, door(), None).leg, Leg::Arrived, "a fixed limit misses a soft push");
    let o = run(soft, 9000, door(), normal);
    assert!(o.blocked() && (2990.0..3300.0).contains(&o.pos), "{o:?}");
}

/// A dog that shoves the opening panel doesn't stop it; a real jam does.
#[test]
fn shoved_while_opening() {
    let (cfg, normal) = (LegConfig { push_ok: true, ..door() }, learned(150.0));
    // Near 700 mA smoothed, as a real dog's shove, and near 770.
    for ma in [110.0, 140.0] {
        let o = run(Drive { push: (3000.0, 3600.0, ma), ..panel() }, 9000, cfg, normal);
        assert_eq!(o.leg, Leg::Arrived, "{ma} mA");
    }
    let o = run(Drive { push: (3000.0, 3600.0, 300.0), ..panel() }, 9000, cfg, normal);
    assert!(o.blocked() && o.pos < 3600.0, "past the limit: {o:?}");
    let o = run(Drive { push: (3000.0, f64::MAX, 120.0), ..panel() }, 9000, cfg, normal);
    assert!(o.blocked() && o.pos < 6000.0, "a push that never ends: {o:?}");
    let o = run(Drive { wall_at: 3000.0, ..panel() }, 6000, cfg, normal);
    assert!(o.blocked() && o.pos < 3005.0 && o.s < 5.0, "jammed: {o:?}");
    let o = run(Drive { drag: (3000.0, 400.0), ..panel() }, 9000, cfg, normal);
    assert!(o.blocked() && o.pos < 4500.0, "heavy drag: {o:?}");
}

/// With so much more current all along. Where it said "blocked".
fn replay(run: &Run, margin: f32, more_ma: f32) -> Option<i32> {
    const DT: f32 = 0.0012;
    let mut watch = LoadWatch::default();
    let (mut i, mut s) = (0, 1.0);
    while s < run.points.last().unwrap().0 {
        while i + 2 < run.points.len() && run.points[i + 1].0 < s {
            i += 1;
        }
        let (a, b) = (run.points[i], run.points[i + 1]);
        let f = (s - a.0) / (b.0 - a.0).max(0.01);
        let moved = a.1 as f32 + (b.1 - a.1) as f32 * f;
        let x = if run.closing { 45.0 + moved } else { 13_270.0 - moved };
        let slot = (x * 32.0 / 13_558.0 - 0.5).clamp(0.0, 30.99);
        let normal = &MORNING[run.speed][run.closing as usize];
        let (n, part) = (slot as usize, slot.fract());
        let normal = Normal {
            ma: normal[n] + (normal[n + 1] - normal[n]) * part,
            // The seal.
            margin_ma: margin + if run.closing && x > 13_424.0 - 450.0 { 70.0 } else { 0.0 },
        };
        if watch.blocked(DT, moved as i32, a.2 + (b.2 - a.2) * f + more_ma, normal) {
            return Some(moved as i32);
        }
        s += DT;
    }
    None
}

#[test]
fn recorded_on_a_real_door() {
    for run in &RUNS {
        // An easier or a stiffer door: neither may matter.
        for more in [-40.0, 0.0, 80.0] {
            let at = replay(run, if run.closing { 90.0 } else { 150.0 }, more);
            assert_eq!(at.is_some(), run.blocked, "{} {more:+} mA: {at:?}", run.name);
        }
    }
    // Far out of order, not just stiff: that stops it, even though it is steady.
    assert!(replay(&RUNS[2], 90.0, 300.0).is_some());
}
