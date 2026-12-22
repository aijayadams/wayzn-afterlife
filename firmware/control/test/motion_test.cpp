// Host test: c++ -std=c++17 -O2 -Wall -I src test/motion_test.cpp -o /tmp/motion_test && /tmp/motion_test
#include "loads.h"
#include "motion.h"
#include <stdio.h>
#include <stdlib.h>
#include <initializer_list>
#include <random>

static std::minstd_rand noise;  // the same numbers on every system, unlike rand()

// A simulated drive, fitted to the real one's no-load runs: speed follows duty with a lag; current is friction plus
// what it takes to accelerate, or to push. end_at: the end switch opens. wall_at: something solid. drag: extra load.
struct Sim {
  double pos = 0, v = 0, ma = 0;
  double end_at = 1e9, wall_at = 1e9, drag_from = 1e9, drag_ma = 0, push_from = 1e9, push_to = 1e9, push_ma = 0, gain = 17.5;
  bool wire_off = false;
  void step(double duty, double dt) {
    bool cut = wire_off || pos >= end_at;
    double vt = duty > 10.5 ? (duty - 10.5) * gain : 0, load = (pos >= drag_from ? drag_ma : 0) + (pos >= push_from && pos < push_to ? push_ma : 0);
    if (cut) { vt = 0; }
    vt = fmax(0, vt - load * 1.5);
    double tau = cut ? 0.01 : 0.05;
    v += (vt - v) * dt / tau;
    if (pos >= wall_at) v = 0;
    pos += v * dt;
    double emf = v / 17.5;
    ma = cut ? 0 : fmax(0, 220 + load + (duty - 10.5 - emf) * 12);
    if (duty <= 0) ma = 0;
    ma *= 1 + 0.6 * ((noise() % 200) / 100.0 - 1);  // the real readings swing about this much
  }
};
struct Out { Leg s; double pos, t, vmax, dmax; const char *why; float normal; };
static Out run(Sim m, int goal, LegConfig c = {}, float normal = 0, float margin = 0) {
  LegControl l(c, goal);
  Out o{Leg::RUNNING, 0, 0, 0, 0, "", 0};
  double sum = 0;
  int cnt = 0;
  uint32_t us = 0xFFFFF000u;  // micros() wraps during the run
  while (o.t < 120) {
    o.s = l.step(us, (int)floor(m.pos), m.ma, normal, margin);
    if (o.s != Leg::RUNNING) break;
    if (o.t > 1) sum += l.smooth_ma, cnt++;
    m.step(l.duty, 0.0012);
    us += 1200, o.t += 0.0012;
    o.vmax = fmax(o.vmax, m.v), o.dmax = fmax(o.dmax, l.duty);
  }
  for (int i = 0; i < 100; i++) m.v *= 0.9, m.pos += m.v * 0.0012;  // brake
  o.pos = m.pos, o.why = l.why, o.normal = cnt ? sum / cnt : 0;
  return o;
}
static int bad = 0;
static void check(const char *name, const Out &o, bool ok) {
  static const char *n[] = {"RUNNING", "ARRIVED", "END", "BLOCKED"};
  printf("%-4s %-34s %-8s at %7.1f after %5.2f s, top %4.0f/s, duty max %2.0f %%  (%s)\n", ok ? "ok" : "FAIL", name,
         n[(int)o.s], o.pos, o.t, o.vmax, o.dmax, o.why);
  bad += !ok;
}
// A recorded run through LoadWatch, with add mA of extra drag. Returns the count where it said "blocked", or -1.
static int replay(const LoadRun &r, float margin, float add = 0, float *extra = nullptr) {
  LoadWatch w;
  const float dt = 0.0012f;
  int i = 0;
  for (float t = 1.0f; t < r.p[r.n - 1].t; t += dt) {
    while (i + 2 < r.n && r.p[i + 1].t < t) i++;
    const LoadPoint &a = r.p[i], &b = r.p[i + 1];
    float f = (t - a.t) / fmaxf(b.t - a.t, 0.01f), moved = a.moved + (b.moved - a.moved) * f;
    float x = r.dir ? 45 + moved : 13270 - moved, s = fmaxf(0, fminf(30.99f, x * 32 / 13558 - 0.5f));
    const float *n = kMorning[r.speed_i][r.dir];
    if (w.blocked(dt, moved, a.ma + (b.ma - a.ma) * f + add, n[(int)s] + (n[(int)s + 1] - n[(int)s]) * (s - (int)s), margin + (r.dir && x > 13424 - 450 ? 70 : 0))) return moved;
    if (extra) *extra = w.extra;
  }
  return -1;
}
static void recorded() {
  for (const LoadRun &r : kRuns)
    for (float add : {-40.0f, 0.0f, 80.0f}) {  // an easier or a stiffer door: neither may matter
      float extra = 0;
      int at = replay(r, r.dir ? 90 : 150, add, &extra);
      bool ok = r.blocked ? at > 0 : at < 0;
      printf("%-4s recorded: %-28s %+3.0f mA  %s %d of %d (baseline %+.0f mA)\n", ok ? "ok" : "FAIL", r.name, add,
             at < 0 ? "ran through" : "blocked at", at, r.p[r.n - 1].moved, extra);
      bad += !ok;
    }
  // far out of order, not just stiff: stops even though the extra load is steady
  int at = replay(kRuns[2], 90, 300);
  printf("%-4s recorded: +300 mA all the way: blocked at %d\n", at > 0 ? "ok" : "FAIL", at);
  bad += at <= 0;
}
int main() {
  recorded();
  Out o;
  for (int g : {100, 1000, 6000, 13500}) {
    o = run({}, g);
    check("free move", o, o.s == Leg::ARRIVED && fabs(o.pos - g) < 12 && o.vmax < 1000);
  }
  for (double gain : {13.0, 22.0}) {  // stiffer or easier drive than measured
    Sim m; m.gain = gain;
    o = run(m, 6000);
    check("drive off the measured curve", o, o.s == Leg::ARRIVED && fabs(o.pos - 6000) < 15 && o.vmax < 1050);
  }
  { Sim m; m.end_at = 5000; o = run(m, 15000); check("end switch", o, o.s == Leg::END && fabs(o.pos - 5000) < 30); }
  { Sim m; m.end_at = 0; o = run(m, 15000); check("already at the end", o, o.s == Leg::END && o.pos < 5 && o.t < 1); }
  { Sim m; m.wire_off = true; o = run(m, 150); check("loose motor wire", o, o.s == Leg::END && o.pos < 5 && o.t < 1); }
  { Sim m; m.wall_at = 3000; o = run(m, 6000); check("solid obstruction", o, o.s == Leg::BLOCKED && o.pos < 3005); }
  { Sim m; m.wall_at = 0; o = run(m, 6000); check("blocked from the start", o, o.s == Leg::BLOCKED && o.t < 1); }
  { Sim m; m.drag_from = 3000, m.drag_ma = 350; o = run(m, 9000); check("heavy drag", o, o.s == Leg::BLOCKED && o.pos < 3400); }
  { Sim m; m.drag_from = 0, m.drag_ma = 80; o = run(m, 6000); check("light drag (a panel) is fine", o, o.s == Leg::ARRIVED); }
  { LegConfig c; c.limit_ma = 700, c.fast_ma = 1000; Sim m; m.drag_from = 0, m.drag_ma = 180; o = run(m, 6000, c);
    check("real panel load, 700 mA limit", o, o.s == Leg::ARRIVED); }
  { LegConfig c; c.limit_ma = 700, c.fast_ma = 1000; Sim m; m.drag_from = 0, m.drag_ma = 180, m.wall_at = 3000; o = run(m, 6000, c);
    check("panel, solid obstruction, 700 mA", o, o.s == Leg::BLOCKED && o.t < 5); }
  // The learned normal, learned the way the door does it: the average over a free run.
  LegConfig p;
  p.limit_ma = 850, p.fast_ma = 1050;
  Sim panel;
  panel.drag_from = 0, panel.drag_ma = 100;
  float n = run(panel, 13000, p).normal;
  printf("     simulated panel: normal %.0f mA\n", n);
  o = run(panel, 13000, p, n, 90);
  check("learned: free run", o, o.s == Leg::ARRIVED);
  { Sim m = panel; m.wall_at = 3000; o = run(m, 6000, p, n, 90);
    check("learned: solid obstruction", o, o.s == Leg::BLOCKED && o.pos > 2990 && o.pos < 3005); }
  { Sim m = panel; m.push_from = 3000, m.push_ma = 110; o = run(m, 9000, p);
    check("soft push, fixed limit misses it", o, o.s == Leg::ARRIVED);
    o = run(m, 9000, p, n, 90);
    check("learned: soft push", o, o.s == Leg::BLOCKED && o.pos > 2990 && o.pos < 3300); }
  { LegConfig c; c.speed = 250; Sim m; m.end_at = 200; o = run(m, 400, c); check("slow touch of an end", o, o.s == Leg::END); }
  // Opening, push_ok: a dog shoving the panel doesn't stop it; a real jam still does.
  LegConfig q = p;
  q.push_ok = true;
  for (double ma : {110.0, 140.0}) {  // peaks near 700 mA smoothed, as a real dog's shove did, and near 770; the limit is 850
    Sim m = panel; m.push_from = 3000, m.push_to = 3600, m.push_ma = ma; o = run(m, 9000, q, n, 150);
    check(ma < 150 ? "open: shove, kept going" : "open: hard shove, kept going", o, o.s == Leg::ARRIVED);
  }
  { Sim m = panel; m.push_from = 3000, m.push_to = 3600, m.push_ma = 300; o = run(m, 9000, q, n, 150);
    check("open: shove past the 850 mA limit stops", o, o.s == Leg::BLOCKED && o.pos < 3600); }
  { Sim m = panel; m.push_from = 3000, m.push_ma = 120; o = run(m, 9000, q, n, 150);
    check("open: push that never ends", o, o.s == Leg::BLOCKED && o.pos < 6000); }
  { Sim m = panel; m.wall_at = 3000; o = run(m, 6000, q, n, 150);
    check("open: jammed solid", o, o.s == Leg::BLOCKED && o.pos < 3005 && o.t < 5); }
  { Sim m = panel; m.drag_from = 3000, m.drag_ma = 400; o = run(m, 9000, q, n, 150);
    check("open: heavy drag", o, o.s == Leg::BLOCKED && o.pos < 4500); }
  printf(bad ? "%d FAILED\n" : "all passed\n", bad);
  return bad != 0;
}
