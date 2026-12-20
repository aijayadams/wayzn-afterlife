// Host test: c++ -std=c++17 -O2 -Wall -I src test/door_test.cpp -o /tmp/door_test && /tmp/door_test
#include <math.h>
#include <stdio.h>
#include <random>
#include "door.h"
#include "doorway.h"

static int bad = 0;
#define CHECK(c) do { bool k = (c); printf("%-4s %s\n", k ? "ok" : "FAIL", #c); bad += !k; } while (0)

struct World {  // runs next() every 10 ms until it asks for a move or ms have passed
  DoorLogic d;
  uint32_t t = 0xFFFFF000u;  // millis() wraps
  bool known = true, clear = true;
  uint32_t took = 0;
  Act wait(uint32_t ms) {
    for (took = 0; took < ms; took += 10, t += 10) {
      Act a = d.next(t, known, clear);
      if (a != Act::NONE) return a;
    }
    return Act::NONE;
  }
  void end(Act a, Ended e) { d.ended(a, e, t, known); }
};

static void logic() {
  puts("-- power-up");
  { World w; w.known = false, w.clear = false; w.d.begin(w.t, false);
    CHECK(w.wait(60000) == Act::HOME && w.took >= 5000 && w.took < 5100);  // opening doesn't wait for the sensor
    w.known = true; w.end(Act::HOME, Ended::DONE);
    CHECK(w.wait(600000) == Act::NONE); }
  { World w; w.d.begin(w.t, true); CHECK(w.wait(600000) == Act::NONE); }
  { World w; w.known = false; w.d.begin(w.t, false);
    int n = 0;
    while (w.wait(60000) == Act::HOME) n++, w.end(Act::HOME, Ended::BLOCKED);
    CHECK(n == 3 && w.d.fault);
    w.d.press(w.t, false, false);
    CHECK(w.wait(1000) == Act::HOME && !w.d.fault); }
  { World w; w.known = false; w.d.begin(w.t, false); w.wait(6000); w.end(Act::HOME, Ended::USER);
    CHECK(w.wait(600000) == Act::NONE); }
  puts("-- button");
  { World w; w.d.press(w.t, true, false); CHECK(w.wait(1000) == Act::OPEN); }
  { World w; w.d.press(w.t, true, true); CHECK(w.wait(10000) == Act::CLOSE && w.took >= 3000 && w.took < 3100); }
  { World w; w.clear = false; w.d.press(w.t, true, true); CHECK(w.wait(20000) == Act::NONE);
    w.clear = true; CHECK(w.wait(2900) == Act::NONE);
    w.clear = false; CHECK(w.wait(1000) == Act::NONE);  // one more look restarts the 3 s
    w.clear = true; CHECK(w.wait(2900) == Act::NONE); CHECK(w.wait(200) == Act::CLOSE); }
  { World w; w.clear = false; w.d.press(w.t, true, true); CHECK(w.wait(301000) == Act::NONE); w.clear = true;
    CHECK(w.wait(600000) == Act::NONE); }
  { World w; w.d.press(w.t, true, true); w.wait(1000); w.d.press(w.t, true, true); CHECK(w.wait(600000) == Act::NONE); }
  { World w; w.d.press(w.t, true, true); w.wait(1000); w.known = false; CHECK(w.wait(600000) == Act::NONE); }
  puts("-- a close that ends early");
  for (Ended e : {Ended::DOORWAY, Ended::BLOCKED, Ended::FAILED}) {
    World w; w.d.press(w.t, true, true); w.wait(10000); w.end(Act::CLOSE, e); w.clear = false;
    CHECK(w.wait(100) == Act::OPEN);  // at once, occupied or not
    w.end(Act::OPEN, Ended::DONE); w.clear = true;
    CHECK(w.wait(3600000) == Act::NONE); }  // and never closes again by itself
  { World w; w.d.press(w.t, true, true); w.wait(10000); w.known = false; w.end(Act::CLOSE, Ended::FAILED);
    CHECK(w.wait(100) == Act::HOME); }
  { World w; w.d.press(w.t, true, true); w.wait(10000); w.end(Act::CLOSE, Ended::USER); CHECK(w.wait(600000) == Act::NONE);
    w.d.press(w.t, true, false); CHECK(w.wait(100) == Act::OPEN); }
}

static void sensor() {
  puts("-- doorway sensor");
  std::mt19937 rng(1);
  std::normal_distribution<float> nz(0, 0.26f);
  uint32_t t = 0xFFFF0000u;
  float f[64];
  auto run = [&](Doorway &d, int frames, float base, float dog = 0, bool closed = false) {
    int occ = 0;
    for (int n = 0; n < frames; n++, t += 100) {
      for (int i = 0; i < 64; i++) f[i] = roundf((base + nz(rng) + (dog && (i == 27 || i == 28 || i == 35) ? dog : 0)) * 4) / 4;
      d.frame(f, t, closed, true, true);
      occ += !d.clear(t);
    }
    return occ;
  };
  { Doorway d; CHECK(!d.clear(t));
    CHECK(run(d, 899, 18) == 899); CHECK(d.warming);
    run(d, 40, 18); CHECK(!d.warming && d.clear(t));
    CHECK(run(d, 3000, 18) == 0);
    run(d, 10, 18, 3); CHECK(!d.clear(t));  // a dog, seen within a second
    run(d, 60, 18); CHECK(d.clear(t));
    CHECK(!d.clear(t + 600));  // no frames for over half a second
    run(d, 5, 18); CHECK(d.clear(t));
    for (int n = 0; n < 40; n++, t += 100) d.frame(f, t, false, true, true);  // stuck on one frame
    CHECK(!d.clear(t)); }
  { Doorway a; run(a, 1000, 18);
    Doorway b; b.restore(a.det.bg, a.det.var);
    run(b, 10, 18, 3); CHECK(!b.clear(t));  // a dog there at a restart is still a dog
    run(b, 60, 18); CHECK(b.clear(t)); }
}

int main() {
  logic();
  sensor();
  printf(bad ? "%d FAILED\n" : "all passed\n", bad);
  return bad != 0;
}
