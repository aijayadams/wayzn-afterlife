//! Grid-EYE (AMG88xx, 8x8, 10 Hz, 0.25 C/LSB) doorway detector. The Add-on's is `firmware/brain/src/presence2.h`.
//!
//! `present` drives auto-open; `occupied` is the safety level (never close, reverse a close). The findings and the
//! numbers behind every threshold are in `docs/DETECTION.md` and in `presence2.h`; the steps below carry its numbers.
//!
//! Only warming counts. A false `occupied` only delays a close; a missed one can hit a dog, so the occupied thresholds
//! have a hard floor (`OCC_PEAK_MAX`) that settings cannot exceed.

use libm::sqrtf;

use crate::Pixels;

/// The least sensitive the occupied level may be made by settings: the defaults.
pub const OCC_PEAK_MAX: f32 = 0.6;
pub const OCC_SCORE_MAX: f32 = 0.4;

/// Frames that make up the first background.
const WARMUP_FRAMES: u16 = 20;

#[derive(Clone, Debug)]
pub struct Params {
    /// Per-pixel smoothing of the rise (10 Hz: ~0.5 s time constant).
    pub a_s: f32,
    /// Per-pixel floor, in C of a reference pixel (~4 sigma after smoothing).
    pub k: f32,
    // presence (auto-open): summed weighted excess over k
    pub on_score: f32,
    pub off_score: f32,
    pub on_frames: u16,
    pub off_frames: u16,
    // occupied (safety): any one pixel clearly warm, or a little warmth spread over several
    pub occ_peak: f32,
    pub occ_score: f32,
    pub occ_peak_off: f32,
    pub occ_score_off: f32,
    /// Quiet frames before the doorway is called clear.
    pub occ_off_frames: u16,
    // background
    /// ~50 s while clear (or for cold pixels while occupied).
    pub alpha: f32,
    /// ~8 min for warm pixels while occupied.
    pub alpha_present: f32,
    /// The background may sit at most this far above the smoothed scene.
    pub cool_clamp: f32,
    /// After a close: background back toward the pre-open one, per frame.
    pub recover: f32,
    pub recover_frames: u16,
    /// No snapshot (power cut while open): the background follows warming at most this much per frame.
    pub noref_rate: f32,
    /// Reference pixel noise (C); pixels are normalised to it.
    pub noise_ref: f32,
    /// \[7\] Open fraction below which the closed scene is expected.
    pub near_closed: f32,
    /// The most it may cover per pixel in one close (C).
    pub near_cap: f32,
    /// \[8\] The panel's first arrival after a cold start: warming followed by at most this per frame.
    pub follow_rate: f32,
    /// ... not on a pixel this far above the background: that is a dog.
    pub follow_max: f32,
    /// ... and at most this much per pixel in one close (C).
    pub follow_cap: f32,
    /// Noise learning rate (frame-difference variance), while clear.
    pub var_rate: f32,
    // [6] residue release
    /// A warm pixel still for this many frames is residue, not a dog. 0 = off.
    pub res_frames: u16,
    /// The 5 s trend this far above the 50 s trend counts as re-warming.
    pub res_rewarm: f32,
    /// The fast value this far above the 5 s trend counts as re-warming at once.
    pub res_step: f32,
    /// A pixel whose fast value ever reached this is never residue.
    pub res_max: f32,
    /// ... nor one whose 5 s trend ever reached this.
    pub res_max_trend: f32,
    /// Still for this many frames: residue whatever its peak (3-4 min after it came). 0 = off.
    pub res_long: u16,
    pub a_slow: f32,
    pub a_slower: f32,
    /// Presence weights, 0..1.
    pub w: Pixels,
    /// Occupied weights, 0..1.
    pub wo: Pixels,
    /// \[5\] Bit c = cell c counts for nothing: it neither opens the door nor holds it open.
    pub muted: u16,
    /// What the cells cover ([`cell_of`]). The rest of the view counts for nothing either.
    pub view: u8,
}

impl Default for Params {
    fn default() -> Self {
        Self {
            a_s: 0.2,
            k: 0.35,
            on_score: 1.0,
            off_score: 0.5,
            on_frames: 2,
            off_frames: 20,
            occ_peak: OCC_PEAK_MAX,
            occ_score: OCC_SCORE_MAX,
            occ_peak_off: 0.45,
            occ_score_off: 0.25,
            occ_off_frames: 30,
            alpha: 0.002,
            alpha_present: 0.0002,
            cool_clamp: 0.3,
            recover: 0.01,
            recover_frames: 1800,
            noref_rate: 0.002,
            noise_ref: 0.26,
            near_closed: 0.6,
            near_cap: 0.4,
            follow_rate: 0.015,
            follow_max: 0.5,
            follow_cap: 1.3,
            var_rate: 0.0005,
            res_frames: 900,
            res_rewarm: 0.15,
            res_step: 0.4,
            res_max: 1.1,
            res_max_trend: 0.75,
            res_long: 1200,
            a_slow: 0.02,
            a_slower: 0.002,
            w: [1.0; 64],
            wo: [1.0; 64],
            muted: 0,
            view: 0,
        }
    }
}

impl Params {
    /// Sensitivity 1 (least) .. 5 (most), for presence only. The occupied level is a safety function and is not scaled.
    pub fn set_sensitivity(&mut self, level: u8) {
        let f = [2.0, 1.4, 1.0, 0.8, 0.65][level.clamp(1, 5) as usize - 1];
        self.on_score = 1.0 * f;
        self.off_score = 0.5 * f;
    }
}

/// The view as the owner sees and mutes it: 4 x 4 cells of 2 x 2 pixels, numbered like the pixels, row by row.
pub const CELLS: usize = 16;
/// What the cells can cover, see [`cell_of`].
pub const VIEWS: u8 = 3;
/// The cell a pixel is in, of 4 x 4 numbered row by row like the pixels. `None` = in none. View 0: the whole view, 2 x 2
/// pixels a cell. Views 1 and 2: pixel columns 0-3 or 4-7 only, 1 wide and 2 high, for a sensor half of whose view the door
/// fills.
pub fn cell_of(pixel: usize, view: u8) -> Option<usize> {
    let (row, col) = (pixel / 16 * 4, pixel % 8);
    match view {
        0 => Some(row + col / 2),
        v => (col / 4 + 1 == usize::from(v)).then_some(row + col % 4),
    }
}

/// What `GET /api/status` says about the cells.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Cells {
    /// `None` = the sensor isn't reading, or hasn't learned the doorway yet.
    pub heat: Option<[f32; CELLS]>,
    pub dogs: [u16; CELLS],
}

/// What is known about the panel when a frame is judged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Panel {
    Unknown,
    /// `open_frac`: 0 closed, 1 at the open position; `None` if only open or closed is known.
    Known {
        closed: bool,
        open_frac: Option<f32>,
    },
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reading {
    pub present: bool,
    pub occupied: bool,
    /// Pixels above `k` (diagnostics).
    pub warm: u8,
    /// Warm pixels released as residue this frame: bit i = pixel i (diagnostics).
    pub residue: u64,
    pub score: f32,
    pub occ_score: f32,
    /// The largest weighted normalised rise, and its pixel.
    pub peak: f32,
    pub peak_i: Option<u8>,
    /// The largest raw rise this frame.
    pub max_delta: f32,
    /// The largest normalised rise in each cell, without residue; also of muted cells.
    pub heat: [f32; CELLS],
}

/// What the detector keeps about one pixel.
#[derive(Clone, Copy, Debug, Default)]
struct Pixel {
    bg: f32,
    var: f32,
    prev: f32,
    /// The rise over the background: smoothed over ~0.5 s, 5 s and 50 s.
    s: f32,
    s2: f32,
    s3: f32,
    /// \[7\] How much has been covered in this close.
    cover: f32,
    /// \[6\] Since it became warm on the 5 s trend.
    warmth: Option<Warmth>,
}

#[derive(Clone, Copy, Debug)]
struct Warmth {
    /// Highest fast value and highest 5 s trend, both normalised.
    hi: f32,
    hi_trend: f32,
    /// Frames without re-warming.
    still: u16,
}

impl Pixel {
    /// Moves the background. The trends move with it: they are trends of t - bg.
    fn shift_bg(&mut self, step: f32) {
        self.bg += step;
        self.s -= step;
        self.s2 -= step;
        self.s3 -= step;
    }

    /// \[6\] Still-warmth bookkeeping, on the 5 s trend; true = residue. sn: the fast value, f: this pixel's noise.
    fn residue(&mut self, p: &Params, sn: f32, f: f32) -> bool {
        let s2n = self.s2 / f;
        let Some(w) = &mut self.warmth else {
            if s2n > p.k {
                self.warmth = Some(Warmth { hi: sn, hi_trend: s2n, still: 0 }); // newly warm: a dog
            }
            return false;
        };
        if s2n < 0.5 * p.k {
            self.warmth = None; // cold again: forget
            return false;
        }
        w.hi = w.hi.max(sn);
        w.hi_trend = w.hi_trend.max(s2n);
        let rewarmed = s2n > self.s3 / f + p.res_rewarm || sn > s2n + p.res_step;
        w.still = if rewarmed { 0 } else { w.still.saturating_add(1) };
        (w.still >= p.res_frames && w.hi < p.res_max && w.hi_trend < p.res_max_trend)
            || (p.res_long > 0 && w.still >= p.res_long)
    }
}

/// After a close, the background catches up with the scene warming back.
#[derive(Clone, Copy, Debug, PartialEq)]
enum CatchUp {
    /// Toward the closed-door snapshot, never above it.
    Snapshot,
    /// There is none, or a cold one: follow slow warming only (a dog is a ~1 C step, the scene warms ~0.015 C/s).
    Slowly,
}

#[derive(Clone, Debug)]
pub struct Detector {
    pub p: Params,
    /// \[8\] The panel moves in its first close since a cold start: it warms its pixels slowly, a dog at once.
    pub follow: bool,
    /// How often each cell was warm when presence began. Kept over `reset`.
    pub dogs: [u16; CELLS],
    /// The view they are of: another one starts them anew.
    dogs_view: u8,
    px: [Pixel; 64],
    /// The background when the door last started to open.
    snapshot: Option<Pixels>,
    /// It was taken while the scene still warmed back from the close before.
    cold_snapshot: bool,
    learned: u16,
    have_prev: bool,
    /// The last known door state; `None` until the first one.
    was_closed: Option<bool>,
    /// Frames left of each way of catching up. Both can run.
    recover_left: u16,
    noref_left: u16,
    present: bool,
    occupied: bool,
    on_run: u16,
    off_run: u16,
    occ_clear: u16,
}

impl Default for Detector {
    fn default() -> Self {
        Self::new(Params::default())
    }
}

impl Detector {
    pub fn new(p: Params) -> Self {
        let var = p.noise_ref * p.noise_ref;
        Self {
            p,
            follow: false,
            dogs: [0; CELLS],
            dogs_view: 0,
            px: [Pixel { var, ..Pixel::default() }; 64],
            snapshot: None,
            cold_snapshot: false,
            learned: 0,
            have_prev: false,
            was_closed: None,
            recover_left: 0,
            noref_left: 0,
            present: false,
            occupied: false,
            on_run: 0,
            off_run: 0,
            occ_clear: 0,
        }
    }

    /// Forgets everything but the parameters. keep_snapshot: what the closed door looks like stays (learning the empty
    /// doorway again with the door open).
    pub fn reset(&mut self, keep_snapshot: bool) {
        let snapshot = self.snapshot.filter(|_| keep_snapshot);
        let cold_snapshot = self.cold_snapshot && snapshot.is_some();
        *self =
            Self { snapshot, cold_snapshot, dogs: self.dogs, dogs_view: self.dogs_view, ..Self::new(self.p.clone()) };
    }

    /// Whether the background has been learned.
    pub fn ready(&self) -> bool {
        self.learned >= WARMUP_FRAMES
    }

    pub fn background(&self) -> Pixels {
        self.px.map(|p| p.bg)
    }

    /// The learned noise of each pixel, as a variance.
    pub fn noise(&self) -> Pixels {
        self.px.map(|p| p.var)
    }

    /// Background and noise from before a restart, instead of learning the first frames (which would take a dog in
    /// the doorway as background).
    pub fn load_background(&mut self, bg: &Pixels, noise: &Pixels) {
        for (i, p) in self.px.iter_mut().enumerate() {
            p.bg = bg[i];
            p.var = noise[i];
        }
        self.learned = WARMUP_FRAMES;
    }

    /// Adds `by` to the whole background.
    pub fn shift_background(&mut self, by: f32) {
        for p in &mut self.px {
            p.bg += by;
        }
    }

    /// The closed-door snapshot, so a caller can keep it over a restart.
    pub fn snapshot(&self) -> Option<&Pixels> {
        self.snapshot.as_ref()
    }

    pub fn load_snapshot(&mut self, s: &Pixels) {
        self.snapshot = Some(*s);
    }

    /// One frame. Door transitions count only between known states, so a snapshot is never taken of an open door.
    pub fn update(&mut self, t: &Pixels, panel: Panel) -> Reading {
        let mut r = Reading::default();
        if !self.ready() {
            for (p, &t) in self.px.iter_mut().zip(t) {
                p.bg = if self.learned == 0 { t } else { p.bg + (t - p.bg) / (self.learned + 1) as f32 };
            }
            self.learned += 1;
            return r;
        }
        self.cover_returning_panel(t, panel);

        // [1]+[2] smoothed, normalised rise per pixel
        let p = &self.p;
        let mut dog = [false; 64]; // warm, and not residue
        for (i, px) in self.px.iter_mut().enumerate() {
            let d = t[i] - px.bg;
            r.max_delta = r.max_delta.max(d);
            px.s += p.a_s * (d - px.s);
            px.s2 += p.a_slow * (d - px.s2);
            px.s3 += p.a_slower * (d - px.s3);
            let f = (sqrtf(px.var) / p.noise_ref).clamp(0.8, 2.0);
            let sn = px.s / f;
            let warm = sn > p.k;
            r.warm += warm as u8;
            if p.res_frames > 0 && px.residue(p, sn, f) {
                r.residue |= 1 << i;
                continue; // counts for nothing
            }
            dog[i] = warm;
            let Some(cell) = cell_of(i, p.view) else { continue };
            r.heat[cell] = r.heat[cell].max(sn);
            if p.muted >> cell & 1 != 0 {
                continue;
            }
            let e = if warm { sn - p.k } else { 0.0 };
            r.score += p.w[i] * e;
            r.occ_score += p.wo[i] * e;
            let peak = p.wo[i] * sn;
            if r.peak_i.is_none() || peak > r.peak {
                r.peak = peak;
                r.peak_i = Some(i as u8);
            }
        }
        self.judge(&r);
        self.watch_door(panel);
        self.learn(t, &dog, panel);
        r.present = self.present;
        r.occupied = self.occupied;
        r
    }

    /// \[7\] Closing (or opening) with the panel in view and a snapshot: cover warmth up to the closed scene, less the
    /// room's own cooling, by at most `near_cap`. Warmth above that (a dog) counts in full. Never with the door closed: there the snapshot
    /// ages, and the recovery takes over.
    fn cover_returning_panel(&mut self, t: &Pixels, panel: Panel) {
        let snap = match (panel, &self.snapshot) {
            (Panel::Known { closed: false, open_frac: Some(open) }, Some(snap))
                if (0.0..self.p.near_closed).contains(&open) =>
            {
                snap
            }
            _ if self.follow => return self.follow_new_panel(),
            _ => {
                self.px.iter_mut().for_each(|px| px.cover = 0.0);
                return;
            }
        };
        let cooling = self.room_cooling(snap);
        for (i, px) in self.px.iter_mut().enumerate() {
            let now = px.bg + px.s + self.p.a_s * (t[i] - px.bg - px.s); // where the pixel is, smoothed, with this frame
            let target = (snap[i] - cooling).min(now); // never above that: it only covers warmth
            let step = (target - px.bg).min(self.p.near_cap - px.cover);
            if step > 0.0 {
                px.cover += step;
                px.shift_bg(step);
            }
        }
    }

    fn follow_new_panel(&mut self) {
        let p = &self.p;
        for px in self.px.iter_mut().filter(|px| px.s < p.follow_max) {
            let step = px.s.min(p.follow_rate).min(p.follow_cap - px.cover);
            if step > 0.0 {
                px.cover += step;
                px.shift_bg(step);
            }
        }
    }

    /// How much colder the room is than at the snapshot: the median over the pixels that never see the doorway (rows
    /// 0-1, columns 5-7), never below 0. A dog there moves the median by little.
    fn room_cooling(&self, snap: &Pixels) -> f32 {
        let mut d = [0.0; 34];
        let outside = (0..64).filter(|i| i / 8 < 2 || i % 8 >= 5);
        for (d, i) in d.iter_mut().zip(outside) {
            *d = snap[i] - (self.px[i].bg + self.px[i].s);
        }
        d.sort_unstable_by(f32::total_cmp);
        (0.5 * (d[16] + d[17])).max(0.0)
    }

    fn judge(&mut self, r: &Reading) {
        let p = &self.p;
        if p.view != self.dogs_view {
            (self.dogs, self.dogs_view) = ([0; CELLS], p.view);
        }
        if r.score >= if self.present { p.off_score } else { p.on_score } {
            self.on_run = self.on_run.saturating_add(1);
            self.off_run = 0;
        } else {
            self.off_run = self.off_run.saturating_add(1);
            self.on_run = 0;
        }
        if self.present {
            self.present = self.off_run < p.off_frames;
        } else {
            self.present = self.on_run >= p.on_frames;
            if self.present {
                for (c, dogs) in self.dogs.iter_mut().enumerate() {
                    if p.muted >> c & 1 == 0 && r.heat[c] > p.k {
                        *dogs = dogs.saturating_add(1);
                    }
                }
            }
        }
        // Thresholds capped: settings can't make the safety level blind.
        if r.peak >= p.occ_peak.min(OCC_PEAK_MAX) || r.occ_score >= p.occ_score.min(OCC_SCORE_MAX) {
            self.occupied = true;
            self.occ_clear = 0;
        } else if r.peak >= p.occ_peak_off || r.occ_score >= p.occ_score_off {
            self.occ_clear = 0;
        } else if self.occupied {
            self.occ_clear += 1;
            self.occupied = self.occ_clear < p.occ_off_frames;
        }
        self.occupied |= self.present;
    }

    /// \[3\] Remember the closed-door background when the door starts to open; catch up once it has closed.
    fn watch_door(&mut self, panel: Panel) {
        let Panel::Known { closed, .. } = panel else { return };
        match (self.was_closed.replace(closed), closed) {
            (Some(true), false) => {
                self.cold_snapshot = self.recover_left > 0 || self.noref_left > 0;
                self.snapshot = Some(self.background());
            }
            (Some(false), true) => {
                if self.snapshot.is_some() {
                    self.recover_left = self.p.recover_frames;
                }
                if self.snapshot.is_none() || self.cold_snapshot {
                    self.noref_left = self.p.recover_frames;
                }
            }
            _ => {}
        }
    }

    fn catch_up(&mut self, how: CatchUp) {
        let p = &self.p;
        for (i, px) in self.px.iter_mut().enumerate().filter(|(_, px)| px.s > 0.0) {
            match (how, &self.snapshot) {
                (CatchUp::Snapshot, Some(snap)) if px.bg < snap[i] => {
                    px.shift_bg((p.recover * (snap[i] - px.bg)).min(0.25 * p.a_s));
                }
                (CatchUp::Snapshot, _) => {}
                (CatchUp::Slowly, _) => px.shift_bg(px.s.min(p.noref_rate)),
            }
        }
    }

    fn learn(&mut self, t: &Pixels, dog: &[bool; 64], panel: Panel) {
        // [4] Background. While occupied, warm pixels learn slowly; [6] residue at the clear rate.
        for (i, px) in self.px.iter_mut().enumerate() {
            let a = if self.occupied && dog[i] { self.p.alpha_present } else { self.p.alpha };
            px.bg += a * (t[i] - px.bg);
        }
        if matches!(panel, Panel::Known { closed: true, .. }) {
            if self.recover_left > 0 {
                self.recover_left -= 1;
                self.catch_up(CatchUp::Snapshot);
            }
            if self.noref_left > 0 {
                self.noref_left -= 1;
                self.catch_up(CatchUp::Slowly);
            }
        }
        for (px, &t) in self.px.iter_mut().zip(t) {
            // Noise, from frame differences (insensitive to slow drift), only while clear.
            if self.have_prev && !self.occupied {
                let df = t - px.prev;
                px.var += self.p.var_rate * (df * df * 0.5 - px.var);
            }
            px.prev = t;
            // [3] cooling clamp
            if px.s < -self.p.cool_clamp {
                px.shift_bg(px.s + self.p.cool_clamp);
            }
        }
        self.have_prev = true;
    }
}

/// A raw AMG88xx pixel (12-bit two's complement, 0.25 C/LSB) in degrees C.
pub fn pixel_c(lo: u8, hi: u8) -> f32 {
    // Bit 11 is the sign: move it to bit 15 and back.
    let v = (i16::from_le_bytes([lo, hi]) << 4) >> 4;
    f32::from(v) * 0.25
}
