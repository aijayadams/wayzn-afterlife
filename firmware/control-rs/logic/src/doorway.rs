//! Is the doorway clear? (`doorway.h`)
//!
//! Wraps the detector with what surrounds it: warm-up after a cold start, a sensor that stops answering or freezes, and
//! whole-scene drift. Anything uncertain counts as "not clear": that only keeps the door open.

use crate::{
    Pixels,
    detector::{Cells, Detector, Panel, Reading},
    drift::DriftWatch,
    since,
};

/// The sensor drifts by up to 3 C in its first minutes.
pub const WARMUP_MS: u32 = 90_000;
/// After a restart: this many frames say how far the whole view has shifted. One frame alone is up to 0.25 C off as a
/// whole, which can look like a dog in every pixel at once.
pub const ALIGN_FRAMES: usize = 10;
/// No good frame for this long: not reading.
pub const STALE_MS: u32 = 500;
/// The sensor's own noise makes this many identical frames impossible: it is frozen.
const FROZEN_FRAMES: u32 = 20;

/// The last 5 cm of a close (767 counts per inch) don't ask the sensor: the arriving panel fills its view, and only the
/// motor current stops the door there.
pub const NEARLY_SHUT: i32 = 1510;

/// Positions are counts from open, larger is more closed; `None` while not known.
pub fn nearly_shut(pos: Option<i32>, closed: Option<i32>) -> bool {
    matches!((pos, closed), (Some(pos), Some(closed)) if pos >= closed - NEARLY_SHUT)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    NotReading,
    WarmingUp,
    Learning,
    Occupied,
    Clear,
}

impl State {
    pub const fn text(self) -> &'static str {
        match self {
            State::NotReading => "sensor not reading",
            State::WarmingUp => "sensor warming up",
            State::Learning => "learning the empty doorway",
            State::Occupied => "occupied",
            State::Clear => "clear",
        }
    }
}

/// How the first frame after a restart differed from the background kept over it, for the log.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RestoreCheck {
    pub mean: f32,
    pub max: f32,
    pub max_i: u8,
    /// Pixels more than 0.5 C warmer.
    pub warm: u8,
    /// What was added to the kept background.
    pub shift: f32,
}

#[derive(Clone, Copy, Debug)]
enum Start {
    /// Cold start: since when the sensor has been warming up.
    Cold(Option<u32>),
    /// The background was restored; how far each of the first frames is from it, as a whole.
    Restored {
        shifts: [f32; ALIGN_FRAMES],
        n: usize,
    },
    Done,
}

#[derive(Clone, Debug)]
pub struct Doorway {
    pub det: Detector,
    pub last: Reading,
    pub relearns: u32,
    pub restored: Option<RestoreCheck>,
    start: Start,
    /// Not closed since a cold start.
    first: bool,
    door_open: bool,
    drift: DriftWatch,
    prev: Option<Pixels>,
    same: u32,
    last_good: Option<u32>,
}

impl Default for Doorway {
    fn default() -> Self {
        Self {
            det: Detector::default(),
            last: Reading::default(),
            relearns: 0,
            restored: None,
            start: Start::Cold(None),
            first: false,
            door_open: false,
            drift: DriftWatch::default(),
            prev: None,
            same: 0,
            last_good: None,
        }
    }
}

impl Doorway {
    /// The background from before a software restart: no warm-up, and a dog there now isn't learned as background.
    pub fn restore(&mut self, bg: &Pixels, noise: &Pixels) {
        self.det.load_background(bg, noise);
        self.start = Start::Restored { shifts: [0.0; ALIGN_FRAMES], n: 0 };
    }

    pub fn warming(&self) -> bool {
        matches!(self.start, Start::Cold(_))
    }

    /// One good frame, about every 100 ms. still: nothing is moving.
    pub fn frame(&mut self, t: &Pixels, now: u32, panel: Panel, still: bool) {
        self.same = if self.prev.as_ref() == Some(t) { self.same + 1 } else { 0 };
        self.prev = Some(*t);
        if self.same >= FROZEN_FRAMES {
            return; // let it go stale
        }
        self.last_good = Some(now);
        self.door_open = matches!(panel, Panel::Known { closed: false, .. });
        match &mut self.start {
            Start::Cold(from) => {
                if since(now, *from.get_or_insert(now)) < WARMUP_MS {
                    return;
                }
                self.start = Start::Done;
                self.first = true;
                self.relearn();
            }
            Start::Restored { .. } => {
                if !self.line_up(t) {
                    return;
                }
            }
            Start::Done => {}
        }
        self.first &= !matches!(panel, Panel::Known { closed: true, .. });
        self.det.follow = self.first && self.door_open && !still;
        self.last = self.det.update(t, panel);
        // Relearn on drift only while closed or lost: when open, a stuck "occupied" just keeps it open.
        if self.drift.update(t, self.last.occupied, now) && still && !self.door_open {
            self.relearn();
            self.relearns += 1;
        }
    }

    /// The whole view can come back shifted after a restart. Takes that out of the kept background: the median, as a dog
    /// covers at most ~14 of 64 pixels and so stays a dog.
    /// True once enough frames have been seen.
    fn line_up(&mut self, t: &Pixels) -> bool {
        let Start::Restored { mut shifts, n } = self.start else { return true };
        let bg = self.det.background();
        let mut d: Pixels = core::array::from_fn(|i| t[i] - bg[i]);
        let mut c = RestoreCheck::default();
        for (i, &d) in d.iter().enumerate() {
            c.mean += d / 64.0;
            if d > c.max {
                c.max = d;
                c.max_i = i as u8;
            }
            c.warm += (d > 0.5) as u8;
        }
        d.sort_unstable_by(f32::total_cmp);
        shifts[n] = 0.5 * (d[31] + d[32]);
        if n == 0 {
            self.restored = Some(c);
        }
        if n + 1 < ALIGN_FRAMES {
            self.start = Start::Restored { shifts, n: n + 1 };
            return false;
        }
        // The mean of the middle ones, so that a bad frame or two don't count.
        shifts.sort_unstable_by(f32::total_cmp);
        let middle = &shifts[2..ALIGN_FRAMES - 2];
        let shift = middle.iter().fold(0.0, |sum, s| sum + s / middle.len() as f32).clamp(-2.0, 2.0);
        self.det.shift_background(shift);
        if let Some(c) = &mut self.restored {
            c.shift = shift;
        }
        self.start = Start::Done;
        true
    }

    pub fn relearn(&mut self) {
        self.det.reset(self.door_open); // open: what the closed door looks like is still true, and the next close needs it
        self.drift.reset();
        self.last = Reading::default();
        if let Start::Restored { .. } = self.start {
            self.start = Start::Done;
        }
    }

    pub fn state(&self, now: u32) -> State {
        if self.last_good.is_none_or(|t| since(now, t) >= STALE_MS) {
            State::NotReading
        } else if self.warming() {
            State::WarmingUp
        } else if matches!(self.start, Start::Restored { .. }) || !self.det.ready() {
            State::Learning
        } else if self.last.occupied {
            State::Occupied
        } else {
            State::Clear
        }
    }

    /// Warm, and with fresh frames: what it says about dogs counts.
    pub fn watching(&self, now: u32) -> bool {
        !matches!(self.state(now), State::NotReading | State::WarmingUp)
    }

    pub fn cells(&self, now: u32) -> Cells {
        let known = !matches!(self.state(now), State::NotReading | State::WarmingUp | State::Learning);
        Cells { heat: known.then_some(self.last.heat), dogs: self.det.dogs }
    }

    /// The door hasn't been closed since a cold start: the sensor has never seen the panel arrive, so in the door's own
    /// close only the motor current stops it. A dog still there when it is shut gets a full open.
    pub fn first_close(&self, now: u32) -> bool {
        self.first && matches!(self.state(now), State::Clear | State::Occupied)
    }

    pub fn clear(&self, now: u32) -> bool {
        self.state(now) == State::Clear
    }
}
