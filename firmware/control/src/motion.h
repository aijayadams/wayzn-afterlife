// One leg of a move: speed profile, speed control and the decision to stop. No hardware here, so test/motion_test.cpp
// runs it against a simulated motor. Distances are encoder counts in the direction of the move; speeds are counts/s.
//
// Measured with the panel off the drive (2026-12-19): 20 / 30 / 40 % duty give about 160 / 350 / 500 counts/s at
// 220-250 mA. At either end of its travel the drive cuts its own current, so "stopped with no current" is an end (or
// a loose motor wire: the caller must check where it is) and "stopped, or slow, with current" is something in the way.
#pragma once
#include <math.h>
#include <stdint.h>

struct LegConfig {
  float speed = 800;        // cruising speed
  float accel = 1600;       // counts/s^2, both ways
  float creep = 200;        // speed of the last few counts
  float max_duty = 85;      // %
  float limit_ma = 500;     // smoothed current that means "blocked", once up to speed
  float fast_ma = 850;      // unsmoothed, held 10 ms
  // An open may be pushed: an impatient dog shoves the panel while it opens (2026-12-20, camera). Opening can't squeeze
  // a dog, so a rise above the move's normal doesn't stop it. The guards against a real jam stay: the current limit,
  // the peak, no progress, and a push that lasts longer than push_max_s, which is more than any dog's shove.
  bool push_ok = false;
  float push_max_s = 2.0f;
  float push_slow_s = 1.0f;  // how long it may run much slower than asked while pushed (0.15 s otherwise)
};

enum class Leg { RUNNING, ARRIVED, END, BLOCKED };

// Something in the way, or just a stiffer door? Both draw more current than the learned normal. A stiffer door does
// so from the start and all the way, so each move first takes that extra as its own baseline; something in the way shows
// as a rise above it. A soft pillow's push builds over 2-4 s (measured), so the baseline may rise only slowly with
// distance, and never by more than MAX_EXTRA_MA in all: beyond that the door is out of order, not just stiff.
class LoadWatch {
 public:
  static constexpr float SETTLE_S = 0.5f, RISE_PER_COUNT = 0.005f, MAX_EXTRA_MA = 150;
  float top = 0;    // the largest rise above the baseline so far, mA
  float extra = 0;  // the baseline: how much more than the learned normal this move takes, mA
  // Call once up to speed. True = something is in the way.
  bool blocked(float dt, int moved, float ma, float normal, float margin) {
    float d = ma - normal;
    if (t < SETTLE_S) extra = t == 0 ? d : extra + (d - extra) * dt / (0.15f + dt);
    else if (d < extra) extra += (d - extra) * dt / (1.0f + dt);
    else extra = fminf(d, extra + RISE_PER_COUNT * (moved - last));
    extra = fminf(extra, MAX_EXTRA_MA);
    t += dt, last = moved;
    if (t >= SETTLE_S) top = fmaxf(top, d - extra);
    return d > extra + margin;
  }

 private:
  float t = 0;
  int last = 0;
};

class LegControl {
 public:
  LegControl(const LegConfig &c, int goal) : cfg(c), goal(goal) {}

  // Call about every millisecond. moved: counts so far; ma: motor current. Sets duty (%).
  // normal_ma: what this stretch usually takes at this speed (0 = not known); margin_ma: see LoadWatch.
  Leg step(uint32_t us, int moved, float ma, float normal_ma = 0, float margin_ma = 0) {
    if (!started) {
      started = true;
      t_us = prog_us = win_us = us;
      return state;
    }
    float dt = (us - t_us) / 1e6f;
    t_us = us;
    if (dt <= 0 || state != Leg::RUNNING) return state;
    run_s += dt;
    smooth_ma += (ma - smooth_ma) * dt / (0.050f + dt);
    if (us - win_us >= 20000) {  // speed over 20 ms slices, lightly filtered
      float v = (moved - win_moved) / ((us - win_us) / 1e6f);
      speed += (v - speed) * 0.5f;
      win_us = us, win_moved = moved;
    }

    int left = goal - moved;
    if (left <= STOP_SHORT) return finish(Leg::ARRIVED, "arrived");
    fast_s = ma > cfg.fast_ma ? fast_s + dt : 0;
    if (fast_s >= 0.010f) return finish(Leg::BLOCKED, "current peak");
    if (moved - prog >= 5) prog = moved, prog_us = us;
    if (run_s > 0.35f && us - prog_us > 200000)
      return smooth_ma < END_MA ? finish(Leg::END, "stopped, no current") : finish(Leg::BLOCKED, "stopped, still drawing current");
    if (run_s > 0.5f) {
      // Speeding up takes extra current: allow it until 0.25 s after reaching speed.
      float limit = cfg.limit_ma + (cruise_s < 0.25f ? START_EXTRA_MA : 0);
      if (smooth_ma > limit) return finish(Leg::BLOCKED, "current over the limit");
      bool rose = normal_ma > 0 && cruise_s >= 0.25f && load.blocked(dt, moved, smooth_ma, normal_ma, margin_ma);
      if (rose && !cfg.push_ok) return finish(Leg::BLOCKED, "current rose above this move's normal");
      push_now = rose ? push_now + dt : fmaxf(0, push_now - dt);  // a push, and how long it has gone on (eases off when it stops)
      if (rose) pushed_s += dt;
      if (push_now > cfg.push_max_s) return finish(Leg::BLOCKED, "pushed for too long: stuck");
      slow_s = speed < 0.5f * want && smooth_ma >= END_MA ? slow_s + dt : 0;
      if (slow_s >= (cfg.push_ok && push_now > 0 ? cfg.push_slow_s : 0.15f)) return finish(Leg::BLOCKED, "much slower than asked");
    }

    float brake = sqrtf(2 * cfg.accel * left);  // slow enough to stop in what's left
    float top = fmaxf(cfg.creep, fminf(cfg.speed, brake));
    want = fminf(want + cfg.accel * dt, top);
    if (want >= top) cruise_s += dt;
    float err = want - speed;
    integral = fmaxf(-20, fminf(20, integral + KI * err * dt));
    duty = fmaxf(0, fminf(cfg.max_duty, 10.5f + want / 17.5f + KP * err + integral));
    return state;
  }

  float duty = 0, speed = 0, want = 0, smooth_ma = 0;
  float pushed_s = 0;  // time this leg spent pushed (push_ok), for the log
  const char *why = "";
  LoadWatch load;

 private:
  static constexpr int STOP_SHORT = 4;  // it coasts a few counts at creep speed
  static constexpr float KP = 0.02f, KI = 0.15f, END_MA = 60, START_EXTRA_MA = 150;
  Leg finish(Leg s, const char *w) {
    duty = 0, state = s, why = w;
    return s;
  }
  LegConfig cfg;
  int goal, prog = 0, win_moved = 0;
  bool started = false;
  uint32_t t_us = 0, prog_us = 0, win_us = 0;
  float run_s = 0, integral = 0, fast_s = 0, slow_s = 0, cruise_s = 0, push_now = 0;
  Leg state = Leg::RUNNING;
};
