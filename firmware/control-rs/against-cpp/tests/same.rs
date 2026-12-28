//! Both doors see dogs the same way: the ESP32 Add-on's detector (C++, `firmware/brain/src/presence2.h`) and the Board
//! swap's (Rust) get the same inputs, and every output must be the same, bit for bit.

use std::{
    ffi::c_void,
    fs::File,
    io::{BufRead, BufReader},
    path::Path,
};

use against_cpp as _; // links the C++
use door_logic::{
    Pixels,
    detector::{Detector, Panel, Params, Reading, pixel_c},
};

type Ptr = *mut c_void;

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
unsafe extern "C" {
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
    fn cpp_pixel_c(lo: u8, hi: u8) -> f32;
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

/// Made-up scenes: dogs, drift, the panel cooling the view, a place that isn't known, all settings.
#[test]
fn scenes() {
    let mut rng = Rng(3);
    let (mut occupied, mut present, mut residue, mut covered) = (0, 0, 0, 0);
    for run in 0..60 {
        let muted = if run % 4 == 0 { rng.below(1 << 16) as u16 } else { 0 };
        let mut pair = Pair::new([0, 900][run % 2], rng.range(0.4, 0.6), muted, (run % 3) as u8);
        let base = rng.range(5.0, 28.0);
        let (mut drift, mut drift_step, mut frac, mut toward) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        let (mut dog, mut dog_at, mut known) = (0.0f32, 0usize, true);
        for frame in 0..8000 {
            match rng.below(1200) {
                0..4 => (dog, dog_at) = (rng.range(0.4, 3.0), rng.below(54) as usize),
                4..10 => dog = 0.0,
                10..14 => toward = 1.0 - toward.round(),
                14 => drift_step = 0.004,
                15..19 => drift_step = 0.0,
                19..21 => known = !known,
                22 => pair.reset(),
                _ => {}
            }
            drift += drift_step;
            frac += (toward - frac).clamp(-0.015, 0.015);
            let t = core::array::from_fn(|i| {
                let cold = if i % 8 == 3 { -2.0 * frac } else { -0.7 * frac };
                let d = if [0, 1, 8, 9].map(|o| dog_at + o).contains(&i) { dog } else { 0.0 };
                ((base + drift + cold + d + 0.26 * rng.normal()) * 4.0).round() / 4.0
            });
            let closed = known && frac == 0.0;
            let place = (run % 5 != 0).then_some(frac);
            let r = pair.update(&t, closed, known, place, &format!("run {run}, frame {frame}"));
            occupied += r.occupied as u32;
            present += r.present as u32;
            residue += (r.residue != 0) as u32;
            covered += (known && !closed && frac < 0.6 && place.is_some() && pair.rs.snapshot().is_some()) as u32;
        }
    }
    println!("occupied {occupied}, a dog wants out {present}, residue {residue}, near closed {covered}");
    // A match on a path never taken proves nothing.
    assert!(occupied > 1000 && present > 1000 && residue > 100 && covered > 100);
}

#[test]
fn every_raw_pixel() {
    for v in 0..=u16::MAX {
        let [lo, hi] = v.to_le_bytes();
        assert_eq!(pixel_c(lo, hi), unsafe { cpp_pixel_c(lo, hi) }, "{v:#06x}");
    }
}
