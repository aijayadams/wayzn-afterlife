//! The door's loop: makes the moves the logic decides on, answers requests, and reports. (`main.cpp`)
//!
//! Positions are counts from the open end, larger is more closed. A move stops for the button, a request, heat in the
//! doorway (closing only), the arm swung up, too much current, a driver fault, low supply, or too much time.

use alloc::{borrow::Cow, vec::Vec};

use crate::{
    board::{Board, Command, Dir, Kept, Light, PanelNow, Reply},
    button::{self, Button, Event},
    door::{Act, DoorIn, DoorLogic, Ended},
    doorway::{State, nearly_shut},
    motion::{Blocked, Leg, LegConfig, LegControl, Normal},
    settings::{Learned, SLOTS, Settings},
    since,
    status::{LastMove, Status},
};

const END_NEAR: i32 = 40;
/// The longest arm travel there is.
const TRAVEL_MAX: i32 = 16000;
const TRAVEL_MIN: i32 = 6000;
/// A full close stops this far short of the frame, then presses home slowly.
const PRESS_FROM: i32 = 150;
/// The last 15 mm of a close: the panel slows down and meets the seal, which takes more current.
const FRAME_NEAR: i32 = 450;
const FRAME_EXTRA_MA: i32 = 70;
/// Closing with no learned normal to compare with.
const UNLEARNED_CLOSE_MA: i32 = 700;
/// Learning a door, nobody knows yet what it needs: all there is, just under the driver's own cap of 1.10 A.
const LEARN_MA: i32 = 1050;
/// Any move may draw this, and on a heavier door so much over the most it was found to need.
const LIMIT_MA: i32 = 850;
const LIMIT_OVER_MA: i32 = 300;
/// How firmly the panel is pressed home: so much over what this door takes just to slide.
const PRESS_OVER_MA: i32 = 250;
/// Retracting the loose arm: hands are near, and it carries nothing.
const STOW_MA: i32 = 450;
const SUPPLY_MIN_MV: u32 = 9000;

/// What the board knows about its door, from flash.
#[derive(Clone, Debug)]
pub struct Install {
    /// Moves by itself: at power-up, for the button, for dogs.
    pub on: bool,
    /// Counts between the drive's ends.
    pub travel: Option<i32>,
    /// Where the panel meets the frame.
    pub closed: Option<i32>,
    pub learned: Option<Learned>,
    /// A rise above the move's own baseline that means something is in the way, mA: opening, closing.
    pub margin_ma: [i32; 2],
}

impl Default for Install {
    fn default() -> Self {
        Self { on: false, travel: None, closed: None, learned: None, margin_ma: [150, 90] }
    }
}

/// How one leg of a move ended.
#[derive(Clone, Copy, Debug)]
struct LegResult {
    end: Leg,
    /// Stopped by something other than the motor's own readings: do nothing more.
    stopped: bool,
    moved: i32,
    how: Ended,
}

#[derive(Clone, Copy)]
struct LegPlan {
    name: &'static str,
    dir: Dir,
    goal: i32,
    speed: f32,
    /// mA, `None` = the usual one.
    limit: Option<i32>,
    /// Compare with the learned normal current.
    learned: bool,
    /// A close that must not start, or go on, with the doorway not clear.
    watch: bool,
}

impl LegPlan {
    fn new(name: &'static str, dir: Dir, goal: i32, speed: f32) -> Self {
        Self { name, dir, goal, speed, limit: None, learned: false, watch: true }
    }
}

/// For a new door, while it doesn't move by itself.
#[derive(Clone, Copy)]
enum Job {
    Measure,
    SetUp,
}

impl Job {
    const fn name(self) -> &'static str {
        match self {
            Job::Measure => "arm",
            Job::SetUp => "door",
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Slot {
    sum: f32,
    n: u32,
}

pub struct Control<B: Board> {
    pub board: B,
    pub door: DoorLogic,
    pub settings: Settings,
    pub install: Install,
    /// The encoder's count at the open end, once known.
    open_count: Option<i32>,
    begun: bool,
    calibrating: bool,
    /// What to do next for a new door, then what goes on.
    job: Option<Job>,
    working: Option<Job>,
    /// Why the last of them ended without a result.
    not_done: Option<&'static str>,
    /// Retracting the loose arm.
    stowing: bool,
    moving: Option<Dir>,
    current: i32,
    last_move: Option<LastMove>,
    /// How the last leg ended.
    last_how: Ended,
    seen: [[Slot; SLOTS]; 2],
    settings_dirty: bool,
    button: Button,
    seen_present: Option<u32>,
    seen_occupied: Option<u32>,
    published: Option<u32>,
    answers: Vec<(B::Ticket, Reply)>,
}

macro_rules! log {
    ($self:ident, $($arg:tt)*) => { $self.board.log(format_args!($($arg)*)) };
}

/// From what a slow close took in each stretch: the average over the second half, before the door meets the seal.
fn press_ma(close: &[u16; SLOTS]) -> i32 {
    let half = &close[SLOTS / 2..SLOTS * 5 / 6];
    let (sum, n) = half.iter().filter(|ma| **ma > 0).fold((0, 0), |(sum, n), &ma| (sum + ma as i32, n + 1));
    if n == 0 { LIMIT_MA } else { (sum / n + PRESS_OVER_MA).min(LEARN_MA) }
}

impl<B: Board> Control<B> {
    /// kept: from before a software restart.
    pub fn new(mut board: B, install: Install, settings: Settings, kept: Option<Kept>) -> Self {
        let mut door = DoorLogic::default();
        let mut open_count = None;
        if let Some(kept) = kept {
            door.hold = kept.hold;
            door.stowed = kept.stowed;
            door.fault = kept.fault;
            if install.travel.is_some() {
                open_count = kept.pos.zip(board.encoder()).map(|(pos, count)| pos + count);
            }
        }
        let mut c = Self {
            board,
            door,
            settings,
            install,
            open_count,
            begun: false,
            calibrating: false,
            job: None,
            working: None,
            not_done: None,
            stowing: false,
            moving: None,
            current: 0,
            last_move: None,
            last_how: Ended::Failed,
            seen: Default::default(),
            settings_dirty: false,
            button: Button::default(),
            seen_present: None,
            seen_occupied: None,
            published: None,
            answers: Vec::new(),
        };
        c.use_settings();
        c
    }

    // ------------------------------------------------------------ where it is

    fn encoder(&mut self) -> i32 {
        self.board.encoder().unwrap_or(0)
    }

    /// Counts from the open end; `None` = not known.
    pub fn pos(&mut self) -> Option<i32> {
        self.open_count.map(|open| open - self.encoder())
    }

    pub fn known(&self) -> bool {
        self.open_count.is_some()
    }

    /// Everything measured and learned.
    pub fn ready(&self) -> bool {
        self.install.travel.is_some() && self.install.closed.is_some() && self.install.learned.is_some()
    }

    fn usable(&self) -> bool {
        self.install.on && self.ready()
    }

    fn open_target(&self) -> i32 {
        match (self.settings.open_counts, self.install.closed) {
            (0, _) | (_, None) => END_NEAR,
            (counts, Some(closed)) => (closed + counts).clamp(END_NEAR, closed),
        }
    }

    pub fn is_open(&mut self) -> bool {
        let target = self.open_target();
        self.pos().is_some_and(|x| x <= target + 2 * END_NEAR)
    }

    pub fn is_closed(&mut self) -> bool {
        let closed = self.install.closed;
        matches!((self.pos(), closed), (Some(x), Some(closed)) if x >= closed - END_NEAR)
    }

    /// The owner wants to be sure of the arm, and nobody is.
    fn arm_unsure(&mut self) -> bool {
        self.settings.need_arm_sensor && !self.board.arm_sure()
    }

    fn doorway_ok(&mut self) -> bool {
        let v = self.board.view();
        if self.settings.obstruction { v.clear } else { v.reading() }
    }

    // ------------------------------------------------------------ settings

    fn use_settings(&mut self) {
        self.door.auto_open = self.settings.auto_open;
        self.door.auto_close = self.settings.auto_close;
        self.door.hold_s = self.settings.hold_s;
        self.door.find_at_start = self.settings.move_after_power_cut;
        self.board.levels(self.settings.presence, self.settings.occupied, self.settings.muted, self.settings.view);
    }

    fn set(&mut self, new: Settings) {
        self.settings = new;
        self.use_settings();
        self.settings_dirty = true; // written at rest
    }

    fn write_settings(&mut self) {
        if core::mem::take(&mut self.settings_dirty) {
            self.board.save_settings(&self.settings);
        }
    }

    // ------------------------------------------------------------ one leg

    async fn leg(&mut self, plan: LegPlan) -> LegResult {
        let LegPlan { name, dir, goal, speed, .. } = plan;
        // Setting up, the sensor has turned with the arm and doesn't know the doorway. The owner has said that it is clear
        // and stands by; the force limit and Stop are what counts.
        let watch = plan.watch && dir == Dir::Close && self.working.is_none();
        let usual = match self.working {
            Some(Job::SetUp) => LEARN_MA,
            Some(Job::Measure) => UNLEARNED_CLOSE_MA,
            None if dir == Dir::Close && !plan.learned => UNLEARNED_CLOSE_MA,
            None => self.limit_ma(),
        };
        let limit = if self.stowing { STOW_MA } else { plan.limit.unwrap_or(usual) };
        let mut r = LegResult { end: Leg::Running, stopped: true, moved: 0, how: Ended::Failed };
        self.last_how = Ended::Failed;
        let supply = self.board.supply_mv();
        let Some(start) = self
            .board
            .encoder()
            .filter(|_| !self.board.updating() && supply >= SUPPLY_MIN_MV && !self.board.driver_fault())
        else {
            log!(self, "{name}: refused (update, encoder, supply {supply} mV or driver fault)");
            return r;
        };
        if watch && !self.heat_allows(plan.learned) {
            let state = self.board.view().state;
            log!(self, "{name}: not closing, doorway {}", state.text());
            r.how = Ended::Doorway { moved: false };
            self.last_how = r.how;
            return r;
        }
        let cfg = LegConfig {
            speed,
            limit_ma: limit as f32,
            push_ok: dir == Dir::Open && plan.learned, // the door's own opens: a dog may push
            fast_ma: (limit + 300).clamp(850, 1050) as f32, // under the driver's own cap of 1.10 A
            ..LegConfig::default()
        };
        let mut ctl = LegControl::new(cfg, goal);
        let max_ms = (goal as f32 * 1500.0 / speed) as u32 + 4000;
        self.board.keep(None);
        let base_mv = self.board.current_mv(64);
        if !self.board.wake(dir) {
            self.board.sleep();
            log!(self, "{name}: refused, the motor can't be driven safely");
            return r;
        }
        self.board.wait_ms(2).await;

        self.moving = Some(dir);
        let t0 = self.board.now_ms();
        let (mut pressed, mut low) = (None, None);
        let (mut next_say, mut rise, mut peak) = (500, 0.0f32, 0.0f32);
        let mut stop = None;
        loop {
            let now = self.board.now_ms();
            let t = since(now, t0);
            self.board.alive();
            if t >= max_ms {
                stop = Some(("too long", Ended::Failed));
            }
            if self.board.driver_fault() {
                stop = Some(("driver fault", Ended::Failed));
            }
            if !self.board.button_pressed() {
                pressed = None;
            } else if since(now, *pressed.get_or_insert(now)) >= 5 {
                stop = Some(("button", Ended::User));
            }
            if watch && stop.is_none() && !self.heat_allows(plan.learned) {
                stop = Some(("doorway not clear", Ended::Doorway { moved: false }));
            }
            if stop.is_none() {
                stop = self.service(dir);
            }
            if self.board.supply_mv() >= SUPPLY_MIN_MV {
                low = None;
            } else if since(now, *low.get_or_insert(now)) >= 20 {
                stop = Some(("supply low", Ended::Failed));
            }
            if stop.is_some() {
                break;
            }

            let ma = ((self.board.current_mv(16) - base_mv) / 3).max(0);
            let moved = self.counts_since(start, dir);
            if moved < -20 {
                stop = Some(("moving the wrong way", Ended::Failed));
                break;
            }
            let pos = self.pos();
            let normal = self.normal(plan.learned, dir, pos, ctl.want);
            let margin = normal.map_or(0.0, |n| n.margin_ma);
            r.end = ctl.step(self.board.now_us(), moved, ma as f32, normal);
            if let Leg::Blocked(_) = r.end {
                log!(
                    self,
                    "  blocked at {pos:?}: {:.0} mA; learned normal here {:.0}, this move's baseline {:+.0}",
                    ctl.smooth_ma,
                    normal.map_or(0.0, |n| n.ma),
                    ctl.load.extra
                );
            }
            if !self.board.duty(ctl.duty) {
                stop = Some(("failsafe timer", Ended::Failed));
                break;
            }
            if r.end != Leg::Running {
                break;
            }
            peak = peak.max(ma as f32);
            self.current = ctl.smooth_ma as i32;
            if t > 600 {
                // not the start-up surge
                self.add_seen(dir, pos, ctl.smooth_ma);
                let last = self.last_move.get_or_insert_default();
                last.peak = last.peak.max(Some(self.current));
                if ctl.load.top > rise && margin > 0.0 {
                    // the closest this move came to "something in the way"
                    rise = ctl.load.top;
                    let effort = (rise * 100.0 / margin) as i32;
                    if last.effort.is_none_or(|(most, ..)| effort > most) {
                        let limit = normal.map_or(0.0, |n| n.ma) + ctl.load.extra + margin;
                        last.effort = Some((effort, self.current, limit as i32));
                    }
                }
            }
            if t >= next_say {
                log!(
                    self,
                    "  {:4.1} s  moved {moved:5}  speed {:4.0}/{:4.0}  duty {:2.0}%  {:3.0} mA",
                    t as f32 / 1000.0,
                    ctl.speed,
                    ctl.want,
                    ctl.duty,
                    ctl.smooth_ma
                );
                next_say += 500;
            }
            self.board.wait_ms(1).await;
        }
        let took = since(self.board.now_ms(), t0);
        self.moving = None;
        self.current = 0;
        self.board.duty(0.0); // brake
        let at_stop = self.counts_since(start, dir);
        self.board.wait_ms(100).await;
        self.board.sleep();
        self.board.wait_ms(150).await;
        let (down, now) = (self.board.button_pressed(), self.board.now_ms());
        self.button.after_move(down, now);
        r.stopped = stop.is_some();
        r.how = match (stop, r.end) {
            (Some((_, how)), _) => how,
            (None, Leg::Arrived) => Ended::Done,
            (None, Leg::Blocked(_)) => Ended::Blocked,
            (None, _) => Ended::Failed,
        };
        self.last_how = r.how;
        r.moved = self.counts_since(start, dir);
        log!(
            self,
            "{name}: {} {} counts in {:.1} s, {}{}; {:+} after the stop, {:.0} mA at the stop, peak {peak:.0} mA",
            if dir == Dir::Open { "opened" } else { "closed" },
            r.moved,
            took as f32 / 1000.0,
            if r.stopped { "STOPPED: " } else { "" },
            stop.map_or(r.end.why(), |(why, _)| why),
            r.moved - at_stop,
            ctl.smooth_ma
        );
        if plan.learned {
            log!(
                self,
                "  against the learned normal: baseline {:+.0} mA, highest rise above it {:.0} mA",
                ctl.load.extra,
                ctl.load.top
            );
        }
        if ctl.pushed_s > 0.0 {
            log!(
                self,
                "{name}: pushed while opening for {:.1} s, up to {:.0} mA above normal",
                ctl.pushed_s,
                ctl.load.top
            );
        }
        r
    }

    fn counts_since(&mut self, start: i32, dir: Dir) -> i32 {
        let up = self.encoder() - start;
        if dir == Dir::Open { up } else { -up }
    }

    /// Heat doesn't forbid closing here: the doorway is clear, or it is one of the door's own closes, where only the
    /// current stops it.
    fn heat_allows(&mut self, own: bool) -> bool {
        let first = self.board.view().first_close;
        own && self.only_current_stops(first) || self.doorway_ok()
    }

    /// In the last 5 cm of a close, and in the first one since a cold start. A dog still there once it is shut gets a
    /// full open.
    fn only_current_stops(&mut self, first_close: bool) -> bool {
        first_close || nearly_shut(self.pos(), self.install.closed)
    }

    /// What this stretch usually takes; 0 mA where nothing was learned.
    fn normal(&self, wanted: bool, dir: Dir, pos: Option<i32>, speed: f32) -> Option<Normal> {
        let (learned, travel, x) = (self.install.learned.as_ref()?, self.install.travel?, pos.filter(|_| wanted)?);
        let closing = dir == Dir::Close;
        let ma = learned.normal_ma(closing, x, travel, speed)?;
        let seal = closing && self.install.closed.is_some_and(|c| x > c - FRAME_NEAR);
        let margin = self.install.margin_ma[closing as usize] + if seal { FRAME_EXTRA_MA } else { 0 };
        Some(Normal { ma, margin_ma: margin as f32 })
    }

    /// The most an everyday move may draw.
    fn limit_ma(&self) -> i32 {
        let most = self.install.learned.as_ref().and_then(|l| l.0.iter().flatten().flatten().max());
        most.map_or(LIMIT_MA, |&ma| (ma as i32 + LIMIT_OVER_MA).clamp(LIMIT_MA, LEARN_MA))
    }

    fn press_ma(&self) -> i32 {
        self.install.learned.as_ref().map_or(LIMIT_MA, |l| press_ma(&l.0[0][1]))
    }

    fn add_seen(&mut self, dir: Dir, pos: Option<i32>, ma: f32) {
        if let (Some(x), Some(travel)) = (pos, self.install.travel) {
            let i = (x * SLOTS as i32 / travel).clamp(0, SLOTS as i32 - 1) as usize;
            let slot = &mut self.seen[(dir == Dir::Close) as usize][i];
            slot.sum += ma;
            slot.n += 1;
        }
    }

    // ------------------------------------------------------------ moves made of legs

    /// Finds the open end.
    async fn home(&mut self) -> bool {
        self.open_count = None;
        self.open_count = self.touch_end(Dir::Open).await;
        self.known()
    }

    /// Finds an end of the drive, as the encoder counts: run to it, back off, touch it again slowly. Backing off also
    /// proves that the motor is connected: a loose wire looks like an end.
    async fn touch_end(&mut self, dir: Dir) -> Option<i32> {
        let mut r = self.leg(LegPlan::new("to the end", dir, TRAVEL_MAX + 500, 400.0)).await;
        if !r.stopped && matches!(r.end, Leg::Blocked(_)) {
            // Arriving at an end can show a short current peak. Push again, slowly: at an end nothing moves and no
            // current flows; against anything else it does.
            self.board.wait_ms(300).await;
            r = self.leg(LegPlan::new("end, or something in the way?", dir, 500, 250.0)).await;
            if !r.stopped && r.end == Leg::End && r.moved > END_NEAR {
                r.end = Leg::Blocked(Blocked::Stopped);
            }
        }
        if r.stopped || r.end != Leg::End {
            return None;
        }
        let first = self.encoder();
        let away = if dir == Dir::Open { Dir::Close } else { Dir::Open };
        r = self.leg(LegPlan { watch: false, ..LegPlan::new("back off", away, 200, 300.0) }).await;
        if r.stopped || r.end != Leg::Arrived {
            log!(self, "no movement away from the end: check the motor wire");
            return None;
        }
        r = self.leg(LegPlan::new("touch again", dir, 500, 250.0)).await;
        if r.stopped || r.end != Leg::End {
            return None;
        }
        let end = self.encoder();
        log!(self, "end found twice: counts {first} and {end}");
        ((end - first).abs() <= END_NEAR).then_some(end)
    }

    /// How far the arm goes, from end to end.
    async fn measure(&mut self) -> bool {
        if !self.home().await {
            log!(self, "measure: no zero at the open end, nothing saved");
            return false;
        }
        let end = self.touch_end(Dir::Close).await;
        let travel = self.open_count.zip(end).map_or(0, |(open, end)| open - end);
        if !(TRAVEL_MIN..=TRAVEL_MAX).contains(&travel) {
            self.open_count = None;
            log!(self, "measure: failed ({travel} counts; expected {TRAVEL_MIN} to {TRAVEL_MAX}), nothing saved");
            return false;
        }
        let before = self.install.travel.replace(travel);
        log!(self, "measure: travel {travel} counts (was {}), saved", before.unwrap_or(0));
        if before.is_none_or(|b| (travel - b).abs() > END_NEAR) {
            // A different drive or door: find it again.
            self.install.closed = None;
            self.board.save_closed(None);
        }
        self.board.save_travel(travel);
        // All the way out it doesn't fit back onto the panel.
        let x = self.pos().unwrap_or(0);
        let r = self.leg(LegPlan::new("back in", Dir::Open, x - END_NEAR, 400.0)).await;
        !r.stopped && r.end == Leg::Arrived
    }

    async fn go_open(&mut self) -> Ended {
        let (Some(x), Some(travel)) = (self.pos(), self.install.travel) else { return Ended::Failed };
        let to = self.open_target().min(x); // opening never moves towards closed
        if x - to < 10 {
            log!(self, "go: already there");
            return Ended::Done;
        }
        let r = self.leg(LegPlan { learned: true, ..LegPlan::new("go", Dir::Open, x - to, 800.0) }).await;
        self.check_end(r, travel);
        r.how
    }

    async fn go_closed(&mut self) -> Ended {
        let (Some(x), Some(travel), Some(closed)) = (self.pos(), self.install.travel, self.install.closed) else {
            return Ended::Failed;
        };
        let to = closed - PRESS_FROM;
        let mut r = LegResult { end: Leg::Arrived, stopped: false, moved: 0, how: Ended::Done };
        if x < to {
            r = self.leg(LegPlan { learned: true, ..LegPlan::new("go", Dir::Close, to - x, 800.0) }).await;
        }
        let x = self.pos().unwrap_or(0);
        if !r.stopped && r.end == Leg::Arrived && x >= closed - PRESS_FROM - END_NEAR {
            let limit = Some(self.press_ma());
            let goal = (closed - x + 80).max(20);
            // Nearly shut: only the current stops it.
            r = self.leg(LegPlan { limit, watch: false, ..LegPlan::new("press home", Dir::Close, goal, 200.0) }).await;
            let x = self.pos().unwrap_or(0);
            if !r.stopped && x >= closed - END_NEAR {
                let loose = if r.end == Leg::Arrived { ", but nothing stopped it there: calibrate again" } else { "" };
                log!(self, "go: closed, {:+} counts from where the frame was found{loose}", x - closed);
                return Ended::Done;
            }
        }
        self.check_end(r, travel);
        r.how
    }

    /// The motor cut out away from an end: nobody knows where the door is.
    fn check_end(&mut self, r: LegResult, travel: i32) {
        let away = self.pos().is_some_and(|x| x > END_NEAR && x < travel - END_NEAR);
        if r.end == Leg::End && away {
            self.open_count = None;
            log!(self, "go: the motor cut out away from an end. Position unknown: check the motor wire");
        }
    }

    /// Finds the closed door: slowly, until the panel meets the frame or the arm runs out. Twice,
    /// and both must agree and be near the arm's end, or something else was in the way and nothing is saved.
    async fn find_closed(&mut self) -> bool {
        let Some(travel) = self.install.travel else { return false };
        if !self.known() && !self.home().await {
            log!(self, "closed: no zero at the open end");
            return false;
        }
        let near = travel * 85 / 100;
        self.seen = Default::default();
        let x = self.pos().unwrap_or(0);
        if x < near {
            let r = self.leg(LegPlan::new("approach", Dir::Close, near - x, 400.0)).await;
            if r.stopped || r.end != Leg::Arrived {
                log!(self, "closed: not found, something in the way");
                return false;
            }
        }
        // What it took on the way here.
        let slid = self.seen[1].map(|s| if s.n == 0 { 0 } else { (s.sum / s.n as f32) as u16 });
        let press = press_ma(&slid);
        log!(self, "closed: touching it with up to {press} mA");
        let mut at = [0; 2];
        for (i, at) in at.iter_mut().enumerate() {
            if i > 0 {
                let r = self.leg(LegPlan::new("back off", Dir::Open, 300, 300.0)).await;
                if r.stopped || r.end != Leg::Arrived {
                    log!(self, "closed: not saved, could not back off");
                    return false;
                }
            }
            let goal = travel - self.pos().unwrap_or(0) + 500;
            let r = self.leg(LegPlan { limit: Some(press), ..LegPlan::new("touch", Dir::Close, goal, 200.0) }).await;
            if r.stopped || !matches!(r.end, Leg::End | Leg::Blocked(_)) {
                log!(self, "closed: not saved");
                return false;
            }
            *at = self.pos().unwrap_or(0);
        }
        log!(self, "closed: touched at {} and {}", at[0], at[1]);
        if (at[0] - at[1]).abs() > END_NEAR || at[1] < near {
            log!(self, "closed: not saved, the two disagree or it's too far from the end");
            return false;
        }
        let expected = self.settings.expected_travel;
        if expected != 0 && (at[1] - expected).abs() > expected / 50 {
            log!(self, "closed: not saved, {} is more than 2 % off the expected travel of {expected}", at[1]);
            return false;
        }
        self.install.closed = Some(at[1]);
        self.board.save_closed(Some(at[1]));
        true
    }

    /// Learns the normal current: one full close and open at each speed, with nothing in the way. Any stop: nothing
    /// is saved.
    async fn learn(&mut self) -> bool {
        let Some(closed) = self.install.closed else { return false };
        if !self.known() && !self.home().await {
            return false;
        }
        let shut = closed - PRESS_FROM;
        let mut found = [[[0; SLOTS]; 2]; 2];
        for (speed, found) in [400.0, 800.0].into_iter().zip(&mut found) {
            let x = self.pos().unwrap_or(0);
            if x > END_NEAR + 20 && !self.arrives("learn: to open", Dir::Open, x - END_NEAR, speed).await {
                return false;
            }
            self.seen = Default::default();
            let x = self.pos().unwrap_or(0);
            if !self.arrives("learn: close", Dir::Close, shut - x, speed).await {
                return false;
            }
            let x = self.pos().unwrap_or(0);
            if !self.arrives("learn: open", Dir::Open, x - END_NEAR, speed).await {
                return false;
            }
            for (found, seen) in found.iter_mut().flatten().zip(self.seen.iter().flatten()) {
                *found = if seen.n == 0 { 0 } else { (seen.sum / seen.n as f32) as u16 };
            }
        }
        let learned = Learned(found);
        self.board.save_learned(&learned);
        self.install.learned = Some(learned);
        log!(self, "learn: saved");
        true
    }

    async fn arrives(&mut self, name: &'static str, dir: Dir, goal: i32, speed: f32) -> bool {
        let r = self.leg(LegPlan::new(name, dir, goal, speed)).await;
        let ok = !r.stopped && r.end == Leg::Arrived;
        if !ok {
            log!(self, "learn: stopped, nothing saved");
        }
        ok
    }

    // ------------------------------------------------------------ requests and reports

    /// Everything that goes on besides the motor during a move. `Some`: why it should stop.
    fn service(&mut self, dir: Dir) -> Option<(&'static str, Ended)> {
        self.tell_panel();
        let mut stop = self.requests(Some(dir));
        let view = self.board.view();
        if stop.is_none()
            && dir == Dir::Close
            && !self.calibrating
            && self.known()
            && self.door.auto_open
            && view.present
            && !self.only_current_stops(view.first_close)
        {
            stop = Some(("a dog wants out", Ended::Doorway { moved: false }));
        }
        let up = match self.working {
            Some(Job::Measure) => {
                if self.board.arm_off() == Some(false) {
                    stop = Some(("the arm came down", Ended::Replaced));
                }
                self.door.arm_up
            }
            Some(Job::SetUp) => self.board.arm_off().unwrap_or(false),
            None => self.board.arm_up().unwrap_or(self.door.arm_up),
        };
        if up != self.door.arm_up {
            self.door.arm(self.board.now_ms(), up);
            stop = Some((if up { "the arm was swung up" } else { "the arm came down" }, Ended::Replaced));
        }
        self.report(Some(dir));
        stop
    }

    fn requests(&mut self, dir: Option<Dir>) -> Option<(&'static str, Ended)> {
        let mut stop = None;
        while let Some((ticket, command)) = self.board.request() {
            let r = self.request(&command, dir, &mut stop);
            let reply = match r {
                Ok(reason) => Reply { ok: true, reason: reason.into() },
                Err(reason) => Reply { ok: false, reason },
            };
            let refused = if reply.ok { "" } else { " refused" };
            let colon = if reply.reason.is_empty() { "" } else { ": " };
            log!(self, "api: {}{refused}{colon}{}", command.name(), reply.reason);
            self.answers.push((ticket, reply));
        }
        stop
    }

    /// `Err`: why it is refused. An open is only refused while there is nothing to open with.
    fn request(
        &mut self,
        command: &Command,
        dir: Option<Dir>,
        stop: &mut Option<(&'static str, Ended)>,
    ) -> Result<&'static str, Cow<'static, str>> {
        const OFF: Cow<str> = Cow::Borrowed("the door logic is off or not set up");
        const FAULT: Cow<str> = Cow::Borrowed("a fault is latched: clear it first");
        const UNSURE: Cow<str> = Cow::Borrowed("the arm's sensor doesn't answer: only the door's button moves it");
        let now = self.board.now_ms();
        let arm = if self.door.arm_up {
            "the arm is swung up, off the panel"
        } else {
            "the arm was swung up: press the door's button first"
        };
        match command {
            Command::Open => {
                if !self.usable() {
                    return Err(OFF);
                }
                if self.door.arm_up {
                    return Err(arm.into());
                }
                if dir.is_none() && self.arm_unsure() {
                    return Err(UNSURE);
                }
                let known = self.known() || (dir.is_some() && !self.calibrating);
                self.door.open(now, known, true);
                if dir == Some(Dir::Close) || (dir.is_some() && self.calibrating) {
                    *stop = Some(("open asked for", Ended::Replaced));
                }
            }
            Command::Close => {
                let view = self.board.view();
                if !self.usable() {
                    return Err(OFF);
                } else if self.door.stowed {
                    return Err(arm.into());
                } else if self.door.fault.is_some() {
                    return Err(FAULT);
                } else if self.arm_unsure() {
                    return Err(UNSURE);
                } else if !view.reading() {
                    return Err("Grid-EYE not reading".into());
                } else if view.state == State::WarmingUp {
                    return Err("Grid-EYE warming up after a cold start (90 s)".into());
                } else if self.calibrating {
                    return Err("calibrating".into());
                } else if dir == Some(Dir::Close) || (dir.is_none() && self.is_closed()) {
                    self.door.hold = false;
                    return Ok("already closed or closing");
                }
                self.door.close(now, self.known() || dir.is_some());
                if !self.doorway_ok() {
                    return Ok("waiting for the doorway to clear");
                }
            }
            Command::Stop => {
                if dir.is_some() {
                    *stop = Some(("stop asked for", Ended::User));
                } else if self.door.waiting() {
                    // Nothing moves: only what is waiting ends.
                    self.door.ended(Act::Open, Ended::User, now, self.known());
                }
            }
            Command::Auto(on) => self.set(Settings { auto_open: *on, ..self.settings.clone() }),
            Command::Settings(body) => {
                let new = self.settings.changed(body, self.install.closed)?;
                self.set(new);
                log!(self, "setting: {body}");
                if !self.settings.obstruction {
                    log!(self, "setting: obstruction detection is OFF: only the motor current stops a close");
                }
            }
            Command::ClearFault => self.door.clear_fault(),
            Command::Calibrate => {
                let view = self.board.view();
                if !self.usable() {
                    return Err(OFF);
                } else if self.door.stowed {
                    return Err(arm.into());
                } else if self.door.fault.is_some() {
                    return Err(FAULT);
                } else if self.arm_unsure() {
                    return Err(UNSURE);
                } else if dir.is_some() {
                    return Err("door is moving".into());
                } else if !view.clear {
                    return Err(view.state.text().into());
                }
                self.door.calibrate(now, true);
            }
            Command::Relearn => {
                if dir.is_some() {
                    return Err("door is moving".into());
                }
                self.board.relearn();
            }
            Command::MatterOpen => {
                if !self.board.open_matter() {
                    return Err("the Thread radio hasn't answered yet".into());
                }
            }
            Command::MatterForget => {
                if !self.board.forget_matter() {
                    return Err("the Thread radio hasn't answered yet".into());
                }
            }
            Command::On(_) | Command::Measure | Command::SetUp if dir.is_some() => {
                return Err("door is moving".into());
            }
            Command::On(on) => {
                if *on && !self.ready() {
                    return Err("measure and set up first".into());
                }
                self.install.on = *on;
                self.board.save_on(*on);
            }
            Command::Measure | Command::SetUp => {
                let off = self.board.arm_off();
                let measure = matches!(command, Command::Measure);
                if self.install.on {
                    return Err("turn the door off first".into());
                } else if measure && off == Some(false) {
                    return Err("the arm is on the panel: swing it up first".into());
                } else if !measure && off == Some(true) {
                    return Err("the arm is swung up: put it back on the panel first".into());
                } else if measure {
                    self.job = Some(Job::Measure);
                } else if self.install.travel.is_none() {
                    return Err("measure first".into());
                } else {
                    self.job = Some(Job::SetUp);
                }
                self.not_done = None;
            }
        }
        Ok("")
    }

    fn tell_panel(&mut self) {
        let (pos, closed) = (self.pos(), self.install.closed);
        let open = self.open_at();
        let now = PanelNow {
            moving: self.moving,
            p: pos.map(|x| x - closed.unwrap_or(0)),
            closed: self.is_closed(),
            open_frac: match (pos, closed) {
                (Some(x), Some(c)) if open < 0 => Some(((c - x) as f32 / -open as f32).clamp(0.0, 1.0)),
                _ => None,
            },
        };
        self.board.panel(now);
    }

    /// The open position, counts from the closed door.
    fn open_at(&self) -> i32 {
        self.settings.open_at(self.install.closed.unwrap_or(0))
    }

    fn report(&mut self, dir: Option<Dir>) {
        let now = self.board.now_ms();
        if self.answers.is_empty() && self.published.is_some_and(|t| since(now, t) < 100) {
            return;
        }
        self.published = Some(now);
        let status = self.status(dir, now);
        self.board.publish(status);
        for (ticket, reply) in core::mem::take(&mut self.answers) {
            self.board.answer(ticket, reply);
        }
    }

    fn status(&mut self, dir: Option<Dir>, now: u32) -> Status {
        let view = self.board.view();
        let occupied = !view.clear;
        if view.present {
            self.seen_present = Some(now);
        }
        if occupied {
            self.seen_occupied = Some(now);
        }
        let (pos, closed) = (self.pos(), self.install.closed);
        let (is_open, is_closed) = (self.is_open(), self.is_closed());
        // At rest partway: only "open" if there is a real gap.
        let wide = pos.is_some_and(|x| x < closed.unwrap_or(0) * 85 / 100);
        let state = match dir {
            _ if self.door.stowed => "unknown", // the panel is loose from the arm
            Some(Dir::Open) => "opening",
            Some(Dir::Close) => "closing",
            None if is_closed => "closed",
            None if is_open || wide => "open",
            None => "unknown",
        };
        let detail = if self.door.stowed {
            match dir {
                Some(_) => "stowing",
                None if self.door.arm_up => "stowed",
                None => "press-button",
            }
        } else if self.calibrating {
            "calibrating"
        } else if dir.is_some() {
            state
        } else if pos.is_none() {
            "position-unknown"
        } else if is_closed {
            "closed"
        } else if is_open {
            "open"
        } else {
            "partly-open"
        };
        Status {
            state,
            detail,
            p: pos.map(|x| x - closed.unwrap_or(0)),
            fault: self.door.fault,
            presence: view.present,
            occupied,
            cells: view.cells,
            presence_age_ms: self.seen_present.map(|t| since(now, t)),
            occupied_age_ms: self.seen_occupied.map(|t| since(now, t)),
            hold: self.door.hold,
            close_pending: self.door.waiting_to_close() && dir != Some(Dir::Close),
            grideye_ok: view.reading(),
            engaged: !self.door.stowed,
            can_stow: self.board.arm_up().is_some(),
            current: self.current,
            last_move: self.last_move,
            closed_at: closed,
            learned: self.install.learned.is_some(),
            set_up: self.usable(),
            arm_measured: self.install.travel.is_some(),
            setting_up: self.working.or(self.job).map(Job::name),
            arm_off: self.board.arm_off(),
            setup_failed: self.not_done,
            staying_put: self.staying_put(dir),
            settings: self.settings.clone(),
            at_ms: now,
            place: if is_closed {
                "closed"
            } else if is_open {
                "open"
            } else {
                "partial"
            },
            dir,
            calibrating: self.calibrating,
            arm_up: self.door.arm_up,
            usable: self.usable(),
            sensor_ready: view.reading() && view.state != State::WarmingUp,
        }
    }

    /// What a setting keeps it from doing by itself, in words for the door's owner.
    fn staying_put(&mut self, dir: Option<Dir>) -> Option<&'static str> {
        if dir.is_some() || !self.usable() || self.door.stowed {
            None
        } else if self.arm_unsure() {
            Some("the arm's sensor doesn't answer: only the door's button moves it")
        } else if !self.known() && !self.settings.move_after_power_cut && !self.door.waiting() {
            Some("it doesn't know where the door is. Open or Close finds out, by opening all the way first")
        } else {
            None
        }
    }

    fn say_note(&mut self) {
        let note = core::mem::take(&mut self.door.note);
        match self.door.fault {
            _ if note.is_empty() => {}
            Some(fault) => log!(self, "door: FAULT: {}; {note}", fault.text()),
            None => log!(self, "door: {note}"),
        }
    }

    // ------------------------------------------------------------ the loop

    /// One pass while nothing moves, and the whole move when it is time for one. Call it about every 2 ms.
    pub async fn step(&mut self) {
        self.board.alive();
        self.poll_button();
        self.tell_panel();
        self.write_settings();
        let (pos, door) = (self.pos(), &self.door);
        let kept = Kept { pos, hold: door.hold, stowed: door.stowed, fault: door.fault };
        self.board.keep(Some(kept));
        if self.usable() && !self.board.updating() {
            let act = self.decide();
            self.say_note();
            if let Some(act) = act {
                self.make(act).await;
            }
        } else {
            self.board.light(Light::None);
            if let Some(job) = self.job.take() {
                self.work(job).await;
            }
        }
        match self.button.held_for(self.board.now_ms()) {
            button::RESET_MS.. => self.board.light(Light::HeldToReset),
            button::CLAIM_MS.. => self.board.light(Light::HeldToClaim),
            _ => {}
        }
        self.requests(None);
        self.say_note();
        self.report(None);
    }

    async fn work(&mut self, job: Job) {
        self.calibrating = true;
        self.working = Some(job);
        self.last_move = None;
        let ok = match job {
            Job::Measure => self.measure().await,
            Job::SetUp => {
                self.door.arm_fitted();
                self.open_count = None;
                let ok = self.find_closed().await && self.learn().await;
                if ok {
                    self.install.on = true;
                    self.board.save_on(true);
                    self.tell_panel();
                    self.board.wait_ms(1000).await; // until it hangs still
                    self.board.arm_is_down();
                    self.board.relearn(); // as the sensor sees the empty doorway from here
                }
                ok
            }
        };
        self.calibrating = false;
        self.working = None;
        self.not_done = (!ok).then(|| self.why_not(job));
        let (what, next) = match job {
            Job::Measure => ("measure", "now with the panel on the arm: door set up"),
            Job::SetUp => ("set up", "the door is on"),
        };
        log!(self, "{what}: {}", if ok { next } else { "NOT done" });
    }

    /// In words for the door's owner. The log has the details.
    fn why_not(&self, job: Job) -> &'static str {
        match (self.last_how, job) {
            (Ended::User, _) => "it was stopped",
            (Ended::Replaced, Job::Measure) => "the arm came down before it was done",
            (Ended::Replaced, Job::SetUp) => "the arm came off the panel before it was done",
            (_, Job::Measure) => {
                "the arm didn't reach both of its ends. Is it swung up, free to move, and the motor plugged in?"
            }
            (_, Job::SetUp) => "the panel didn't close and open freely. Is it on the arm, and nothing in its way?",
        }
    }

    fn poll_button(&mut self) {
        let (down, now) = (self.board.button_pressed(), self.board.now_ms());
        match self.button.poll(down, now) {
            Some(Event::Held(ms)) => self.board.held(ms),
            Some(Event::Press) if self.usable() => {
                log!(self, "door: button");
                let (known, open) = (self.known(), self.is_open());
                self.door.press(now, known, open);
                self.say_note();
            }
            _ => {}
        }
    }

    fn decide(&mut self) -> Option<Act> {
        let now = self.board.now_ms();
        if !core::mem::replace(&mut self.begun, true) {
            self.door.begin(now, self.known());
        }
        let up = self.board.arm_up().unwrap_or(self.door.arm_up);
        self.door.arm(now, up);
        let unsure = self.arm_unsure();
        self.door.set_hands_off(unsure);
        let state = DoorIn {
            now,
            known: self.known(),
            open: self.is_open(),
            clear: self.doorway_ok(),
            present: self.board.view().present,
        };
        let act = self.door.next(&state);
        let ignored = !self.door.auto_open;
        let light = if self.door.fault.is_some() {
            Light::Fault
        } else if act.is_some() {
            Light::Moving
        } else if self.door.arm_up {
            Light::Stowed
        } else if self.door.stowed {
            Light::PressButton
        } else if self.door.waiting_to_close() {
            Light::Waiting
        } else if self.staying_put(None).is_some() {
            Light::PressButton
        } else if ignored && state.present {
            Light::DogNotLetOut
        } else if ignored {
            Light::AutoOff
        } else {
            Light::None
        };
        self.board.light(light);
        act
    }

    async fn make(&mut self, act: Act) {
        log!(
            self,
            "door: {}",
            match act {
                Act::Home => "finding the open end",
                Act::Open => "opening",
                Act::Close => "closing",
                Act::Calibrate => "calibrating",
                Act::Stow => "retracting the arm",
            }
        );
        self.last_move = None;
        self.last_how = Ended::Failed;
        let from = self.encoder();
        let how = match act {
            Act::Home => {
                let ok = self.home().await;
                self.outcome(ok)
            }
            Act::Stow => {
                self.stowing = true;
                let how = self.retract().await;
                self.stowing = false;
                how
            }
            Act::Calibrate => {
                self.calibrating = true;
                self.open_count = None;
                let ok = self.find_closed().await && self.learn().await;
                self.calibrating = false;
                self.outcome(ok)
            }
            Act::Open => self.go_open().await,
            Act::Close => self.go_closed().await,
        };
        let moved = (self.encoder() - from).abs() > END_NEAR;
        let how = if let Ended::Doorway { .. } = how { Ended::Doorway { moved } } else { how };
        self.door.ended(act, how, self.board.now_ms(), self.known());
        self.say_note();
        let place = match (self.known(), self.is_open(), self.is_closed()) {
            (false, ..) => "position unknown",
            (_, true, _) => "open",
            (.., true) => "closed",
            _ => "partly open",
        };
        let state = self.board.view().state;
        log!(self, "door: {place}; doorway {}", state.text());
    }

    async fn retract(&mut self) -> Ended {
        match self.pos() {
            None => {
                let ok = self.home().await;
                self.outcome(ok)
            }
            Some(x) if x <= END_NEAR + 20 => Ended::Done,
            Some(x) => self.leg(LegPlan::new("retract", Dir::Open, x - END_NEAR, 400.0)).await.how,
        }
    }

    /// Of several legs: why the last one ended, unless that one was fine and the whole wasn't.
    fn outcome(&self, ok: bool) -> Ended {
        match self.last_how {
            _ if ok => Ended::Done,
            Ended::Done => Ended::Failed,
            how => how,
        }
    }
}
