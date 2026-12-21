// Host tests for the pure logic, run against real captures:
//   c++ -std=c++17 -I../src host_test.cpp -o /tmp/host_test && /tmp/host_test <capture.log>...
// 1. Feeds every channel-B (STM -> host) byte of each capture to stm::Parser and prints the
//    events, so the parse can be checked by eye.
// 2. Unit checks on known lines, on the detector with synthetic frames, and on the drift watch.
// The detector's own tests (synthetic and the committed camera-labelled captures) are
// test/detector_test.cpp.
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <string>
#include "stm_parse.h"
#include "presence2.h"
#include "drift.h"
#include "closed_end.h"
#include "quick_zero.h"

static int fails = 0;
#define CHECK(c) do { if (!(c)) { printf("FAIL %s:%d %s\n", __FILE__, __LINE__, #c); fails++; } } while (0)

static stm::Parser feedStr(const char *s, int *events, int nev) {
  stm::Parser p;
  for (int i = 0; i < nev; i++) events[i] = 0;
  for (const char *c = s; *c; c++) events[p.feed(*c)]++;
  return p;
}

static void unit() {
  int ev[6];
  stm::Parser p = feedStr("EU3Z0%1BH0;1E0v0=FFFFFFB8p3514K\r\n", ev, 6);
  CHECK(ev[stm::STATUS] == 1);
  CHECK(p.st.U == 0x0E && p.st.Z == 3 && p.st.p == -72 && p.st.K == 0x3514 && p.st.H == 0x1B);
  CHECK(p.version == 0x1E0);
  p = feedStr("1BU0ZFFFE7960%226H0;1E0v0=FFFFFE50p0K\r\n", ev, 6);
  CHECK(p.st.U == 0x1B && p.st.dest == -100000 && p.st.p == -432);
  p = feedStr("@@0U0Z0%0H0;1E0v0=0{0^0(0)4`0#4U0Z0%1BH0;1E0v0=0p0K\r\n", ev, 6);
  CHECK(ev[stm::BOOT] == 1 && ev[stm::MOVE] == 1 && ev[stm::STATUS] == 1 && p.st.U == 4);
  p = feedStr("0{FFFFCB9F^1C(11A)1D`1C#", ev, 6);
  CHECK(ev[stm::MOVE] == 1 && p.mv.pos == -13409 && p.mv.state == 0x1D);
  p = feedStr("11606\r\n", ev, 6);
  CHECK(ev[stm::REPLY] == 1 && p.reply == 11606);
  p = feedStr("-6143\r\n", ev, 6);
  CHECK(ev[stm::REPLY] == 1 && p.reply == -6143);
  p = feedStr("1E0v", ev, 6);
  CHECK(p.version == 0x1E0 && ev[stm::REPLY] == 0);
  p = feedStr("~", ev, 6);
  CHECK(ev[stm::WIPED] == 1);
  // A status line broken by a garbage byte must not produce a bogus STATUS.
  p = feedStr("4U0Z0%1C", ev, 6);
  p.feed('\0');
  CHECK(p.st.U == -1);

  CHECK(stm::phase(0x0E) == stm::PH_CLOSED && stm::phase(0x0F) == stm::PH_OPEN && stm::phase(0x27) == stm::PH_FAILED);
  CHECK(ge2::pixelC(0x40, 0x00) == 16.0f && ge2::pixelC(0xFC, 0x0F) == -1.0f);

  // Detector: flat 20 C scene, then a 4-pixel 24 C blob, then gone.
  ge2::Detector d;
  float f[64];
  for (int i = 0; i < 64; i++) f[i] = 20.0f;
  for (int k = 0; k < 25; k++) d.update(f, true);
  CHECK(d.ready);
  ge2::Result r = d.update(f, true);
  CHECK(!r.present && r.warm == 0);
  f[27] = f[28] = f[35] = f[36] = 24.0f;
  int k_on = 0;
  for (; k_on < 10 && !(r = d.update(f, true)).present; k_on++) {}
  CHECK(r.present && k_on <= 3);  // on within 0.4 s
  for (int i = 0; i < 64; i++) f[i] = 20.0f;
  int k_off = 0;
  for (; k_off < 100 && (r = d.update(f, true)).present; k_off++) {}
  CHECK(!r.present && k_off >= 20 && k_off <= 40);  // holds >= 2 s, clears within 4 s
  // Cooling (door opened to cold air) never counts.
  for (int i = 0; i < 64; i++) f[i] = 5.0f;
  for (int k = 0; k < 5; k++) r = d.update(f, true);
  CHECK(!r.present && r.warm == 0);
  // A weak signal (one pixel +0.9 C: a dog at the edge of the view) must make the doorway
  // "occupied" (no closing) without counting as presence, and stay occupied while it lasts
  // (60 s: a still dog must not be learned into the background).
  {
    ge2::Detector w;
    float g[64];
    for (int i = 0; i < 64; i++) g[i] = 16.5f;
    for (int k = 0; k < 25; k++) w.update(g, true);
    g[26] = 16.5f + 0.9f;
    ge2::Result q2;
    for (int k = 0; k < 10; k++) q2 = w.update(g, true);
    CHECK(q2.occupied && !q2.present);
    for (int k = 0; k < 600; k++) q2 = w.update(g, true);  // 60 s standing still
    CHECK(q2.occupied);
    for (int i = 0; i < 64; i++) g[i] = 16.5f;
    int k = 0;
    for (; k < 100 && (q2 = w.update(g, true)).occupied; k++) {}
    CHECK(!q2.occupied && k >= 30);  // clear only after >= 3 s
  }
  // Zero weights exclude pixels from presence and (occupied weights) from the safety level.
  ge2::Detector m;
  m.p.w[27] = m.p.w[28] = m.p.w[35] = m.p.w[36] = 0;
  m.p.wo[27] = m.p.wo[28] = m.p.wo[35] = m.p.wo[36] = 0;
  for (int i = 0; i < 64; i++) f[i] = 20.0f;
  for (int k = 0; k < 25; k++) m.update(f, true);
  f[27] = f[28] = f[35] = f[36] = 30.0f;
  for (int k = 0; k < 10; k++) r = m.update(f, true);
  CHECK(!r.present && !r.occupied && r.warm == 4);
}

// Replay Grid-EYE frames ("<time> # F <ms> t0..t63", C x4) through the detector; door state from
// "# door: <old> -> <new>" lines when the capture has them (the test/data fixtures do).
static void replayFrames(const char *path) {
  FILE *f = fopen(path, "rb");
  if (!f) return;
  ge2::Detector d2;
  ge2::DriftWatch dw;
  int drift_fires = 0;
  uint32_t drift_max = 0;
  float q_max = -9;
  char line[4096];
  bool was = false, wasO = false, closed = true, known = false;
  int n = 0, on = 0, occ_on = 0;
  float maxScore = 0;
  char tmax[16] = {0};
  while (fgets(line, sizeof line, f)) {
    if (char *q = strstr(line, " # door: ")) {
      if (char *arrow = strstr(q, "-> ")) { closed = strncmp(arrow + 3, "closed", 6) == 0; known = strncmp(arrow + 3, "unknown", 7) != 0; }
      continue;
    }
    char *p = strstr(line, " # F ");
    if (!p) continue;
    p += 5;
    uint32_t ms = (uint32_t)strtol(p, &p, 10);
    float fr[64];
    int k = 0;
    for (; k < 64; k++) { char *e; long v = strtol(p, &e, 10); if (e == p) break; fr[k] = v / 4.0f; p = e; }
    if (k != 64) continue;
    ge2::Result r2 = d2.update(fr, closed, known);
    if (d2.ready) {
      if (dw.update(fr, r2.occupied, ms)) {
        drift_fires++;
        printf("%.15s DRIFT relearn q=%.2f\n", line, dw.q);
        d2.reset(); dw.reset();
      }
      if (dw.heldMs(ms) > drift_max) drift_max = dw.heldMs(ms);
      if (dw.q > q_max) q_max = dw.q;
    }
    n++;
    if (r2.score > maxScore && !r2.present) { maxScore = r2.score; snprintf(tmax, sizeof tmax, "%.15s", line); }
    if (r2.present != was) {
      printf("%.15s presence %s score=%.2f peak=%.2f warm=%d max=+%.1f\n", line, r2.present ? "ON " : "off", r2.score, r2.peak,
             r2.warm, r2.max_delta);
      was = r2.present;
      if (r2.present) on++;
    }
    if (r2.occupied != wasO) {
      printf("%.15s occupied %s peak=%.2f score=%.2f residue=%d\n", line, r2.occupied ? "ON " : "off", r2.peak, r2.occ_score,
             r2.residue);
      wasO = r2.occupied;
      if (r2.occupied) occ_on++;
    }
  }
  fclose(f);
  if (n) printf("== frames %s: %d frames, %d presence episodes, %d occupied episodes, highest score while absent %.2f at %s\n",
                path, n, on, occ_on, maxScore, tmax);
  if (n) printf("== drift %s: %d relearns, longest drift-like stretch %.1f s, highest quartile while occupied %.2f C\n", path,
                drift_fires, drift_max / 1000.0f, q_max);
}

// Feed channel-B bytes from a capture line "<time> <secs> B [n] HH HH ... |ascii|".
static void replay(const char *path) {
  FILE *f = fopen(path, "rb");
  if (!f) { perror(path); return; }
  stm::Parser p;
  char line[4096];
  int counts[6] = {0};
  int lastU = -2;
  while (fgets(line, sizeof line, f)) {
    char *b = strstr(line, " B [");
    if (!b) continue;
    char *hx = strchr(b, ']');
    if (!hx) continue;
    hx++;
    char t[16];
    snprintf(t, sizeof t, "%.15s", line);
    while (*hx == ' ') hx++;
    while (hx[0] && hx[1] && hx[0] != ' ' && hx[0] != '|') {
      char c = (char)strtol(std::string(hx, 2).c_str(), nullptr, 16);
      stm::Event e = p.feed(c);
      counts[e]++;
      if (e == stm::STATUS && p.st.U != lastU) {
        printf("%s STATUS U=%X (%s) Z=%d dest=%d H=%X p=%d K=%d\n", t, p.st.U, stm::phaseName(stm::phase(p.st.U)),
               p.st.Z, p.st.dest, p.st.H, p.st.p, p.st.K);
        lastU = p.st.U;
      } else if (e == stm::BOOT) {
        printf("%s BOOT\n", t);
        lastU = -2;
      } else if (e == stm::MOVE) {
        printf("%s MOVE pos=%d state=%X I=%X lim=%X\n", t, p.mv.pos, p.mv.state, p.mv.current, p.mv.limit);
      } else if (e == stm::WIPED) {
        printf("%s WIPED\n", t);
      }
      hx += 3;
    }
  }
  fclose(f);
  printf("== %s: status=%d move=%d boot=%d reply=%d wiped=%d\n", path, counts[1], counts[2], counts[3], counts[4],
         counts[5]);
}

// Drift watch: a scene-wide warming relearns; a dog-sized warm patch held for 10 min does not.
static float noise() { return ((rand() % 1000) / 1000.0f - 0.5f) * 0.9f; }  // ~0.26 C sigma
static void driftUnit() {
  for (int pass = 0; pass < 2; pass++) {
    ge2::Detector d2;
    ge2::DriftWatch dw;
    float base[64], fr[64];
    for (int i = 0; i < 64; i++) base[i] = 16.5f + (i / 8 >= 6 ? 0.6f : 0.0f);
    int fires = 0, fire_at = -1;
    bool occ_seen = false;
    for (int k = 0; k < 6000; k++) {  // 10 min at 10 Hz
      for (int i = 0; i < 64; i++) {
        float add = 0;
        if (pass == 0) add = (k < 1800 ? k / 1800.0f : 1.0f) * (0.3f + 1.5f * (i / 8) / 7.0f);  // warm-up drift, bottom rows most
        else if (k > 200 && (i == 34 || i == 35 || i == 26 || i == 27 || i == 42 || i == 43)) add = 2.0f;  // dog, 6 px
        fr[i] = base[i] + add + noise();
      }
      ge2::Result r2 = d2.update(fr, true, false);
      if (!d2.ready) continue;
      occ_seen |= r2.occupied;
      bool fire = dw.update(fr, r2.occupied, (uint32_t)k * 100 + 1);
      if (getenv("DRIFT_DBG") && k % 300 == 0) printf("  k=%d occ=%d q=%.2f held=%u\n", k, r2.occupied, dw.q, dw.heldMs((uint32_t)k * 100 + 1));
      if (fire) {
        fires++;
        if (fire_at < 0) fire_at = k;
        d2.reset(); dw.reset();
      }
    }
    printf("drift unit %s: occupied seen %d, relearns %d, first at %.0f s\n", pass == 0 ? "warm-up drift" : "dog 10 min",
           occ_seen, fires, fire_at / 10.0f);
    CHECK(occ_seen);
    if (pass == 0) CHECK(fires >= 1 && fire_at < 3600);
    else CHECK(fires == 0);
  }
}

// Closed-end tracking: steps only on a smoothed effort after kSettle closes, bounded both ways; a stall
// moves it further at once.
static int feed(door::ClosedEnd &c, const int *e, int n) {
  int moved = 0;
  for (int i = 0; i < n; i++) { moved += c.onClosed(e[i]); c.applied(); }
  return moved;
}
static void closedEndUnit() {
  using CE = door::ClosedEnd;
  CE c;
  CHECK(c.onClosed(-1) == 0 && c.n == 0);           // unknown effort: ignored
  CHECK(c.onClosed(90) == 0 && c.onClosed(90) == 0);  // not settled yet
  CHECK(c.onClosed(90) == CE::kStepOut && c.n == 0);  // third close: step, and settle again
  const int band[] = {50, 45, 55, 48, 52, 60, 44, 50};
  CHECK(feed(c, band, 8) == 0);                       // in the band: never moves
  // One high close among normal ones doesn't move it (the week had single closes at 80-94 %).
  CE s;
  const int spike[] = {45, 92, 45, 45, 45, 45};
  CHECK(feed(s, spike, 6) == 0);
  // 2026-12-14 afternoon, real end efforts 13:00-14:20 PST, before the 14:29 end stall (3 counts past the rest).
  CE d;
  const int pm[] = {35, 38, 41, 61, 68, 80, 69, 51, 68, 64, 78};
  int moved = feed(d, pm, 11);
  printf("closed end unit: 2026-12-14 13:00-14:20 -> %+d counts before the 14:29 close\n", moved);
  CHECK(moved >= 8 && d.drift == moved);
  CHECK(d.onEndStall() == CE::kStepStall && d.n == 0);
  // Bounds: out stops at kOutMax (atLimit()), in at -kInMax (the calibrated end).
  CE o;
  for (int i = 0; i < 300; i++) { o.onClosed(100); o.applied(); }
  CHECK(o.drift == CE::kOutMax && o.atLimit() && o.onEndStall() == 0);
  for (int i = 0; i < 1000; i++) { o.onClosed(10); o.applied(); }
  CHECK(o.drift == -CE::kInMax && !o.atLimit());  // in-steps undo out-steps, never past the calibration
  CE r;
  r.drift = 24;
  r.reanchored();
  CHECK(r.drift == 0 && r.pending == 24);
  r.applied();
  CHECK(r.drift == 24);
  o.reset();
  CHECK(o.drift == 0 && o.pending == 0 && o.n == 0 && !o.atLimit());
  // Queued steps add up until applied, within the bound.
  CE q;
  q.drift = CE::kOutMax - 10;
  CHECK(q.onEndStall() == 10 && q.onEndStall() == 0);
  q.applied();
  CHECK(q.drift == CE::kOutMax);
}

// The quick re-zero's decisions (src/quick_zero.h).
static void quickZeroUnit() {
  // Used only with a measured travel and a stored profile, and not after a wipe or a failed check.
  CHECK(qz::usable(13588, true, false, false));
  CHECK(!qz::usable(0, true, false, false));
  CHECK(!qz::usable(1500, true, false, false));
  CHECK(!qz::usable(13588, false, false, false));
  CHECK(!qz::usable(13588, true, true, false));
  CHECK(!qz::usable(13588, true, false, true));
  // The seek: from closed it moves one travel (either sign); from partly or fully open, less; never much more.
  CHECK(qz::seekOk(-13500, 13588) && qz::seekOk(13588, 13588) && qz::seekOk(0, 13588) && qz::seekOk(-5369, 13588));
  CHECK(qz::seekOk(-14700, 13588));   // within 5 % + 500
  CHECK(!qz::seekOk(-15000, 13588));  // a slipping count, or not the end stop
  CHECK(qz::openEnd(13588) == -13588);
  // The first close: on the seal, as after a calibration (-68..-71), is good.
  CHECK(qz::firstCloseOk(true, -69, false) && qz::firstCloseOk(true, -95, false) && qz::firstCloseOk(true, -60, false));
  CHECK(!qz::firstCloseOk(true, -52, false));   // reached the -50 target without a stall: short of the seal
  CHECK(!qz::firstCloseOk(true, -100, false));  // outside the STM's closed window
  CHECK(!qz::firstCloseOk(false, -300, false)); // didn't come to rest closed
  CHECK(!qz::firstCloseOk(true, -70, true));    // reversed on its own effort limit
}

int main(int argc, char **argv) {
  unit();
  quickZeroUnit();
  driftUnit();
  closedEndUnit();
  for (int i = 1; i < argc; i++) { replay(argv[i]); replayFrames(argv[i]); }
  printf(fails ? "%d FAILED\n" : "all unit checks passed\n", fails);
  return fails != 0;
}
