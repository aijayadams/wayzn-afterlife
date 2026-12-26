// Is the doorway clear? Wraps the thermal detector (presence2.h and drift.h, exact copies of the ESP32 Add-on's in
// ../brain/src: tuned on camera-labelled recordings) with what surrounds it: warm-up after a cold start, a sensor that
// stops answering or freezes, and whole-scene drift. No hardware here, so test/door_test.cpp can run it.
// Anything uncertain counts as "not clear": that only keeps the door open.
#pragma once
#include <stdint.h>
#include <string.h>
#include <algorithm>
#include "drift.h"
#include "presence2.h"
// The last 5 cm of a close (767 counts per inch) don't ask the Grid-EYE: the arriving panel fills its view, and only the
// motor current stops the door there. Counts from open, larger is more closed; closed is 0 while it isn't known.
constexpr int NEARLY_SHUT = 1510;
inline bool nearly_shut(int pos, int closed, bool homed) { return homed && closed > 0 && pos >= closed - NEARLY_SHUT; }

class Doorway {
 public:
  static constexpr uint32_t WARMUP_MS = 90000;  // the sensor drifts by up to 3 C in its first minutes (seen on the ESP32 Add-on)
  // After restore(): this many frames say how far the whole view has shifted. One frame alone is up to 0.25 C off as a
  // whole, which can look like a dog in every pixel at once.
  static constexpr int ALIGN_FRAMES = 10;
  static constexpr uint32_t STALE_MS = 500;     // no good frame for this long: not reading
  ge2::Detector det;
  ge2::Result last;
  uint32_t relearns = 0;

  // The background from before a software restart: no warm-up, and a dog there now isn't learned as background.
  void restore(const float bg[64], const float var[64]) {
    det.loadBackground(bg, var);
    warming = false;
    aligning = true, aligned = 0;
  }
  // How the first frame after restore() differed from the restored background, and the whole-view shift taken out.
  bool restore_checked = false;
  float restore_mean = 0, restore_max = 0, restore_shift = 0;  // shift: what was added to the kept background
  int restore_max_i = 0, restore_warm = 0;
  // One good frame (C), about every 100 ms. still: nothing is moving. Closed and known are the door's; open_frac is how
  // far open the panel is (0 closed, 1 at the open position), < 0 if not known.
  void frame(const float t[64], uint32_t now, bool closed, bool known, bool still, float open_frac = -1) {
    same = have && !memcmp(prev, t, sizeof prev) ? same + 1 : 0;
    memcpy(prev, t, sizeof prev);
    have = true;
    if (same >= 20) return;  // its own noise makes 20 identical frames impossible: frozen, so let it go stale
    last_ms = now;
    if (warming) {
      if (!warm_started) warm_started = true, warm_t0 = now;
      if (now - warm_t0 < WARMUP_MS) return;
      warming = false;
      first = true;
      relearn();
    }
    door_open = known && !closed;
    if (aligning) {  // the whole view can come back shifted after a restart (seen +-0.4 C)
      float d[64];
      bool one = !aligned;
      for (int i = 0; i < 64; i++) {
        d[i] = t[i] - det.bg[i];
        if (one) restore_mean += d[i] / 64;
        if (one && d[i] > restore_max) restore_max = d[i], restore_max_i = i;
        if (one && d[i] > 0.5f) restore_warm++;
      }
      // Take out the shift of the whole view (the median: a dog covers at most ~14 of 64 pixels, so stays a dog).
      std::sort(d, d + 64);
      shifts[aligned++] = 0.5f * (d[31] + d[32]);
      if (aligned < ALIGN_FRAMES) return;
      aligning = false, restore_checked = true;
      // The mean of the middle ones, so that a bad frame or two don't count.
      std::sort(shifts, shifts + ALIGN_FRAMES);
      restore_shift = 0;
      for (int i = 2; i < ALIGN_FRAMES - 2; i++) restore_shift += shifts[i] / (ALIGN_FRAMES - 4);
      if (restore_shift > 2) restore_shift = 2;
      if (restore_shift < -2) restore_shift = -2;
      for (int i = 0; i < 64; i++) det.bg[i] += restore_shift;
    }
    if (known && closed) first = false;
    det.follow = first && door_open && !still;
    last = det.update(t, closed, known, open_frac);
    // Relearn on drift only while closed or lost, as the ESP32 Add-on: when open, a stuck "occupied" just keeps it open.
    if (drift.update(t, last.occupied, now) && still && (closed || !known)) relearn(), relearns++;
  }
  void relearn() {
    det.reset(door_open);  // open: what the closed door looks like is still true, and the next close needs it
    drift.reset();
    last = ge2::Result();
    aligning = false;
  }
  bool reading(uint32_t now) const { return have && now - last_ms < STALE_MS; }
  bool ready(uint32_t now) const { return reading(now) && !warming && !aligning && det.ready; }
  bool clear(uint32_t now) const { return ready(now) && !last.occupied; }
  // The door hasn't been closed since a cold start: the sensor has never seen the panel arrive, so in the door's own close
  // only the motor current stops it. A dog still there when it is shut gets a full open.
  bool first_close(uint32_t now) const { return first && ready(now); }
  const char *state(uint32_t now) const {
    return !reading(now) ? "sensor not reading" : warming ? "sensor warming up" : aligning || !det.ready ? "learning the empty doorway"
           : last.occupied ? "occupied" : "clear";
  }
  bool warming = true;

 private:
  ge2::DriftWatch drift;
  float prev[64];
  bool first = false, door_open = false, have = false, warm_started = false, aligning = false;
  int same = 0, aligned = 0;
  float shifts[ALIGN_FRAMES];
  uint32_t warm_t0 = 0, last_ms = 0;
};
