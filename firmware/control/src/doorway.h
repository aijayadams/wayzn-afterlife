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
  static constexpr uint32_t STALE_MS = 500;     // no good frame for this long: not reading
  ge2::Detector det;
  ge2::Result last;
  uint32_t relearns = 0;

  // The background from before a software restart: no warm-up, and a dog there now isn't learned as background.
  void restore(const float bg[64], const float var[64]) {
    det.loadBackground(bg, var);
    warming = false;
    check_restore = true;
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
    if (check_restore) {  // the first frame after restore(): the whole view can come back shifted (seen +-0.4 C, 2026-12-20)
      check_restore = false, restore_checked = true;
      float d[64];
      for (int i = 0; i < 64; i++) {
        d[i] = t[i] - det.bg[i];
        restore_mean += d[i] / 64;
        if (d[i] > restore_max) restore_max = d[i], restore_max_i = i;
        if (d[i] > 0.5f) restore_warm++;
      }
      // Take out the shift of the whole view (the median: a dog covers at most ~14 of 64 pixels, so stays a dog).
      std::sort(d, d + 64);
      restore_shift = 0.5f * (d[31] + d[32]);
      if (restore_shift > 2) restore_shift = 2;
      if (restore_shift < -2) restore_shift = -2;
      for (int i = 0; i < 64; i++) det.bg[i] += restore_shift;
    }
    door_open = known && !closed;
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
  }
  bool reading(uint32_t now) const { return have && now - last_ms < STALE_MS; }
  bool clear(uint32_t now) const { return reading(now) && !warming && det.ready && !last.occupied; }
  // The door hasn't been closed since a cold start: the sensor has never seen the panel arrive, so in the door's own close
  // only the motor current stops it. A dog still there when it is shut gets a full open.
  bool first_close(uint32_t now) const { return first && reading(now) && !warming && det.ready; }
  const char *state(uint32_t now) const {
    return !reading(now) ? "sensor not reading" : warming ? "sensor warming up" : !det.ready ? "learning the empty doorway"
           : last.occupied ? "occupied" : "clear";
  }
  bool warming = true;

 private:
  ge2::DriftWatch drift;
  float prev[64];
  bool first = false, door_open = false, have = false, warm_started = false, check_restore = false;
  int same = 0;
  uint32_t warm_t0 = 0, last_ms = 0;
};
