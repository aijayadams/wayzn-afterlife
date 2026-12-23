//! One leg of a move: speed profile, speed control and the decision to stop. (`motion.h`)
//!
//! Distances are encoder counts in the direction of the move; speeds are counts/s. At either end of its travel the
//! drive cuts its own current, so "stopped with no current" is an end (or a loose motor wire: the caller must check
//! where it is) and "stopped, or slow, with current" is something in the way.

use libm::sqrtf;

use crate::since;

const STOP_SHORT: i32 = 4; // it coasts a few counts at creep speed
const KP: f32 = 0.02;
const KI: f32 = 0.15;
const END_MA: f32 = 60.0;
const START_EXTRA_MA: f32 = 150.0;

#[derive(Clone, Copy, Debug)]
pub struct LegConfig {
    /// Cruising speed.
    pub speed: f32,
    /// counts/s², both ways.
    pub accel: f32,
    /// Speed of the last few counts.
    pub creep: f32,
    /// %
    pub max_duty: f32,
    /// Smoothed current that means "blocked", once up to speed.
    pub limit_ma: f32,
    /// Unsmoothed, held 10 ms.
    pub fast_ma: f32,
    /// An open may be pushed: an impatient dog shoves the panel while it opens. Opening can't squeeze a dog, so a rise
    /// above the move's normal doesn't stop it. The guards against a real jam stay.
    pub push_ok: bool,
    /// A push that lasts longer than this is more than any dog's shove.
    pub push_max_s: f32,
    /// How long it may run much slower than asked while pushed (0.15 s otherwise).
    pub push_slow_s: f32,
}

impl Default for LegConfig {
    fn default() -> Self {
        Self {
            speed: 800.0,
            accel: 1600.0,
            creep: 200.0,
            max_duty: 85.0,
            limit_ma: 500.0,
            fast_ma: 850.0,
            push_ok: false,
            push_max_s: 2.0,
            push_slow_s: 1.0,
        }
    }
}

/// Why a leg was stopped as blocked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blocked {
    Peak,
    Stopped,
    OverLimit,
    RoseAboveNormal,
    PushedTooLong,
    TooSlow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Leg {
    Running,
    Arrived,
    /// Stopped, no current: an end, or a loose motor wire.
    End,
    Blocked(Blocked),
}

impl Leg {
    /// For the log.
    pub const fn why(self) -> &'static str {
        match self {
            Leg::Running => "",
            Leg::Arrived => "arrived",
            Leg::End => "stopped, no current",
            Leg::Blocked(Blocked::Peak) => "current peak",
            Leg::Blocked(Blocked::Stopped) => "stopped, still drawing current",
            Leg::Blocked(Blocked::OverLimit) => "current over the limit",
            Leg::Blocked(Blocked::RoseAboveNormal) => "current rose above this move's normal",
            Leg::Blocked(Blocked::PushedTooLong) => "pushed for too long: stuck",
            Leg::Blocked(Blocked::TooSlow) => "much slower than asked",
        }
    }
}

/// What this stretch of the travel usually takes at this speed, and how much more means something is in the way.
#[derive(Clone, Copy, Debug)]
pub struct Normal {
    pub ma: f32,
    pub margin_ma: f32,
}

/// Something in the way, or just a stiffer door? Both draw more than the learned normal. A stiffer door does so from
/// the start and all the way, so each move first takes that extra as its own baseline; something in the way shows as a
/// rise above it. The baseline may rise only slowly with distance, and never by more than `MAX_EXTRA_MA` in all:
/// beyond that the door is out of order, not just stiff.
#[derive(Clone, Debug, Default)]
pub struct LoadWatch {
    /// The largest rise above the baseline so far, mA.
    pub top: f32,
    /// The baseline: how much more than the learned normal this move takes, mA.
    pub extra: f32,
    t: f32,
    last: i32,
}

impl LoadWatch {
    const SETTLE_S: f32 = 0.5;
    const RISE_PER_COUNT: f32 = 0.005;
    const MAX_EXTRA_MA: f32 = 150.0;

    /// Call once up to speed. True = something is in the way.
    pub fn blocked(&mut self, dt: f32, moved: i32, ma: f32, normal: Normal) -> bool {
        let d = ma - normal.ma;
        if self.t < Self::SETTLE_S {
            self.extra = if self.t == 0.0 { d } else { self.extra + (d - self.extra) * dt / (0.15 + dt) };
        } else if d < self.extra {
            self.extra += (d - self.extra) * dt / (1.0 + dt);
        } else {
            self.extra = d.min(self.extra + Self::RISE_PER_COUNT * (moved - self.last) as f32);
        }
        self.extra = self.extra.min(Self::MAX_EXTRA_MA);
        self.t += dt;
        self.last = moved;
        if self.t >= Self::SETTLE_S {
            self.top = self.top.max(d - self.extra);
        }
        d > self.extra + normal.margin_ma
    }
}

pub struct LegControl {
    /// %, for the motor. 0 once the leg has ended.
    pub duty: f32,
    pub speed: f32,
    pub want: f32,
    pub smooth_ma: f32,
    /// Time this leg spent pushed (`push_ok`), for the log.
    pub pushed_s: f32,
    pub load: LoadWatch,
    cfg: LegConfig,
    goal: i32,
    state: Leg,
    clock: Option<Clock>,
    progress: i32,
    win_moved: i32,
    run_s: f32,
    integral: f32,
    fast_s: f32,
    slow_s: f32,
    cruise_s: f32,
    push_now: f32,
}

/// Microsecond timestamps: the last step, the last progress, the start of the speed window.
struct Clock {
    step: u32,
    progress: u32,
    window: u32,
}

impl LegControl {
    pub fn new(cfg: LegConfig, goal: i32) -> Self {
        Self {
            duty: 0.0,
            speed: 0.0,
            want: 0.0,
            smooth_ma: 0.0,
            pushed_s: 0.0,
            load: LoadWatch::default(),
            cfg,
            goal,
            state: Leg::Running,
            clock: None,
            progress: 0,
            win_moved: 0,
            run_s: 0.0,
            integral: 0.0,
            fast_s: 0.0,
            slow_s: 0.0,
            cruise_s: 0.0,
            push_now: 0.0,
        }
    }

    /// Call about every millisecond, then drive the motor at `duty`. moved: counts so far; ma: motor current.
    pub fn step(&mut self, us: u32, moved: i32, ma: f32, normal: Option<Normal>) -> Leg {
        let Some(clock) = &mut self.clock else {
            self.clock = Some(Clock { step: us, progress: us, window: us });
            return self.state;
        };
        let dt = since(us, clock.step) as f32 / 1e6;
        clock.step = us;
        if dt <= 0.0 || self.state != Leg::Running {
            return self.state;
        }
        self.run_s += dt;
        self.smooth_ma += (ma - self.smooth_ma) * dt / (0.050 + dt);
        let window = since(us, clock.window);
        if window >= 20_000 {
            // speed over 20 ms slices, lightly filtered
            let v = (moved - self.win_moved) as f32 / (window as f32 / 1e6);
            self.speed += (v - self.speed) * 0.5;
            clock.window = us;
            self.win_moved = moved;
        }

        let left = self.goal - moved;
        if left <= STOP_SHORT {
            return self.finish(Leg::Arrived);
        }
        self.fast_s = if ma > self.cfg.fast_ma { self.fast_s + dt } else { 0.0 };
        if self.fast_s >= 0.010 {
            return self.finish(Leg::Blocked(Blocked::Peak));
        }
        if moved - self.progress >= 5 {
            self.progress = moved;
            clock.progress = us;
        }
        if self.run_s > 0.35 && since(us, clock.progress) > 200_000 {
            return self.finish(if self.smooth_ma < END_MA { Leg::End } else { Leg::Blocked(Blocked::Stopped) });
        }
        if self.run_s > 0.5
            && let Some(why) = self.in_the_way(dt, moved, normal)
        {
            return self.finish(Leg::Blocked(why));
        }

        let brake = sqrtf(2.0 * self.cfg.accel * left as f32); // slow enough to stop in what's left
        let top = self.cfg.creep.max(self.cfg.speed.min(brake));
        self.want = (self.want + self.cfg.accel * dt).min(top);
        if self.want >= top {
            self.cruise_s += dt;
        }
        let err = self.want - self.speed;
        self.integral = (self.integral + KI * err * dt).clamp(-20.0, 20.0);
        self.duty = (10.5 + self.want / 17.5 + KP * err + self.integral).clamp(0.0, self.cfg.max_duty);
        self.state
    }

    fn in_the_way(&mut self, dt: f32, moved: i32, normal: Option<Normal>) -> Option<Blocked> {
        // Speeding up takes extra current: allow it until 0.25 s after reaching speed.
        let cruising = self.cruise_s >= 0.25;
        if self.smooth_ma > self.cfg.limit_ma + if cruising { 0.0 } else { START_EXTRA_MA } {
            return Some(Blocked::OverLimit);
        }
        let rose = match normal {
            Some(n) if cruising => self.load.blocked(dt, moved, self.smooth_ma, n),
            _ => false,
        };
        if rose && !self.cfg.push_ok {
            return Some(Blocked::RoseAboveNormal);
        }
        // A push, and how long it has gone on (eases off when it stops).
        if rose {
            self.push_now += dt;
            self.pushed_s += dt;
        } else {
            self.push_now = (self.push_now - dt).max(0.0);
        }
        if self.push_now > self.cfg.push_max_s {
            return Some(Blocked::PushedTooLong);
        }
        let slow = self.speed < 0.5 * self.want && self.smooth_ma >= END_MA;
        self.slow_s = if slow { self.slow_s + dt } else { 0.0 };
        let allowed = if self.cfg.push_ok && self.push_now > 0.0 { self.cfg.push_slow_s } else { 0.15 };
        (self.slow_s >= allowed).then_some(Blocked::TooSlow)
    }

    fn finish(&mut self, s: Leg) -> Leg {
        self.duty = 0.0;
        self.state = s;
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whatever the encoder and the current say, also nonsense: the duty stays within its limits, a leg that has ended
    /// stays ended, and it always ends within its time at a standstill.
    #[test]
    fn any_input() {
        let mut seed = 1u64;
        let mut below = |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        for round in 0..3000 {
            let cfg = LegConfig { push_ok: round % 2 == 0, ..Default::default() };
            let mut leg = LegControl::new(cfg, below(14_000) as i32);
            let (mut us, mut moved, mut ma) = (below(1 << 32) as u32, 0, 0.0);
            let mut ended = None;
            for _ in 0..below(6000) {
                us = us.wrapping_add([0, 900, 1000, 1100, 30_000][below(5) as usize]);
                if below(20) == 0 {
                    moved = [moved, moved + 50, moved - 50, 0, 100_000_000, -100_000_000][below(6) as usize];
                }
                moved += below(2) as i32;
                if below(30) == 0 {
                    ma = [0.0, 50.0, 330.0, 700.0, 1e6][below(5) as usize];
                }
                let normal = (below(3) > 0).then_some(Normal { ma: 330.0, margin_ma: 250.0 });
                let leg_is = leg.step(us, moved, ma, normal);
                assert!((0.0..=85.0).contains(&leg.duty), "{}", leg.duty);
                assert!(ended.is_none_or(|e| e == leg_is));
                if leg_is != Leg::Running {
                    assert_eq!(leg.duty, 0.0);
                    ended = Some(leg_is);
                }
            }
        }
    }

    /// Steps every ms with this current, moving at the speed that is asked for. How it ended, and when, ms.
    fn run(cfg: LegConfig, normal: Option<Normal>, ma: impl Fn(u32) -> f32) -> (Leg, u32) {
        let mut leg = LegControl::new(cfg, 13_000);
        let mut x = 0.0;
        for ms in 0..60_000 {
            x += leg.want / 1000.0;
            let is = leg.step(ms * 1000, x as i32, ma(ms), normal);
            if is != Leg::Running {
                return (is, ms);
            }
        }
        panic!("it never ended");
    }

    #[test]
    fn what_stops_it() {
        let cfg = LegConfig::default();
        let normal = Some(Normal { ma: 330.0, margin_ma: 250.0 });
        let from_3_s = |then: f32| move |ms| if ms < 3000 { 330.0 } else { then };
        assert_eq!(run(cfg, normal, |_| 330.0).0, Leg::Arrived);
        let (why, at) = run(cfg, normal, from_3_s(900.0));
        assert!(matches!(why, Leg::Blocked(_)) && at < 3060, "{why:?} at {at}");
        let high = LegConfig { limit_ma: 2000.0, fast_ma: 850.0, ..cfg };
        assert_eq!(run(high, None, from_3_s(851.0)), (Leg::Blocked(Blocked::Peak), 3009));
        assert_eq!(run(high, None, from_3_s(849.0)).0, Leg::Arrived);
        let (why, at) = run(cfg, None, from_3_s(520.0));
        assert!(why == Leg::Blocked(Blocked::OverLimit) && (3050..3250).contains(&at), "{why:?} at {at}");
        assert_eq!(run(cfg, None, from_3_s(499.0)).0, Leg::Arrived);
        let high = LegConfig { limit_ma: 850.0, fast_ma: 1050.0, ..cfg };
        let (why, at) = run(high, normal, from_3_s(650.0));
        assert!(why == Leg::Blocked(Blocked::RoseAboveNormal) && at < 3200, "{why:?} at {at}");
        assert_eq!(run(high, normal, |_| 460.0).0, Leg::Arrived, "only a stiffer door");
        assert!(matches!(run(high, normal, |_| 740.0).0, Leg::Blocked(_)), "too stiff to be in order");
        // A dog that shoves the opening panel doesn't stop it; one that never lets go does.
        let push = LegConfig { push_ok: true, ..high };
        let shove = |from: u32, to: u32| move |ms| if (from..to).contains(&ms) { 650.0 } else { 330.0 };
        assert_eq!(run(push, normal, shove(3000, 4500)).0, Leg::Arrived);
        assert_eq!(run(push, normal, shove(3000, 60_000)).0, Leg::Blocked(Blocked::PushedTooLong));
    }
}

#[cfg(kani)]
mod proofs {
    use super::*;

    /// However stiff a door has been: this much current over the learned normal always means something is in the way.
    #[kani::proof]
    fn no_stiffness_hides_a_dog() {
        let mut w = LoadWatch { top: 0.0, extra: kani::any(), t: kani::any(), last: kani::any() };
        kani::assume(w.extra <= LoadWatch::MAX_EXTRA_MA && w.extra >= -2000.0);
        kani::assume(w.t >= 0.0 && w.t < 100.0 && (-20_000..20_000).contains(&w.last));
        let (dt, moved, ma): (f32, i32, f32) = kani::any();
        let normal = Normal { ma: kani::any(), margin_ma: 250.0 };
        kani::assume(dt > 0.0 && dt < 0.5 && (-20_000..20_000).contains(&moved));
        kani::assume((0.0..=2000.0).contains(&ma) && (0.0..=1500.0).contains(&normal.ma));
        let blocked = w.blocked(dt, moved, ma, normal);
        assert!(w.extra <= LoadWatch::MAX_EXTRA_MA);
        assert!(blocked || ma - normal.ma <= LoadWatch::MAX_EXTRA_MA + normal.margin_ma);
    }
}
