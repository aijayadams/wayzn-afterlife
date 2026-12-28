// The ESP32 Add-on's dog detector (C++) behind plain C functions, for tests/same.rs.
#include <stdint.h>
#include <string.h>
#include "presence2.h"

extern "C" {
struct ReadingOut { bool present, occupied, has_ref; int warm, peak_i; uint64_t residue; float score, occ_score, peak, max_delta, heat[16]; uint16_t dogs[16]; };
static void out(const ge2::Detector &d, const ge2::Result &r, ReadingOut *o, float *bg, float *var) {
  *o = {r.present, r.occupied, d.hasRef(), r.warm, r.peak_i, r.residue_mask, r.score, r.occ_score, r.peak, r.max_delta, {}, {}};
  memcpy(o->heat, r.heat, sizeof o->heat), memcpy(o->dogs, d.dogs, sizeof o->dogs);
  memcpy(bg, d.bg, sizeof d.bg), memcpy(var, d.var, sizeof d.var);
}
void *det_new(int res_frames, float occ_peak, uint16_t muted, uint8_t view) {
  auto *d = new ge2::Detector;
  d->p.res_frames = res_frames, d->p.occ_peak = occ_peak, d->p.occ_peak_off = 0.75f * occ_peak, d->p.muted = muted, d->p.view = view;
  return d;
}
void det_free(void *p) { delete (ge2::Detector *)p; }
void det_reset(void *p, bool keep_ref) { ((ge2::Detector *)p)->reset(keep_ref); }
void det_update(void *p, const float *t, bool closed, bool known, float frac, ReadingOut *o, float *bg, float *var) {
  auto &d = *(ge2::Detector *)p;
  out(d, d.update(t, closed, known, frac), o, bg, var);
}
float cpp_pixel_c(uint8_t lo, uint8_t hi) { return ge2::pixelC(lo, hi); }
}
