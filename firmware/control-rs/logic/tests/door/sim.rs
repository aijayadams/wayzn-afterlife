//! A simulated door for the whole control loop: a motor, a panel, a frame with a seal, things in the way, and dogs.

use std::{
    collections::VecDeque,
    fmt,
    future::{Future, pending},
    pin::pin,
    task::{Context, Poll, Waker},
};

use door_logic::{
    board::{Board, Command, Dir, Kept, Light, PanelNow, Reply, View},
    control::{Control, Install},
    detector::{Cells, Panel},
    doorway::{Doorway, State},
    keep,
    settings::{Learned, Settings},
    status::Status,
};

pub const TRAVEL: i32 = 13_600;
pub const CLOSED: f32 = 13_424.0;

pub struct Sim {
    pub us: u64,
    /// Counts from open, and counts/s towards closed.
    pub x: f32,
    pub v: f32,
    /// The encoder's count at the open end.
    pub zero: i32,
    pub dir: Dir,
    pub duty: f32,
    pub awake: bool,
    pub fed_us: u64,
    /// The longest the motor ran without being steered.
    pub unsteered_ms: u32,
    /// Something solid here, met when closing.
    pub block: Option<f32>,
    /// Extra current all the way, mA.
    pub stiff: f32,
    /// Both happen once the panel gets to 5000 while it closes.
    pub arm_up_halfway: bool,
    pub ask_halfway: Option<Command>,
    /// The program hangs once it is here: nothing is steered for a second.
    pub hang_at: Option<f32>,
    /// Heat in the doorway / a dog that wants out, while the panel is at `heat_from` or further closed.
    pub heat: bool,
    pub dog: bool,
    pub heat_from: f32,
    pub reading: bool,
    /// Not closed since a cold start.
    pub first_close: bool,
    pub arm_up: bool,
    pub pressed: bool,
    pub supply: u32,
    pub fault: bool,
    pub asked: VecDeque<Command>,
    pub replies: Vec<Reply>,
    pub status: Option<Status>,
    /// What the Thread chip would have been told, without repeats.
    pub matter: Vec<String>,
    pub kept: Option<Kept>,
    pub light: Light,
    pub held: Vec<u32>,
    pub arm_kept: u32,
    pub no_tilt: bool,
    /// It fails with the panel this far closed.
    pub no_tilt_from: f32,
    /// So much less travel than most: the arm's, and with it the closed door.
    pub shorter: f32,
    pub relearned: u32,
    pub saved: Vec<Settings>,
    pub saved_closed: Option<i32>,
    pub saved_travel: Option<i32>,
    pub saved_on: Option<bool>,
    /// The panel isn't on the arm: no frame to meet.
    pub bare: bool,
    pub saved_learned: Option<Learned>,
    /// The most current that flowed while pressed against something, mA.
    pub push: f32,
    pub log: Vec<String>,
    /// The motor's wire is loose: no movement and no current. / The drive is stuck: current, but no movement.
    pub wire_off: bool,
    pub jam: bool,
    /// The sensor warms up until then.
    pub warm_us: u64,
    pub updating: bool,
    /// The program stops here and now, even in the middle of a move, and never comes back.
    pub cut: bool,
    pub panel: Option<PanelNow>,
    /// What survives a software restart.
    pub memory: keep::Memory,
    /// The real detector looks at a made-up picture of the doorway, instead of being told what is there.
    pub eye: Option<Box<Eye>>,
    /// The detector was told to use these.
    pub levels: (f32, f32, u16, u8),
    /// Looks on every millisecond, and may change anything.
    pub every_ms: Option<Box<dyn FnMut(&mut Sim)>>,
}

impl Sim {
    pub fn at(x: f32) -> Self {
        Sim {
            us: 5_000_000,
            x,
            v: 0.0,
            zero: 777,
            dir: Dir::Open,
            duty: 0.0,
            awake: false,
            fed_us: 0,
            unsteered_ms: 0,
            block: None,
            stiff: 0.0,
            arm_up_halfway: false,
            ask_halfway: None,
            hang_at: None,
            heat: false,
            dog: false,
            heat_from: f32::MIN,
            reading: true,
            first_close: false,
            arm_up: false,
            pressed: false,
            supply: 12_000,
            fault: false,
            asked: VecDeque::new(),
            replies: Vec::new(),
            status: None,
            matter: Vec::new(),
            kept: None,
            light: Light::None,
            held: Vec::new(),
            arm_kept: 0,
            no_tilt: false,
            no_tilt_from: f32::MAX,
            shorter: 0.0,
            relearned: 0,
            saved: Vec::new(),
            saved_closed: None,
            saved_travel: None,
            saved_on: None,
            bare: false,
            saved_learned: None,
            push: 0.0,
            wire_off: false,
            jam: false,
            warm_us: 0,
            updating: false,
            cut: false,
            panel: None,
            memory: [0xA5A5_5A5A; keep::WORDS],
            eye: None,
            levels: (0.0, 0.0, 0, 0),
            every_ms: None,
            log: Vec::new(),
        }
    }

    /// The drive cuts its own current at the ends.
    pub fn at_end(&self) -> bool {
        match self.dir {
            Dir::Open => self.x <= 0.0,
            Dir::Close => self.x >= TRAVEL as f32 - self.shorter,
        }
    }

    /// Current from pressing into the frame's seal, or into something.
    fn load(&self) -> f32 {
        if self.dir == Dir::Open {
            return 0.0;
        }
        let into = |from: f32| (self.x - from).max(0.0) * 12.0;
        (if self.bare { 0.0 } else { into(CLOSED - self.shorter - 30.0) }) + self.block.map_or(0.0, into)
    }

    pub fn ma(&self) -> f32 {
        if !self.awake || self.duty == 0.0 || self.at_end() || self.wire_off {
            0.0
        } else if self.jam {
            330.0 + self.duty * 10.0
        } else {
            330.0 + self.stiff + self.load()
        }
    }

    fn step(&mut self, dt: f32) {
        self.us += (dt * 1e6) as u64;
        if self.awake && self.us - self.fed_us > 400_000 {
            self.awake = false;
        }
        let drive = if self.awake { self.duty } else { 0.0 };
        if drive > 0.0 {
            self.unsteered_ms = self.unsteered_ms.max(((self.us - self.fed_us) / 1000) as u32);
        }
        let speed = ((drive - 10.5) * 17.5 - self.load() * 1.3).max(0.0);
        let speed = if self.at_end() || self.jam || self.wire_off { 0.0 } else { speed };
        let want = if self.dir == Dir::Close { speed } else { -speed };
        self.v += (want - self.v) * (dt / 0.03).min(1.0);
        self.x = (self.x + self.v * dt).clamp(-3.0, TRAVEL as f32 - self.shorter + 3.0);
        if self.load() > 0.0 {
            self.push = self.push.max(self.ma());
        }
    }
}

impl Board for Sim {
    type Ticket = ();

    fn now_ms(&self) -> u32 {
        (self.us / 1000) as u32
    }
    fn now_us(&self) -> u32 {
        self.us as u32
    }
    async fn wait_ms(&mut self, ms: u32) {
        let hang = self.awake && self.duty > 0.0 && self.hang_at.is_some_and(|at| self.x >= at);
        let ms = if hang { 1000 } else { ms };
        if hang {
            self.hang_at = None;
        }
        for _ in 0..ms {
            self.step(0.001);
            if let Some(mut look) = self.every_ms.take() {
                look(self);
                self.every_ms = Some(look);
            }
            if self.cut {
                pending::<()>().await;
            }
        }
        if self.awake && self.dir == Dir::Close && self.x >= 5000.0 {
            self.arm_up |= std::mem::take(&mut self.arm_up_halfway);
            self.asked.extend(self.ask_halfway.take());
        }
    }
    fn alive(&mut self) {}
    fn log(&mut self, line: fmt::Arguments) {
        self.log.push(format!("{:8.2} {line}", self.us as f64 / 1e6));
    }
    fn encoder(&mut self) -> Option<i32> {
        Some(self.zero - self.x.round() as i32)
    }
    fn supply_mv(&mut self) -> u32 {
        self.supply
    }
    fn current_mv(&mut self, _: u32) -> i32 {
        (self.ma() * 3.0) as i32 + 6
    }
    fn driver_fault(&mut self) -> bool {
        self.fault
    }
    fn button_pressed(&mut self) -> bool {
        self.pressed
    }
    fn wake(&mut self, dir: Dir) -> bool {
        (self.dir, self.duty, self.awake, self.fed_us) = (dir, 0.0, true, self.us);
        true
    }
    fn duty(&mut self, percent: f32) -> bool {
        (self.duty, self.fed_us) = (percent, self.us);
        self.awake
    }
    fn sleep(&mut self) {
        (self.duty, self.awake) = (0.0, false);
    }
    fn view(&mut self) -> View {
        if let Some(eye) = &self.eye {
            return eye.view(self.now_ms());
        }
        let near = self.x >= self.heat_from;
        let warming = self.us < self.warm_us;
        let state = match (self.reading, (self.heat || self.dog) && near) {
            (false, _) => State::NotReading,
            _ if warming => State::WarmingUp,
            (_, true) => State::Occupied,
            _ => State::Clear,
        };
        View {
            state,
            clear: state == State::Clear,
            present: self.reading && !warming && self.dog && near,
            first_close: self.reading && !warming && self.first_close,
            cells: Cells { heat: self.reading.then_some([0.25; 16]), dogs: [3; 16] },
        }
    }
    fn arm_up(&mut self) -> Option<bool> {
        (!self.no_tilt).then_some(self.arm_up)
    }
    fn arm_sure(&mut self) -> bool {
        !self.no_tilt && self.x < self.no_tilt_from
    }
    fn arm_off(&mut self) -> Option<bool> {
        (!self.no_tilt).then_some(self.arm_up)
    }
    fn panel(&mut self, now: PanelNow) {
        self.first_close &= !now.closed;
        self.panel = Some(now);
    }
    fn relearn(&mut self) {
        self.relearned += 1;
    }
    fn levels(&mut self, presence: f32, occupied: f32, muted: u16, view: u8) {
        self.levels = (presence, occupied, muted, view);
    }
    fn updating(&mut self) -> bool {
        self.updating
    }
    fn request(&mut self) -> Option<((), Command)> {
        self.asked.pop_front().map(|c| ((), c))
    }
    fn answer(&mut self, _: (), reply: Reply) {
        self.replies.push(reply);
    }
    fn publish(&mut self, status: Status) {
        let line = status.matter_line();
        if self.matter.last() != Some(&line) {
            self.matter.push(line);
        }
        self.status = Some(status);
    }
    fn open_matter(&mut self) -> bool {
        false
    }
    fn forget_matter(&mut self) -> bool {
        false
    }
    fn held(&mut self, ms: u32) {
        self.held.push(ms);
    }
    fn arm_is_down(&mut self) {
        assert!(!self.awake, "a flash write with the motor on");
        self.arm_kept += 1;
    }
    fn light(&mut self, light: Light) {
        self.light = light;
    }
    fn keep(&mut self, kept: Option<Kept>) {
        self.kept = kept;
        keep::save(&mut self.memory, kept);
    }
    fn save_settings(&mut self, settings: &Settings) {
        assert!(!self.awake, "a flash write with the motor on");
        self.saved.push(settings.clone());
    }
    fn save_on(&mut self, on: bool) {
        assert!(!self.awake, "a flash write with the motor on");
        self.saved_on = Some(on);
    }
    fn save_travel(&mut self, travel: i32) {
        assert!(!self.awake, "a flash write with the motor on");
        self.saved_travel = Some(travel);
    }
    fn save_closed(&mut self, closed: Option<i32>) {
        assert!(!self.awake, "a flash write with the motor on");
        self.saved_closed = closed;
    }
    fn save_learned(&mut self, learned: &Learned) {
        assert!(!self.awake, "a flash write with the motor on");
        self.saved_learned = Some(learned.clone());
    }
}

/// The simulated board never really waits, so a future is done at its first poll. `None` = it was cut off.
pub fn run<T>(f: impl Future<Output = T>) -> Option<T> {
    match pin!(f).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(v) => Some(v),
        Poll::Pending => None,
    }
}

pub type Door = Control<Sim>;

/// A door that has been measured and set up.
pub fn installed() -> Install {
    Install {
        on: true,
        travel: Some(TRAVEL),
        closed: Some(CLOSED as i32),
        learned: Some(Learned([[[330; 32]; 2]; 2])),
        ..Install::default()
    }
}

/// Set up, at x. kept: as after a software restart, else as after a power cut.
pub fn door(x: f32, kept: bool) -> Door {
    let kept = kept.then(|| Kept { pos: Some(x as i32), ..Kept::default() });
    let settings = Settings { auto_open: true, open_counts: 0, view: 0, ..Settings::default() };
    Control::new(Sim::at(x), installed(), settings, kept)
}

/// Runs the loop until `end` holds with nothing moving; panics after `s` seconds.
pub fn until(d: &mut Door, s: u32, what: &str, mut end: impl FnMut(&mut Door) -> bool) {
    let t0 = d.board.us;
    while !end(d) {
        if d.board.us - t0 > s as u64 * 1_000_000 {
            panic!("not within {s} s: {what}\n{}", d.board.log.join("\n"));
        }
        let whole = run(async {
            d.step().await;
            d.board.wait_ms(2).await;
        });
        assert!(whole.is_some(), "cut off");
    }
}

pub fn for_s(d: &mut Door, s: u32) {
    let end = d.board.us + s as u64 * 1_000_000;
    until(d, s + 60, "time passes", |d| d.board.us >= end);
}

pub fn ask(d: &mut Door, c: Command) -> Reply {
    d.board.asked.push_back(c);
    let n = d.board.replies.len();
    until(d, 20, "an answer", |d| d.board.replies.len() > n);
    d.board.replies[n].clone()
}

pub fn state(d: &Door) -> &'static str {
    d.board.status.as_ref().unwrap().state
}

pub fn log_has(d: &Door, what: &str) -> usize {
    d.board.log.iter().filter(|l| l.contains(what)).count()
}

/// SplitMix64: the same numbers every run.
#[derive(Clone)]
pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    pub fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    pub fn chance(&mut self, one_in: u64) -> bool {
        self.below(one_in) == 0
    }
    pub fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }
    /// Short times as likely as long ones.
    pub fn time(&mut self, lo_ms: f32, hi_ms: f32) -> u64 {
        (self.range(lo_ms.ln(), hi_ms.ln()).exp() * 1000.0) as u64
    }
}

/// The doorway's real detector, looking at a made-up picture ten times a second (what `control/src/sensors.rs` does).
pub struct Eye {
    pub doorway: Doorway,
    pub rng: Rng,
    /// The scene's temperature, C, and how much warmer a dog is.
    pub room: f32,
    pub dog: f32,
    pub dog_at: usize,
    pub last_us: u64,
}

impl Eye {
    pub fn new(seed: u64, room: f32) -> Self {
        Self { doorway: Doorway::default(), rng: Rng(seed), room, dog: 0.0, dog_at: 0, last_us: 0 }
    }

    /// Call every ms.
    pub fn look(&mut self, us: u64, reading: bool, panel: Option<PanelNow>, memory: &mut keep::Memory) {
        if us - self.last_us < 100_000 {
            return;
        }
        self.last_us = us;
        let now = (us / 1000) as u32;
        if reading {
            let open = panel.and_then(|p| p.open_frac).unwrap_or(1.0);
            let moves = self.rng.range(-0.3, 0.6); // a dog is never still
            let t = std::array::from_fn(|i| {
                let noise = (0..4).map(|_| self.rng.range(-0.26, 0.26)).sum::<f32>();
                // The open door lets the cold in; the panel, coming back, is warmer. No more than the detector allows for.
                let cold = if i % 8 == 3 { -0.4 * open } else { -0.2 * open };
                let warm = self.dog > 0.0 && [0, 1, 2, 8, 9, 10].contains(&(i.wrapping_sub(self.dog_at)));
                let dog = if warm { self.dog + moves } else { 0.0 };
                ((self.room + cold + noise + dog) * 4.0).round() / 4.0
            });
            let at = match panel {
                Some(p) if p.p.is_some() => Panel::Known { closed: p.closed, open_frac: p.open_frac },
                _ => Panel::Unknown,
            };
            self.doorway.frame(&t, now, at, panel.is_none_or(|p| p.moving.is_none()));
        }
        if self.doorway.clear(now) && us / 5_000_000 != (us - 100_000) / 5_000_000 {
            keep::save_background(memory, &self.doorway.det.background(), &self.doorway.det.noise());
        }
    }

    pub fn view(&self, now: u32) -> View {
        View {
            state: self.doorway.state(now),
            clear: self.doorway.clear(now),
            present: self.doorway.last.present && self.doorway.watching(now),
            first_close: self.doorway.first_close(now),
            cells: self.doorway.cells(now),
        }
    }
}
