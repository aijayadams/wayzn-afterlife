//! What the tasks tell each other. The door's loop and the sensor run above the network in priority, so everything here
//! is a short copy inside a critical section.

use alloc::string::String;
use core::{
    cell::RefCell,
    sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
};

use critical_section::Mutex;
use door_logic::{
    Pixels,
    board::{Command, Light, PanelNow, Reply},
    detector::{Cells, OCC_PEAK_MAX},
    doorway::State,
    matter::Pairing,
    status::Status,
    tilt::ArmTilt,
};
use embassy_net::{Stack, StaticConfigV4};
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, channel::Channel, signal::Signal};
use embassy_time::{Duration, Instant, Timer, with_timeout};

/// What the sensor task saw last.
#[derive(Clone, Copy)]
pub struct Seen {
    pub state: State,
    pub present: bool,
    pub first_close: bool,
    pub cells: Cells,
    pub at_ms: u32,
    /// `None` = the arm's normal place isn't set, or the sensor doesn't answer.
    pub arm_up: Option<bool>,
    /// It has said something believable within the last seconds.
    pub arm_sure: bool,
    /// The same, also without that place. `None` = the sensor doesn't answer.
    pub arm_off: Option<bool>,
}

pub struct Shared {
    pub seen: Option<Seen>,
    pub panel: Option<PanelNow>,
    /// What the doorway's sensor saw last.
    pub frame: Option<Pixels>,
    pub arm: ArmTilt,
    pub accelerometer_ok: bool,
    /// Set another normal place for the arm, or none.
    pub new_arm: Option<Option<[f32; 3]>>,
    pub relearn: bool,
    pub presence: f32,
    pub occupied: f32,
    pub muted: u16,
    pub view: u8,
    pub status: Option<Status>,
    pub light: Light,
    /// The Thread chip's own pairing code. `None` = it hasn't said yet.
    pub matter: Option<Pairing>,
    /// Why it restarted, if it crashed.
    pub crash: String,
    /// SHA-256 of the door's key. `None` = not claimed.
    pub key: Option<[u8; 32]>,
}

static SHARED: Mutex<RefCell<Shared>> = Mutex::new(RefCell::new(Shared {
    seen: None,
    panel: None,
    frame: None,
    arm: ArmTilt { reference: None, g: None, angle: 0.0, up: false, since: 0, heard: None },
    accelerometer_ok: false,
    new_arm: None,
    relearn: false,
    presence: 1.0,
    occupied: OCC_PEAK_MAX,
    muted: 0,
    view: 0,
    status: None,
    light: Light::None,
    matter: None,
    crash: String::new(),
    key: None,
}));

pub fn shared<T>(f: impl FnOnce(&mut Shared) -> T) -> T {
    critical_section::with(|cs| f(&mut SHARED.borrow_ref_mut(cs)))
}

/// A new program that crashed at its last start, before it had confirmed itself, first gives the network this long to
/// tell why: the motor and the sensors may crash it again.
const TELL_FIRST_S: u64 = 25;
pub static CRASHED_NEW: AtomicBool = AtomicBool::new(false);

pub fn telling_first() -> bool {
    CRASHED_NEW.load(Relaxed) && Instant::now().as_secs() < TELL_FIRST_S
}

pub async fn tell_first() {
    if telling_first() {
        Timer::at(Instant::from_secs(TELL_FIRST_S)).await;
    }
}

pub fn now_ms() -> u32 {
    Instant::now().as_millis() as u32
}

// ---------------------------------------------------------------- requests

/// One per web connection.
pub const WEB_ASKERS: usize = HOME_ASKERS + 3;
/// Those on the home network; the others serve the setup network.
pub const HOME_ASKERS: usize = 6;
pub const CONSOLE_ASKER: usize = WEB_ASKERS;
pub const MATTER_ASKER: usize = WEB_ASKERS + 1;
/// As many as can ask at the same time.
const ASKERS: usize = WEB_ASKERS + 2;

/// Who asked. The number tells a late answer from the one to the next question.
#[derive(Clone, Copy, PartialEq)]
pub struct Ticket {
    asker: usize,
    n: u32,
}

static REQUESTS: Channel<CriticalSectionRawMutex, (Ticket, Command), ASKERS> = Channel::new();
static REPLIES: [Signal<CriticalSectionRawMutex, (Ticket, Reply)>; ASKERS] = [const { Signal::new() }; ASKERS];
static ASKED: AtomicU32 = AtomicU32::new(0);

/// Asks the door's loop, which answers within milliseconds. `None` = it doesn't.
pub async fn ask(asker: usize, command: Command) -> Option<Reply> {
    let n = ASKED.load(Relaxed) + 1;
    ASKED.store(n, Relaxed); // only the network's tasks do this, one at a time
    let ticket = Ticket { asker, n };
    REQUESTS.try_send((ticket, command)).ok()?;
    let mine = async {
        loop {
            let (to, reply) = REPLIES[asker].wait().await;
            if to == ticket {
                return reply;
            }
        }
    };
    with_timeout(Duration::from_secs(5), mine).await.ok()
}

pub fn next_request() -> Option<(Ticket, Command)> {
    REQUESTS.try_receive().ok()
}

pub fn answer(to: Ticket, reply: Reply) {
    REPLIES[to.asker].signal((to, reply));
}

/// A hold of the button asked for on the console, ms; 0 = none.
pub static HOLD_MS: AtomicU32 = AtomicU32::new(0);
/// A line for the Thread chip: open its pairing, or forget everybody.
pub static TELL_THREAD: Signal<CriticalSectionRawMutex, &'static str> = Signal::new();
/// For the Thread chip.
pub enum ForThread {
    /// A line for its shell.
    Line(String),
    Restart,
    /// Its log on the consoles.
    Watch(bool),
    /// Open or close the way to flash it.
    Bridge(bool),
    /// Forget everybody it is paired with, then open pairing.
    Forget,
}
pub static FOR_THREAD: Channel<CriticalSectionRawMutex, ForThread, 4> = Channel::new();
/// The door has been claimed: updates have a new password.
pub static NEW_KEY: Signal<CriticalSectionRawMutex, ()> = Signal::new();

// ---------------------------------------------------------------- log

static LOG: Channel<CriticalSectionRawMutex, String, 48> = Channel::new();

/// Never waits: with nobody reading, lines are lost.
pub fn log(line: String) {
    let _ = LOG.try_send(line);
}

pub async fn next_log() -> String {
    LOG.receive().await
}

/// Waits for the home network's IPv4 address. Not `wait_config_up`: an IPv6 one alone is enough for that.
pub async fn address(stack: Stack<'static>) -> StaticConfigV4 {
    loop {
        if let Some(config) = stack.config_v4() {
            return config;
        }
        Timer::after_millis(100).await;
    }
}

/// Counts for the trial's report.
pub mod count {
    use super::AtomicU32;

    pub static FRAMES: AtomicU32 = AtomicU32::new(0);
    pub static ACCELERATIONS: AtomicU32 = AtomicU32::new(0);
    /// The door's loop: passes, and the longest time from one to the next, us.
    pub static PASSES: AtomicU32 = AtomicU32::new(0);
    pub static LONGEST_WITHOUT_FLASH: AtomicU32 = AtomicU32::new(0);
    pub static LONGEST_PASS: AtomicU32 = AtomicU32::new(0);
    /// The first passes over 20 ms: when they ended, and how long they were, ms.
    pub static SLOW: [(AtomicU32, AtomicU32); 12] = [const { (AtomicU32::new(0), AtomicU32::new(0)) }; 12];
    pub static REQUESTS: AtomicU32 = AtomicU32::new(0);
    pub static BROKEN: AtomicU32 = AtomicU32::new(0);
}

/// The network, for the light and the door.
pub mod net {
    /// Stay off the network for so many seconds: to try what happens when it goes away.
    pub static STAY_OFF_S: super::AtomicU32 = super::AtomicU32::new(0);

    use core::sync::atomic::{AtomicBool, AtomicU32};

    pub static UP: AtomicBool = AtomicBool::new(false);
    /// Since when it is up, or down: seconds from the start.
    pub static SINCE_S: AtomicU32 = AtomicU32::new(0);
    /// The setup network is on.
    pub static SETUP: AtomicBool = AtomicBool::new(false);
    pub static CLAIMED: AtomicBool = AtomicBool::new(false);
    /// An update is coming in: nothing may move.
    pub static UPDATING: AtomicBool = AtomicBool::new(false);
}

/// How many consoles can be open at once.
pub const CONSOLES: usize = 2;
static CONSOLE: [Channel<CriticalSectionRawMutex, String, 32>; CONSOLES] = [const { Channel::new() }; CONSOLES];

/// To each console, if somebody is reading.
pub fn to_console(line: String) {
    let _ = CONSOLE[1].try_send(line.clone());
    let _ = CONSOLE[0].try_send(line);
}

pub async fn next_console(n: usize) -> String {
    CONSOLE[n].receive().await
}
