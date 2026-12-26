// Host test: c++ -std=c++17 -O2 -Wall -I src test/door_test.cpp -o /tmp/door_test && /tmp/door_test
#include <math.h>
#include <stdio.h>
#include <string.h>
#include <random>
#include "door.h"
#include "doorway.h"
#include "tilt.h"

static int bad = 0;
static void check(bool ok, const char *what, int line) {
  printf("%-4s %d: %s\n", ok ? "ok" : "FAIL", line, what);
  bad += !ok;
}
#define CHECK(c) check(c, #c, __LINE__)

struct World {  // the door as main.cpp sees it; next() every 10 ms until it asks for a move or ms have passed
  DoorLogic d;
  DoorIn in;
  uint32_t took = 0;
  World(bool known = true, bool open = true) { in.now = 0xFFFFF000u, in.known = known, in.open = open; }  // millis() wraps
  uint32_t &t = in.now;
  Act wait(uint32_t ms) {
    for (took = 0; took < ms; took += 10, t += 10) {
      Act a = d.next(in);
      if (a != Act::NONE) return a;
    }
    return Act::NONE;
  }
  void end(Act a, Ended e, bool moved = true) {
    if (e == Ended::DONE && a != Act::CLOSE) in.known = in.open = true;
    if (moved && a == Act::CLOSE) in.open = false;
    t += moved ? 5000 : 10;
    d.ended(a, e, t, in.known, moved);
  }
  void press() { d.press(t, in.known, in.open); }
  void dog(bool b) { in.present = b, in.clear = !b; }
};
static const uint32_t HOUR = 3600000;

static void logic() {
  puts("-- power-up");
  { World w(false, false); w.in.clear = false; w.d.begin(w.t, false);
    CHECK(w.wait(60000) == Act::HOME && w.took >= 5000 && w.took < 5100);  // opening doesn't wait for the sensor
    w.end(Act::HOME, Ended::DONE); w.in.clear = true;
    CHECK(w.wait(HOUR) == Act::NONE); }
  { World w; w.d.begin(w.t, true); CHECK(w.wait(HOUR) == Act::NONE); }
  { World w(false, false); w.d.begin(w.t, false);
    int n = 0;
    while (w.wait(60000) == Act::HOME) n++, w.end(Act::HOME, Ended::BLOCKED);
    CHECK(n == 3 && !strcmp(w.d.fault, "could not open"));
    CHECK(!w.d.close(w.t, false));
    w.d.open(w.t, false, true); CHECK(w.wait(1000) == Act::HOME);  // an open is never refused
    w.end(Act::HOME, Ended::DONE);
    w.press(); CHECK(!*w.d.fault && w.wait(HOUR) == Act::NONE); }
  puts("-- button");
  { World w(true, false); w.press(); CHECK(w.wait(1000) == Act::OPEN); }
  { World w; w.wait(5000); w.press(); CHECK(w.wait(10000) == Act::CLOSE); w.end(Act::CLOSE, Ended::DONE); CHECK(w.wait(HOUR) == Act::NONE); }
  { World w; w.in.clear = false; w.press(); CHECK(w.wait(20000) == Act::NONE);
    w.in.clear = true; CHECK(w.wait(2900) == Act::NONE);
    w.in.clear = false; CHECK(w.wait(1000) == Act::NONE);  // one more look restarts the 3 s
    w.in.clear = true; CHECK(w.wait(2900) == Act::NONE); CHECK(w.wait(200) == Act::CLOSE); }
  { World w; w.in.clear = false; w.press(); CHECK(w.wait(301000) == Act::NONE); w.in.clear = true; CHECK(w.wait(HOUR) == Act::NONE); }
  { World w; w.in.clear = false; w.press(); w.wait(1000); w.press(); w.in.clear = true; CHECK(w.wait(HOUR) == Act::NONE); }
  puts("-- a close that ends early");
  for (Ended e : {Ended::BLOCKED, Ended::FAILED}) {
    World w; w.d.auto_open = true; w.wait(5000); w.press(); CHECK(w.wait(10000) == Act::CLOSE); w.end(Act::CLOSE, e); w.in.clear = false;
    CHECK(w.wait(100) == Act::OPEN);  // at once, whatever the sensor says
    w.end(Act::OPEN, Ended::DONE); w.in.clear = true;
    CHECK(w.d.hold && w.wait(HOUR) == Act::NONE); }  // and never closes again by itself, even with auto on
  { World w; w.wait(5000); w.press(); w.wait(10000); w.in.clear = false; w.end(Act::CLOSE, Ended::DOORWAY);
    CHECK(w.wait(100) == Act::OPEN); w.end(Act::OPEN, Ended::DONE); CHECK(w.wait(60000) == Act::NONE);
    w.in.clear = true; CHECK(w.wait(60000) == Act::CLOSE && w.took >= 14900 && w.took < 15100); }  // asked for: tries again
  { World w; w.wait(5000); w.press(); w.wait(10000); w.end(Act::CLOSE, Ended::DOORWAY, false);  // refused before it moved
    CHECK(w.wait(2900) == Act::NONE); CHECK(w.wait(200) == Act::CLOSE); }
  { World w; w.wait(5000); w.press(); w.wait(10000); w.in.known = false; w.end(Act::CLOSE, Ended::FAILED); CHECK(w.wait(100) == Act::HOME); }
  { World w; w.d.auto_open = true; w.wait(5000); w.press(); w.wait(10000); w.end(Act::CLOSE, Ended::USER); CHECK(w.wait(HOUR) == Act::NONE);
    w.press(); CHECK(w.wait(100) == Act::OPEN); }
  { World w; int n = 0; w.wait(5000); w.press();
    while (w.wait(60000) == Act::CLOSE && n < 20) n++, w.end(Act::CLOSE, Ended::DOORWAY), CHECK(w.wait(100) == Act::OPEN), w.end(Act::OPEN, Ended::DONE);
    CHECK(n == 3 && !strncmp(w.d.fault, "oscillation", 11));
    CHECK(!w.d.close(w.t, true)); w.d.clear_fault(); CHECK(w.d.close(w.t, true)); }
  puts("-- a dog");
  { World w(true, false); w.dog(true); CHECK(w.wait(60000) == Act::NONE); }  // auto off
  { World w(true, false); w.d.auto_open = true; CHECK(w.wait(HOUR) == Act::NONE);
    w.dog(true); CHECK(w.wait(100) == Act::OPEN && w.took == 0); w.end(Act::OPEN, Ended::DONE);
    CHECK(w.wait(HOUR) == Act::NONE);  // stays open while the dog is there
    w.dog(false); CHECK(w.wait(60000) == Act::CLOSE && w.took >= 14900 && w.took < 15100);
    w.dog(true); w.end(Act::CLOSE, Ended::DOORWAY); CHECK(w.wait(100) == Act::OPEN); w.end(Act::OPEN, Ended::DONE);
    w.dog(false); CHECK(w.wait(60000) == Act::CLOSE); w.end(Act::CLOSE, Ended::DONE); CHECK(w.wait(HOUR) == Act::NONE); }
  { World w(true, false); w.d.auto_open = true, w.d.auto_close = false; w.dog(true); w.wait(100); w.end(Act::OPEN, Ended::DONE); w.dog(false);
    CHECK(w.wait(HOUR) == Act::NONE); }
  { World w(false, false); w.d.auto_open = true; w.dog(true); CHECK(w.wait(100) == Act::HOME); }
  { World w(true, false); w.d.auto_open = true; w.dog(true); w.wait(100); w.end(Act::OPEN, Ended::USER);
    CHECK(w.wait(HOUR) == Act::NONE);  // stopped by hand: not against that hand
    w.dog(false); w.wait(100); w.dog(true); CHECK(w.wait(100) == Act::OPEN); }  // a new arrival
  { World w(true, false); w.d.auto_open = true; w.dog(true);
    for (int i = 0; i < 3; i++) CHECK(w.wait(60000) == Act::OPEN), w.end(Act::OPEN, Ended::BLOCKED);
    CHECK(*w.d.fault && w.wait(HOUR) == Act::NONE);  // doesn't hammer
    w.dog(false); w.wait(100); w.dog(true); CHECK(w.wait(100) == Act::OPEN); }  // but a new dog gets a try
  { World w(true, false); w.d.auto_open = true; int n = 0;
    for (; n < 30 && !*w.d.fault; n++) {
      w.dog(true); w.wait(100); w.end(Act::OPEN, Ended::DONE); w.dog(false);
      if (w.wait(60000) == Act::CLOSE) w.end(Act::CLOSE, Ended::DONE); }
    CHECK(n == 10 && !strncmp(w.d.fault, "cycling", 7) && w.in.open && w.wait(HOUR) == Act::NONE); }
  puts("-- Home Assistant");
  { World w(true, false); w.d.auto_open = true; w.d.open(w.t, true, true); CHECK(w.wait(100) == Act::OPEN); w.end(Act::OPEN, Ended::DONE);
    CHECK(w.wait(HOUR) == Act::NONE);  // held
    CHECK(w.d.close(w.t, true)); CHECK(w.wait(10000) == Act::CLOSE); w.end(Act::CLOSE, Ended::DONE); CHECK(!w.d.hold); }
  { World w; w.wait(5000); w.d.close(w.t, true); w.wait(10000); w.d.open(w.t, true, true); w.end(Act::CLOSE, Ended::REPLACED);  // open during a close
    CHECK(w.wait(100) == Act::OPEN && w.took == 0); }
  { World w(false, false); w.d.close(w.t, false); CHECK(w.wait(100) == Act::HOME); w.end(Act::HOME, Ended::DONE); CHECK(w.wait(10000) == Act::CLOSE); }
  { World w; w.d.calibrate(w.t, true); CHECK(w.wait(100) == Act::CALIBRATE); w.end(Act::CALIBRATE, Ended::DONE); CHECK(w.wait(10000) == Act::CLOSE); }
  { World w; w.d.calibrate(w.t, false); w.wait(100); w.in.known = false; w.end(Act::CALIBRATE, Ended::FAILED); CHECK(w.wait(100) == Act::HOME); }
}

// A dog that comes up in the last 5 cm: the close finishes, then the door opens fully if the dog is still there.
static void late_dog() {
  puts("-- a dog in the last 5 cm");
  for (bool stays : {true, false}) {
    World w; w.d.auto_open = true; w.wait(5000); w.press(); CHECK(w.wait(10000) == Act::CLOSE);
    w.dog(true); w.end(Act::CLOSE, Ended::DONE); w.in.open = false; w.dog(stays);
    if (stays) CHECK(w.wait(100) == Act::OPEN);
    else CHECK(w.wait(HOUR) == Act::NONE);
  }
}

static void stow() {
  puts("-- the arm");
  { World w(true, false); w.d.auto_open = true; w.wait(1000); w.d.arm(w.t, true); CHECK(w.wait(100) == Act::STOW);
    w.end(Act::STOW, Ended::DONE); w.dog(true); CHECK(w.wait(HOUR) == Act::NONE);  // no dog, button or command moves it
    CHECK(!w.d.close(w.t, true)); w.d.open(w.t, true, true); CHECK(w.d.stowed && w.wait(HOUR) == Act::NONE);
    w.press(); CHECK(w.wait(100) == Act::STOW); w.end(Act::STOW, Ended::USER); CHECK(w.wait(HOUR) == Act::NONE);
    w.d.arm(w.t, false); w.in.open = true; w.dog(false);                         // down: still nothing, whoever asks for a close
    CHECK(w.d.stowed && !w.d.close(w.t, true)); CHECK(w.wait(HOUR) == Act::NONE);
    w.press(); CHECK(!w.d.stowed && w.wait(HOUR) == Act::NONE);                  // in charge again, held where it is
    w.press(); CHECK(w.wait(10000) == Act::CLOSE); }
  { World w; w.d.arm(w.t, true); w.wait(100); w.end(Act::STOW, Ended::DONE); w.in.open = false; w.d.arm(w.t, false);
    w.d.open(w.t, true, true); CHECK(!w.d.stowed && w.wait(100) == Act::OPEN); }  // an open also takes over
  { World w; w.wait(5000); w.press(); w.wait(10000); w.d.arm(w.t, true); w.end(Act::CLOSE, Ended::REPLACED); CHECK(w.wait(100) == Act::STOW); }
  { World w; w.d.arm(w.t, true); CHECK(w.wait(100) == Act::STOW); w.d.arm(w.t, false); w.end(Act::STOW, Ended::REPLACED); CHECK(w.wait(HOUR) == Act::NONE && w.d.stowed); }
  { World w(false, false); w.d.begin(w.t, false); w.d.arm(w.t, true); CHECK(w.wait(100) == Act::STOW); w.end(Act::STOW, Ended::BLOCKED);
    w.in.known = false; w.d.arm(w.t, false); CHECK(w.wait(HOUR) == Act::NONE); w.d.press(w.t, false, false); CHECK(w.wait(100) == Act::HOME); }
  { World w; int n = 0; w.wait(5000);  // Home Assistant asks again every minute against something solid
    for (; n < 30 && !*w.d.fault; n++) { w.d.close(w.t, true); if (w.wait(60000) != Act::CLOSE) break; w.end(Act::CLOSE, Ended::BLOCKED); w.wait(100); w.end(Act::OPEN, Ended::DONE); w.wait(60000); }
    CHECK(n == 3 && !strncmp(w.d.fault, "something", 9)); }
  ArmTilt a;
  uint32_t t = 0xFFFFFF00u;
  auto feed = [&](float x, float y, float z, int n) { float v[3] = {x, y, z}; for (int i = 0; i < n; i++, t += 100) a.update(v, t); return a.up; };
  CHECK(!feed(0, 0, 1000, 50));  // no reference: never up
  a.ref[0] = -1020, a.ref[1] = -10, a.ref[2] = -46;
  CHECK(!feed(-1020, -10, -46, 50)); CHECK(!feed(-900, -400, 0, 50));  // 24 degrees: not yet
  CHECK(!feed(0, -1000, 0, 5)); CHECK(!feed(-1020, 0, 0, 30));         // a knock
  CHECK(feed(0, -1000, 0, 30)); CHECK(feed(-900, -400, 0, 100));        // up, and still up at 24
  CHECK(!feed(-1020, 0, 0, 60));
  CHECK(!feed(0, -200, 0, 50));  // free fall or shaking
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
  for (float shift : {0.6f, -0.6f}) {  // the whole view comes back shifted after a restart (seen 2026-12-20)
    Doorway a; run(a, 1000, 18);
    Doorway b; b.restore(a.det.bg, a.det.var);
    CHECK(run(b, 50, 18 + shift) == Doorway::ALIGN_FRAMES - 1);  // empty: clear once it is lined up, and no false open
    Doorway c; c.restore(a.det.bg, a.det.var);
    CHECK(run(c, 20, 18 + shift, 3) == 20);        // a dog there at the restart is still one
  }
  for (float off : {-0.5f, 0.5f, -18.0f}) {  // the first frame alone is off as a whole, or nonsense
    Doorway a; run(a, 1000, 18);
    Doorway b; b.restore(a.det.bg, a.det.var);
    run(b, 1, 18 + off);
    bool dog = false;
    for (int n = 0; n < 50; n++) run(b, 1, 18), dog |= b.last.present || b.last.occupied;
    CHECK(!dog && b.clear(t - 100));
  }
}

// presence2.h [7]: a close after a long cold open. The open view cools the room 1.5 C and the doorway column (col 3)
// 3 C; the detector learns that. Closing, the panel brings the closed scene back (less the room's cooling). That is
// more than near_cap covers, so it reads "occupied" and the door stays open. A dog by the door near closed must too,
// also a small one (1 C) in the column that cooled most.
static void panel() {
  puts("-- the panel coming back after a cold open");
  std::mt19937 rng(2);
  std::normal_distribution<float> nz(0, 0.26f);
  float f[64];
  auto scene = [&](float frac, float cool, float dog, bool col3 = false) {  // frac: how far open
    for (int i = 0; i < 64; i++) {
      int r = i / 8, c = i % 8;
      float closed_v = 18 + (r >= 6 ? 0.6f : 0), open_v = closed_v - cool - (c == 3 && r >= 3 ? 1.5f * cool / 1.5f : 0);
      float seen = frac > 0.3f ? open_v : open_v + (closed_v - cool - open_v) * (1 - frac / 0.3f);  // the panel covers the view
      if (r >= 5 && c >= 3 && c <= 5) seen = frac > 0.3f ? open_v : closed_v - cool + 0.0f * frac;  // the panel itself, near closed
      f[i] = roundf((seen + nz(rng) + (dog && (col3 ? i == 27 || i == 35 : i == 33 || i == 34 || i == 41) ? dog : 0)) * 4) / 4;
    }
  };
  for (int use_pos = 0; use_pos < 2; use_pos++)
    for (float dog : {0.0f, 1.5f, -1.0f}) {  // < 0: in col 3
      Doorway d;
      uint32_t t = 0;
      d.warming = false;
      for (int n = 0; n < 600; n++, t += 100) { scene(0, 0, 0); d.frame(f, t, true, true, true, use_pos ? 0 : -1); }
      for (int n = 0; n < 6000; n++, t += 100) {  // open 10 minutes, cooling over the first 5
        scene(1, fminf(1.5f, n / 2000.0f), 0); d.frame(f, t, false, true, true, use_pos ? 1 : -1);
      }
      int occ = 0;
      for (int n = 0; n <= 70; n++, t += 100) {  // a 7 s close; a dog arrives at the door for the last 2 s if dog
        float frac = 1 - n / 70.0f;
        scene(frac, 1.5f, n > 50 ? fabsf(dog) : 0, dog < 0); d.frame(f, t, false, true, false, use_pos ? frac : -1);
        if (n > 50) occ += !d.clear(t);
      }
      printf("     position %s, dog %.1f C: occupied in %d of the last 20 frames\n", use_pos ? "known" : "unknown", dog, occ);
      if (dog) CHECK(occ >= 10);  // a dog is, either way
    }
}

// A real cold morning (2026-12-22, test/data/warm-view.txt.gz: ms, phase, position, 64 pixels as (C + 16) x 4). At 184 s a
// person and dogs passed and the view stayed warmer; a camera shows the doorway empty from about 240 s. The door stood open
// until the owner had the doorway learned again (767 s), and three closes turned back on the arriving panel.
static void nearly() {
  puts("-- the last 5 cm");
  CHECK(nearly_shut(5366, 5366, true));
  CHECK(nearly_shut(5366 - 1510, 5366, true));
  CHECK(!nearly_shut(5366 - 1511, 5366, true));
  CHECK(!nearly_shut(0, 5366, true));
  CHECK(!nearly_shut(5366, 0, true));       // closed position not known
  CHECK(!nearly_shut(5366, 5366, false));   // position not known
}

static void morning() {
  puts("-- a view that changed for good");
  FILE *f = popen("gzip -dc test/data/warm-view.txt.gz", "r");
  Doorway d;
  d.warming = false;
  long ms, frames = 0;
  int p, v, freed = -1, late = 0;
  char ph, was_ph = '?';
  bool learned = false, was = false, closing = false;
  while (f && fscanf(f, "%ld %c %d", &ms, &ph, &p) == 3) {
    float t[64];
    for (float &x : t) { if (fscanf(f, "%d", &v) != 1) break; x = v / 4.0f - 16; }
    if (!learned && ms >= 767000) learned = true, d.relearn();
    if (ph == 'c') closing = true;
    else if (ph == 'O' || (ph == 'C' && was_ph == 'C')) closing = false;
    const float frac = fminf(1, fmaxf(0, p / -5366.0f));
    d.frame(t, ms, ph == 'C', true, ph == 'C' || ph == 'O', frac);
    if (freed < 0 && ms > 240000 && !d.last.occupied) freed = ms;
    if (closing && frac < 0.2f && d.last.occupied && !was) late++;
    was = d.last.occupied, was_ph = ph, frames++;
  }
  if (f) pclose(f);
  printf("     %ld frames; clear again at %d s; closes turned back near shut: %d\n", frames, freed / 1000, late);
  CHECK(frames > 13000);
  CHECK(freed > 0 && freed < 184000 + 240000);
  CHECK(late == 0);
}

// A dog opens the door again 6 s after it closed, twice on a cold morning (test/data/reopened.txt.gz, lines as in
// warm-view). After that nobody is there: the panel only warms back, up to 1.2 C in half a minute.
static void reopened() {
  puts("-- opened again while the closed door still warms back");
  FILE *f = popen("gzip -dc test/data/reopened.txt.gz", "r");
  Doorway d;
  d.warming = false;
  long ms, frames = 0;
  int p, v, dog = 0, empty = 0;
  char ph;
  while (f && fscanf(f, "%ld %c %d", &ms, &ph, &p) == 3) {
    float t[64];
    for (float &x : t) { if (fscanf(f, "%d", &v) != 1) break; x = v / 4.0f - 16; }
    d.frame(t, ms, ph == 'C', true, ph == 'C' || ph == 'O', fminf(1, fmaxf(0, p / -5366.0f)));
    if (ph == 'C') (ms < 400000 ? dog : empty) += d.last.present;
    frames++;
  }
  if (f) pclose(f);
  printf("     %ld frames; closed: a dog seen in %d, one that wasn't there in %d\n", frames, dog, empty);
  CHECK(frames > 12000);
  CHECK(dog > 0);
  CHECK(empty == 0);
}

// First closes after a cold start (2026-12-22, test/data/cold-start.txt.gz: "# ...", then lines as in warm-view). The
// sensor had learned the doorway with the door fully open. The real closes stopped on the panel's own warmth; these are
// their moving parts put together. Only the first goes all the way.
static void cold_start() {
  puts("-- the first close after a cold start");
  for (float dog : {0.0f, 1.0f, 1.5f, 3.0f}) {
    FILE *f = popen("gzip -dc test/data/cold-start.txt.gz", "r");
    char line[600];
    Doorway *d = nullptr;
    int wrong = 0, runs = 0, shut = 0, n_shut = 0, false_presence = 0, seen = 0, lost = 0;
    uint32_t end = 0;
    while (f && fgets(line, sizeof line, f)) {
      if (line[0] == '#') { delete d; d = new Doorway; runs++, n_shut = 0; continue; }
      char *at = line;
      uint32_t t = 100000 + strtoul(at, &at, 10);
      char ph = *++at;
      int p = strtol(at + 1, &at, 10);
      float px[64];
      for (float &x : px) x = strtol(at, &at, 10) / 4.0f - 16;
      if (d->warming) { d->frame(px, t - 95000, false, true, true, 1); CHECK(!d->first_close(t - 95000)); }
      // A dog walks up with the door halfway and stays.
      if (dog && ph != 'O' && p > -7000) for (int i : {33, 34, 41, 42}) px[i] += dog;
      bool closed = ph == 'C';
      d->frame(px, t, closed, true, ph != 'c', fminf(1, fmaxf(0, p / -5366.0f)));
      wrong += d->first_close(t) != (d->det.ready && !closed);
      if (!dog && ph != 'O') false_presence += d->last.present;
      if (closed && n_shut++ >= 5) shut++, seen += d->last.present;
      if (dog && ph == 'c' && p > -5000) lost += d->clear(t);
      end = t;
    }
    if (f) pclose(f);
    printf("     dog %.1f C: %d closes; false presence %d frames; shut %d frames, dog seen in %d; moving with a dog, called clear %d\n", dog, runs, false_presence, shut, seen, lost);
    CHECK(runs == 3 && shut > 15 && end);
    CHECK(wrong == 0);  // it ends with the door shut
    CHECK(false_presence == 0);
    if (dog) CHECK(seen == shut);  // it is still there when the door is shut, which then opens fully
    delete d;
  }
}

int main() {
  cold_start();
  nearly();
  morning();
  reopened();
  panel();
  logic();
  stow();
  late_dog();
  sensor();
  printf(bad ? "%d FAILED\n" : "all passed\n", bad);
  return bad != 0;
}
