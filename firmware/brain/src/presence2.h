// Grid-EYE (AMG88xx, 8x8, 10 Hz, 0.25 C/LSB) doorway detector, v2. The firmware's only detector:
// `present` drives auto-open, `occupied` is the safety level (never close, reverse a close).
// Findings and numbers: docs/DETECTION.md. Python reference: research/detectors.py
// (PixelDetector); test/detector_test.cpp replays the committed captures (test/data) through it.
//
// What it does, and why (the original detector it replaced thresholded each raw frame and summed):
// 1. Smooth each pixel BEFORE thresholding. Thresholding every raw frame at 0.7 C (~2.7 sigma of
//    the 0.26 C pixel noise) and smoothing the sum afterwards lets a dog that warms one pixel by
//    1.1-1.6 C (a dog standing beside the door) contribute only ~0.5 per frame and stay under the
//    "occupied" level. A per-pixel EMA (a = 0.2, ~0.5 s) cuts the noise to ~0.09 C; over 22 min
//    of empty doorway no smoothed pixel exceeded 0.45 C, while such a dog holds 1.1-1.6 C.
//    Latency for real arrivals is unchanged or ~0.2 s faster.
// 2. Noise-normalised pixels. Edge/corner pixels are ~1.5x noisier (0.38 vs 0.23 C); each
//    pixel's noise is learned from frame-to-frame differences and its rise is expressed in
//    units of a 0.26 C reference pixel, so one threshold fits all 64.
// 3. Cooling clamp + post-close recovery. An opening door cools the doorway columns by up to
//    1.0 C (cold air), which hides a dog standing there. The background may not sit more than
//    `cool_clamp` above the smoothed scene, so warming is measured against the cold scene.
//    After the door closes the scene warms back over 1-2 min; the background then recovers
//    toward the pre-open background (never above it) instead of calling that warmth a dog. If the
//    door opened again before that was over, the pre-open background is itself too cold: then slow
//    warming is followed past it. Without that, each false opening made the next one, and an empty
//    door on a cold morning opened eight times in a row.
// 4. Per-pixel learning freeze. While occupied, only the warm pixels stop learning; the rest
//    of the scene keeps tracking drift, so a long "occupied" cannot be prolonged by drift
//    elsewhere.
// 5. Pixel weights (0..1) for presence and for occupied separately, and the owner's muted cells: the view, or one half
//    of it, as 4 x 4 cells, any of which can be left out of both (docs/DETECTION.md, "Muted cells").
// 7. Door position (Board swap only; the ESP32 Add-on doesn't pass one). Near closed, the empty scene is the
//    closed-door snapshot less the whole room's cooling since (median over rows 0-1 and cols 5-7). After a long cold
//    open the arriving panel reads up to +0.65 against a background learned on the open view, at the 0.6 occupied level:
//    32 of 113 recorded closes turned back, mostly on those cells (12 with this rule). Warmth up to the closed scene
//    is covered, but by no more than near_cap (0.4 C) and only once the panel is in view (near_closed), so a
//    dog (1 C or more) still reads as occupied, also on cells that cooled more than that.
// 8. First close after a cold start (Board swap only). The doorway was learned with the door fully open, there is no
//    closed-door snapshot, and the panel sliding in reads +0.4 C after a quarter of the way and +1.0 closed, on 4-6
//    pixels. While `follow` is set the background follows warming as slow as that. A pixel that jumps further than the
//    panel ever does is a dog and is left alone, so it is still seen when the door is shut.
// 6. Residue release. After a dog lies or stands by the door and leaves, the floor where it was
//    stays warm (0.4-0.7 reference-C over the background, one or two pixels) and rule 4 holds
//    `occupied` until that warmth has been learned at alpha_present (~8 min): the door stays open
//    for minutes with nobody there. On 22 captures with a camera on the doorway, that patch had no
//    frame-to-frame or slow fluctuation beyond sensor noise, and neither had a dog holding still
//    on the same cells at the same level: an 8x8 0.25 C sensor cannot tell them apart by shape,
//    level or flicker, so the only thing that can be traded is time. Rule, per pixel: a pixel that
//    is warm on its 5 s trend, whose fast value (the one compared with occ_peak) has never reached
//    `res_max` since it became warm, and that has not re-warmed for `res_frames`, is residue: it
//    counts for nothing (present, occupied) and its background learns at `alpha` (~50 s) instead
//    of alpha_present. The parts and why:
//    - `res_frames` = 900 (90 s): the longest a labelled dog sat still in the doorway was ~65 s
//      (the detector saw no re-warming in that time), so 90 s is the shortest safe value. Shorter
//      lost labelled dog frames in the study; at 90 s none of 5997 were lost and the two long
//      false holds fell from 126 s and 173 s to 88 s and 34 s.
//    - `res_max` = 1.1, a guard on the peak of the fast value since the pixel became warm, not on
//      its current value: a pixel whose fast value once read >= 1.1 has seen a body and is never
//      released, however long it stays still. Dogs in the doorway read 1.0-2.0 and their noise
//      peaks cross 1.1 within a second or two; residue stays under 0.7, and with the fast value's
//      noise of ~0.09 its highest excursion over 90 s is ~1.0 (at 0.8, or at 1.0, a 0.7 patch is
//      never, or only sometimes, let go). alpha_present learning lowers the current value of a dog
//      that lies there for minutes, which is why the peak is what is kept.
//    - `res_max_trend` = 0.75, the same guard on the 5 s trend: a dog lying perfectly still at a
//      steady +0.85..0.95 C has a fast value whose noise may never cross 1.1, but its trend sits
//      above any residue (which stays under 0.7), so it is never released either (at 0.8, 1 in 20
//      such dogs at +0.85 C was; at 0.7 a +0.7 C patch is never let go). Erring high only keeps a
//      patch longer (fails safe). Both
//      guards are needed: the fast one catches a hot dog that lies down quickly (its trend lags),
//      the trend one a steady, moderately warm dog.
//    - Re-warming restarts the count at once: the 5 s trend rising `res_rewarm` above the 50 s
//      trend (a dog settling or shifting), or the fast value stepping `res_step` above the 5 s
//      trend (a dog arriving, also on a pixel already released: it is caught as fast as on a clean
//      pixel). A newly warm pixel is a dog from its first frame. A pixel that goes cold forgets.
//    - `res_long` = 1200 (2 min, counted once the trends have levelled off: 3-4 min after the warmth came): warmth that has
//      not re-warmed for this long is let go however warm it once was. The view
//      itself can change for good: on 2026-12-22 a patch read up to +1.3 and held the door open in the cold for 10 min with
//      nobody there. The longest a recorded dog kept still is ~65 s.
//    Cost: a dog that keeps perfectly still for over 3 min is released (a close then stops on the motor current alone); a faint dog (fast value never >= 1.1, 5 s trend never >= 0.75) that holds perfectly still for 90 s is released
//    too; the sensor cannot tell it from the warmth it leaves behind. Setting res_frames = 0 turns
//    the rule off (then bit-identical to the detector without it).
//
// Only warming counts. A false `occupied` only delays a close; a missed one can hit a dog,
// so the occupied thresholds have a hard floor (kOccPeakMax) that settings cannot exceed.
//
// RAM: 10 x 64 floats + 64 x uint16 + 2 x 64 weights ~= 3.1 KB (the residue rule is 1152 B of it).
// CPU: ~64 x 40 flops per frame (~10 of them for the residue rule), well under 1 ms at 10 Hz.
#pragma once
#include <stdint.h>
#include <math.h>
#include <stdio.h>
#include <string.h>
#include <algorithm>

namespace ge2 {

struct Params {
  float a_s = 0.2f;             // per-pixel EMA of the rise (10 Hz: ~0.5 s time constant)
  float k = 0.35f;              // per-pixel floor in reference-pixel C (~4 sigma after smoothing)
  // presence (auto-open): summed weighted excess over k
  float on_score = 1.0f;        // dogs here 1.5-7, person 9-17, empty <= 0.25 (smoothed units)
  float off_score = 0.5f;
  int on_frames = 2;            // 0.2 s
  int off_frames = 20;          // 2 s
  // occupied (safety): any one pixel clearly warm, or a little warmth spread over several
  float occ_peak = 0.6f;        // single pixel, reference-pixel C (empty max 0.45; dogs 1.1+)
  float occ_score = 0.4f;
  float occ_peak_off = 0.45f;
  float occ_score_off = 0.25f;
  int occ_off_frames = 30;      // 3 s quiet to call the doorway clear
  // background
  float alpha = 0.002f;         // ~50 s while clear (or for cold pixels while occupied)
  float alpha_present = 0.0002f;// ~8 min for warm pixels while occupied
  float cool_clamp = 0.3f;      // bg may sit at most this far above the smoothed scene
  float recover = 0.01f;        // after a close: bg back toward the pre-open bg, per frame
  int recover_frames = 1800;    // for at most 3 min after the door closed
  float noref_rate = 0.002f;    // no snapshot (power cut while open): bg follows warming at most this per frame
  float noise_ref = 0.26f;      // reference pixel noise (C); pixels are normalised to it
  // [7] door position (when the caller knows it): near closed, the empty scene is the closed-door snapshot,
  // less however much the whole room has cooled since. Warmth that only brings a pixel back up to that is the
  // panel or the room coming back, not a dog; anything warmer still counts in full.
  float near_closed = 0.6f;     // open fraction below which the closed scene is expected
  float near_cap = 0.4f;        // most it may cover per pixel in one close (C)
  // [8] the panel's first arrival after a cold start
  float follow_rate = 0.015f;   // follows warming by at most this per frame (the panel at full speed: ~0.006 on average)
  float follow_max = 0.5f;      // not on a pixel this far above the background: that is a dog
  float follow_cap = 1.3f;      // most it may follow per pixel in one close (C)
  float var_rate = 0.0005f;     // noise learning rate (frame-difference variance), while clear
  // [6] residue release
  int res_frames = 900;         // a warm pixel still (no re-warming) this long (90 s) is residue; 0 = off
  float res_rewarm = 0.15f;     // 5 s trend this far above the 50 s trend counts as re-warming (~5 sigma of their difference)
  float res_step = 0.4f;        // fast value this far above the 5 s trend counts as re-warming at once (~4 sigma)
  float res_max = 1.1f;         // a pixel whose fast value ever reached this is never residue (a body under the sensor)
  float res_max_trend = 0.75f;   // ... nor one whose 5 s trend ever reached this (a steady dog lying still at ~0.85+)
  int res_long = 1200;          // still this long: residue whatever its peak (3-4 min after it came); 0 = off
  float a_slow = 0.02f;         // 5 s per-pixel trend the residue judgement is made on
  float a_slower = 0.002f;      // 50 s per-pixel trend re-warming is measured against
  float w[64];                  // presence weights 0..1 (row-major, register 0x80 order)
  float wo[64];                 // occupied weights 0..1
  uint16_t muted = 0;           // bit c = cell c counts for nothing: it neither opens the door nor holds it open
  uint8_t view = 0;             // what the cells cover (cellOf); the rest of the view counts for nothing either
  Params() { for (int i = 0; i < 64; i++) w[i] = wo[i] = 1.0f; }
};

static constexpr int kCells = 16;
static constexpr int kViews = 3;
// The cell a pixel is in, of 4 x 4 numbered row by row like the pixels; kCells = in none. View 0: the whole view, 2 x 2 pixels
// a cell. Views 1 and 2: pixel columns 0-3 or 4-7 only, 1 wide and 2 high, for a sensor half of whose view the door fills.
inline int cellOf(int pixel, int view) {
  const int row = pixel / 16 * 4, col = pixel % 8;
  if (view == 0) return row + col / 2;
  return col / 4 == view - 1 ? row + col % 4 : kCells;
}

// The least sensitive the occupied level may be made by settings (reference-pixel C): the defaults.
// A setting can only make the safety level more sensitive, never less (on the labelled captures,
// occ_peak 0.8 or 1.0 loses 1761 of 5993 dog frames; 0.6 loses none).
static constexpr float kOccPeakMax = 0.6f;
static constexpr float kOccScoreMax = 0.4f;

// User sensitivity 1 (least) .. 5 (most) for presence only; 3 = defaults. The occupied level
// is a safety function and is not scaled down by it (see docs/DETECTION.md).
inline void applySensitivity(Params &p, int level) {
  static const float f[5] = {2.0f, 1.4f, 1.0f, 0.8f, 0.65f};
  if (level < 1) level = 1;
  if (level > 5) level = 5;
  p.on_score = 1.0f * f[level - 1];
  p.off_score = 0.5f * f[level - 1];
}

struct Result {
  bool present = false;
  bool occupied = false;
  int warm = 0;          // pixels above k (diagnostics)
  int residue = 0;       // warm pixels released as residue this frame (diagnostics)
  uint64_t residue_mask = 0;  // which ones (bit i = pixel i)
  float score = 0;       // presence score (weighted excess over k, smoothed per pixel)
  float occ_score = 0;
  float peak = 0;        // largest weighted normalised pixel rise
  int peak_i = -1;
  float max_delta = 0;   // largest raw rise this frame
  float heat[kCells] = {};  // the largest normalised rise in each cell, without residue; also of muted cells
};

class Detector {
 public:
  Params p;
  float bg[64], s[64], var[64], prev[64], ref[64];
  float s2[64], s3[64];  // [6] 5 s and 50 s trends of the rise
  float hi[64];          // [6] highest fast normalised value since the pixel became warm
  float hs[64];          // [6] highest 5 s trend (normalised) since the pixel became warm
  uint16_t still[64];    // [6] frames the pixel has been warm without re-warming
  float cover[64];       // [7] what has been covered in this close
  bool ready = false;
  bool follow = false;   // [8] set by the caller while the panel moves in its first close
  uint16_t dogs[kCells] = {};  // how often each cell was warm when presence began; kept over reset(), not over a new view

  Detector() { reset(); }

  // keep_ref: the closed-door snapshot stays (learning the empty doorway again with the door open).
  void reset(bool keep_ref = false) {
    ready = false; n_ = 0; have_prev_ = false; have_ref_ = have_ref_ && keep_ref; ref_cold_ = ref_cold_ && have_ref_; was_closed_ = true;
    rec_left_ = noref_left_ = 0; known_ = false; present_ = occupied_ = false; on_run_ = off_run_ = occ_clear_ = 0;
    warm_ = 0;
    for (int i = 0; i < 64; i++) { s[i] = 0; var[i] = p.noise_ref * p.noise_ref; s2[i] = s3[i] = 0; hi[i] = hs[i] = 0; still[i] = 0; cover[i] = 0; }
  }

  // The closed-door snapshot (taken when the door starts to open), so a caller can keep it across
  // a reboot. refSeq() changes each time a new one is taken.
  bool hasRef() const { return have_ref_; }
  // Background and noise saved before a software reset (RTC memory), instead of learning the
  // first frames (which would take a dog in the doorway as background).
  void loadBackground(const float b[64], const float v[64]) {
    memcpy(bg, b, sizeof bg);
    memcpy(var, v, sizeof var);
    n_ = kWarmup;
    ready = true;
  }
  const float *refData() const { return ref; }
  uint32_t refSeq() const { return ref_seq_; }
  void loadRef(const float r[64]) { memcpy(ref, r, sizeof ref); have_ref_ = true; }

  // One frame (deg C), whether the door is closed, and whether the door state is known at all.
  // Door transitions count only between known states, and not until the first known state after a
  // reset, so a snapshot is never taken of an open door.
  // open_frac: how far open the panel is (0 closed, 1 at the open position), or < 0 if the caller doesn't know.
  Result update(const float t[64], bool door_closed, bool door_known = true, float open_frac = -1) {
    Result r;
    if (!ready) {
      for (int i = 0; i < 64; i++) bg[i] = n_ ? bg[i] + (t[i] - bg[i]) / (n_ + 1) : t[i];
      if (++n_ >= kWarmup) ready = true;
      return r;
    }
    // [7] near closed with a snapshot, while the panel is off the frame: cover warmth up to the closed scene, less the
    // room's own cooling. Before this frame is judged, so the frame the panel arrives in already counts against the
    // closed scene. Never with the door closed: there the snapshot ages, and [3]'s recovery takes over.
    if (open_frac >= 0 && open_frac < p.near_closed && !door_closed && have_ref_ && door_known) {
      float c = roomCooling();
      for (int i = 0; i < 64; i++) {
        float now = bg[i] + s[i] + p.a_s * (t[i] - bg[i] - s[i]);  // where the pixel is, smoothed, with this frame
        float target = ref[i] - c < now ? ref[i] - c : now;         // never above that: it only covers warmth
        float step = target - bg[i];
        if (step > p.near_cap - cover[i]) step = p.near_cap - cover[i];
        if (step > 0) { cover[i] += step; bg[i] += step; s[i] -= step; s2[i] -= step; s3[i] -= step; }
      }
    }
    else if (follow) {
      for (int i = 0; i < 64; i++) {
        if (s[i] >= p.follow_max) continue;
        float step = s[i] < p.follow_rate ? s[i] : p.follow_rate;
        if (step > p.follow_cap - cover[i]) step = p.follow_cap - cover[i];
        if (step > 0) { cover[i] += step; bg[i] += step; s[i] -= step; s2[i] -= step; s3[i] -= step; }
      }
    }
    else memset(cover, 0, sizeof cover);
    // [1]+[2] smoothed, normalised rise per pixel
    float sn[64];
    bool res[64];
    for (int i = 0; i < 64; i++) {
      float d = t[i] - bg[i];
      if (d > r.max_delta) r.max_delta = d;
      s[i] += p.a_s * (d - s[i]);
      s2[i] += p.a_slow * (d - s2[i]);
      s3[i] += p.a_slower * (d - s3[i]);
      float f = sqrtf(var[i]) / p.noise_ref;
      f = f < 0.8f ? 0.8f : (f > 2.0f ? 2.0f : f);
      sn[i] = s[i] / f;
      bool warm = sn[i] > p.k;
      // [6] still-warmth bookkeeping. The warm state and the stillness are judged on the 5 s trend
      // s2 (noise ~0.03), not on the fast value sn (noise ~0.09), whose excursions would restart
      // the count every ~30 s; the warm state has hysteresis (in above k, out below k/2), since on
      // the fast value a faint pixel flickers in and out of "warm" every few seconds, which would
      // call the same warmth a new arrival. The peak guard is on the fast value, the one compared
      // with occ_peak: a dog at 1.0 is a dog from its first frames, not 8 s later when the trend
      // gets there. Re-warming = the 5 s trend has risen res_rewarm above the 50 s trend s3 (a dog
      // settling or shifting), or the fast value has stepped res_step above the 5 s trend (a dog
      // arriving, also on a pixel already released); for still or cooling warmth both are noise.
      res[i] = false;
      if (p.res_frames > 0) {
        float s2n = s2[i] / f;
        uint64_t bit = 1ULL << i;
        if (!(warm_ & bit)) { if (s2n > p.k) { warm_ |= bit; hi[i] = sn[i]; hs[i] = s2n; still[i] = 0; } }  // newly warm: a dog
        else if (s2n < 0.5f * p.k) { warm_ &= ~bit; hi[i] = hs[i] = 0; still[i] = 0; }                  // cold again: forget
        else {
          if (sn[i] > hi[i]) hi[i] = sn[i];
          if (s2n > hs[i]) hs[i] = s2n;
          if (s2n > s3[i] / f + p.res_rewarm || sn[i] > s2n + p.res_step) still[i] = 0;        // re-warming: a dog
          else if (still[i] < 65535) still[i]++;
          res[i] = (still[i] >= p.res_frames && hi[i] < p.res_max && hs[i] < p.res_max_trend) ||
                   (p.res_long > 0 && still[i] >= p.res_long);
        }
      }
      if (warm) r.warm++;
      if (res[i]) { r.residue++; r.residue_mask |= 1ULL << i; continue; }  // residue counts for nothing
      const int c = cellOf(i, p.view);
      if (c == kCells) continue;
      if (sn[i] > r.heat[c]) r.heat[c] = sn[i];
      if (p.muted >> c & 1) continue;
      float e = warm ? sn[i] - p.k : 0.0f;
      r.score += p.w[i] * e;
      r.occ_score += p.wo[i] * e;
      float pk = p.wo[i] * sn[i];
      if (r.peak_i < 0 || pk > r.peak) { r.peak = pk; r.peak_i = i; }
    }
    // presence
    if (p.view != dogs_view_) memset(dogs, 0, sizeof dogs), dogs_view_ = p.view;
    bool hot = present_ ? r.score >= p.off_score : r.score >= p.on_score;
    if (hot) { on_run_++; off_run_ = 0; } else { off_run_++; on_run_ = 0; }
    if (!present_ && on_run_ >= p.on_frames) {
      present_ = true;
      for (int c = 0; c < kCells; c++)
        if (!(p.muted >> c & 1) && r.heat[c] > p.k && dogs[c] < 65535) dogs[c]++;
    }
    if (present_ && off_run_ >= p.off_frames) present_ = false;
    // occupied (thresholds capped: settings can't make the safety level blind)
    float op = p.occ_peak < kOccPeakMax ? p.occ_peak : kOccPeakMax;
    float os = p.occ_score < kOccScoreMax ? p.occ_score : kOccScoreMax;
    if (r.peak >= op || r.occ_score >= os) { occupied_ = true; occ_clear_ = 0; }
    else if (r.peak < p.occ_peak_off && r.occ_score < p.occ_score_off) {
      if (occupied_ && ++occ_clear_ >= p.occ_off_frames) occupied_ = false;
    } else occ_clear_ = 0;
    if (present_) occupied_ = true;
    // [3] remember the closed-door background when the door starts to open
    if (door_known) {
      if (!known_) known_ = true;
      else {
        if (was_closed_ && !door_closed) {
          ref_cold_ = rec_left_ > 0 || noref_left_ > 0;  // still warming back from the last close
          memcpy(ref, bg, sizeof bg);
          have_ref_ = true;
          ref_seq_++;
        }
        if (door_closed && !was_closed_) {
          if (have_ref_) rec_left_ = p.recover_frames;
          if (!have_ref_ || ref_cold_) noref_left_ = p.recover_frames;
        }
      }
      was_closed_ = door_closed;
    }
    // [4] background learning; [6] residue pixels learn at the clear rate
    for (int i = 0; i < 64; i++) {
      float a = (occupied_ && sn[i] > p.k && !res[i]) ? p.alpha_present : p.alpha;
      bg[i] += a * (t[i] - bg[i]);
    }
    // Every adjustment of bg below moves all three trends with it (they are trends of t - bg).
    if (rec_left_ > 0 && door_closed) {
      rec_left_--;
      for (int i = 0; i < 64; i++) {
        if (bg[i] < ref[i] && s[i] > 0) {
          float step = p.recover * (ref[i] - bg[i]);
          float cap = 0.25f * p.a_s;
          if (step > cap) step = cap;
          bg[i] += step; s[i] -= step; s2[i] -= step; s3[i] -= step;
        }
      }
    }
    // No snapshot, or a cold one: follow slow warming only (a dog is a ~1 C step, the scene warms ~0.015 C/s).
    if (noref_left_ > 0 && door_closed) {
      noref_left_--;
      for (int i = 0; i < 64; i++) {
        if (s[i] > 0) {
          float step = s[i] < p.noref_rate ? s[i] : p.noref_rate;
          bg[i] += step; s[i] -= step; s2[i] -= step; s3[i] -= step;
        }
      }
    }
    // noise, from frame differences (insensitive to slow drift), only while clear
    if (have_prev_ && !occupied_)
      for (int i = 0; i < 64; i++) { float df = t[i] - prev[i]; var[i] += p.var_rate * (df * df * 0.5f - var[i]); }
    memcpy(prev, t, sizeof prev); have_prev_ = true;
    // [3] cooling clamp
    for (int i = 0; i < 64; i++) {
      if (s[i] < -p.cool_clamp) { float adj = s[i] + p.cool_clamp; bg[i] += adj; s[i] -= adj; s2[i] -= adj; s3[i] -= adj; }
    }
    r.present = present_;
    r.occupied = occupied_;
    return r;
  }

 private:
  // [7] how much colder the room is than at the snapshot: the median over the pixels that never see the doorway
  // (rows 0-1, cols 5-7), never below 0. A dog there moves the median by little.
  float roomCooling() const {
    float d[40];
    int n = 0;
    for (int i = 0; i < 64; i++)
      if (i < 16 || i % 8 >= 5) d[n++] = ref[i] - (bg[i] + s[i]);
    for (int a = 1; a < n; a++) for (int b = a; b > 0 && d[b] < d[b - 1]; b--) { float x = d[b]; d[b] = d[b - 1]; d[b - 1] = x; }
    float m = 0.5f * (d[n / 2 - 1] + d[n / 2]);
    return m > 0 ? m : 0;
  }
  static constexpr int kWarmup = 20;
  int n_ = 0, on_run_ = 0, off_run_ = 0, occ_clear_ = 0, rec_left_ = 0, noref_left_ = 0;
  uint32_t ref_seq_ = 0;
  uint64_t warm_ = 0;  // [6] bit i = pixel i is warm on the 5 s trend
  bool have_prev_ = false, have_ref_ = false, ref_cold_ = false, was_closed_ = true, known_ = false, present_ = false, occupied_ = false;
  uint8_t dogs_view_ = 0;  // the view the counts are of; kept over reset()
};

// What GET /api/status says about the cells (docs/API.md).
struct CellView {
  bool ok = false;  // the sensor is reading and has learned the doorway
  float heat[kCells] = {};
  uint16_t dogs[kCells] = {};
};
// Writes `"cell_heat":[...],"cell_dogs":[...]`, at most 230 characters; no heat while there is none to tell.
inline void cellsJson(char *b, size_t n, const CellView &v) {
  size_t at = snprintf(b, n, "\"cell_heat\":[");
  for (int c = 0; v.ok && c < kCells && at < n; c++) at += snprintf(b + at, n - at, "%s%.2f", c ? "," : "", v.heat[c]);
  if (at < n) at += snprintf(b + at, n - at, "],\"cell_dogs\":[");
  for (int c = 0; c < kCells && at < n; c++) at += snprintf(b + at, n - at, "%s%u", c ? "," : "", (unsigned)v.dogs[c]);
  if (at < n) snprintf(b + at, n - at, "]");
}

// After a restart, with the background kept: the whole view can come back shifted (seen +-0.4 C). This says by how much.
// It takes kFrames frames (1 s), as one alone is up to 0.25 C off as a whole, which can look like a dog in every pixel at
// once. The median of a frame leaves out a dog, which covers at most ~14 of 64 pixels.
struct LineUp {
  static constexpr int kFrames = 10;
  int n = kFrames;  // frames seen; kFrames: done
  float shift = 0;  // once done
  void start() { n = 0; }
  bool busy() const { return n < kFrames; }
  void frame(const float t[64], const float bg[64]) {
    float d[64];
    for (int i = 0; i < 64; i++) d[i] = t[i] - bg[i];
    std::sort(d, d + 64);
    shifts[n++] = 0.5f * (d[31] + d[32]);
    if (busy()) return;
    // The mean of the middle ones, so that a bad frame or two don't count.
    std::sort(shifts, shifts + kFrames);
    shift = 0;
    for (int i = 2; i < kFrames - 2; i++) shift += shifts[i] / (kFrames - 4);
    shift = shift > 2 ? 2 : shift < -2 ? -2 : shift;
  }

 private:
  float shifts[kFrames];
};

// Raw AMG88xx pixel (12-bit two's complement, 0.25 C/LSB) to degrees C.
inline float pixelC(uint8_t lo, uint8_t hi) {
  int v = (int16_t)(((hi & 0x0F) << 8) | lo);
  if (v & 0x800) v -= 0x1000;
  return v * 0.25f;
}

}  // namespace ge2
