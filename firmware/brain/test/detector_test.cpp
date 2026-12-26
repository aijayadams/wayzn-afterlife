// Host tests for the Grid-EYE detector (src/presence2.h): synthetic frames, then the committed
// real captures (test/data, camera-labelled) replayed through it. No hardware, no Python; the
// captures are gunzipped with the system `gzip`.
//   c++ -std=c++17 -O2 -I src test/detector_test.cpp -o /tmp/detector_test && /tmp/detector_test [test/data]
//
// What the capture replay asserts (the labels and their kinds: test/data/labels.txt):
//  (a) Safety. Every frame inside a `dog` interval, or the first 5 s of a `mixed` one, that the
//      detector WITHOUT the residue rule (res_frames = 0, the baseline) marks occupied is still
//      occupied with the rule: no dog frame is lost. Reported as coverage, new vs baseline.
//  (b) The residue rule does its job: the two long false holds (`none` intervals of 138 s and
//      191 s, after a dog left) are cut to under 100 s and 45 s (the study measured 88 s and 34 s,
//      against 126 s and 173 s without the rule), and no `none` interval gets longer.
//  (c) The dogs at the door while it was CLOSING (the `dog` interval that overlaps a closing
//      phase; the live door reversed on it) are still caught: the detector reads occupied before
//      that closing phase ends, no later than the baseline does, and covers >= 85 % of the interval.
//  (d) Empty-doorway controls (`control`): neither detector reads occupied at all.
//  (e) The occupied setting at the most and the least sensitive value main.cpp accepts (0.6 = the
//      default and the cap, 0.4) loses no dog frame against the default.
// No capture exercises res_max (no labelled dog was released and should not have been); that
// guard is covered by the synthetic tests only (7, 12).
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <random>
#include <string>
#include <vector>
#include <map>
#include "presence2.h"

static int fails = 0;
#define CHECK(c) do { if (!(c)) { printf("FAIL %s:%d %s\n", __FILE__, __LINE__, #c); fails++; } } while (0)

static void fill(float *f, float v) { for (int i = 0; i < 64; i++) f[i] = v; }

// ---------- synthetic frames ----------
static void synthetic() {
  std::mt19937 rng(1);
  std::normal_distribution<float> nz(0.0f, 0.26f);
  auto noisy = [&](float *f, float base) { for (int i = 0; i < 64; i++) f[i] = roundf((base + nz(rng)) * 4) / 4; };
  float f[64];
  // 1. Noise only, 10 min: nothing.
  {
    ge2::Detector d; int p = 0, o = 0;
    for (int k = 0; k < 6000; k++) { noisy(f, 17.0f); ge2::Result r = d.update(f, true); p += r.present; o += r.occupied; }
    CHECK(p == 0 && o == 0);
  }
  // 2. One pixel +1.0 C (a dog at the edge of the view) -> occupied within 1 s, not present.
  {
    ge2::Detector d; ge2::Result r;
    for (int k = 0; k < 600; k++) { noisy(f, 17.0f); d.update(f, true); }
    int k_occ = -1;
    for (int k = 0; k < 120; k++) {
      noisy(f, 17.0f); f[34] += 1.0f;
      r = d.update(f, true);
      if (r.occupied && k_occ < 0) k_occ = k;
    }
    CHECK(k_occ >= 0 && k_occ <= 10);
    CHECK(r.occupied && !r.present);
    printf("  single pixel +1.0 C: occupied after %d frames\n", k_occ);
  }
  // 3. A dog-sized blob (4 px +2 C) -> present within 0.5 s; clears 2-5 s after it leaves.
  {
    ge2::Detector d; ge2::Result r;
    for (int k = 0; k < 600; k++) { noisy(f, 17.0f); d.update(f, true); }
    int k_on = -1;
    for (int k = 0; k < 50; k++) {
      noisy(f, 17.0f); f[33] += 2; f[34] += 2; f[41] += 2; f[42] += 2;
      r = d.update(f, true);
      if (r.present && k_on < 0) k_on = k;
    }
    CHECK(k_on >= 0 && k_on <= 5);
    int k_off = -1;
    for (int k = 0; k < 200; k++) { noisy(f, 17.0f); r = d.update(f, true); if (!r.occupied && k_off < 0) k_off = k; }
    CHECK(k_off >= 20 && k_off <= 60);
  }
  // 4. Door opens: doorway column cools 1 C; a dog there (+1.2 over the cold scene, i.e. only
  //    +0.2 over the closed-door background) must still be occupied. Then the door closes and
  //    the scene warms back over 90 s: that must not read as occupied.
  {
    ge2::Detector d; ge2::Result r;
    for (int k = 0; k < 600; k++) { noisy(f, 17.0f); d.update(f, true); }
    for (int k = 0; k < 300; k++) {  // open, cooling ramps in over 10 s
      noisy(f, 17.0f); float c = k < 100 ? k / 100.0f : 1.0f;
      for (int row = 2; row < 7; row++) f[row * 8 + 3] -= c;
      r = d.update(f, false);
      CHECK(!r.occupied);
    }
    int occ = 0;
    for (int k = 0; k < 50; k++) {  // dog
      noisy(f, 17.0f); for (int row = 2; row < 7; row++) f[row * 8 + 3] -= 1.0f;
      f[4 * 8 + 3] += 1.2f;
      r = d.update(f, false); occ += r.occupied;
    }
    CHECK(occ >= 40);
    for (int k = 0; k < 100; k++) {  // dog leaves, door still open
      noisy(f, 17.0f); for (int row = 2; row < 7; row++) f[row * 8 + 3] -= 1.0f;
      r = d.update(f, false);
    }
    CHECK(!r.occupied);
    int false_occ = 0;
    for (int k = 0; k < 1500; k++) {  // closed, warms back over 90 s
      noisy(f, 17.0f); float c = k < 900 ? 1.0f - k / 900.0f : 0.0f;
      for (int row = 2; row < 7; row++) f[row * 8 + 3] -= c;
      r = d.update(f, true); false_occ += r.occupied;
    }
    CHECK(false_occ == 0);
  }
  // 5. Cooling never counts.
  {
    ge2::Detector d; ge2::Result r;
    for (int k = 0; k < 300; k++) { fill(f, 20); d.update(f, true); }
    for (int k = 0; k < 100; k++) { fill(f, 5); r = d.update(f, true); }
    CHECK(!r.present && !r.occupied);
  }
  // 6. Weights: a zero-weight cell can't trigger presence; occupied caps can't be exceeded.
  {
    ge2::Detector d; ge2::Result r;
    d.p.w[34] = 0; d.p.occ_peak = 5.0f; d.p.occ_score = 5.0f;  // user tries to blind "occupied"
    for (int k = 0; k < 300; k++) { noisy(f, 17.0f); d.update(f, true); }
    for (int k = 0; k < 30; k++) { noisy(f, 17.0f); f[34] += 3; r = d.update(f, true); }
    CHECK(!r.present && r.occupied);
  }
  // 7. A dog lying still for 3 min stays occupied (+1.0 C is over res_max, so only res_long can release it).
  {
    ge2::Detector d; ge2::Result r;
    for (int k = 0; k < 300; k++) { noisy(f, 17.0f); d.update(f, true); }
    int occ = 0;
    for (int k = 0; k < 1800; k++) { noisy(f, 17.0f); f[32] += 1.0f; f[33] += 1.0f; r = d.update(f, true); occ += r.occupied; }
    CHECK(occ >= 1790);
    printf("  dog lying still 3 min (constant +1.0 C, 2 px): occupied %d of 1800 frames\n", occ);
  }
  // 8. Reboot while open (a false obstruction seen on the door). The open-door scene (column
  //    cooled 1 C) is all the detector has seen; then the door closes and the scene warms back over
  //    90 s. a) with the snapshot restored (as from RTC memory), b) with none (power cut): no false
  //    occupied either way, and a dog arriving after the close is still caught.
  for (int withRef = 1; withRef >= 0; withRef--) {
    ge2::Detector before, d; ge2::Result r;
    for (int k = 0; k < 600; k++) { noisy(f, 17.0f); before.update(f, true); }
    noisy(f, 17.0f); before.update(f, false);  // door starts to open: snapshot
    CHECK(before.hasRef());
    if (withRef) d.loadRef(before.refData());
    for (int k = 0; k < 600; k++) {  // reboot while open
      noisy(f, 17.0f); for (int row = 2; row < 7; row++) f[row * 8 + 3] -= 1.0f;
      r = d.update(f, false, k >= 30);  // door state unknown for the first 3 s
    }
    CHECK(!r.occupied);
    int false_occ = 0;
    for (int k = 0; k < 1500; k++) {
      noisy(f, 17.0f); float c = k < 900 ? 1.0f - k / 900.0f : 0.0f;
      for (int row = 2; row < 7; row++) f[row * 8 + 3] -= c;
      r = d.update(f, true); false_occ += r.occupied;
    }
    CHECK(false_occ == 0);
    int k_occ = -1;
    for (int k = 0; k < 50; k++) { noisy(f, 17.0f); f[34] += 1.0f; r = d.update(f, true); if (r.occupied && k_occ < 0) k_occ = k; }
    CHECK(k_occ >= 0 && k_occ <= 10);
    printf("  reboot while open (%s): false occupied %d frames after close; dog caught after %d frames\n",
           withRef ? "snapshot restored" : "no snapshot", false_occ, k_occ);
  }
  // 9. No snapshot: a dog arriving 20 s after the close (scene still warming) is caught and held >= 20 s.
  {
    ge2::Detector d; ge2::Result r;
    for (int k = 0; k < 600; k++) { noisy(f, 17.0f); for (int row = 2; row < 7; row++) f[row * 8 + 3] -= 1.0f; d.update(f, false); }
    int k_occ = -1, held = 0;
    for (int k = 0; k < 600; k++) {
      noisy(f, 17.0f); float c = k < 900 ? 1.0f - k / 900.0f : 0.0f;
      for (int row = 2; row < 7; row++) f[row * 8 + 3] -= c;
      if (k >= 200) f[42] += 1.1f;
      r = d.update(f, true);
      if (k >= 200 && r.occupied) { if (k_occ < 0) k_occ = k - 200; held++; }
    }
    CHECK(k_occ >= 0 && k_occ <= 10);
    CHECK(held >= 200);
    printf("  no snapshot, dog 20 s after close: caught after %d frames, occupied %d of 400 frames\n", k_occ, held);
  }
  // 9b. Muted cells: warmth in one neither opens the door nor holds it, but shows in `heat`; the cell next to it still
  //     sees a dog, and only that one counts it. Unmuting takes effect at once.
  {
    ge2::Detector d; ge2::Result r;
    CHECK(ge2::cellOf(0, 0) == 0 && ge2::cellOf(9, 0) == 0 && ge2::cellOf(34, 0) == 9 && ge2::cellOf(63, 0) == 15);
    int size[ge2::kCells] = {};
    for (int i = 0; i < 64; i++) size[ge2::cellOf(i, 0)]++;
    for (int n : size) CHECK(n == 4);
    d.p.muted = 1 << 9;  // rows 4-5, columns 2-3
    for (int k = 0; k < 600; k++) { noisy(f, 17.0f); d.update(f, true); }
    auto warm = [&](int from) { noisy(f, 17.0f); for (int i : {from, from + 1, from + 8, from + 9}) f[i] += 2.0f; };
    int seen = 0;
    for (int k = 0; k < 300; k++) { warm(34); r = d.update(f, true); seen += r.present + r.occupied; }
    CHECK(seen == 0 && r.heat[9] > 1.0f && r.heat[8] < 0.6f && d.dogs[9] == 0);
    for (int k = 0; k < 20; k++) { warm(34); for (int i : {32, 33, 40, 41}) f[i] += 2.0f; r = d.update(f, true); }
    CHECK(r.present && r.occupied && d.dogs[8] == 1 && d.dogs[9] == 0);
    for (int k = 0; k < 100; k++) { warm(34); r = d.update(f, true); }
    CHECK(!r.present && !r.occupied);  // the dog next to it has gone
    d.p.muted = 0;
    for (int k = 0; k < 10; k++) { warm(34); r = d.update(f, true); }
    CHECK(r.present && r.occupied && d.dogs[9] == 1);
    d.reset();
    CHECK(d.dogs[8] == 1);  // learning the doorway again keeps the counts
    // The cells over one half of the view: its pixels one by two, and nothing in the other half counts, warm as it is.
    CHECK(ge2::cellOf(0, 1) == 0 && ge2::cellOf(11, 1) == 3 && ge2::cellOf(4, 1) == ge2::kCells && ge2::cellOf(35, 1) == 11);
    CHECK(ge2::cellOf(4, 2) == 0 && ge2::cellOf(63, 2) == 15 && ge2::cellOf(3, 2) == ge2::kCells);
    for (int view : {1, 2}) {
      int n[ge2::kCells + 1] = {};
      for (int i = 0; i < 64; i++) n[ge2::cellOf(i, view)]++;
      for (int c = 0; c < ge2::kCells; c++) CHECK(n[c] == 2);
      CHECK(n[ge2::kCells] == 32);
    }
    for (int k = 0; k < 100; k++) { noisy(f, 17.0f); r = d.update(f, true); }
    d.p.view = 1;
    for (int k = 0; k < 100; k++) { warm(37); r = d.update(f, true); CHECK(!r.present && !r.occupied); }
    for (int n : d.dogs) CHECK(n == 0);  // counted anew
    for (int k = 0; k < 10; k++) { warm(34); r = d.update(f, true); }
    CHECK(r.present && r.occupied && r.heat[10] > 1 && r.heat[11] > 1 && r.heat[9] < 0.6f && d.dogs[10] == 1 && d.dogs[11] == 1);
    ge2::CellView v;
    char b[240];
    ge2::cellsJson(b, sizeof b, v);
    CHECK(!strcmp(b, "\"cell_heat\":[],\"cell_dogs\":[0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0]"));
    v.ok = true;
    for (int c = 0; c < ge2::kCells; c++) v.heat[c] = 88.88f, v.dogs[c] = 65535;
    ge2::cellsJson(b, sizeof b, v);
    CHECK(strlen(b) < sizeof b - 1 && b[strlen(b) - 1] == ']');  // the longest there is fits
    printf("  muted cell: 300 warm frames ignored; the cell next to it still sees a dog\n");
  }
  // 10. Reboot with a dog in the doorway (+1.5 C over 4 px). Learning from the first frames takes
  //     the dog as background (blind); a background restored from RTC memory sees it.
  {
    ge2::Detector d2;
    for (int k = 0; k < 600; k++) { noisy(f, 17.0f); d2.update(f, true); }
    float b2[64], var2[64];
    memcpy(b2, d2.bg, sizeof b2); memcpy(var2, d2.var, sizeof var2);
    auto dog = [&](float *fr) { noisy(fr, 17.0f); fr[33] += 1.5f; fr[34] += 1.5f; fr[41] += 1.5f; fr[42] += 1.5f; };
    for (int restored = 0; restored <= 1; restored++) {
      ge2::Detector n2;
      if (restored) n2.loadBackground(b2, var2);
      int occ = 0;
      for (int k = 0; k < 100; k++) {
        dog(f);
        ge2::Result r2 = n2.update(f, false);
        if (k >= 30) occ += r2.occupied;
      }
      if (restored) CHECK(occ >= 65); else CHECK(occ <= 5);
      printf("  reboot with a dog in the doorway, background %s: occupied %d of 70 frames\n",
             restored ? "restored" : "learned from first frames", occ);
    }
  }
  // 11. Residue: a dog sits on the threshold (1 px +0.7 C, as in the captures) for 90 s and
  //     leaves; the threshold stays +0.7 C (the background learning does the fading, as on the door).
  //     Occupied must clear within res_frames + 10 s of the dog leaving (without the rule: ~2.5 min).
  //     Then a dog (+1.0 C) arrives on that pixel: occupied within 2 s.
  {
    ge2::Detector d; ge2::Result r;
    for (int k = 0; k < 600; k++) { noisy(f, 17.0f); d.update(f, true); }
    for (int k = 0; k < 900; k++) { noisy(f, 17.0f); f[26] += 0.7f; r = d.update(f, false); }
    CHECK(r.occupied);
    int k_clear = -1;
    for (int k = 0; k < 3600; k++) { noisy(f, 17.0f); f[26] += 0.7f; r = d.update(f, false); if (!r.occupied && k_clear < 0) k_clear = k; }
    int limit = d.p.res_frames + 100;
    CHECK(k_clear >= 0 && k_clear <= limit);
    int k_occ = -1;
    for (int k = 0; k < 100; k++) { noisy(f, 17.0f); f[26] += 0.7f + 1.0f; r = d.update(f, false); if (r.occupied && k_occ < 0) k_occ = k; }
    CHECK(k_occ >= 0 && k_occ <= 10);  // by then the background has absorbed the patch: a clean-pixel arrival
    printf("  threshold +0.7 C after the dog left: occupied cleared after %d frames (limit %d); dog arriving on it caught after %d frames\n", k_clear, limit, k_occ);
  }
  // 12. A faint dog (+0.7 C, 1 px) that holds perfectly still is kept for res_frames - 2 s; a
  //     hot one (+1.2 C) that holds still is kept for 3 min (the longest a recorded dog kept still is ~65 s),
  //     then let go: a view that changed for good looks the same. A dog that moves again counts at once.
  {
    ge2::Detector d; ge2::Result r; int n = d.p.res_frames - 20; int occ = 0;
    for (int k = 0; k < 600; k++) { noisy(f, 17.0f); d.update(f, true); }
    for (int k = 0; k < n; k++) { noisy(f, 17.0f); f[26] += 0.7f; r = d.update(f, false); occ += r.occupied; }
    CHECK(occ >= n - 20);  // ~1 s onset latency for a faint pixel
    ge2::Detector d2; int occ2 = 0;
    for (int k = 0; k < 600; k++) { noisy(f, 17.0f); d2.update(f, true); }
    for (int k = 0; k < 1800; k++) { noisy(f, 17.0f); f[26] += 1.2f; r = d2.update(f, false); occ2 += r.occupied; }
    CHECK(occ2 >= 1790);
    for (int k = 0; k < 900; k++) { noisy(f, 17.0f); f[26] += 1.2f; r = d2.update(f, false); }
    CHECK(!r.occupied);
    int again = -1;
    for (int k = 0; k < 50 && again < 0; k++) { noisy(f, 17.0f); f[26] += 1.2f; f[27] += 1.2f; r = d2.update(f, false); if (r.occupied) again = k; }
    CHECK(again >= 0 && again <= 10);
    printf("  faint still dog kept %d of %d frames; hot still dog kept %d of %d frames, then let go; moving again: %d frames\n", occ, n, occ2,
           1800, again);
  }
  // 14. A moderately warm dog (+0.85 / +0.9 C, 1 px) lying perfectly still is not released in the first 3 min:
  //     its fast value's noise may never cross res_max (1.1), but its 5 s trend sits above
  //     res_max_trend (0.8). 20 trials each; every trial must stay occupied after onset.
  {
    const float levels[2] = {0.85f, 0.9f};
    for (float lv : levels) {
      int released = 0, worst_occ = 1750;
      for (int t = 0; t < 20; t++) {
        ge2::Detector d; ge2::Result r; int occ = 0;
        for (int k = 0; k < 600; k++) { noisy(f, 17.0f); d.update(f, true); }
        for (int k = 0; k < 1750; k++) { noisy(f, 17.0f); f[26] += lv; r = d.update(f, false); occ += r.occupied; if (r.residue) { released++; break; } }
        if (occ < worst_occ) worst_occ = occ;
      }
      CHECK(released == 0);
      printf("  steady still dog +%.2f C for just under 3 min: released in %d of 20 trials (worst kept %d frames)\n", lv, released, worst_occ);
    }
  }
  // 13. A dog arriving on a pixel already released as residue is caught as fast as on a clean one.
  //     +0.7 C sits until released, 20 s more (the patch is still there, half absorbed), then a dog
  //     adds +1.0 C on that pixel. The fast value steps res_step above the 5 s trend within 2-3
  //     frames and un-releases it; a clean pixel needs ~5 frames to reach occ_peak. 10 trials each.
  {
    int lat_res = 0, lat_clean = 0, worst_res = 0, worst_clean = 0;
    const int trials = 10;
    for (int t = 0; t < trials; t++) {
      ge2::Detector d; ge2::Result r;
      for (int k = 0; k < 600; k++) { noisy(f, 17.0f); d.update(f, true); }
      int k_rel = -1;
      for (int k = 0; k < 3000 && k_rel < 0; k++) { noisy(f, 17.0f); f[26] += 0.7f; r = d.update(f, false); if (r.residue) k_rel = k; }
      CHECK(k_rel >= 0);
      for (int k = 0; k < 200; k++) { noisy(f, 17.0f); f[26] += 0.7f; r = d.update(f, false); }
      CHECK(!r.occupied && r.residue == 1);
      int k_occ = -1;
      for (int k = 0; k < 50 && k_occ < 0; k++) { noisy(f, 17.0f); f[26] += 0.7f + 1.0f; r = d.update(f, false); if (r.occupied) k_occ = k; }
      CHECK(k_occ >= 0);
      lat_res += k_occ; if (k_occ > worst_res) worst_res = k_occ;
      ge2::Detector c;  // the same dog on a clean pixel
      for (int k = 0; k < 600; k++) { noisy(f, 17.0f); c.update(f, true); }
      int k_c = -1;
      for (int k = 0; k < 50 && k_c < 0; k++) { noisy(f, 17.0f); f[26] += 1.0f; r = c.update(f, false); if (r.occupied) k_c = k; }
      CHECK(k_c >= 0);
      lat_clean += k_c; if (k_c > worst_clean) worst_clean = k_c;
    }
    CHECK(lat_res <= lat_clean + trials);  // mean within 0.1 s of a clean pixel
    CHECK(worst_res <= 6);                 // never over 0.6 s
    printf("  dog on a released pixel: mean %.1f frames (worst %d); on a clean pixel: mean %.1f (worst %d)\n",
           lat_res / (float)trials, worst_res, lat_clean / (float)trials, worst_clean);
  }
}

// ---------- the committed captures (test/data) ----------
struct Frame { int t; char ph; bool base_occ, occ, present, occ_lo, occ_hi; float peak; };
struct Label { std::string cap; int start, dur; std::string kind, note; };

static FILE *openCapture(const std::string &dir, const std::string &cap, bool &piped) {
  std::string plain = dir + "/" + cap + ".log";
  if (FILE *f = fopen(plain.c_str(), "r")) { piped = false; return f; }
  std::string cmd = "gzip -dc '" + plain + ".gz'";
  piped = true;
  return popen(cmd.c_str(), "r");
}

static char phaseChar(const char *name) {
  if (!strncmp(name, "closed", 6)) return 'C';
  if (!strncmp(name, "open", 4) && name[4] != 'i') return 'O';
  if (!strncmp(name, "opening", 7)) return 'o';
  if (!strncmp(name, "closing", 7)) return 'c';
  if (!strncmp(name, "reversing", 9)) return 'r';
  return '?';
}

// The occupied setting as main.cpp maps it (occupied_threshold -> occ_peak, off at 3/4).
static void setOcc(ge2::Detector &d, float v) { d.p.occ_peak = v; d.p.occ_peak_off = 0.75f * v; }

// Replay one capture through the detector with and without the residue rule, and with the
// occupied setting at the least and the most sensitive value a setting may give it.
static bool replayCapture(const std::string &dir, const std::string &cap, std::vector<Frame> &out) {
  bool piped;
  FILE *f = openCapture(dir, cap, piped);
  if (!f) return false;
  ge2::Detector base, det, lo, hi;
  base.p.res_frames = 0;
  setOcc(hi, ge2::kOccPeakMax);  // the maximum a setting may ask for (= the default)
  setOcc(lo, 0.4f);              // the minimum (main.cpp OCC_MIN)
  static char line[8192];
  char ph = '?';
  long last_ms = -1;
  while (fgets(line, sizeof line, f)) {
    if (char *q = strstr(line, " # door: ")) {
      if (char *arrow = strstr(q, "-> ")) ph = phaseChar(arrow + 3);
      continue;
    }
    char *p = strstr(line, " # F ");
    if (!p) continue;
    p += 5;
    long ms = strtol(p, &p, 10);
    float fr[64]; int k = 0;
    for (; k < 64; k++) { char *e; long v = strtol(p, &e, 10); if (e == p) break; fr[k] = v / 4.0f; p = e; }
    if (k != 64) continue;
    if (last_ms >= 0 && (ms <= last_ms || ms - last_ms > 5000)) { base.reset(); det.reset(); lo.reset(); hi.reset(); }  // a gap
    last_ms = ms;
    bool closed = ph == 'C', known = ph != '?';
    ge2::Result rb = base.update(fr, closed, known);
    ge2::Result r = det.update(fr, closed, known);
    ge2::Result rl = lo.update(fr, closed, known);
    ge2::Result rh = hi.update(fr, closed, known);
    out.push_back({(int)ms, ph, rb.occupied, r.occupied, r.present, rl.occupied, rh.occupied, r.peak});
  }
  if (piped) pclose(f); else fclose(f);
  return !out.empty();
}

static void captures(const std::string &dir) {
  std::vector<Label> labels;
  {
    FILE *f = fopen((dir + "/labels.txt").c_str(), "r");
    if (!f) { printf("SKIP capture tests: %s/labels.txt not found (run from firmware/brain, or give the data dir)\n", dir.c_str()); fails++; return; }
    char line[512];
    while (fgets(line, sizeof line, f)) {
      if (line[0] == '#' || line[0] == '\n') continue;
      char cap[32], kind[32]; int start, dur; int n = 0;
      if (sscanf(line, "%31s %d %d %31s %n", cap, &start, &dur, kind, &n) < 4) continue;
      std::string note = n ? line + n : "";
      while (!note.empty() && (note.back() == '\n' || note.back() == ' ')) note.pop_back();
      labels.push_back({cap, start, dur, kind, note});
    }
    fclose(f);
  }
  std::map<std::string, std::vector<Frame>> frames;
  int total = 0;
  for (auto &l : labels) {
    if (frames.count(l.cap)) continue;
    if (!replayCapture(dir, l.cap, frames[l.cap])) { printf("FAIL cannot read %s/%s.log[.gz]\n", dir.c_str(), l.cap.c_str()); fails++; return; }
    total += frames[l.cap].size();
  }
  printf("  %zu captures, %d frames, %zu labelled intervals\n", frames.size(), total, labels.size());

  const int kDogLeadMs = 5000;  // of a `mixed` interval, the dog is there
  int dog_n = 0, dog_occ = 0, dog_base = 0, lost = 0, lost_closing = 0, lost_lo = 0, lost_hi = 0;
  int none_n = 0;
  printf("  %-5s %8s %8s %-12s %18s %6s %20s\n", "cap", "start", "dur s", "label", "dog occ new (base)", "lost", "occupied s new (base)");
  for (auto &l : labels) {
    auto &fr = frames[l.cap];
    int d_n = 0, d_occ = 0, d_base = 0, d_lost = 0, d_lost_c = 0, e_occ = 0, e_base = 0;
    bool closing_dog = false;
    for (auto &x : fr) {
      if (x.t < l.start || x.t >= l.start + l.dur) continue;
      e_occ += x.occ; e_base += x.base_occ;
      bool dog = l.kind == "dog" || (l.kind == "mixed" && x.t < l.start + kDogLeadMs);
      if (!dog) continue;
      d_n++; d_occ += x.occ; d_base += x.base_occ;
      if (x.base_occ && !x.occ) { d_lost++; if (x.ph == 'c') d_lost_c++; }
      if (x.occ && !x.occ_lo) lost_lo++;  // (e) the occupied setting at its limits, against the default
      if (x.occ && !x.occ_hi) lost_hi++;
      if (x.ph == 'c') closing_dog = true;
    }
    dog_n += d_n; dog_occ += d_occ; dog_base += d_base; lost += d_lost; lost_closing += d_lost_c;
    char dogcol[40] = "", occcol[40] = "";
    if (d_n) snprintf(dogcol, sizeof dogcol, "%4d/%4d (%4d)", d_occ, d_n, d_base);
    if (l.kind != "control") snprintf(occcol, sizeof occcol, "%6.1f (%6.1f)", e_occ / 10.0f, e_base / 10.0f);
    if (l.kind != "control")
      printf("  %-5s %8d %8.1f %-12s %18s %6d %20s  %s\n", l.cap.c_str(), l.start, l.dur / 1000.0f, l.kind.c_str(), dogcol, d_lost, occcol, l.note.c_str());
    if (l.kind == "none") {
      none_n++;
      CHECK(e_occ <= e_base);  // (b) the rule never lengthens a false hold
      if (l.dur >= 100000) {
        // (b) the two long false holds: 138 s (e05) and 191 s (e07); study 87.7 s and 33.7 s
        int limit = l.cap == "e05" ? 1000 : 450;
        CHECK(e_occ <= limit);
        CHECK(e_base >= (l.cap == "e05" ? 1200 : 1600));  // the baseline really holds this long: the test discriminates
        printf("  long false hold %s: occupied %.1f s with the residue rule, %.1f s without (limit %d s)\n",
               l.cap.c_str(), e_occ / 10.0f, e_base / 10.0f, limit / 10);
      }
    }
    if (closing_dog) {  // (c) the dogs at the door while it was closing
      // The whole closing phase that the interval overlaps (the label is only good to ~1 s). This
      // close ended BECAUSE the live detector fired: the frame after the last closing frame is the
      // door's reversal (`# door: closing -> opening` in the capture), so "caught 0.0 s before the
      // close ended" is by construction, not a thin margin of the test. The replay has 150 s of the
      // capture to learn its background before this close (the live door had hours); it must read
      // occupied inside the closing phase, no later than the live door reversed and no later than
      // the baseline, and the door log must confirm the reversal right after. The margin that is
      // real is the peak over occ_peak at that frame, printed below (0.61 vs 0.60 on this event).
      size_t i0 = 0;
      while (i0 < fr.size() && !(fr[i0].ph == 'c' && fr[i0].t >= l.start)) i0++;
      while (i0 > 0 && fr[i0 - 1].ph == 'c') i0--;
      int c_n = 0, first = -1, first_base = -1, c_t0 = fr[i0].t, c_t1 = c_t0;
      float peak_first = 0;
      size_t i = i0;
      for (; i < fr.size() && fr[i].ph == 'c'; i++) {
        c_n++; c_t1 = fr[i].t;
        if (fr[i].occ && first < 0) { first = fr[i].t; peak_first = fr[i].peak; }
        if (fr[i].base_occ && first_base < 0) first_base = fr[i].t;
      }
      bool reversed = i < fr.size() && (fr[i].ph == 'o' || fr[i].ph == 'r');  // the door log: the live detector fired
      CHECK(reversed);
      CHECK(first >= 0 && first <= c_t1);           // caught inside the closing phase, by the live reversal
      CHECK(first_base >= 0 && first <= first_base);  // no later than without the rule
      CHECK(d_lost_c == 0);
      CHECK(d_occ >= 0.85 * d_n);
      printf("  dogs at the door while closing (%s): closing phase %d frames (%d..%d ms), the door reversed after it (%s); "
             "replay occupied from %d ms (baseline %d), peak %.2f vs occ_peak %.2f; interval coverage %d/%d\n",
             l.cap.c_str(), c_n, c_t0, c_t1, reversed ? "yes" : "NO", first, first_base, peak_first, ge2::Params().occ_peak,
             d_occ, d_n);
    }
    if (l.kind == "control") {  // (d)
      int o = 0, b = 0;
      for (auto &x : fr) { o += x.occ; b += x.base_occ; }
      CHECK(o == 0 && b == 0);
      printf("  control %s: %zu frames, occupied %d (baseline %d)\n", l.cap.c_str(), fr.size(), o, b);
    }
  }
  CHECK(dog_n > 6000 && none_n >= 4);  // the labels loaded
  CHECK(lost == 0);                    // (a)
  CHECK(lost_closing == 0);
  CHECK(dog_occ >= dog_base);
  CHECK(lost_hi == 0 && lost_lo == 0); // (e)
  printf("  dog frames occupied: %d of %d with the residue rule, %d without; lost %d (%d while closing)\n",
         dog_occ, dog_n, dog_base, lost, lost_closing);
  printf("  occupied setting at its maximum (%.2f): %d dog frames lost against the default; at its minimum (0.40): %d\n",
         ge2::kOccPeakMax, lost_hi, lost_lo);
}

int main(int argc, char **argv) {
  printf("synthetic:\n");
  synthetic();
  printf("captures:\n");
  captures(argc > 1 ? argv[1] : "test/data");
  printf(fails ? "%d FAILED\n" : "all detector checks passed\n", fails);
  return fails != 0;
}
