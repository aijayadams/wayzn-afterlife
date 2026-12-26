//! The C++ firmware's logic and the Rust port, on the same inputs: every output must be the same, bit for bit.
//! Each test also checks that its inputs reached every outcome; a match on a path never taken proves nothing.

use std::{
    collections::BTreeSet,
    ffi::{CStr, c_char, c_void},
    fs::File,
    io::{BufRead, BufReader},
    path::Path,
};

use against_cpp as _; // links the C++
use door_logic::{
    Pixels,
    detector::{Detector, Panel, Params, Reading, pixel_c},
    door::{Act, DoorIn, DoorLogic, Ended},
    doorway::{Doorway, nearly_shut},
    motion::{Leg, LegConfig, LegControl, Normal},
    tilt::ArmTilt,
};

type Ptr = *mut c_void;

#[repr(C)]
struct LegIn {
    speed: f32,
    accel: f32,
    creep: f32,
    max_duty: f32,
    limit_ma: f32,
    fast_ma: f32,
    push_max_s: f32,
    push_slow_s: f32,
    push_ok: bool,
}
#[repr(C)]
struct LegOut {
    state: i32,
    /// duty, speed, want, smooth_ma, pushed_s, top, extra
    v: [f32; 7],
    why: *const c_char,
}
#[repr(C)]
#[derive(Default)]
struct ReadingOut {
    present: bool,
    occupied: bool,
    has_ref: bool,
    warm: i32,
    peak_i: i32,
    residue: u64,
    /// score, occ_score, peak, max_delta
    v: [f32; 4],
    heat: [f32; 16],
    dogs: [u16; 16],
}
#[repr(C)]
struct DoorOut {
    hold: bool,
    stowed: bool,
    arm_up: bool,
    waiting: bool,
    waiting_to_close: bool,
    fault: *const c_char,
    note: *const c_char,
}

unsafe extern "C" {
    fn leg_new(c: *const LegIn, goal: i32) -> Ptr;
    fn leg_free(p: Ptr);
    fn leg_step(p: Ptr, us: u32, moved: i32, ma: f32, normal: f32, margin: f32, o: *mut LegOut);
    fn tilt_new(reference: *const f32) -> Ptr;
    fn tilt_free(p: Ptr);
    fn tilt_update(p: Ptr, a: *const f32, now: u32, angle: *mut f32) -> bool;
    fn det_new(res_frames: i32, occ_peak: f32, muted: u16, view: u8) -> Ptr;
    fn det_free(p: Ptr);
    fn det_reset(p: Ptr, keep_ref: bool);
    fn det_update(
        p: Ptr,
        t: *const f32,
        closed: bool,
        known: bool,
        frac: f32,
        o: *mut ReadingOut,
        bg: *mut f32,
        var: *mut f32,
    );
    fn dw_new() -> Ptr;
    fn dw_free(p: Ptr);
    fn dw_restore(p: Ptr, bg: *const f32, var: *const f32);
    fn dw_frame(
        p: Ptr,
        t: *const f32,
        now: u32,
        closed: bool,
        known: bool,
        still: bool,
        frac: f32,
        o: *mut ReadingOut,
        bg: *mut f32,
        var: *mut f32,
    );
    fn dw_state(p: Ptr, now: u32, relearns: *mut u32, shift: *mut f32) -> *const c_char;
    fn dw_relearn(p: Ptr);
    fn dw_first_close(p: Ptr, now: u32) -> bool;
    fn cpp_nearly_shut(pos: i32, closed: i32, homed: bool) -> bool;
    fn cpp_pixel_c(lo: u8, hi: u8) -> f32;
    fn door_new(auto_open: bool, auto_close: bool, hold_s: u32) -> Ptr;
    fn door_free(p: Ptr);
    fn door_begin(p: Ptr, now: u32, known: bool);
    fn door_open(p: Ptr, now: u32, known: bool, held: bool);
    fn door_close(p: Ptr, now: u32, known: bool) -> bool;
    fn door_calibrate(p: Ptr, now: u32, then_close: bool);
    fn door_press(p: Ptr, now: u32, known: bool, is_open: bool);
    fn door_arm(p: Ptr, now: u32, up: bool);
    fn door_clear_fault(p: Ptr);
    fn door_next(p: Ptr, now: u32, known: bool, open: bool, clear: bool, present: bool) -> i32;
    fn door_ended(p: Ptr, act: i32, how: i32, now: u32, known: bool, moved: bool);
    fn door_state(p: Ptr, o: *mut DoorOut);
}

/// SAFETY: the shim only returns string literals and the live `fault` buffer.
fn text(p: *const c_char) -> &'static str {
    unsafe { CStr::from_ptr(p) }.to_str().unwrap()
}

/// SplitMix64: the same numbers every run.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn chance(&mut self, one_in: u64) -> bool {
        self.below(one_in) == 0
    }
    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }
    fn normal(&mut self) -> f32 {
        (0..12).map(|_| self.range(0.0, 1.0)).sum::<f32>() - 6.0
    }
}

fn same_bits(a: &[f32], b: &[f32], what: &str) {
    for (i, (a, b)) in a.iter().zip(b).enumerate() {
        // 0.0 and -0.0 are the same reading.
        assert!(a.to_bits() == b.to_bits() || (*a == 0.0 && *b == 0.0), "{what}: value {i}: Rust {a:?}, C++ {b:?}");
    }
}

// ---------- motion ----------

#[test]
fn legs() {
    let mut rng = Rng(1);
    let mut seen = BTreeSet::new();
    let mut steps = 0u64;
    for run in 0..6000 {
        let c = LegConfig {
            speed: [250.0, 400.0, 800.0][rng.below(3) as usize],
            limit_ma: rng.range(400.0, 900.0),
            fast_ma: rng.range(700.0, 1200.0),
            push_ok: rng.chance(2),
            ..LegConfig::default()
        };
        let goal = rng.range(50.0, 6000.0) as i32;
        let normal =
            (!rng.chance(3)).then(|| Normal { ma: rng.range(250.0, 420.0), margin_ma: rng.range(60.0, 200.0) });
        let from = |rng: &mut Rng, one_in| if rng.chance(one_in) { rng.range(0.0, goal as f32) } else { f32::MAX };
        let (end, wall, drag, push) = (from(&mut rng, 6), from(&mut rng, 6), from(&mut rng, 3), from(&mut rng, 3));
        let (drag_ma, push_ma, push_len) = (rng.range(0.0, 400.0), rng.range(50.0, 350.0), rng.range(100.0, 3000.0));
        let gain = rng.range(12.0, 23.0);
        let ci = LegIn {
            speed: c.speed,
            accel: c.accel,
            creep: c.creep,
            max_duty: c.max_duty,
            limit_ma: c.limit_ma,
            fast_ma: c.fast_ma,
            push_max_s: c.push_max_s,
            push_slow_s: c.push_slow_s,
            push_ok: c.push_ok,
        };
        let mut rs = LegControl::new(c, goal);
        let cpp = unsafe { leg_new(&ci, goal) };
        let (mut pos, mut v, mut ma) = (0.0f32, 0.0f32, 0.0f32);
        let mut us = rng.next() as u32;
        for _ in 0..20_000 {
            let mut o = LegOut { state: 0, v: [0.0; 7], why: c"".as_ptr() };
            let moved = pos.floor() as i32;
            let n = normal.unwrap_or(Normal { ma: 0.0, margin_ma: 0.0 });
            unsafe { leg_step(cpp, us, moved, ma, n.ma, n.margin_ma, &mut o) };
            let leg = rs.step(us, moved, ma, normal);
            steps += 1;
            let state = match leg {
                Leg::Running => 0,
                Leg::Arrived => 1,
                Leg::End => 2,
                Leg::Blocked(_) => 3,
            };
            assert_eq!((state, leg.why()), (o.state, text(o.why)), "run {run} at {pos}");
            same_bits(
                &[rs.duty, rs.speed, rs.want, rs.smooth_ma, rs.pushed_s, rs.load.top, rs.load.extra],
                &o.v,
                "leg",
            );
            if leg != Leg::Running {
                seen.insert(leg.why());
                break;
            }
            // the motor: speed follows duty with a lag, current is friction plus what it takes to accelerate or push
            let step_us = 1200 + rng.below(5) as u32 * 100;
            us = us.wrapping_add(step_us);
            let dt = step_us as f32 / 1e6;
            let cut = pos >= end;
            let load = if pos >= drag { drag_ma } else { 0.0 }
                + if pos >= push && pos < push + push_len { push_ma } else { 0.0 };
            let vt = if cut { 0.0 } else { ((rs.duty - 10.5).max(0.0) * gain - load * 1.5).max(0.0) };
            v += (vt - v) * dt / if cut { 0.01 } else { 0.05 };
            if pos >= wall {
                v = 0.0;
            }
            pos += v * dt;
            ma = if cut { 0.0 } else { (220.0 + load + (rs.duty - 10.5 - v / 17.5) * 12.0).max(0.0) };
            ma *= rng.range(0.4, 1.6);
        }
        unsafe { leg_free(cpp) };
    }
    println!("{steps} steps; ended by: {seen:?}");
    assert_eq!(seen.len(), 8, "not every way for a leg to end was reached");
}

// ---------- tilt ----------

#[test]
fn tilt() {
    let mut rng = Rng(2);
    let mut flips = 0;
    for run in 0..200 {
        let reference = if run % 10 == 0 { [0.0; 3] } else { [-1020.0, rng.range(-300.0, 300.0), -46.0] };
        let cpp = unsafe { tilt_new(reference.as_ptr()) };
        let mut rs = ArmTilt::default();
        rs.reference = (run % 10 != 0).then_some(reference);
        let (mut now, mut a, mut was) = (rng.next() as u32, reference, false);
        for _ in 0..5000 {
            if rng.chance(40) {
                let turn = rng.range(0.0, 1.6);
                a = [-1000.0 * turn.cos(), 1000.0 * turn.sin(), rng.range(-100.0, 100.0)];
                if rng.chance(10) {
                    a = a.map(|x| x * 0.3); // shaken
                }
            }
            let g = a.map(|x| x + 20.0 * rng.normal());
            let mut angle = 0.0;
            let up = unsafe { tilt_update(cpp, g.as_ptr(), now, &mut angle) };
            rs.update(g, now);
            assert_eq!(rs.up, up, "run {run}");
            // The one place that isn't bit for bit: acosf comes from a different maths library.
            assert!((rs.angle - angle).abs() < 1e-4, "angle: Rust {}, C++ {angle}", rs.angle);
            flips += (up != was) as u32;
            was = up;
            now = now.wrapping_add(100);
        }
        unsafe { tilt_free(cpp) };
    }
    assert!(flips > 1000, "only {flips} changes");
}

// ---------- detector and doorway ----------

fn same_reading(r: &Reading, o: &ReadingOut, what: &str) {
    assert_eq!(
        (r.present, r.occupied, i32::from(r.warm), r.peak_i.map_or(-1, i32::from), r.residue),
        (o.present, o.occupied, o.warm, o.peak_i, o.residue),
        "{what}"
    );
    same_bits(&[r.score, r.occ_score, r.peak, r.max_delta], &o.v, what);
    same_bits(&r.heat, &o.heat, what);
}

struct Pair {
    rs: Detector,
    cpp: Ptr,
}
impl Pair {
    fn new(res_frames: u16, occ_peak: f32, muted: u16, view: u8) -> Self {
        let p = Params { res_frames, occ_peak, occ_peak_off: 0.75 * occ_peak, muted, view, ..Params::default() };
        Self { rs: Detector::new(p), cpp: unsafe { det_new(res_frames.into(), occ_peak, muted, view) } }
    }
    fn reset(&mut self) {
        self.rs.reset(false);
        unsafe { det_reset(self.cpp, false) };
    }
    fn update(&mut self, t: &Pixels, closed: bool, known: bool, frac: Option<f32>, what: &str) -> Reading {
        let (mut o, mut bg, mut var) = (ReadingOut::default(), [0.0; 64], [0.0; 64]);
        unsafe {
            det_update(
                self.cpp,
                t.as_ptr(),
                closed,
                known,
                frac.unwrap_or(-1.0),
                &mut o,
                bg.as_mut_ptr(),
                var.as_mut_ptr(),
            )
        };
        let panel = if known { Panel::Known { closed, open_frac: frac } } else { Panel::Unknown };
        let r = self.rs.update(t, panel);
        same_reading(&r, &o, what);
        same_bits(&self.rs.background(), &bg, what);
        same_bits(&self.rs.noise(), &var, what);
        assert_eq!((self.rs.snapshot().is_some(), self.rs.dogs), (o.has_ref, o.dogs), "{what}");
        r
    }
}
impl Drop for Pair {
    fn drop(&mut self) {
        unsafe { det_free(self.cpp) }
    }
}

/// The camera-labelled recordings the detector was tuned on.
#[test]
fn recordings() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../brain/test/data");
    let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
    files.retain(|p| p.extension().is_some_and(|e| e == "gz"));
    files.sort();
    assert_eq!(files.len(), 21);
    let (mut frames, mut occupied, mut present, mut residue) = (0, 0, 0, 0);
    for path in files {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let mut pairs = [
            Pair::new(900, 0.6, 0, 0),
            Pair::new(0, 0.6, 0, 0),
            Pair::new(900, 0.4, 0, 0),
            Pair::new(900, 0.6, 1 << 9 | 1 << 4, 0),
            Pair::new(900, 0.6, 1 << 9, 1),
            Pair::new(900, 0.6, 1 << 6, 2),
        ];
        let (mut closed, mut known, mut last) = (false, false, None::<i64>);
        for line in BufReader::new(flate2::read::GzDecoder::new(File::open(&path).unwrap())).lines() {
            let line = line.unwrap();
            if let Some((_, door)) = line.split_once(" # door: ") {
                if let Some((_, to)) = door.split_once("-> ") {
                    closed = to.starts_with("closed");
                    known = closed || ["open", "closing", "reversing"].iter().any(|s| to.starts_with(s));
                }
                continue;
            }
            let Some((_, f)) = line.split_once(" # F ") else { continue };
            let mut n = f.split_whitespace().map_while(|s| s.parse::<i64>().ok());
            let Some(ms) = n.next() else { continue };
            let raw: Vec<f32> = n.take(64).map(|v| v as f32 / 4.0).collect();
            let Ok(t) = Pixels::try_from(raw) else { continue };
            if last.is_some_and(|l| ms <= l || ms - l > 5000) {
                pairs.iter_mut().for_each(Pair::reset); // a gap
            }
            last = Some(ms);
            for (i, p) in pairs.iter_mut().enumerate() {
                let r = p.update(&t, closed, known, None, &format!("{name} at {ms} ms, settings {i}"));
                if i == 0 {
                    frames += 1;
                    occupied += r.occupied as u32;
                    present += r.present as u32;
                    residue += (r.residue != 0) as u32;
                }
            }
        }
    }
    println!("{frames} recorded frames: occupied {occupied}, a dog wants out {present}, residue {residue}");
    assert!(frames > 30_000 && occupied > 5000 && present > 1000 && residue > 100);
}

/// A cold morning on a real door: a view that changed for good, the doorway learned again with the door open, and the
/// panel coming back into view (`firmware/control/test/door_test.cpp`, `morning`).
#[test]
fn cold_morning() {
    let (frames, occupied) = recorded_morning("warm-view.txt.gz", Some(767_000));
    assert!(frames > 13_000 && occupied > 1000);
}

/// The door opened again while it still warmed back from the last close (`door_test.cpp`, `reopened`).
#[test]
fn reopened() {
    let (frames, occupied) = recorded_morning("reopened.txt.gz", None);
    assert!(frames > 12_000 && occupied > 1000);
}

/// How many frames, and how many of them occupied. relearn_ms: when the owner had the doorway learned again.
fn recorded_morning(file: &str, relearn_ms: Option<u32>) -> (u32, u32) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../control/test/data").join(file);
    let (cpp, mut rs) = (unsafe { dw_new() }, Doorway::default());
    let (mut frames, mut occupied, mut learned) = (0, 0, false);
    for line in BufReader::new(flate2::read::GzDecoder::new(File::open(path).unwrap())).lines() {
        let line = line.unwrap();
        let mut n = line.split_whitespace();
        let (ms, phase) = (n.next().unwrap().parse::<u32>().unwrap(), n.next().unwrap());
        let frac = (n.next().unwrap().parse::<f32>().unwrap() / -5366.0).clamp(0.0, 1.0);
        let t: Vec<f32> = n.map(|v| v.parse::<f32>().unwrap() / 4.0 - 16.0).collect();
        let t = Pixels::try_from(t).unwrap();
        if !learned && relearn_ms.is_some_and(|at| ms >= at) {
            learned = true;
            rs.relearn();
            unsafe { dw_relearn(cpp) };
        }
        let (closed, still) = (phase == "C", phase == "C" || phase == "O");
        let (mut o, mut bg, mut var) = (ReadingOut::default(), [0.0; 64], [0.0; 64]);
        unsafe { dw_frame(cpp, t.as_ptr(), ms, closed, true, still, frac, &mut o, bg.as_mut_ptr(), var.as_mut_ptr()) };
        rs.frame(&t, ms, Panel::Known { closed, open_frac: Some(frac) }, still);
        let what = format!("at {ms} ms");
        same_reading(&rs.last, &o, &what);
        if rs.det.ready() {
            same_bits(&rs.det.background(), &bg, &what);
            same_bits(&rs.det.noise(), &var, &what);
        }
        assert_eq!(rs.det.snapshot().is_some(), o.has_ref, "{what}");
        frames += 1;
        occupied += rs.last.occupied as u32;
    }
    unsafe { dw_free(cpp) };
    println!("{frames} frames, occupied {occupied}");
    (frames, occupied)
}

/// First closes after a cold start (`firmware/control/test/door_test.cpp`, `cold_start`), empty and with a dog.
#[test]
fn cold_start() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../control/test/data/cold-start.txt.gz");
    for dog in [0.0, 1.5] {
        let (mut cpp, mut rs) = (unsafe { dw_new() }, Doorway::default());
        let (mut firsts, mut present) = (0, 0);
        for line in BufReader::new(flate2::read::GzDecoder::new(File::open(&path).unwrap())).lines() {
            let line = line.unwrap();
            if line.starts_with('#') {
                unsafe { dw_free(cpp) };
                (cpp, rs) = (unsafe { dw_new() }, Doorway::default());
                continue;
            }
            let mut n = line.split_whitespace();
            let (ms, phase) = (100_000 + n.next().unwrap().parse::<u32>().unwrap(), n.next().unwrap());
            let p: f32 = n.next().unwrap().parse().unwrap();
            let t: Vec<f32> = n.map(|v| v.parse::<f32>().unwrap() / 4.0 - 16.0).collect();
            let mut t = Pixels::try_from(t).unwrap();
            if phase != "O" && p > -7000.0 {
                [33, 34, 41, 42].iter().for_each(|i| t[*i] += dog);
            }
            let (closed, still) = (phase == "C", phase != "c");
            let frac = (p / -5366.0).clamp(0.0, 1.0);
            // The first frame starts the warm-up, 95 s before.
            for ms in rs.warming().then_some(ms - 95_000).into_iter().chain([ms]) {
                let (mut o, mut bg, mut var) = (ReadingOut::default(), [0.0; 64], [0.0; 64]);
                unsafe {
                    dw_frame(cpp, t.as_ptr(), ms, closed, true, still, frac, &mut o, bg.as_mut_ptr(), var.as_mut_ptr())
                };
                rs.frame(&t, ms, Panel::Known { closed, open_frac: Some(frac) }, still);
                let what = format!("dog {dog}, at {ms} ms");
                same_reading(&rs.last, &o, &what);
                if rs.det.ready() {
                    same_bits(&rs.det.background(), &bg, &what);
                }
                assert_eq!(rs.first_close(ms), unsafe { dw_first_close(cpp, ms) }, "{what}");
                firsts += rs.first_close(ms) as u32;
                present += rs.last.present as u32;
            }
        }
        unsafe { dw_free(cpp) };
        println!("dog {dog}: first close in {firsts} frames, present in {present}");
        assert!(firsts > 600 && (present > 0) == (dog > 0.0));
    }
}

#[test]
fn last_5_cm() {
    for pos in 0..8000 {
        for closed in [0, 1510, 5366] {
            for homed in [false, true] {
                let rs = nearly_shut(homed.then_some(pos), (closed > 0).then_some(closed));
                assert_eq!(rs, unsafe { cpp_nearly_shut(pos, closed, homed) }, "{pos} {closed} {homed}");
            }
        }
    }
}

/// Made-up scenes: dogs, drift, the panel cooling the view, a frozen sensor, restarts, the clock wrapping.
#[test]
fn scenes() {
    let mut rng = Rng(3);
    let mut seen = BTreeSet::new();
    let (mut relearned, mut frames, mut covered) = (0, 0u64, 0);
    for run in 0..60 {
        let mut cpp = unsafe { dw_new() };
        let mut rs = Doorway::default();
        let mut now = if run % 2 == 0 { 0u32.wrapping_sub(60_000 + rng.below(200_000) as u32) } else { 1000 };
        let base = rng.range(5.0, 28.0);
        let (mut drift, mut drift_step, mut frac, mut toward) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        let (mut dog, mut dog_at, mut frozen, mut known) = (0.0f32, 0usize, 0, true);
        let mut t = [0.0; 64];
        for _ in 0..8000 {
            match rng.below(1200) {
                0..4 => (dog, dog_at) = (rng.range(0.4, 3.0), rng.below(54) as usize),
                4..10 => dog = 0.0,
                10..14 => toward = 1.0 - toward.round(),
                14 => drift_step = 0.004,
                15..18 => drift_step = 0.0,
                18 => frozen = 30,
                19..21 => known = !known,
                22 => {
                    rs.relearn();
                    unsafe { dw_relearn(cpp) };
                }
                21 => {
                    let (bg, var) = (rs.det.background(), rs.det.noise());
                    if rs.det.ready() {
                        // a restart, with the background kept
                        unsafe { dw_free(cpp) };
                        cpp = unsafe { dw_new() };
                        unsafe { dw_restore(cpp, bg.as_ptr(), var.as_ptr()) };
                        rs = Doorway::default();
                        rs.restore(&bg, &var);
                        drift += rng.range(-2.5, 2.5);
                    }
                }
                _ => {}
            }
            drift += drift_step;
            frac += (toward - frac).clamp(-0.015, 0.015);
            if frozen > 0 {
                frozen -= 1;
            } else {
                for (i, t) in t.iter_mut().enumerate() {
                    let cold = if i % 8 == 3 { -2.0 * frac } else { -0.7 * frac };
                    let d = if [0, 1, 8, 9].map(|o| dog_at + o).contains(&i) { dog } else { 0.0 };
                    *t = ((base + drift + cold + d + 0.26 * rng.normal()) * 4.0).round() / 4.0;
                }
            }
            let (closed, still) = (frac == 0.0, frac == toward);
            let open_frac = (run % 3 != 0).then_some(frac);
            let (mut o, mut bg, mut var) = (ReadingOut::default(), [0.0; 64], [0.0; 64]);
            unsafe {
                dw_frame(
                    cpp,
                    t.as_ptr(),
                    now,
                    closed && known,
                    known,
                    still,
                    open_frac.unwrap_or(-1.0),
                    &mut o,
                    bg.as_mut_ptr(),
                    var.as_mut_ptr(),
                )
            };
            rs.frame(&t, now, if known { Panel::Known { closed, open_frac } } else { Panel::Unknown }, still);
            let what = format!("run {run}, frame {frames}");
            same_reading(&rs.last, &o, &what);
            if rs.det.ready() {
                same_bits(&rs.det.background(), &bg, &what);
                same_bits(&rs.det.noise(), &var, &what);
            }
            covered += (known && !closed && frac < 0.6 && open_frac.is_some() && rs.det.snapshot().is_some()) as u32;
            for later in [0, 499, 500] {
                let (mut n, mut shift) = (0, 0.0);
                let at = now.wrapping_add(later);
                let state = text(unsafe { dw_state(cpp, at, &mut n, &mut shift) });
                assert_eq!((rs.state(at).text(), rs.relearns), (state, n), "{what}");
                same_bits(&[rs.restored.unwrap_or_default().shift], &[shift], &what);
                seen.insert(state);
            }
            frames += 1;
            now = now.wrapping_add(100);
        }
        relearned += rs.relearns;
        unsafe { dw_free(cpp) };
    }
    println!("{frames} frames, {relearned} relearns for drift, {covered} near closed; {seen:?}");
    assert_eq!(seen.len(), 5);
    assert!(relearned > 0 && covered > 100);
}

#[test]
fn every_raw_pixel() {
    for v in 0..=u16::MAX {
        let [lo, hi] = v.to_le_bytes();
        assert_eq!(pixel_c(lo, hi), unsafe { cpp_pixel_c(lo, hi) }, "{v:#06x}");
    }
}

// ---------- decisions ----------

/// Millions of random button presses, dogs, commands, arm movements and move endings.
#[test]
fn decisions() {
    const ACTS: [Act; 5] = [Act::Home, Act::Open, Act::Close, Act::Calibrate, Act::Stow];
    let mut rng = Rng(4);
    let (mut acts, mut notes, mut faults) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
    let mut moves = 0u64;
    for run in 0..3000 {
        let (auto_open, auto_close, hold_s) = (!rng.chance(4), !rng.chance(6), rng.below(40) as u32);
        let cpp = unsafe { door_new(auto_open, auto_close, hold_s) };
        let mut rs = DoorLogic::default();
        (rs.auto_open, rs.auto_close, rs.hold_s) = (auto_open, auto_close, hold_s);
        let trouble = 1 + rng.below(12); // how often a move ends badly in this run
        let busy = 100 + rng.below(3000);
        let mut d =
            DoorIn { now: rng.next() as u32, known: rng.chance(2), open: rng.chance(2), clear: true, present: false };
        rs.begin(d.now, d.known);
        unsafe { door_begin(cpp, d.now, d.known) };
        for step in 0..4000 {
            d.now =
                d.now.wrapping_add(if rng.chance(100) { rng.below(400_000) as u32 } else { rng.below(1500) as u32 });
            match rng.below(busy) {
                0..20 => (d.present, d.clear) = (true, false),
                20..60 => (d.present, d.clear) = (false, true),
                60..66 => d.clear = !d.clear,
                66..76 => {
                    rs.press(d.now, d.known, d.open);
                    unsafe { door_press(cpp, d.now, d.known, d.open) };
                }
                76..81 => {
                    let held = rng.chance(2);
                    rs.open(d.now, d.known, held);
                    unsafe { door_open(cpp, d.now, d.known, held) };
                }
                81..91 => assert_eq!(rs.close(d.now, d.known), unsafe { door_close(cpp, d.now, d.known) }),
                91 => {
                    let then_close = rng.chance(2);
                    rs.calibrate(d.now, then_close);
                    unsafe { door_calibrate(cpp, d.now, then_close) };
                }
                92..95 => {
                    let up = rng.chance(2);
                    rs.arm(d.now, up);
                    unsafe { door_arm(cpp, d.now, up) };
                }
                95 => {
                    rs.clear_fault();
                    unsafe { door_clear_fault(cpp) };
                }
                96 => d.known = false,
                _ => {}
            }
            let mut check = |rs: &DoorLogic, what: &str| {
                let mut o = DoorOut {
                    hold: false,
                    stowed: false,
                    arm_up: false,
                    waiting: false,
                    waiting_to_close: false,
                    fault: c"".as_ptr(),
                    note: c"".as_ptr(),
                };
                unsafe { door_state(cpp, &mut o) };
                let fault = rs.fault.map_or("", |f| f.text());
                assert_eq!(
                    (rs.hold, rs.stowed, rs.arm_up, rs.waiting(), rs.waiting_to_close(), fault, rs.note),
                    (o.hold, o.stowed, o.arm_up, o.waiting, o.waiting_to_close, text(o.fault), text(o.note)),
                    "run {run} step {step}, {what}"
                );
                notes.insert(rs.note);
                faults.insert(fault);
            };
            check(&rs, "after an event");
            let act = rs.next(&d);
            let cpp_act = unsafe { door_next(cpp, d.now, d.known, d.open, d.clear, d.present) };
            assert_eq!(
                act.map_or(0, |a| 1 + ACTS.iter().position(|b| *b == a).unwrap() as i32),
                cpp_act,
                "run {run} step {step}"
            );
            check(&rs, "after next");
            let Some(act) = act else { continue };
            moves += 1;
            let how = if rng.chance(trouble) { 1 + rng.below(5) as i32 } else { 0 };
            let moved = how != 2 || !rng.chance(3);
            let ended =
                [Ended::Done, Ended::User, Ended::Doorway { moved }, Ended::Blocked, Ended::Failed, Ended::Replaced]
                    [how as usize];
            d.now = d.now.wrapping_add(if moved { 5000 } else { 10 });
            match act {
                Act::Close if moved => d.open = false,
                Act::Close => {}
                _ if how == 0 => (d.known, d.open) = (true, true),
                _ => {}
            }
            if how == 4 && rng.chance(2) {
                d.known = false;
            }
            rs.ended(act, ended, d.now, d.known);
            unsafe { door_ended(cpp, cpp_act, how, d.now, d.known, moved) };
            check(&rs, "after a move");
            acts.insert((cpp_act, how));
        }
        unsafe { door_free(cpp) };
    }
    println!("{moves} moves, {} of 30 ways for a move to end, {} notes, faults {faults:?}", acts.len(), notes.len());
    assert_eq!(acts.len(), 30);
    assert_eq!(faults.len(), 5); // four, and none
    let all = include_str!("../../logic/src/door.rs");
    let (rules, _proofs) = all.split_once("#[cfg(kani)]").unwrap();
    let missed: Vec<_> = rules
        .split('"')
        .skip(1)
        .step_by(2)
        .filter(|s| s.contains(' '))
        .filter(|s| !notes.contains(s) && !faults.contains(s))
        .collect();
    assert!(missed.is_empty(), "never said: {missed:?}");
}
