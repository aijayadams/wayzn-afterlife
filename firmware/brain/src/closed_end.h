// Closed-end tracking: let the calibrated closed position follow the door. Pure C++: also built on the host.
//
// The STM closes to a fixed position in the coordinate a calibration gave it. The physical end
// moves under it (the panel and frame swell in the afternoon sun, the seal wears, grit in the
// track). The motor effort at the closed end shows it: on one door over a week a normal close
// ended at 30-55 % of the STM's end-zone limit, rising on sunny afternoons; one afternoon it went
// 64, 68, 78 %, then three closes hit the limit a few counts short of the usual end, the STM
// reversed each one to fully open, and three reversals latched the oscillation fault.
//
// So the brain follows the effort at the closed end and moves the closed end: out (the door stops
// a little shorter) when it runs high, in, more slowly, when it runs low, and further out at once
// after an overcurrent reversal at the very end. One close's effort swings 30-90 % with no trouble,
// so it acts on a smoothed effort (EMA) over at least kSettle closes since the last step, then
// starts that over: each step is judged by closes made after it (the effort follows the end
// within a few tens of counts: 103-118 % at the calibration's stall spot, 28-53 % 30 counts out).
// Replayed open-loop on a week of real end efforts (2026-12-07..14) this stays within 0..+70
// counts (no feedback in a replay, so an upper bound) and moves +16 in the 90 min before that
// afternoon's first end stall. Whether a small step lowers the end effort isn't measured yet: a
// close stalls on the seal inside the STM's "near closed" window, so below ~+14 a step only
// shrinks its position error there (the first flash checks this). Moving the end is a
// re-declared position at rest (`zero <p + step> <state>`): telling the STM the door is `step`
// counts more closed than it thought makes every later close stop `step` counts shorter. No motion.
// The total since the last calibration is bounded (0..+230: never further in than calibrated); a
// calibration or an STM boot starts again from 0. Out to +230 the door rests up to 0.28 in short
// of the seal and still reads closed. A step can't stop the end-stall reversal that prompted it:
// after 0x25 the STM recloses by itself within ms of reaching open, so the step lands at the next
// rest; it helps the closes after that.
#pragma once

namespace door {

class ClosedEnd {
 public:
  static constexpr float kAlpha = 0.3f;   // EMA of the end effort, per close
  static constexpr int kSettle = 3;       // closes since the last step before the next one
  static constexpr int kHighEffort = 62;  // smoothed % of the STM's limit at the closed end: move out
  static constexpr int kLowEffort = 42;   // and at or under this: move in (week median 38-56 %)
  static constexpr int kStepOut = 8;      // counts (767 per inch): 0.01 in
  static constexpr int kStepIn = 3;       // in slower than out: a tight door costs a reversal, a loose one doesn't
  static constexpr int kStepStall = 30;   // after an overcurrent reversal at the end
  static constexpr int kOutMax = 230;     // 0.3 in out of the calibrated end at most
  static constexpr int kInMax = 0;        // never further in than the calibration put it: in-steps only undo out-steps
                                          // (further in adds squeeze, and past ~-26 the rest leaves the STM's
                                          // "stall near closed counts as closed" window, p > -100)
  static constexpr int kEndZone = 150;    // an overcurrent reversal this close to the closed rest is an end stall

  int drift = 0;    // counts the closed end has moved out (+) or in (-) since the last calibration (applied)
  int pending = 0;  // queued, applied at the next rest
  float ema = 0;    // smoothed end effort over the closes since the last step
  int n = 0;        // closes since the last step

  // A close ended at the closed rest with this effort (% of the STM's limit; < 0 = unknown).
  // Returns the counts queued (0 = none: in the band, or at a bound).
  int onClosed(int effort) {
    if (effort < 0) return 0;
    ema = n ? ema + kAlpha * (effort - ema) : effort;
    if (++n < kSettle) return 0;
    int step = ema >= kHighEffort ? kStepOut : ema <= kLowEffort ? -kStepIn : 0;
    if (!step) return 0;
    n = 0;
    return queue(step);
  }
  // The STM reversed a close on overcurrent at the end (state 0x25 within kEndZone of the rest).
  int onEndStall() {
    n = 0;
    return queue(kStepStall);
  }
  // The queued step was sent to the STM.
  void applied() { drift += pending; pending = 0; }
  // The STM re-based its position (open end stop: p = -K): what was applied is gone, queue it again.
  void reanchored() {
    pending += drift;
    drift = 0;
  }
  // A calibration (or a lost position): start again from the new zero.
  void reset() { drift = pending = n = 0; }
  // At the out bound: the door has moved further than this tracks; it needs a look and a calibration.
  bool atLimit() const { return drift + pending >= kOutMax; }  // in, the bound is the calibrated end: normal

 private:
  int queue(int step) {
    int want = drift + pending + step;
    if (want > kOutMax) want = kOutMax;
    if (want < -kInMax) want = -kInMax;
    int got = want - drift - pending;
    pending += got;
    return got;
  }
};

}  // namespace door
