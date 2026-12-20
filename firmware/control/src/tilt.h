// Is the arm swung up, off the panel? From the accelerometer, against how the board hangs in normal use (the reference,
// stored once with "arm ref": it depends on how the case is mounted). No hardware here: test/door_test.cpp runs it.
// Only the angle to the reference counts, so it doesn't matter which way the arm swings.
#pragma once
#include <math.h>
#include <stdint.h>

class ArmTilt {
 public:
  static constexpr float UP_DEG = 35, DOWN_DEG = 20;  // between the two: no change
  static constexpr uint32_t UP_MS = 1000, DOWN_MS = 2000;
  float ref[3] = {0, 0, 0};  // mg; all 0 = not set, and the arm always counts as down
  float g[3] = {0, 0, 0};    // smoothed reading
  float angle = 0;
  bool up = false;
  bool has_ref() const { return ref[0] || ref[1] || ref[2]; }
  // One reading (mg), about every 100 ms.
  void update(const float a[3], uint32_t now) {
    const bool first = !g[0] && !g[1] && !g[2];
    for (int i = 0; i < 3; i++) g[i] = first ? a[i] : g[i] + 0.3f * (a[i] - g[i]);
    const float n = norm(g), r = norm(ref);
    if (!has_ref() || n < 700 || n > 1300) { since = now; return; }  // being shaken: say nothing new
    const float c = (g[0] * ref[0] + g[1] * ref[1] + g[2] * ref[2]) / (n * r);
    angle = acosf(c > 1 ? 1 : c < -1 ? -1 : c) * 57.29578f;
    if (up ? angle >= DOWN_DEG : angle <= UP_DEG) since = now;
    else if (now - since >= (up ? DOWN_MS : UP_MS)) up = !up, since = now;
  }

 private:
  static float norm(const float v[3]) { return sqrtf(v[0] * v[0] + v[1] * v[1] + v[2] * v[2]); }
  uint32_t since = 0;
};
