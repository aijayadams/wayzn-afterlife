//! The doorway's sensor: made-up views, and mornings recorded on a real door.
//!
//! In the recordings (`data/`) each line is: ms, phase (`C`losed, `O`pen, `o`pening, `c`losing), position, and the 64
//! pixels as (C + 16) x 4.

use std::{
    fs::File,
    io::{BufRead, BufReader},
};

use door_logic::{
    Pixels,
    detector::Panel,
    doorway::{ALIGN_FRAMES, Doorway, nearly_shut},
};
use flate2::read::GzDecoder;

/// SplitMix64: the same numbers every run.
struct Rng(u64);

impl Rng {
    fn part(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 40) as f32 / (1u64 << 24) as f32
    }
    /// The sensor's own noise, C.
    fn noise(&mut self) -> f32 {
        0.26 * ((0..12).map(|_| self.part()).sum::<f32>() - 6.0)
    }
}

/// As the sensor gives it: in steps of 0.25 C.
fn step(c: f32) -> f32 {
    (c * 4.0).round() / 4.0
}

fn door(closed: bool, open_frac: Option<f32>) -> Panel {
    Panel::Known { closed, open_frac }
}

struct Line {
    ms: u32,
    phase: char,
    p: f32,
    t: Pixels,
}

impl Line {
    fn frac(&self) -> f32 {
        (self.p / -5366.0).clamp(0.0, 1.0)
    }
    fn show(&self, doorway: &mut Doorway, ms: u32) {
        doorway.frame(&self.t, ms, door(self.phase == 'C', Some(self.frac())), "CO".contains(self.phase));
    }
}

/// `None` = the start of another recording in the same file.
fn recording(name: &str) -> impl Iterator<Item = Option<Line>> {
    let file = File::open(format!("{}/tests/data/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap();
    BufReader::new(GzDecoder::new(file)).lines().map(|line| {
        let line = line.unwrap();
        if line.starts_with('#') {
            return None;
        }
        let mut n = line.split_whitespace();
        let mut next = || n.next().unwrap();
        let (ms, phase, p) = (next().parse().unwrap(), next().parse().unwrap(), next().parse().unwrap());
        let t: Vec<f32> = n.map(|v| v.parse::<f32>().unwrap() / 4.0 - 16.0).collect();
        Some(Line { ms, phase, p, t: t.try_into().unwrap() })
    })
}

/// One that has been on for a while.
fn warm() -> Doorway {
    let mut doorway = Doorway::default();
    doorway.restore(&[0.0; 64], &[0.0; 64]);
    doorway.relearn();
    doorway
}

/// A person and dogs passed at 184 s on a cold morning, and the view stayed warmer; a camera shows the doorway empty from
/// about 240 s. The owner had it learned again at 767 s.
#[test]
fn a_view_that_changed_for_good() {
    let mut d = warm();
    let (mut frames, mut freed, mut late, mut learned) = (0, None, 0, false);
    let (mut was, mut was_phase, mut closing) = (false, '?', false);
    for line in recording("warm-view.txt.gz").flatten() {
        if !learned && line.ms >= 767_000 {
            learned = true;
            d.relearn();
        }
        match line.phase {
            'c' => closing = true,
            'O' => closing = false,
            'C' if was_phase == 'C' => closing = false,
            _ => {}
        }
        line.show(&mut d, line.ms);
        if freed.is_none() && line.ms > 240_000 && !d.last.occupied {
            freed = Some(line.ms);
        }
        late += (closing && line.frac() < 0.2 && d.last.occupied && !was) as u32;
        (was, was_phase, frames) = (d.last.occupied, line.phase, frames + 1);
    }
    assert!(frames > 13_000);
    assert!(freed.is_some_and(|ms| ms < 184_000 + 240_000), "clear again at {freed:?}");
    assert_eq!(late, 0, "closes turned back near shut");
}

/// A dog opens the door again 6 s after it closed, twice. After that nobody is there: the panel only warms back, up to
/// 1.2 C in half a minute.
#[test]
fn opened_again_while_the_closed_door_still_warms_back() {
    let mut d = warm();
    let (mut frames, mut dog, mut empty) = (0, 0, 0);
    for line in recording("reopened.txt.gz").flatten() {
        line.show(&mut d, line.ms);
        if line.phase == 'C' {
            *(if line.ms < 400_000 { &mut dog } else { &mut empty }) += d.last.present as u32;
        }
        frames += 1;
    }
    assert!(frames > 12_000 && dog > 0);
    assert_eq!(empty, 0, "a dog that wasn't there");
}

/// The sensor had learned the doorway with the door fully open. The real closes stopped on the panel's own warmth; these
/// are their moving parts put together. Only the first goes all the way.
#[test]
fn the_first_close_after_a_cold_start() {
    for dog in [0.0, 1.0, 1.5, 3.0] {
        let mut d = Doorway::default();
        let (mut runs, mut shut, mut shut_now, mut seen, mut never_there) = (0, 0, 0, 0, 0);
        for line in recording("cold-start.txt.gz") {
            let Some(mut line) = line else {
                (d, runs, shut_now) = (Doorway::default(), runs + 1, 0);
                continue;
            };
            let ms = 100_000 + line.ms;
            if d.warming() {
                d.frame(&line.t, ms - 95_000, door(false, Some(1.0)), true);
                assert!(!d.first_close(ms - 95_000));
            }
            // A dog walks up with the door halfway, and stays.
            if line.phase != 'O' && line.p > -7000.0 {
                [33, 34, 41, 42].iter().for_each(|i| line.t[*i] += dog);
            }
            let closed = line.phase == 'C';
            d.frame(&line.t, ms, door(closed, Some(line.frac())), line.phase != 'c');
            assert_eq!(d.first_close(ms), d.det.ready() && !closed, "it ends with the door shut");
            if dog == 0.0 && line.phase != 'O' {
                never_there += d.last.present as u32;
            }
            if closed {
                shut_now += 1;
                if shut_now > 5 {
                    (shut, seen) = (shut + 1, seen + d.last.present as u32);
                }
            }
        }
        assert!(runs == 3 && shut > 15);
        assert_eq!(never_there, 0);
        // It is still there when the door is shut, which then opens fully.
        assert_eq!(seen, if dog > 0.0 { shut } else { 0 }, "dog {dog}");
    }
}

/// An even view with the sensor's noise.
struct View {
    rng: Rng,
    ms: u32,
    last: Pixels,
}

impl View {
    fn new() -> Self {
        Self { rng: Rng(1), ms: 0xFFFF_0000, last: [0.0; 64] } // the clock wraps
    }
    /// So many frames, C, with somebody there who is so much warmer. In how many of them it wasn't clear.
    fn show(&mut self, d: &mut Doorway, frames: usize, base: f32, dog: f32) -> usize {
        let mut not_clear = 0;
        for _ in 0..frames {
            self.last = core::array::from_fn(|i| {
                step(base + self.rng.noise() + if [27, 28, 35].contains(&i) { dog } else { 0.0 })
            });
            d.frame(&self.last, self.ms, door(false, None), true);
            not_clear += !d.clear(self.ms) as usize;
            self.ms = self.ms.wrapping_add(100);
        }
        not_clear
    }
    fn learned(&mut self) -> Doorway {
        let mut d = Doorway::default();
        self.show(&mut d, 1000, 18.0, 0.0);
        d
    }
}

fn restarted(before: &Doorway) -> Doorway {
    let mut d = Doorway::default();
    d.restore(&before.det.background(), &before.det.noise());
    d
}

#[test]
fn warming_up_a_dog_and_a_sensor_that_stops() {
    let (mut v, mut d) = (View::new(), Doorway::default());
    assert!(!d.clear(v.ms));
    assert_eq!(v.show(&mut d, 899, 18.0, 0.0), 899);
    assert!(d.warming());
    v.show(&mut d, 40, 18.0, 0.0);
    assert!(!d.warming() && d.clear(v.ms));
    assert_eq!(v.show(&mut d, 3000, 18.0, 0.0), 0);
    v.show(&mut d, 10, 18.0, 3.0);
    assert!(!d.clear(v.ms), "a dog is seen within a second");
    v.show(&mut d, 60, 18.0, 0.0);
    assert!(d.clear(v.ms));
    assert!(!d.clear(v.ms.wrapping_add(600)), "no frames for over half a second");
    v.show(&mut d, 5, 18.0, 0.0);
    assert!(d.clear(v.ms));
    for _ in 0..40 {
        d.frame(&v.last, v.ms, door(false, None), true);
        v.ms = v.ms.wrapping_add(100);
    }
    assert!(!d.clear(v.ms), "stuck on one frame");
}

#[test]
fn a_restart() {
    let mut v = View::new();
    let before = v.learned();
    let mut d = restarted(&before);
    v.show(&mut d, 10, 18.0, 3.0);
    assert!(!d.clear(v.ms), "a dog there at a restart is still a dog");
    v.show(&mut d, 60, 18.0, 0.0);
    assert!(d.clear(v.ms));
    // The whole view comes back shifted.
    for shift in [0.6, -0.6] {
        let not_clear = v.show(&mut restarted(&before), 50, 18.0 + shift, 0.0);
        assert_eq!(not_clear, ALIGN_FRAMES - 1, "clear once it is lined up");
        assert_eq!(v.show(&mut restarted(&before), 20, 18.0 + shift, 3.0), 20, "a dog is still one");
    }
    // The first frame alone is off as a whole, or nonsense.
    for off in [-0.5, 0.5, -18.0] {
        let mut d = restarted(&before);
        v.show(&mut d, 1, 18.0 + off, 0.0);
        for _ in 0..50 {
            v.show(&mut d, 1, 18.0, 0.0);
            assert!(!d.last.present && !d.last.occupied, "{off}");
        }
        assert!(d.clear(v.ms));
    }
}

/// A close after a long cold open: the open view cools the room by 1.5 C and one column by 3 C, and the sensor learns
/// that. A dog by the door near closed is still seen, also a small one (1 C) in the column that cooled most.
#[test]
fn a_dog_as_the_panel_comes_back_after_a_cold_open() {
    let mut rng = Rng(2);
    // frac: how far open.
    let mut scene = |frac: f32, cool: f32, dog: f32, places: &[usize]| -> Pixels {
        core::array::from_fn(|i| {
            let (row, column) = (i / 8, i % 8);
            let closed = 18.0 + if row >= 6 { 0.6 } else { 0.0 };
            let open = closed - cool - if column == 3 && row >= 3 { cool } else { 0.0 };
            // The panel covers the view, and is itself in it near closed.
            let seen = if frac > 0.3 {
                open
            } else if row >= 5 && (3..=5).contains(&column) {
                closed - cool
            } else {
                open + (closed - cool - open) * (1.0 - frac / 0.3)
            };
            step(seen + rng.noise() + if places.contains(&i) { dog } else { 0.0 })
        })
    };
    for position in [false, true] {
        for (dog, places) in [(1.5, &[33, 34, 41][..]), (1.0, &[27, 35])] {
            let (mut d, mut ms) = (warm(), 0);
            let mut show = |d: &mut Doorway, t: Pixels, closed, still, frac| {
                d.frame(&t, ms, door(closed, position.then_some(frac)), still);
                ms += 100;
                !d.clear(ms - 100)
            };
            for _ in 0..600 {
                show(&mut d, scene(0.0, 0.0, 0.0, places), true, true, 0.0);
            }
            for n in 0..6000 {
                show(&mut d, scene(1.0, (n as f32 / 2000.0).min(1.5), 0.0, places), false, true, 1.0);
            }
            // A 7 s close; the dog arrives for its last 2 s.
            let mut occupied = 0;
            for n in 0..=70 {
                let (frac, there) = (1.0 - n as f32 / 70.0, n > 50);
                let seen = show(&mut d, scene(frac, 1.5, if there { dog } else { 0.0 }, places), false, false, frac);
                occupied += (there && seen) as u32;
            }
            assert!(occupied >= 10, "position {position}, dog {dog}: seen in {occupied} of 20 frames");
        }
    }
}

#[test]
fn the_last_5_cm() {
    assert!(nearly_shut(Some(5366), Some(5366)));
    assert!(nearly_shut(Some(5366 - 1510), Some(5366)));
    assert!(!nearly_shut(Some(5366 - 1511), Some(5366)));
    assert!(!nearly_shut(Some(0), Some(5366)));
    assert!(!nearly_shut(Some(5366), None), "closed position not known");
    assert!(!nearly_shut(None, Some(5366)), "position not known");
}
