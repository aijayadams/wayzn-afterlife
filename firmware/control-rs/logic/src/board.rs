//! What the door's logic needs from the board, so the same code runs on the real one and on a simulated door.

use alloc::{borrow::Cow, string::String};
use core::fmt;

use crate::{
    detector::Cells,
    door::Fault,
    doorway::State,
    settings::{Learned, Settings},
    status::Status,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    /// The arm retracts; the encoder counts up.
    Open,
    Close,
}

/// What the doorway's sensor says now. Nothing is clear or present once the sensor task has stopped.
#[derive(Clone, Copy, Debug)]
pub struct View {
    pub state: State,
    /// Nothing warm in it, for closing.
    pub clear: bool,
    /// A dog wants out.
    pub present: bool,
    /// The next close is the first since a cold start: heat doesn't stop it.
    pub first_close: bool,
    pub cells: Cells,
}

impl View {
    pub fn reading(&self) -> bool {
        self.state != State::NotReading
    }
}

/// Where the panel is, for the sensor and the recordings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PanelNow {
    pub moving: Option<Dir>,
    /// Counts from the closed door, negative towards open. `None` = not known.
    pub p: Option<i32>,
    pub closed: bool,
    /// 0 closed, 1 at the open position.
    pub open_frac: Option<f32>,
}

/// Kept over a software restart (not a power cut), only while the motor rests: the drive is a screw, so the door can't
/// move while the board restarts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Kept {
    /// Counts from the open end.
    pub pos: Option<i32>,
    pub hold: bool,
    pub stowed: bool,
    pub fault: Option<Fault>,
}

/// The door's own signals on the light. `None` = whatever the network has to say; `AutoOff` and `DogNotLetOut` only show
/// where that would be "all is well".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Light {
    None,
    /// It doesn't open for dogs.
    AutoOff,
    /// Nor for the one that wants out now.
    DogNotLetOut,
    Waiting,
    Fault,
    Stowed,
    Moving,
    PressButton,
    /// The button has been held long enough to claim the door again / to reset it.
    HeldToClaim,
    HeldToReset,
}

/// Something asked for over the network.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Open,
    Close,
    Stop,
    Auto(bool),
    /// A JSON object.
    Settings(String),
    ClearFault,
    Calibrate,
    Relearn,
    /// Open Matter pairing.
    MatterOpen,
    /// Forget everybody it is paired with over Matter, then open pairing.
    MatterForget,
    /// Move by itself: at power-up, for the button, for dogs.
    On(bool),
    /// A new door, before the panel is on the arm: how far the arm goes.
    Measure,
    /// Then, with the panel on: where the door is closed and what current is normal. Turns it on.
    SetUp,
}

impl Command {
    pub const fn name(&self) -> &'static str {
        match self {
            Command::Open => "open",
            Command::Close => "close",
            Command::Stop => "stop",
            Command::Auto(true) => "auto on",
            Command::Auto(false) => "auto off",
            Command::Settings(_) => "settings",
            Command::ClearFault => "clear_fault",
            Command::Calibrate => "calibrate",
            Command::Relearn => "relearn",
            Command::MatterOpen => "matter_open",
            Command::MatterForget => "matter_forget",
            Command::On(true) => "door on",
            Command::On(false) => "door off",
            Command::Measure => "measure",
            Command::SetUp => "set up",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reply {
    pub ok: bool,
    /// Empty = nothing to add.
    pub reason: Cow<'static, str>,
}

#[allow(async_fn_in_trait, reason = "used by one program, on one core")]
pub trait Board {
    /// Tells who asked, for the answer.
    type Ticket;

    /// Both wrap.
    fn now_ms(&self) -> u32;
    fn now_us(&self) -> u32;
    async fn wait_ms(&mut self, ms: u32);
    /// Tells the watchdog that the door's loop is alive.
    fn alive(&mut self);
    fn log(&mut self, line: fmt::Arguments);

    /// Up while opening. `None` = the counter doesn't work.
    fn encoder(&mut self) -> Option<i32>;
    fn supply_mv(&mut self) -> u32;
    /// The driver's current output, averaged over so many readings: 3 mV per mA.
    fn current_mv(&mut self, readings: u32) -> i32;
    fn driver_fault(&mut self) -> bool;
    fn button_pressed(&mut self) -> bool;

    /// Wakes the motor driver, at duty 0. False = it can't be driven safely.
    ///
    /// The board puts the driver to sleep by itself when 400 ms pass without a `duty`, whatever this code does.
    fn wake(&mut self, dir: Dir) -> bool;
    /// % of the time on; 0 brakes. False = the board has put the driver to sleep.
    fn duty(&mut self, percent: f32) -> bool;
    fn sleep(&mut self);

    fn view(&mut self) -> View;
    /// `None` = the arm's place can't be told (not set, or the sensor doesn't answer): it counts as down.
    fn arm_up(&mut self) -> Option<bool>;
    /// `arm_up` has been reliable within the last seconds.
    fn arm_sure(&mut self) -> bool;
    /// The same, for setting the door up: also on a board that hasn't stored how its arm hangs.
    fn arm_off(&mut self) -> Option<bool>;
    fn panel(&mut self, now: PanelNow);
    fn relearn(&mut self);
    /// The detector's levels and the cells it leaves out, from the settings.
    fn levels(&mut self, presence: f32, occupied: f32, muted: u16, view: u8);

    /// An update is coming in: nothing moves.
    fn updating(&mut self) -> bool;
    fn request(&mut self) -> Option<(Self::Ticket, Command)>;
    /// Called after `publish`, so a status read straight after it shows what the request changed.
    fn answer(&mut self, to: Self::Ticket, reply: Reply);
    fn publish(&mut self, status: Status);
    /// False = the Thread radio hasn't answered yet.
    fn open_matter(&mut self) -> bool;
    /// As above.
    fn forget_matter(&mut self) -> bool;
    /// The button was held for 5 s (claim again) or 15 s (factory reset) and let go.
    fn held(&mut self, ms: u32);
    /// A new door has just been set up: the arm is on the panel now, so remember how it hangs.
    fn arm_is_down(&mut self);
    fn light(&mut self, light: Light);

    /// `None` from the start of a move to its end.
    fn keep(&mut self, kept: Option<Kept>);
    // Flash writes stall the program for tens of ms: only asked for with the motor asleep.
    fn save_settings(&mut self, settings: &Settings);
    fn save_on(&mut self, on: bool);
    fn save_travel(&mut self, travel: i32);
    fn save_closed(&mut self, closed: Option<i32>);
    fn save_learned(&mut self, learned: &Learned);
}
