//! The door's loop on the real board.

use alloc::format;
use core::{fmt, sync::atomic::Ordering::Relaxed};

use door_logic::{
    board::{Board, Command, Dir, Kept, Light, PanelNow, Reply, View},
    control::{Control, Install},
    doorway::State,
    settings::{Learned, Settings},
    since,
    status::Status,
};
use embassy_time::{Instant, Timer};
use esp_hal::{
    gpio::{Input, InputConfig, Pull},
    peripherals::GPIO26,
};

use crate::{
    keep,
    motor::{Motor, Parts},
    shared::{self, Ticket, count, log, now_ms, shared},
};

struct Real {
    motor: Motor,
    button: Input<'static>,
    kept: Option<Option<Kept>>,
}

impl Board for Real {
    type Ticket = Ticket;

    fn now_ms(&self) -> u32 {
        now_ms()
    }
    fn now_us(&self) -> u32 {
        Instant::now().as_micros() as u32
    }
    async fn wait_ms(&mut self, ms: u32) {
        Timer::after_millis(ms as u64).await;
    }
    fn alive(&mut self) {
        count::PASSES.fetch_add(1, Relaxed);
    }
    fn log(&mut self, line: fmt::Arguments) {
        log(format!("{line}"));
    }
    fn encoder(&mut self) -> Option<i32> {
        Some(self.motor.encoder())
    }
    fn supply_mv(&mut self) -> u32 {
        self.motor.supply_mv()
    }
    fn current_mv(&mut self, readings: u32) -> i32 {
        self.motor.current_mv(readings)
    }
    fn driver_fault(&mut self) -> bool {
        self.motor.fault()
    }
    fn button_pressed(&mut self) -> bool {
        self.button.is_low()
    }
    fn wake(&mut self, dir: Dir) -> bool {
        self.motor.wake(dir)
    }
    fn duty(&mut self, percent: f32) -> bool {
        self.motor.duty(percent)
    }
    fn sleep(&mut self) {
        self.motor.sleep();
    }
    fn view(&mut self) -> View {
        let now = now_ms();
        // Nothing from the sensor task for a second: it has stopped.
        let fresh = shared(|s| s.seen).filter(|seen| since(now, seen.at_ms) <= 1000);
        let state = fresh.map_or(State::NotReading, |seen| seen.state);
        View { state, clear: state == State::Clear, present: fresh.is_some_and(|seen| seen.present) }
    }
    fn arm_up(&mut self) -> Option<bool> {
        shared(|s| s.seen).and_then(|seen| seen.arm_up)
    }
    fn panel(&mut self, now: PanelNow) {
        shared(|s| s.panel = Some(now));
    }
    fn relearn(&mut self) {
        shared(|s| s.relearn = true);
    }
    fn levels(&mut self, presence: f32, occupied: f32) {
        shared(|s| (s.presence, s.occupied) = (presence, occupied));
    }
    fn updating(&mut self) -> bool {
        false
    }
    fn request(&mut self) -> Option<(Ticket, Command)> {
        shared::next_request()
    }
    fn answer(&mut self, to: Ticket, reply: Reply) {
        shared::answer(to, reply);
    }
    fn publish(&mut self, status: Status) {
        shared(|s| s.status = Some(status));
    }
    fn open_matter(&mut self) -> bool {
        false
    }
    fn held(&mut self, ms: u32) {
        log(format!("button: held for {ms} ms"));
    }
    fn light(&mut self, light: Light) {
        shared(|s| s.light = light);
    }
    fn keep(&mut self, kept: Option<Kept>) {
        if self.kept != Some(kept) {
            self.kept = Some(kept);
            keep::save(kept);
        }
    }
    // Not written yet: a restart brings back the settings from before.
    fn save_settings(&mut self, _: &Settings) {
        log("settings: changed until the next restart".into());
    }
    fn save_closed(&mut self, closed: i32) {
        log(format!("closed at {closed}: until the next restart"));
    }
    fn save_learned(&mut self, _: &Learned) {
        log("learned: until the next restart".into());
    }
}

/// Runs in a thread of its own, above the network's.
#[embassy_executor::task]
pub async fn door(parts: Parts, button: GPIO26<'static>, install: Install, settings: Settings) {
    let button = Input::new(button, InputConfig::default().with_pull(Pull::Up));
    let Some(mut motor) = Motor::new(parts) else {
        log("FAIL  the motor's parts can't be set up".into());
        return;
    };
    let works = motor.failsafe_works();
    log(format!("{}  the failsafe timer puts the driver to sleep", if works { "ok  " } else { "FAIL" }));
    if !works {
        return; // never a move without it
    }
    let kept = keep::load();
    log(format!("      kept over the last restart: {kept:?}"));
    let mut control = Control::new(Real { motor, button, kept: None }, install, settings, kept);
    let mut last = Instant::now();
    loop {
        control.step().await;
        Timer::after_millis(2).await;
        let us = last.elapsed().as_micros() as u32;
        last = Instant::now();
        count::LONGEST_PASS.fetch_max(us, Relaxed);
    }
}
