//! The whole control loop on a simulated door: a motor, a panel, a frame with a seal, things in the way, and dogs.

use std::{
    collections::VecDeque,
    fmt,
    future::Future,
    pin::pin,
    task::{Context, Poll, Waker},
};

use door_logic::{
    board::{Board, Command, Dir, Kept, Light, PanelNow, Reply, View},
    control::{Control, Install},
    door::Fault,
    doorway::State,
    settings::{Learned, Settings},
    status::{About, Status},
};

const TRAVEL: i32 = 13_600;
const CLOSED: f32 = 13_424.0;

struct Sim {
    us: u64,
    /// Counts from open, and counts/s towards closed.
    x: f32,
    v: f32,
    /// The encoder's count at the open end.
    zero: i32,
    dir: Dir,
    duty: f32,
    awake: bool,
    fed_us: u64,
    /// The longest the motor ran without being steered.
    unsteered_ms: u32,
    /// Something solid here, met when closing.
    block: Option<f32>,
    /// Extra current all the way, mA.
    stiff: f32,
    /// Both happen once the panel gets to 5000 while it closes.
    arm_up_halfway: bool,
    ask_halfway: Option<Command>,
    /// The program hangs once it is here: nothing is steered for a second.
    hang_at: Option<f32>,
    /// Heat in the doorway / a dog that wants out, while the panel is at `heat_from` or further closed.
    heat: bool,
    dog: bool,
    heat_from: f32,
    reading: bool,
    /// Not closed since a cold start.
    first_close: bool,
    arm_up: bool,
    pressed: bool,
    supply: u32,
    fault: bool,
    asked: VecDeque<Command>,
    replies: Vec<Reply>,
    status: Option<Status>,
    /// What the Thread chip would have been told, without repeats.
    matter: Vec<String>,
    kept: Option<Kept>,
    light: Light,
    held: Vec<u32>,
    saved: Vec<Settings>,
    saved_closed: Option<i32>,
    saved_travel: Option<i32>,
    saved_on: Option<bool>,
    /// The panel isn't on the arm: no frame to meet.
    bare: bool,
    saved_learned: Option<Learned>,
    /// The most current that flowed while pressed against something, mA.
    push: f32,
    log: Vec<String>,
}

impl Sim {
    fn at(x: f32) -> Self {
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
            saved: Vec::new(),
            saved_closed: None,
            saved_travel: None,
            saved_on: None,
            bare: false,
            saved_learned: None,
            push: 0.0,
            log: Vec::new(),
        }
    }

    /// The drive cuts its own current at the ends.
    fn at_end(&self) -> bool {
        match self.dir {
            Dir::Open => self.x <= 0.0,
            Dir::Close => self.x >= TRAVEL as f32,
        }
    }

    /// Current from pressing into the frame's seal, or into something.
    fn load(&self) -> f32 {
        if self.dir == Dir::Open {
            return 0.0;
        }
        let into = |from: f32| (self.x - from).max(0.0) * 12.0;
        (if self.bare { 0.0 } else { into(CLOSED - 30.0) }) + self.block.map_or(0.0, into)
    }

    fn ma(&self) -> f32 {
        if !self.awake || self.duty == 0.0 || self.at_end() { 0.0 } else { 330.0 + self.stiff + self.load() }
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
        let speed = if self.at_end() { 0.0 } else { speed };
        let want = if self.dir == Dir::Close { speed } else { -speed };
        self.v += (want - self.v) * (dt / 0.03).min(1.0);
        self.x = (self.x + self.v * dt).clamp(-3.0, TRAVEL as f32 + 3.0);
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
        (0..ms).for_each(|_| self.step(0.001));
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
        let near = self.x >= self.heat_from;
        let state = match (self.reading, (self.heat || self.dog) && near) {
            (false, _) => State::NotReading,
            (_, true) => State::Occupied,
            _ => State::Clear,
        };
        View {
            state,
            clear: state == State::Clear,
            present: self.reading && self.dog && near,
            first_close: self.reading && self.first_close,
        }
    }
    fn arm_up(&mut self) -> Option<bool> {
        Some(self.arm_up)
    }
    fn panel(&mut self, now: PanelNow) {
        self.first_close &= !now.closed;
    }
    fn relearn(&mut self) {}
    fn levels(&mut self, _: f32, _: f32) {}
    fn updating(&mut self) -> bool {
        false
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
    fn held(&mut self, ms: u32) {
        self.held.push(ms);
    }
    fn light(&mut self, light: Light) {
        self.light = light;
    }
    fn keep(&mut self, kept: Option<Kept>) {
        self.kept = kept;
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

/// The simulated board never really waits, so a future is done at its first poll.
fn run<T>(f: impl Future<Output = T>) -> T {
    match pin!(f).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(v) => v,
        Poll::Pending => panic!("the simulated board waited"),
    }
}

type Door = Control<Sim>;

/// Set up, at x. kept: as after a software restart, else as after a power cut.
fn door(x: f32, kept: bool) -> Door {
    let install = Install {
        on: true,
        travel: Some(TRAVEL),
        closed: Some(CLOSED as i32),
        learned: Some(Learned([[[330; 32]; 2]; 2])),
        ..Install::default()
    };
    let kept = kept.then(|| Kept { pos: Some(x as i32), ..Kept::default() });
    let settings = Settings { auto_open: true, ..Settings::default() };
    Control::new(Sim::at(x), install, settings, kept)
}

/// Runs the loop until `end` holds with nothing moving; panics after `s` seconds.
fn until(d: &mut Door, s: u32, what: &str, mut end: impl FnMut(&mut Door) -> bool) {
    let t0 = d.board.us;
    while !end(d) {
        if d.board.us - t0 > s as u64 * 1_000_000 {
            panic!("not within {s} s: {what}\n{}", d.board.log.join("\n"));
        }
        run(async {
            d.step().await;
            d.board.wait_ms(2).await;
        });
    }
}

fn for_s(d: &mut Door, s: u32) {
    let end = d.board.us + s as u64 * 1_000_000;
    until(d, s + 60, "time passes", |d| d.board.us >= end);
}

fn ask(d: &mut Door, c: Command) -> Reply {
    d.board.asked.push_back(c);
    let n = d.board.replies.len();
    until(d, 20, "an answer", |d| d.board.replies.len() > n);
    d.board.replies[n].clone()
}

fn state(d: &Door) -> &'static str {
    d.board.status.as_ref().unwrap().state
}

fn log_has(d: &Door, what: &str) -> usize {
    d.board.log.iter().filter(|l| l.contains(what)).count()
}

#[test]
fn power_cut_finds_the_open_end() {
    let mut d = door(6000.0, false);
    for_s(&mut d, 1);
    assert_eq!((state(&d), d.board.status.as_ref().unwrap().p), ("unknown", None));
    until(&mut d, 60, "known", |d| d.known());
    assert!(d.pos().unwrap().abs() <= 5, "{:?}", d.pos());
    for_s(&mut d, 1);
    assert_eq!(state(&d), "open");
    // And then it closes by itself, onto the seal.
    until(&mut d, 60, "closed", |d| d.is_closed());
    for_s(&mut d, 1);
    assert_eq!((state(&d), d.door.fault), ("closed", None));
    assert!((560.0..760.0).contains(&d.board.push), "pressed home with {} mA", d.board.push);
}

#[test]
fn restart_keeps_the_place() {
    let mut d = door(CLOSED, true);
    for_s(&mut d, 60);
    assert_eq!(state(&d), "closed");
    assert_eq!(log_has(&d, "door: "), 0, "{:?}", d.board.log);
    assert_eq!(d.board.kept.unwrap().pos, Some(CLOSED as i32));
}

#[test]
fn a_dog_goes_out() {
    let mut d = door(CLOSED, true);
    d.board.dog = true;
    let t = d.board.us;
    until(&mut d, 15, "open", |d| d.is_open());
    assert!(d.board.us - t < 20_000_000);
    d.board.dog = false;
    for_s(&mut d, 14);
    assert!(d.is_open(), "it waits {} s", d.settings.hold_s);
    until(&mut d, 30, "closed", |d| d.is_closed());
    assert_eq!((log_has(&d, "opening"), log_has(&d, "door: closing")), (1, 1));
}

#[test]
fn a_dog_stops_a_close() {
    let mut d = door(40.0, true);
    assert!(ask(&mut d, Command::Close).ok);
    d.board.heat_from = 7000.0;
    d.board.dog = true;
    until(&mut d, 30, "reversed", |d| log_has(d, "opening again") > 0);
    let furthest = d.board.x;
    assert!(furthest < 7300.0, "stopped at {furthest}");
    until(&mut d, 15, "open", |d| d.is_open());
    // Gone again: the close that was asked for still happens.
    d.board.dog = false;
    until(&mut d, 40, "closed", |d| d.is_closed());
}

#[test]
fn heat_that_isnt_a_dog_stops_a_close() {
    let mut d = door(40.0, true);
    d.board.heat = true;
    d.board.heat_from = 7000.0;
    assert!(ask(&mut d, Command::Close).ok);
    until(&mut d, 30, "reversed", |d| log_has(d, "opening again") > 0);
    assert_eq!(log_has(&d, "STOPPED: doorway not clear"), 1);
    assert!(d.board.x < 7300.0, "stopped at {}", d.board.x);
    until(&mut d, 15, "open", |d| d.is_open());
}

#[test]
fn heat_in_the_last_5_cm_doesnt_stop_a_close() {
    let mut d = door(40.0, true);
    d.settings.auto_open = false;
    d.door.auto_open = false;
    d.board.heat = true;
    d.board.heat_from = CLOSED - 1500.0;
    assert!(ask(&mut d, Command::Close).ok);
    until(&mut d, 30, "closed", |d| d.is_closed());
    assert_eq!(log_has(&d, "opening again"), 0);
}

#[test]
fn heat_doesnt_stop_the_first_close_after_a_power_cut() {
    let mut d = door(3000.0, false);
    (d.settings.auto_open, d.door.auto_open) = (false, false);
    d.board.first_close = true;
    until(&mut d, 60, "open end found", |d| d.known() && d.is_open());
    (d.board.heat, d.board.heat_from) = (true, 4000.0);
    assert!(ask(&mut d, Command::Close).ok);
    until(&mut d, 40, "closed", |d| d.is_closed());
    assert_eq!(log_has(&d, "opening again"), 0);
    // The next one stops for it again.
    d.board.heat = false;
    assert!(ask(&mut d, Command::Open).ok);
    until(&mut d, 30, "open", |d| d.is_open());
    (d.board.heat, d.board.heat_from) = (true, 7000.0);
    assert!(ask(&mut d, Command::Close).ok);
    until(&mut d, 30, "reversed", |d| log_has(d, "opening again") > 0);
}

#[test]
fn the_first_close_after_a_power_cut_waits_and_can_be_stopped() {
    let mut d = door(3000.0, false);
    d.board.first_close = true;
    until(&mut d, 60, "open end found", |d| d.known() && d.is_open());
    (d.settings.auto_open, d.door.auto_open) = (false, false);
    d.board.heat = true; // from the start: it waits
    let x = d.board.x;
    assert!(ask(&mut d, Command::Close).ok);
    for_s(&mut d, 20);
    assert!((d.board.x - x).abs() < 50.0, "moved to {}", d.board.x);
    d.board.heat = false;
    d.board.block = Some(7000.0); // solid: the current stops it
    until(&mut d, 40, "stopped by the current", |d| log_has(d, "something in the way") > 0);
    assert!(d.board.push < 330.0 + 330.0, "pushed with {} mA", d.board.push);
}

#[test]
fn a_dog_in_the_last_5_cm_gets_a_full_open() {
    let mut d = door(40.0, true);
    d.board.heat = true;
    d.board.heat_from = CLOSED - 1500.0;
    assert!(ask(&mut d, Command::Close).ok);
    until(&mut d, 30, "closed", |d| d.is_closed());
    d.board.dog = true;
    until(&mut d, 15, "open", |d| d.is_open());
}

#[test]
fn something_solid() {
    let mut d = door(40.0, true);
    d.board.block = Some(5000.0);
    assert!(ask(&mut d, Command::Close).ok);
    until(&mut d, 30, "met it", |d| log_has(d, "something in the way") > 0);
    assert!(d.board.push < 330.0 + 330.0, "pushed with {} mA", d.board.push);
    for_s(&mut d, 60);
    assert!(d.is_open() && d.door.hold, "it stays open");
    // Three of those are a fault, and it stays open.
    for i in 0..2 {
        assert!(ask(&mut d, Command::Close).ok, "{i}");
        for_s(&mut d, 40);
    }
    assert!(matches!(d.door.fault, Some(Fault::Oscillation | Fault::InTheWay)), "{:?}", d.door.fault);
    assert_eq!(d.board.light, Light::Fault);
    assert!(d.is_open());
    assert_eq!(ask(&mut d, Command::Close).reason, "a fault is latched: clear it first");
    assert!(ask(&mut d, Command::Open).ok, "an open is never refused");
    // The button clears it.
    d.board.block = None;
    d.board.pressed = true;
    for_s(&mut d, 1);
    d.board.pressed = false;
    for_s(&mut d, 1);
    assert_eq!(d.door.fault, None);
}

#[test]
fn a_stiffer_door_still_closes() {
    let mut d = door(40.0, true);
    d.board.stiff = 120.0;
    assert!(ask(&mut d, Command::Close).ok);
    until(&mut d, 30, "closed", |d| d.is_closed());
}

#[test]
fn stopped_by_the_button() {
    let mut d = door(CLOSED, true);
    d.board.asked.push_back(Command::Open);
    d.board.pressed = true; // held from the start: the move ends at once
    for_s(&mut d, 1);
    d.board.pressed = false;
    for_s(&mut d, 30);
    assert_eq!(log_has(&d, "STOPPED: button"), 1);
    assert!(!d.is_open(), "it stays where it was stopped");
    assert_eq!(log_has(&d, "door: button"), 0, "letting go asks for nothing");
}

#[test]
fn a_hung_program_leaves_the_motor_asleep() {
    let mut d = door(40.0, true);
    d.board.hang_at = Some(4000.0);
    assert!(ask(&mut d, Command::Close).ok);
    until(&mut d, 30, "stopped", |d| log_has(d, "failsafe timer") > 0);
    assert!(d.board.unsteered_ms <= 401, "{} ms", d.board.unsteered_ms);
    until(&mut d, 60, "open again", |d| d.is_open());
}

#[test]
fn supply_and_driver_trouble() {
    for (set, why) in
        [((|b: &mut Sim| b.supply = 8000) as fn(&mut Sim), "refused"), (|b: &mut Sim| b.fault = true, "refused")]
    {
        let mut d = door(CLOSED, true);
        set(&mut d.board);
        assert!(ask(&mut d, Command::Open).ok);
        for_s(&mut d, 60);
        assert_eq!(log_has(&d, why), 3);
        assert_eq!(d.door.fault, Some(Fault::CouldNotOpen));
        assert_eq!(d.board.x, CLOSED);
    }
}

#[test]
fn calibration() {
    let mut d = door(5000.0, true);
    d.install.closed = Some(13_300); // a little wrong, and the current far too low
    d.install.learned = Some(Learned([[[200; 32]; 2]; 2]));
    assert!(ask(&mut d, Command::Calibrate).ok);
    until(&mut d, 300, "learned", |d| d.board.saved_learned.is_some());
    let closed = d.board.saved_closed.unwrap();
    assert!((closed - CLOSED as i32).abs() < 30, "{closed}");
    let Learned(ma) = d.board.saved_learned.clone().unwrap();
    assert!((325..340).contains(&ma[0][0][16]) && (325..340).contains(&ma[1][1][16]), "{ma:?}");
    until(&mut d, 60, "closed after it", |d| d.is_closed());
    assert_eq!(d.door.fault, None);
    // Not where it is expected: nothing is saved.
    d.board.saved_closed = None;
    d.settings.expected_travel = 12_000;
    assert!(ask(&mut d, Command::Calibrate).ok);
    until(&mut d, 200, "given up", |d| log_has(d, "expected travel") > 0);
    assert_eq!(d.board.saved_closed, None);
    until(&mut d, 30, "open", |d| d.is_open());
}

#[test]
fn a_new_door() {
    let settings = Settings { auto_open: true, ..Settings::default() };
    let mut d = Control::new(Sim::at(6000.0), Install::default(), settings, None);
    d.board.bare = true;
    for_s(&mut d, 5);
    assert_eq!(d.board.x, 6000.0, "it doesn't move by itself");
    assert_eq!(ask(&mut d, Command::SetUp).reason, "measure first");
    assert_eq!(ask(&mut d, Command::On(true)).reason, "measure and set up first");
    assert!(ask(&mut d, Command::Measure).ok);
    until(&mut d, 200, "measured", |d| d.board.saved_travel.is_some());
    let travel = d.board.saved_travel.unwrap();
    assert!((travel - TRAVEL).abs() < 20, "{travel}");
    assert!(!d.ready());

    d.board.bare = false;
    assert!(ask(&mut d, Command::SetUp).ok);
    until(&mut d, 400, "on", |d| d.board.saved_on == Some(true));
    let closed = d.board.saved_closed.unwrap();
    assert!((closed - CLOSED as i32).abs() < 30, "{closed}");
    assert!(d.board.saved_learned.is_some());
    assert!(ask(&mut d, Command::Close).ok);
    until(&mut d, 60, "closed", |d| d.is_closed());
    assert_eq!(d.door.fault, None);

    assert_eq!(ask(&mut d, Command::Measure).reason, "turn the door off first");
    assert!(ask(&mut d, Command::On(false)).ok);
    d.board.dog = true;
    for_s(&mut d, 30);
    assert!(d.is_closed(), "off: it stays");
}

#[test]
fn a_new_door_not_measured() {
    // Something in the way, the frame in the way, heat, and the button: nothing is saved, and it stays off.
    let measure = |change: fn(&mut Sim), then: fn(&mut Sim)| {
        let mut d = Control::new(Sim::at(300.0), Install::default(), Settings::default(), None);
        d.board.bare = true;
        change(&mut d.board);
        let ok = ask(&mut d, Command::Measure).ok;
        then(&mut d.board);
        for_s(&mut d, 90);
        assert_eq!((d.board.saved_travel, d.board.saved_on, d.board.awake), (None, None, false));
        assert!(!d.known());
        ok
    };
    assert!(measure(|b| b.block = Some(7000.0), |_| ()));
    assert!(measure(|b| b.bare = false, |_| ()));
    assert!(measure(|_| (), |b| b.pressed = true));
    assert!(!measure(|b| b.heat = true, |_| ()));
    assert!(!measure(|b| b.arm_up = true, |_| ()));
    let stopped = |b: &mut Sim| b.ask_halfway = Some(Command::Stop);
    assert!(measure(stopped, |_| ()));
}

#[test]
fn the_arm_swung_up() {
    let mut d = door(40.0, true);
    d.board.arm_up_halfway = true;
    assert!(ask(&mut d, Command::Close).ok);
    until(&mut d, 40, "stowed", |d| log_has(d, "arm retracted and stowed") > 0);
    for_s(&mut d, 1);
    assert_eq!((state(&d), d.board.light), ("unknown", Light::Stowed));
    assert_eq!(log_has(&d, "STOPPED: the arm was swung up"), 1);
    d.board.dog = true;
    for_s(&mut d, 30);
    assert!(d.board.x < 100.0, "nothing moves");
    assert_eq!(ask(&mut d, Command::Open).reason, "the arm is swung up, off the panel");
    d.board.dog = false;
    d.board.arm_up = false;
    for_s(&mut d, 30);
    assert_eq!(d.board.light, Light::PressButton);
    assert_eq!(ask(&mut d, Command::Close).reason, "the arm was swung up: press the door's button first");
    d.board.pressed = true;
    for_s(&mut d, 1);
    d.board.pressed = false;
    for_s(&mut d, 1);
    assert!(d.board.status.as_ref().unwrap().engaged);
    assert!(ask(&mut d, Command::Close).ok);
    until(&mut d, 40, "closed", |d| d.is_closed());
}

#[test]
fn sensor_not_reading() {
    let mut d = door(40.0, true);
    d.board.reading = false;
    for_s(&mut d, 60);
    assert!(d.is_open(), "it doesn't close blind");
    assert_eq!(ask(&mut d, Command::Close).reason, "Grid-EYE not reading");
    assert!(ask(&mut d, Command::Open).ok);
}

#[test]
fn button_holds() {
    let mut d = door(CLOSED, true);
    for (s, held) in [(6, 6000), (16, 16000)] {
        d.board.pressed = true;
        for_s(&mut d, s);
        assert_eq!(d.board.light, if s > 15 { Light::HeldToReset } else { Light::HeldToClaim });
        d.board.pressed = false;
        for_s(&mut d, 1);
        assert!(d.board.held.last().unwrap().abs_diff(held) < 100, "{:?}", d.board.held);
    }
    assert_eq!(d.board.x, CLOSED, "a hold doesn't move the door");
}

#[test]
fn settings() {
    let mut d = door(CLOSED, true);
    let ok = |d: &mut Door, body: &str| {
        let r = ask(d, Command::Settings(body.into()));
        if r.ok { "ok".into() } else { r.reason.into_owned() }
    };
    assert_eq!(ok(&mut d, r#"{"hold_s": 20, "open_percent": 50}"#), "ok");
    assert_eq!((d.settings.hold_s, d.settings.open_counts, d.door.hold_s), (20, -6712, 20));
    let before = d.settings.clone();
    for (body, why) in [
        ("[1]", "body must be a JSON object"),
        ("", "body must be a JSON object"),
        (r#"{"hold_s": 30, "colour": 1}"#, "unknown setting colour"),
        (r#"{"hold_s": 2}"#, "hold_s out of range 3.00..600.00"),
        (r#"{"hold_s": "9"}"#, "hold_s must be a number"),
        (r#"{"auto_open": 1}"#, "auto_open must be true or false"),
        (r#"{"occupied_threshold": 0.7}"#, "occupied_threshold out of range 0.40..0.60"),
        (r#"{"expected_travel": 500}"#, "expected_travel: 0 (no check) or at least 2000 counts"),
    ] {
        assert_eq!(ok(&mut d, body), why);
    }
    assert_eq!(d.settings, before, "nothing was changed");
    assert_eq!(ok(&mut d, r#"{"open_percent": 100, "occupied_threshold": 0.6}"#), "ok");
    assert_eq!(d.settings.open_counts, 0);
    for_s(&mut d, 1);
    assert_eq!(d.board.saved.last(), Some(&d.settings));
    // Asked for during a move: written after it.
    let mut d = door(40.0, true);
    d.board.ask_halfway = Some(Command::Settings(r#"{"open_percent": 40}"#.into()));
    assert!(ask(&mut d, Command::Close).ok);
    until(&mut d, 30, "closed", |d| d.is_closed());
    for_s(&mut d, 1);
    assert_eq!(d.board.saved.last().unwrap().open_counts, -5370);
}

#[test]
fn status_json() {
    let mut d = door(CLOSED, true);
    for_s(&mut d, 1);
    let about = About { version: "1", built: "now", uptime_s: 7 };
    let status = d.board.status.clone().unwrap();
    println!("STATUS {}", status.json(about, d.board.now_ms()));
    let json: serde_json::Value = serde_json::from_str(&status.json(about, d.board.now_ms())).unwrap();
    assert_eq!((&json["state"], &json["p"]), (&"closed".into(), &0.into()));
    assert_eq!(json["settings"]["open_percent"], 100.0);
    assert_eq!(json["travel_inches"], 17.5);
    // The loop has stopped: nobody knows any more.
    let late: serde_json::Value = serde_json::from_str(&status.json(about, d.board.now_ms() + 20_000)).unwrap();
    assert_eq!(late["state"], "unknown");
}

#[test]
fn learned_as_stored() {
    let mut l = Learned([[[0; 32]; 2]; 2]);
    l.0[1][0][3] = 0x1234;
    let b = l.to_bytes();
    assert_eq!(b[4 + 2 * (64 + 3)..][..2], [0x34, 0x12]);
    assert_eq!(Learned::from_bytes(&b), Some(l));
    assert_eq!(Learned::from_bytes(&[0; Learned::SIZE]), None);
}

/// The line the Thread chip gets, in the situations that change it.
#[test]
fn what_matter_hears() {
    let line = |d: &Door| d.board.status.as_ref().unwrap().matter_line();
    let mut d = door(CLOSED, true);
    for_s(&mut d, 1);
    assert_eq!(line(&d), "matter esp door set pos=closed main=stopped dir=- dog=0 acc=ock err=-");
    assert!(ask(&mut d, Command::Open).ok);
    for_s(&mut d, 5);
    let moving = "pos=partial main=moving dir=open dog=0 acc=oc err=-";
    assert!(d.board.matter.iter().any(|l| l.ends_with(moving)), "{:?}", d.board.matter);
    d.board.heat = true;
    for_s(&mut d, 1);
    assert_eq!(line(&d), "matter esp door set pos=open main=stopped dir=- dog=1 acc=ock err=-");
    d.board.reading = false;
    for_s(&mut d, 1);
    assert!(line(&d).contains("acc=ok "), "no closing without the sensor: {}", line(&d));
    d.board.arm_up = true;
    for_s(&mut d, 20);
    assert!(line(&d).contains("pos=unknown main=disengaged dir=-") && line(&d).contains("acc=- "), "{}", line(&d));
}
