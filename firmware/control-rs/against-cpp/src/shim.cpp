// The C++ door logic behind plain C functions, for tests/same.rs.
#include "door.h"
#include "doorway.h"
#include "motion.h"
#include "tilt.h"

extern "C" {
// ---- motion.h
struct LegIn { float speed, accel, creep, max_duty, limit_ma, fast_ma, push_max_s, push_slow_s; bool push_ok; };
struct LegOut { int state; float duty, speed, want, smooth_ma, pushed_s, top, extra; const char *why; };
void *leg_new(const LegIn *c, int goal) {
  LegConfig k;
  k.speed = c->speed, k.accel = c->accel, k.creep = c->creep, k.max_duty = c->max_duty, k.limit_ma = c->limit_ma, k.fast_ma = c->fast_ma;
  k.push_max_s = c->push_max_s, k.push_slow_s = c->push_slow_s, k.push_ok = c->push_ok;
  return new LegControl(k, goal);
}
void leg_free(void *p) { delete (LegControl *)p; }
void leg_step(void *p, uint32_t us, int moved, float ma, float normal, float margin, LegOut *o) {
  auto &l = *(LegControl *)p;
  o->state = (int)l.step(us, moved, ma, normal, margin);
  o->duty = l.duty, o->speed = l.speed, o->want = l.want, o->smooth_ma = l.smooth_ma, o->pushed_s = l.pushed_s;
  o->top = l.load.top, o->extra = l.load.extra, o->why = l.why;
}
// ---- tilt.h
void *tilt_new(const float *ref) { auto *t = new ArmTilt; for (int i = 0; i < 3; i++) t->ref[i] = ref[i]; return t; }
void tilt_free(void *p) { delete (ArmTilt *)p; }
bool tilt_update(void *p, const float *a, uint32_t now, float *angle) {
  auto &t = *(ArmTilt *)p;
  t.update(a, now);
  *angle = t.angle;
  return t.up;
}
// ---- presence2.h, drift.h, doorway.h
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
void *dw_new() { return new Doorway; }
void dw_free(void *p) { delete (Doorway *)p; }
void dw_restore(void *p, const float *bg, const float *var) { ((Doorway *)p)->restore(bg, var); }
void dw_frame(void *p, const float *t, uint32_t now, bool closed, bool known, bool still, float frac, ReadingOut *o, float *bg, float *var) {
  auto &d = *(Doorway *)p;
  d.frame(t, now, closed, known, still, frac);
  out(d.det, d.last, o, bg, var);
}
const char *dw_state(void *p, uint32_t now, uint32_t *relearns, float *shift) {
  auto &d = *(Doorway *)p;
  *relearns = d.relearns, *shift = d.restore_shift;
  return d.state(now);
}
bool dw_first_close(void *p, uint32_t now) { return ((Doorway *)p)->first_close(now); }
void dw_relearn(void *p) { ((Doorway *)p)->relearn(); }
bool cpp_nearly_shut(int pos, int closed, bool homed) { return nearly_shut(pos, closed, homed); }
float cpp_pixel_c(uint8_t lo, uint8_t hi) { return ge2::pixelC(lo, hi); }
// ---- door.h
struct DoorOut { bool hold, stowed, arm_up, waiting, waiting_to_close; const char *fault, *note; };
void *door_new(bool auto_open, bool auto_close, uint32_t hold_s) {
  auto *d = new DoorLogic;
  d->auto_open = auto_open, d->auto_close = auto_close, d->hold_s = hold_s;
  return d;
}
void door_free(void *p) { delete (DoorLogic *)p; }
void door_begin(void *p, uint32_t now, bool known) { ((DoorLogic *)p)->begin(now, known); }
void door_open(void *p, uint32_t now, bool known, bool held) { ((DoorLogic *)p)->open(now, known, held); }
bool door_close(void *p, uint32_t now, bool known) { return ((DoorLogic *)p)->close(now, known); }
void door_calibrate(void *p, uint32_t now, bool then_close) { ((DoorLogic *)p)->calibrate(now, then_close); }
void door_press(void *p, uint32_t now, bool known, bool is_open) { ((DoorLogic *)p)->press(now, known, is_open); }
void door_arm(void *p, uint32_t now, bool up) { ((DoorLogic *)p)->arm(now, up); }
void door_clear_fault(void *p) { ((DoorLogic *)p)->clear_fault(); }
int door_next(void *p, uint32_t now, bool known, bool open, bool clear, bool present) {
  return (int)((DoorLogic *)p)->next({now, known, open, clear, present});
}
void door_ended(void *p, int act, int how, uint32_t now, bool known, bool moved) { ((DoorLogic *)p)->ended((Act)act, (Ended)how, now, known, moved); }
void door_state(void *p, DoorOut *o) {
  auto &d = *(DoorLogic *)p;
  *o = {d.hold, d.stowed, d.arm_up, d.waiting(), d.waiting_to_close(), d.fault, d.note};
}
}
