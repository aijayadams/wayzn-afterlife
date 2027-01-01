//! The door's loop on the real board.

use alloc::format;
use core::{fmt, sync::atomic::Ordering::Relaxed};

use door_logic::{
    board::{Board, Command, Dir, Kept, Light, PanelNow, Reply, View},
    button,
    control::{Control, Install},
    doorway::State,
    matter::{OPEN_PAIRING, RESET_PAIRING},
    settings::{Learned, Settings},
    since,
    status::Status,
};
use embassy_time::{Duration, Instant, Timer};
use esp_hal::{
    delay::Delay,
    gpio::{Input, InputConfig, Pull},
    peripherals::GPIO26,
};

use crate::{
    claim, keep, memory,
    motor::{FAILSAFE_MS, Motor, Parts},
    report, setup,
    shared::{self, ForThread, Ticket, count, log, net, now_ms, shared},
    storage,
};

struct Real {
    motor: Motor,
    button: Input<'static>,
    kept: Option<Option<Kept>>,
    /// To be stored once the panel stands still: a flash write stops the whole program.
    settings: Option<Settings>,
    on: Option<bool>,
    travel: Option<i32>,
    closed: Option<Option<i32>>,
    learned: Option<Learned>,
    /// After a factory reset.
    restart: Option<Instant>,
}

impl Real {
    /// Only between moves.
    fn store(&mut self) {
        if let Some(settings) = self.settings.take() {
            stored("settings", storage::save_settings(&settings));
        }
        if let Some(on) = self.on.take() {
            stored("door on or off", storage::save_on(on));
        }
        if let Some(travel) = self.travel.take() {
            stored("travel", storage::save_travel(travel));
        }
        if let Some(closed) = self.closed.take() {
            stored("closed door", storage::save_closed(closed));
        }
        if let Some(learned) = self.learned.take() {
            stored("learned current", storage::save_learned(&learned));
        }
    }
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
        View {
            state,
            clear: state == State::Clear,
            present: fresh.is_some_and(|seen| seen.present),
            first_close: fresh.is_some_and(|seen| seen.first_close),
            cells: fresh.map(|seen| seen.cells).unwrap_or_default(),
        }
    }
    fn arm_up(&mut self) -> Option<bool> {
        shared(|s| s.seen).and_then(|seen| seen.arm_up)
    }
    fn arm_sure(&mut self) -> bool {
        shared(|s| s.seen).is_some_and(|seen| seen.arm_sure)
    }
    fn arm_off(&mut self) -> Option<bool> {
        shared(|s| s.seen).and_then(|seen| seen.arm_off)
    }
    fn panel(&mut self, now: PanelNow) {
        shared(|s| s.panel = Some(now));
    }
    fn relearn(&mut self) {
        shared(|s| s.relearn = true);
    }
    fn levels(&mut self, presence: f32, occupied: f32, muted: u16, view: u8) {
        shared(|s| (s.presence, s.occupied, s.muted, s.view) = (presence, occupied, muted, view));
    }
    fn updating(&mut self) -> bool {
        net::UPDATING.load(Relaxed)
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
        let ready = shared(|s| s.matter.is_some());
        if ready {
            shared::TELL_THREAD.signal(OPEN_PAIRING);
        }
        ready
    }
    fn forget_matter(&mut self) -> bool {
        shared(|s| s.matter.is_some()) && shared::FOR_THREAD.try_send(ForThread::Forget).is_ok()
    }
    fn held(&mut self, ms: u32) {
        if ms >= button::RESET_MS {
            if shared(|s| s.panel.is_none_or(|p| p.moving.is_some())) {
                log("setup: factory reset refused: the door is moving".into());
                return;
            }
            let ok = storage::forget_setup();
            log(format!(
                "setup: FACTORY RESET: Wi-Fi and key {}, restarting",
                if ok { "forgotten" } else { "NOT all forgotten" }
            ));
            shared::TELL_THREAD.signal(RESET_PAIRING);
            // The Thread chip needs a moment to read that.
            self.restart = Some(Instant::now() + Duration::from_millis(600));
        } else if ms >= button::CLAIM_MS {
            claim::open_again();
            shared::TELL_THREAD.signal(OPEN_PAIRING);
            setup::ASK.signal(setup::Ask::Held);
        }
    }
    fn arm_is_down(&mut self) {
        log(crate::console::arm(Some(true)).trim_end().into());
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
    fn save_settings(&mut self, settings: &Settings) {
        self.settings = Some(settings.clone());
    }
    fn save_on(&mut self, on: bool) {
        self.on = Some(on);
    }
    fn save_travel(&mut self, travel: i32) {
        self.travel = Some(travel);
    }
    fn save_closed(&mut self, closed: Option<i32>) {
        self.closed = Some(closed);
    }
    fn save_learned(&mut self, learned: &Learned) {
        self.learned = Some(learned.clone());
    }
}

fn stored(what: &str, ok: bool) {
    log(format!("{what}: {}", if ok { "stored" } else { "NOT stored, lost at the next restart" }));
}

/// Only for a board with a resistor in place of the motor, in a build with `RESISTOR` set: short pulses both ways, and
/// whether the failsafe timer ends one that nothing else ends. Stops at the first fault, or over 300 mA.
fn try_with_resistor(motor: &mut Motor) {
    let delay = Delay::new();
    let zero = motor.current_mv(64);
    log(format!("pulses: {} mV supply, zero {zero} mV, fault {}", motor.supply_mv(), motor.fault()));
    for (dir, percent) in [Dir::Open, Dir::Close].into_iter().flat_map(|d| [25.0, 50.0, 100.0].map(|p| (d, p))) {
        let awake = motor.wake(dir);
        delay.delay_millis(2);
        let (mut sum, mut most, mut n) = (0, 0, 0);
        let mut fault = motor.fault();
        let start = Instant::now();
        while awake && !fault && most <= 900 && start.elapsed().as_millis() < 60 && motor.duty(percent) {
            // Many at once: the pulses of the PWM are shorter than a reading.
            let mv = motor.current_mv(32) - zero;
            (sum, most, n) = (sum + mv, most.max(mv), n + 1);
            fault = motor.fault();
        }
        let ms = start.elapsed().as_millis();
        motor.sleep();
        let ok = awake && !fault && most <= 900 && ms >= 60;
        let (average, most) = (sum as f32 / 3.0 / n.max(1) as f32, most as f32 / 3.0);
        let word = if ok { "ok  " } else { "FAIL" };
        log(format!("{word}  {dir:?} {percent} %: {ms} ms, {average:.1} mA, most {most:.1}, fault {fault}"));
        if !ok {
            return;
        }
        delay.delay_millis(20);
    }
    let on = motor.wake(Dir::Open) && motor.duty(100.0);
    delay.delay_millis(FAILSAFE_MS as u32 - 50);
    let before = motor.current_mv(64) - zero;
    delay.delay_millis(100);
    let after = motor.current_mv(64) - zero;
    let refused = !motor.duty(100.0);
    motor.sleep();
    let word = if on && before > 10 && after < before / 4 && refused { "ok  " } else { "FAIL" };
    log(format!(
        "{word}  the failsafe timer ends a pulse: {before} mV before, {after} mV after, then refused {refused}"
    ));
}

/// Runs in a thread of its own, above the network's.
#[embassy_executor::task]
pub async fn door(parts: Parts, button: GPIO26<'static>, install: Install, settings: Settings) {
    shared::tell_first().await;
    keep::may_move();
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
    if cfg!(feature = "motor") && option_env!("RESISTOR").is_some() {
        try_with_resistor(&mut motor);
    }
    let kept = keep::load();
    log(format!("      kept over the last restart: {kept:?}"));
    let real = Real {
        motor,
        button,
        kept: None,
        settings: None,
        on: None,
        travel: None,
        closed: None,
        learned: None,
        restart: None,
    };
    let mut control = Control::new(real, install, settings, kept);
    let mut last = Instant::now();
    let trial_ends = crate::trial_ends();
    loop {
        if [trial_ends, control.board.restart].iter().flatten().any(|end| Instant::now() > *end) {
            report::restart();
        }
        let flash = report::uses();
        // Whole moves happen in here.
        control.step().await;
        control.board.store();
        match shared::HOLD_MS.swap(0, Relaxed) {
            0 => {}
            ms => control.board.held(ms),
        }
        Timer::after_millis(2).await;
        memory::look();
        let us = last.elapsed().as_micros() as u32;
        last = Instant::now();
        if us > 20_000
            && let Some((at, ms)) = count::SLOW.iter().find(|s| s.0.load(Relaxed) == 0)
        {
            at.store(last.as_millis() as u32, Relaxed);
            ms.store(us / 1000, Relaxed);
        }
        count::LONGEST_PASS.fetch_max(us, Relaxed);
        if report::uses() == flash {
            count::LONGEST_WITHOUT_FLASH.fetch_max(us, Relaxed);
        }
    }
}
