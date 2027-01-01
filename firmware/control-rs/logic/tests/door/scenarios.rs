//! One thing at a time, and exactly what the door does about it.

use std::{cell::RefCell, rc::Rc};

use door_logic::{
    board::{Board, Command, Kept, Light},
    control::{Control, Install},
    door::Fault,
    settings::{Learned, Settings},
    status::About,
};

use crate::sim::*;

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
fn the_light_says_that_auto_open_is_off() {
    let mut d = door(CLOSED, true);
    for_s(&mut d, 1);
    assert_eq!(d.board.light, Light::None);
    assert!(ask(&mut d, Command::Auto(false)).ok);
    for_s(&mut d, 1);
    assert_eq!(d.board.light, Light::AutoOff);
    d.board.dog = true;
    until(&mut d, 15, "a dog", |d| d.board.light == Light::DogNotLetOut);
    for_s(&mut d, 20);
    assert_eq!((d.board.light, d.board.x), (Light::DogNotLetOut, CLOSED), "it doesn't open");
    d.board.dog = false;
    until(&mut d, 30, "the dog is gone", |d| d.board.light == Light::AutoOff);
    // Anything else it has to say goes first.
    d.board.pressed = true;
    for_s(&mut d, 6);
    assert_eq!(d.board.light, Light::HeldToClaim);
    d.board.pressed = false;
    for_s(&mut d, 1);
    // Turned on with a dog there: out it goes.
    d.board.dog = true;
    until(&mut d, 15, "a dog", |d| d.board.light == Light::DogNotLetOut);
    assert!(ask(&mut d, Command::Auto(true)).ok);
    until(&mut d, 20, "open", |d| d.is_open());
    for_s(&mut d, 1);
    assert_eq!(d.board.light, Light::None);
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

/// The same for a dog, with the door opening by itself: it completes the close, then opens fully.
#[test]
fn a_dog_in_the_last_5_cm_waits_until_it_is_shut() {
    let mut d = door(40.0, true);
    d.board.dog = true;
    d.board.heat_from = CLOSED - 1500.0;
    assert!(ask(&mut d, Command::Close).ok);
    until(&mut d, 30, "closed", |d| d.is_closed());
    assert_eq!(log_has(&d, "opening again"), 0);
    until(&mut d, 20, "open", |d| d.is_open());
    assert_eq!(log_has(&d, "a dog wants out"), 1);
}

#[test]
fn a_dog_doesnt_stop_the_first_close_after_a_power_cut() {
    let mut d = door(3000.0, false);
    d.board.first_close = true;
    until(&mut d, 60, "open end found", |d| d.known() && d.is_open());
    (d.board.dog, d.board.heat_from) = (true, 4000.0);
    assert!(ask(&mut d, Command::Close).ok);
    until(&mut d, 40, "closed", |d| d.is_closed());
    assert_eq!(log_has(&d, "opening again"), 0);
    until(&mut d, 20, "open", |d| d.is_open());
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

/// Stopped anywhere, also in the last millimetres: the next close ends on the seal, not "in the way".
#[test]
fn closes_from_everywhere() {
    for from in (0..13_380).step_by(1000).chain(13_200..13_384) {
        let mut d = door(from as f32, true);
        assert!(ask(&mut d, Command::Close).ok);
        until(&mut d, 30, "closed", |d| d.is_closed() || d.door.hold);
        for_s(&mut d, 1);
        assert!(d.is_closed() && !d.door.hold, "from {from}: {}", d.board.log.join("\n"));
        assert!((540.0..760.0).contains(&d.board.push), "from {from}: pressed home with {} mA", d.board.push);
    }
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
    for_s(&mut d, 1);
    assert_eq!(ask(&mut d, Command::Measure).reason, "the arm is on the panel: swing it up first");
    (d.board.bare, d.board.arm_up) = (true, true);
    for_s(&mut d, 5);
    assert_eq!(d.board.x, 6000.0, "it doesn't move by itself");
    assert_eq!(ask(&mut d, Command::SetUp).reason, "the arm is swung up: put it back on the panel first");
    d.board.heat = true; // whoever swung it up
    assert_eq!(ask(&mut d, Command::On(true)).reason, "measure and set up first");
    let said = |d: &Door| {
        let s = d.board.status.as_ref().unwrap();
        (s.set_up, s.arm_measured, s.setting_up, s.setup_failed)
    };
    assert_eq!(said(&d), (false, false, None, None));
    let seen = Rc::new(RefCell::new(Vec::new()));
    let to = seen.clone();
    d.board.every_ms = Some(Box::new(move |b| {
        let now = b.status.as_ref().and_then(|s| s.setting_up);
        if to.borrow().last() != Some(&now) {
            to.borrow_mut().push(now);
        }
    }));
    let t = d.board.us;
    assert!(ask(&mut d, Command::Measure).ok);
    until(&mut d, 200, "measured", |d| d.board.saved_travel.is_some());
    for_s(&mut d, 1);
    println!("the arm took {} s", (d.board.us - t) / 1_000_000);
    assert_eq!(said(&d), (false, true, None, None));
    assert!(d.board.x < 60.0, "the arm is back in, to fit onto the panel: {}", d.board.x);
    let travel = d.board.saved_travel.unwrap();
    assert!((travel - TRAVEL).abs() < 20, "{travel}");
    assert!(!d.ready());

    (d.board.bare, d.board.arm_up) = (false, false);
    // The sensor has turned with the arm: what it says now doesn't count, all the way through.
    // Stopped halfway: it says so, stays off, and can be tried again.
    d.board.ask_halfway = Some(Command::Stop);
    assert!(ask(&mut d, Command::SetUp).ok);
    for_s(&mut d, 60);
    assert_eq!(said(&d), (false, true, None, Some("it was stopped")));
    assert_eq!((d.board.saved_on, d.board.arm_kept, d.board.awake), (None, 0, false));
    assert!(!ask(&mut d, Command::Open).ok);
    let t = d.board.us;
    assert!(ask(&mut d, Command::SetUp).ok);
    until(&mut d, 400, "on", |d| d.board.arm_kept > 0);
    println!("the door took {} s", (d.board.us - t) / 1_000_000);
    assert_eq!((d.board.saved_on, d.board.arm_kept, d.board.relearned), (Some(true), 1, 1));
    d.board.heat = false;
    for_s(&mut d, 1);
    assert_eq!(said(&d), (true, true, None, None));
    assert_eq!(*seen.borrow(), [Some("arm"), None, Some("door"), None, Some("door"), None]);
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
    assert!(!d.board.status.as_ref().unwrap().set_up, "it can be taught again");
    assert!(d.is_closed(), "off: it stays");
}

#[test]
fn a_door_taught_again() {
    // It knows how its arm hangs, so it notices that it is off the panel. Swung up before or after the door is off.
    for up_first in [true, false] {
        let mut d = door(CLOSED, true);
        for_s(&mut d, 1);
        if up_first {
            d.board.arm_up = true;
            for_s(&mut d, 30);
        }
        // Changed one's mind: as before.
        assert!(ask(&mut d, Command::On(false)).ok);
        assert!(ask(&mut d, Command::On(true)).ok);
        for_s(&mut d, 1);
        assert!(d.board.status.as_ref().unwrap().set_up && d.known());
        assert!(ask(&mut d, Command::On(false)).ok);
        (d.board.arm_up, d.board.bare) = (true, true);
        d.board.saved_travel = None;
        assert!(ask(&mut d, Command::Measure).ok);
        for_s(&mut d, 1);
        assert!(d.board.saved_travel.is_some(), "{:?}", d.board.log);
        assert_eq!(ask(&mut d, Command::SetUp).reason, "the arm is swung up: put it back on the panel first");
        (d.board.arm_up, d.board.bare) = (false, false);
        assert!(ask(&mut d, Command::SetUp).ok);
        until(&mut d, 400, "on", |d| d.board.arm_kept > 0);
        for_s(&mut d, 1);
        assert!(d.board.status.as_ref().unwrap().engaged, "nobody has to press the button");
        assert!(ask(&mut d, Command::Close).ok);
        until(&mut d, 60, "closed", |d| d.is_closed());
        assert_eq!(d.door.fault, None);
    }
}

#[test]
fn a_new_door_not_measured() {
    // Something in the way, the frame in the way, heat, and the button: nothing is saved, and it stays off.
    let measure = |change: fn(&mut Sim), then: fn(&mut Sim)| {
        let mut d = Control::new(Sim::at(300.0), Install::default(), Settings::default(), None);
        (d.board.bare, d.board.arm_up) = (true, true);
        change(&mut d.board);
        let ok = ask(&mut d, Command::Measure).ok;
        then(&mut d.board);
        for_s(&mut d, 90);
        assert_eq!((d.board.saved_travel, d.board.saved_on, d.board.awake), (None, None, false));
        assert!(!d.known());
        let s = d.board.status.as_ref().unwrap();
        assert_eq!((s.set_up, s.setting_up, s.setup_failed.is_some()), (false, None, ok));
        ok
    };
    assert!(measure(|b| b.block = Some(7000.0), |_| ()));
    assert!(measure(|b| b.bare = false, |_| ()));
    assert!(measure(|_| (), |b| b.pressed = true));
    assert!(measure(|_| (), |b| b.arm_up = false), "put down meanwhile");
    let stopped = |b: &mut Sim| b.ask_halfway = Some(Command::Stop);
    // Something solid in the way of the panel: only the motor's current tells, and nothing is saved.
    let mut d =
        Control::new(Sim::at(300.0), Install { travel: Some(TRAVEL), ..Install::default() }, Settings::default(), None);
    (d.board.heat, d.board.block) = (true, Some(7000.0));
    assert!(ask(&mut d, Command::SetUp).ok);
    for_s(&mut d, 90);
    assert_eq!((d.board.saved_closed, d.board.saved_on, d.board.awake), (None, None, false));
    // A door that needs far more than most is learned all the same.
    let mut d =
        Control::new(Sim::at(300.0), Install { travel: Some(TRAVEL), ..Install::default() }, Settings::default(), None);
    d.board.stiff = 400.0;
    assert!(ask(&mut d, Command::SetUp).ok);
    until(&mut d, 400, "learned the stiff door", |d| d.board.arm_kept > 0);
    (d.board.heat, d.board.push) = (false, 0.0);
    for _ in 0..3 {
        assert!(ask(&mut d, Command::Close).ok);
        until(&mut d, 60, "closed", |d| d.is_closed());
        assert!(ask(&mut d, Command::Open).ok);
        until(&mut d, 60, "open", |d| d.is_open());
    }
    assert_eq!(d.door.fault, None);
    assert!((900.0..1100.0).contains(&d.board.push), "pressed home with {} mA", d.board.push);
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
    assert_eq!((&json["cell_heat"][15], &json["cell_dogs"][15]), (&0.25.into(), &3.into()));
    assert_eq!((json["cell_heat"].as_array().unwrap().len(), &json["settings"]["muted_cells"]), (16, &0.into()));
    assert_eq!((&json["set_up"], &json["arm_measured"]), (&true.into(), &true.into()));
    assert!(json["setting_up"].is_null() && json["setup_failed"].is_null());
    // As a new door says it.
    let mut new = status.clone();
    (new.set_up, new.setting_up, new.setup_failed) = (false, Some("arm"), Some("it was stopped"));
    let new: serde_json::Value = serde_json::from_str(&new.json(about, d.board.now_ms())).unwrap();
    assert_eq!((&new["setting_up"], &new["setup_failed"]), (&"arm".into(), &"it was stopped".into()));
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

#[test]
fn settings_take_effect_at_once() {
    let mut d = door(40.0, true);
    for body in [
        r#"{"auto_close": false}"#,
        r#"{"presence_threshold": 2.5, "occupied_threshold": 0.45, "muted_cells": 768, "cell_view": 1}"#,
    ] {
        assert!(ask(&mut d, Command::Settings(body.into())).ok);
    }
    assert_eq!(d.board.levels, (2.5, 0.45, 768, 1), "the detector hears of it");
    for_s(&mut d, 120);
    assert!(d.is_open(), "it doesn't close by itself");
    assert!(ask(&mut d, Command::Settings(r#"{"auto_close": true, "hold_s": 5}"#.into())).ok);
    until(&mut d, 40, "closed", |d| d.is_closed());
    // Dogs are left to Home Assistant.
    assert!(ask(&mut d, Command::Auto(false)).ok);
    d.board.dog = true;
    for_s(&mut d, 30);
    assert!(d.is_closed() && !d.board.saved.last().unwrap().auto_open);
}

/// For a door that is worked from afar: after a power cut it stays as it is until somebody asks.
#[test]
fn stays_put_after_a_power_cut() {
    let cut = |auto_open| {
        let mut d = door(CLOSED, false);
        let settings = Settings { auto_open, move_after_power_cut: false, ..d.settings.clone() };
        d = Control::new(d.board, installed(), settings, None);
        for_s(&mut d, 600);
        assert_eq!((d.board.x, d.known(), d.board.light), (CLOSED, false, Light::PressButton));
        let s = d.board.status.as_ref().unwrap();
        assert_eq!((s.state, s.detail), ("unknown", "position-unknown"), "it doesn't say closed: nobody knows");
        assert!(s.staying_put.unwrap().contains("opening all the way first"));
        d
    };
    // A close finds the open end first. Asked to open, it stays open.
    let mut d = cut(false);
    assert!(ask(&mut d, Command::Close).ok);
    until(&mut d, 120, "closed", |d| d.is_closed());
    for_s(&mut d, 1);
    assert_eq!((d.board.status.as_ref().unwrap().staying_put, d.board.light), (None, Light::AutoOff));
    let mut d = cut(false);
    assert!(ask(&mut d, Command::Open).ok);
    until(&mut d, 60, "open", |d| d.is_open());
    for_s(&mut d, 300);
    assert!(d.is_open());
    // The button, and a dog if the door is to open for dogs.
    let mut d = cut(false);
    d.board.pressed = true;
    for_s(&mut d, 1);
    d.board.pressed = false;
    until(&mut d, 60, "open", |d| d.is_open());
    let mut d = cut(true);
    d.board.dog = true;
    until(&mut d, 60, "open", |d| d.is_open());
    // Changing one's mind doesn't make it move there and then.
    let mut d = cut(false);
    assert!(ask(&mut d, Command::Settings(r#"{"move_after_power_cut": true}"#.into())).ok);
    for_s(&mut d, 60);
    assert_eq!(d.board.x, CLOSED);
}

/// As it comes: without auto-open, the open end is where it stays after a power cut.
#[test]
fn after_a_power_cut_without_auto_open() {
    let mut d = door(CLOSED, false);
    assert!(ask(&mut d, Command::Auto(false)).ok);
    until(&mut d, 60, "open", |d| d.is_open());
    for_s(&mut d, 600);
    assert!(d.is_open() && d.door.fault.is_none());
}

#[test]
fn without_the_arms_sensor() {
    let need = || Command::Settings(r#"{"need_arm_sensor": true}"#.into());
    // As it comes, the door goes on with what it last saw.
    let mut d = door(CLOSED, true);
    d.board.no_tilt = true;
    d.board.dog = true;
    until(&mut d, 15, "open", |d| d.is_open());

    let mut d = door(CLOSED, true);
    assert!(ask(&mut d, need()).ok);
    for_s(&mut d, 5);
    assert_eq!((d.board.light, d.board.status.as_ref().unwrap().staying_put), (Light::None, None));
    d.board.no_tilt = true;
    d.board.dog = true;
    for_s(&mut d, 60);
    for c in [Command::Open, Command::Close, Command::Calibrate] {
        let r = ask(&mut d, c);
        assert!(!r.ok && r.reason.contains("sensor"), "{r:?}");
    }
    assert_eq!((d.board.x, d.board.light), (CLOSED, Light::PressButton));
    assert!(d.board.status.as_ref().unwrap().staying_put.is_some());
    assert_eq!(log_has(&d, "only the button moves the door"), 1, "said once");
    // Somebody at the door can use it.
    d.board.pressed = true;
    for_s(&mut d, 1);
    d.board.pressed = false;
    until(&mut d, 30, "open", |d| d.is_open());
    d.board.dog = false;
    for_s(&mut d, 120);
    assert!(d.is_open(), "no auto-close");
    // It answers again: as before.
    d.board.no_tilt = false;
    until(&mut d, 60, "closed", |d| d.is_closed());

    // It fails while a close waits, and in the middle of one that meets something: that still opens again.
    let mut d = door(40.0, true);
    assert!(ask(&mut d, need()).ok);
    d.board.heat = true;
    for_s(&mut d, 1);
    assert!(ask(&mut d, Command::Close).ok);
    d.board.no_tilt = true;
    for_s(&mut d, 2);
    d.board.heat = false;
    for_s(&mut d, 60);
    assert!(d.is_open(), "the waiting close is off");
    (d.board.no_tilt, d.board.no_tilt_from, d.board.block) = (false, 4000.0, Some(8000.0));
    until(&mut d, 60, "open again", |d| log_has(d, "something in the way: opening") > 0 && d.is_open());
    assert_eq!(log_has(&d, "doorway clear, closing"), 1);

    // A power cut with the sensor dead: it waits for it, or for the button.
    let mut d = door(6000.0, false);
    d.board.no_tilt = true;
    assert!(ask(&mut d, need()).ok);
    for_s(&mut d, 120);
    assert_eq!((d.board.x, d.known()), (6000.0, false));
    d.board.no_tilt = false;
    until(&mut d, 60, "open", |d| d.is_open());
}

#[test]
fn opens_as_far_as_it_is_told() {
    let mut d = door(CLOSED, true);
    assert!(ask(&mut d, Command::Settings(r#"{"open_percent": 40}"#.into())).ok);
    assert!(ask(&mut d, Command::Open).ok);
    until(&mut d, 30, "open", |d| d.is_open());
    for_s(&mut d, 1);
    assert!((d.board.x - CLOSED * 0.6).abs() < 20.0, "{}", d.board.x);
    // Asked again it stays, and never moves towards closed to get there.
    let mut d = door(3000.0, true);
    d.settings.open_counts = -5370;
    assert!(ask(&mut d, Command::Open).ok);
    for_s(&mut d, 10);
    assert_eq!((d.board.x, state(&d)), (3000.0, "open"));
}

/// Wayzn's arms come in more than one length: one of 12 inches is on a real door.
#[test]
fn a_new_door_with_a_short_arm() {
    let mut d = Control::new(Sim::at(300.0), Install::default(), Settings::default(), None);
    d.board.shorter = 4400.0;
    (d.board.bare, d.board.arm_up) = (true, true);
    assert!(ask(&mut d, Command::Measure).ok);
    until(&mut d, 200, "measured", |d| d.board.saved_travel.is_some());
    until(&mut d, 60, "back in", |d| !d.board.awake);
    (d.board.bare, d.board.arm_up) = (false, false);
    for_s(&mut d, 5);
    assert!(ask(&mut d, Command::SetUp).ok);
    until(&mut d, 400, "on", |d| d.board.arm_kept > 0);
    let closed = d.board.saved_closed.unwrap();
    assert!((closed - 9024).abs() < 30, "{closed}");
    for _ in 0..2 {
        assert!(ask(&mut d, Command::Close).ok);
        until(&mut d, 60, "closed", |d| d.is_closed());
        assert!(ask(&mut d, Command::Open).ok);
        until(&mut d, 60, "open", |d| d.is_open());
        assert!(d.board.x < 60.0, "16 inches is more than it has: all the way, {}", d.board.x);
    }
    assert_eq!(d.door.fault, None);
}

/// As a new door is set: 16 inches, or all the way on a door that has less, and it says so.
#[test]
fn open_distance_of_a_new_door() {
    for (closed, open) in [(CLOSED as i32, -12_272), (11_000, -11_000)] {
        let install = Install { closed: Some(closed), ..installed() };
        let kept = Kept { pos: Some(closed), ..Kept::default() };
        let mut d = Control::new(Sim::at(closed as f32), install, Settings::default(), Some(kept));
        assert!(ask(&mut d, Command::Open).ok);
        until(&mut d, 40, "open", |d| d.is_open());
        for_s(&mut d, 1);
        assert!((d.board.x - (closed + open) as f32).abs() < 45.0, "{closed}: {}", d.board.x);
        assert_eq!((state(&d), d.door.fault), ("open", None));
        let s = d.board.status.as_ref().unwrap();
        assert_eq!(s.settings.open_at(closed), open);
    }
}

/// With heat in the doorway not stopping a close, the sensor still has to work, and dogs still get out.
#[test]
fn heat_check_turned_off() {
    let mut d = door(40.0, true);
    assert!(ask(&mut d, Command::Settings(r#"{"obstruction_detection": false}"#.into())).ok);
    assert_eq!(log_has(&d, "obstruction detection is OFF"), 1);
    d.board.heat = true;
    assert_eq!(ask(&mut d, Command::Close).reason, "");
    until(&mut d, 30, "closed", |d| d.is_closed());
    d.board.heat = false;
    d.board.dog = true;
    until(&mut d, 30, "open", |d| d.is_open());
    d.board.dog = false;
    d.board.reading = false;
    assert_eq!(ask(&mut d, Command::Close).reason, "Grid-EYE not reading");
    assert!(ask(&mut d, Command::Settings(r#"{"obstruction_detection": true}"#.into())).ok);
    assert_eq!(log_has(&d, "obstruction detection is OFF"), 1);
}

#[test]
fn stop_ends_what_is_waiting() {
    let mut d = door(40.0, true);
    assert!(ask(&mut d, Command::Settings(r#"{"auto_close": false}"#.into())).ok);
    d.board.heat = true;
    assert_eq!(ask(&mut d, Command::Close).reason, "waiting for the doorway to clear");
    for_s(&mut d, 1);
    assert_eq!(d.board.light, Light::Waiting);
    assert!(d.board.status.as_ref().unwrap().close_pending);
    assert!(ask(&mut d, Command::Stop).ok);
    d.board.heat = false;
    for_s(&mut d, 60);
    assert!(d.is_open() && !d.board.status.as_ref().unwrap().close_pending);
}

/// Something solid an inch short of the frame is taken for the closed door, unless the door knows what to expect.
#[test]
fn calibrating_against_something_solid() {
    for (expected, saved) in [(CLOSED as i32, false), (0, true)] {
        let mut d = door(40.0, true);
        d.board.saved_closed = None;
        d.settings.expected_travel = expected;
        d.board.block = Some(12_664.0);
        assert!(ask(&mut d, Command::Calibrate).ok);
        until(&mut d, 200, "over", |d| log_has(d, "closed: touched") > 0 && d.is_open());
        assert_eq!(d.board.saved_closed.is_some(), saved);
    }
    // Further out it can't be the frame.
    let mut d = door(40.0, true);
    d.board.block = Some(9000.0);
    assert!(ask(&mut d, Command::Calibrate).ok);
    until(&mut d, 200, "over", |d| log_has(d, "something in the way") > 0 && d.is_open());
    assert_eq!((d.board.saved_closed, d.board.saved_learned.is_some()), (None, false));
}

/// Stopped anywhere in a calibration, it keeps what it knew, and works.
#[test]
fn a_calibration_that_is_stopped() {
    for s in (1..150).step_by(7) {
        let mut d = door(CLOSED, true);
        let end = d.board.us + s * 1_000_000;
        // Longer than the pause between two moves.
        d.board.every_ms = Some(Box::new(move |b| b.pressed = (end..end + 600_000).contains(&b.us)));
        assert!(ask(&mut d, Command::Calibrate).ok);
        until(&mut d, 400, "over", |d| !d.is_closed() && log_has(d, "door: calibrating") > 0 || d.board.us > end);
        for_s(&mut d, 2);
        d.board.every_ms = None;
        assert_eq!(d.board.saved_learned, None, "stopped after {s} s");
        assert!(ask(&mut d, Command::Open).ok);
        until(&mut d, 90, "open", |d| d.is_open());
        assert!(ask(&mut d, Command::Close).ok);
        until(&mut d, 60, "closed", |d| d.is_closed());
        assert_eq!(d.door.fault, None);
    }
}

#[test]
fn last_move_and_limits() {
    let mut d = door(CLOSED, true);
    d.board.stiff = 60.0;
    assert!(ask(&mut d, Command::Open).ok);
    until(&mut d, 30, "open", |d| d.is_open());
    for_s(&mut d, 1);
    let last = d.board.status.as_ref().unwrap().last_move.unwrap();
    assert!((380..=400).contains(&last.peak.unwrap()), "{last:?}");
    d.board.block = Some(6000.0);
    assert!(ask(&mut d, Command::Close).ok);
    until(&mut d, 30, "met it", |d| log_has(d, "in the way") > 0);
    for_s(&mut d, 1);
    assert!(d.board.push < 1100.0, "pushed with {} mA", d.board.push);
    let json: serde_json::Value = serde_json::from_str(
        &d.board.status.as_ref().unwrap().json(About { version: "", built: "", uptime_s: 0 }, d.board.now_ms()),
    )
    .unwrap();
    assert_eq!(json["motor_current"], 0, "at rest");
}

/// docs/API.md is the contract with Home Assistant: it names everything the status has.
#[test]
fn status_as_documented() {
    let docs = include_str!("../../../../../docs/API.md");
    let mut d = door(CLOSED, true);
    for_s(&mut d, 1);
    let about = About { version: "1", built: "now", uptime_s: 7 };
    let json: serde_json::Value =
        serde_json::from_str(&d.board.status.as_ref().unwrap().json(about, d.board.now_ms())).unwrap();
    let names = json.as_object().unwrap().keys().chain(json["settings"].as_object().unwrap().keys());
    let missing: Vec<_> =
        names.filter(|n| !docs.contains(&format!("`{n}`")) && !docs.contains(&format!("\"{n}\""))).collect();
    assert!(missing.is_empty(), "not in docs/API.md: {missing:?}");
}
