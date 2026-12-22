//! What the tasks tell each other. The door's loop and the sensor run above the network in priority, so everything here
//! is a short copy inside a critical section.

use alloc::string::String;
use core::{
    cell::RefCell,
    sync::atomic::{AtomicU32, Ordering::Relaxed},
};

use critical_section::Mutex;
use door_logic::{
    board::{Command, Light, PanelNow, Reply},
    detector::OCC_PEAK_MAX,
    doorway::State,
    status::Status,
};
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, channel::Channel, signal::Signal};
use embassy_time::{Duration, Instant, with_timeout};

/// What the sensor task saw last.
#[derive(Clone, Copy)]
pub struct Seen {
    pub state: State,
    pub present: bool,
    pub at_ms: u32,
    /// `None` = the arm's normal place isn't set, or the sensor doesn't answer.
    pub arm_up: Option<bool>,
}

pub struct Shared {
    pub seen: Option<Seen>,
    pub panel: Option<PanelNow>,
    pub relearn: bool,
    pub presence: f32,
    pub occupied: f32,
    pub status: Option<Status>,
    pub light: Light,
}

static SHARED: Mutex<RefCell<Shared>> = Mutex::new(RefCell::new(Shared {
    seen: None,
    panel: None,
    relearn: false,
    presence: 1.0,
    occupied: OCC_PEAK_MAX,
    status: None,
    light: Light::None,
}));

pub fn shared<T>(f: impl FnOnce(&mut Shared) -> T) -> T {
    critical_section::with(|cs| f(&mut SHARED.borrow_ref_mut(cs)))
}

pub fn now_ms() -> u32 {
    Instant::now().as_millis() as u32
}

// ---------------------------------------------------------------- requests

/// As many as can ask at the same time: one per web connection.
pub const ASKERS: usize = 6;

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

// ---------------------------------------------------------------- log

static LOG: Channel<CriticalSectionRawMutex, String, 48> = Channel::new();

/// Never waits: with nobody reading, lines are lost.
pub fn log(line: String) {
    let _ = LOG.try_send(line);
}

pub async fn next_log() -> String {
    LOG.receive().await
}

/// Counts for the trial's report.
pub mod count {
    use super::AtomicU32;

    pub static FRAMES: AtomicU32 = AtomicU32::new(0);
    pub static ACCELERATIONS: AtomicU32 = AtomicU32::new(0);
    /// The door's loop: passes, and the longest time from one to the next, us.
    pub static PASSES: AtomicU32 = AtomicU32::new(0);
    pub static LONGEST_PASS: AtomicU32 = AtomicU32::new(0);
    pub static REQUESTS: AtomicU32 = AtomicU32::new(0);
    pub static BROKEN: AtomicU32 = AtomicU32::new(0);
}
