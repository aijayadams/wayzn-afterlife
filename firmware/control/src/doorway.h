// Is the doorway clear? Wraps the thermal detector (presence2.h and drift.h, exact copies of the ESP32 Add-on's in
// ../brain/src: tuned on camera-labelled recordings) with what surrounds it: warm-up after a cold start, a sensor that
// stops answering or freezes, and whole-scene drift. No hardware here, so test/door_test.cpp can run it.
// Anything uncertain counts as "not clear": that only keeps the door open.
#pragma once
#include <stdint.h>
#include <string.h>
#include "drift.h"
#include "presence2.h"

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
  }
  // One good frame (C), about every 100 ms. still: nothing is moving. Closed and known are the door's.
  void frame(const float t[64], uint32_t now, bool closed, bool known, bool still) {
    same = have && !memcmp(prev, t, sizeof prev) ? same + 1 : 0;
    memcpy(prev, t, sizeof prev);
    have = true;
    if (same >= 20) return;  // its own noise makes 20 identical frames impossible: frozen, so let it go stale
    last_ms = now;
    if (warming) {
      if (!warm_started) warm_started = true, warm_t0 = now;
      if (now - warm_t0 < WARMUP_MS) return;
      warming = false;
      relearn();
    }
    last = det.update(t, closed, known);
    // Relearn on drift only while closed or lost, as the ESP32 Add-on: when open, a stuck "occupied" just keeps it open.
    if (drift.update(t, last.occupied, now) && still && (closed || !known)) relearn(), relearns++;
  }
  void relearn() {
    det.reset();
    drift.reset();
    last = ge2::Result();
  }
  bool reading(uint32_t now) const { return have && now - last_ms < STALE_MS; }
  bool clear(uint32_t now) const { return reading(now) && !warming && det.ready && !last.occupied; }
  const char *state(uint32_t now) const {
    return !reading(now) ? "sensor not reading" : warming ? "sensor warming up" : !det.ready ? "learning the empty doorway"
           : last.occupied ? "occupied" : "clear";
  }
  bool warming = true;

 private:
  ge2::DriftWatch drift;
  float prev[64];
  bool have = false, warm_started = false;
  int same = 0;
  uint32_t warm_t0 = 0, last_ms = 0;
};
