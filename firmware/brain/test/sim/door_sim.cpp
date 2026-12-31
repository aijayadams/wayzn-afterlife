// The Add-on's whole door logic (src/main.cpp, as it is) against a pretend door: Wayzn's STM32, the panel on its drive,
// the doorway sensor, power cuts and restarts. No hardware. Run with run.sh.
//
// The STM32 here behaves as recorded on a real one (docs/STM-FIRMWARE.md, STM-PROTOCOL.md): states, move summaries,
// 1.5 s status lines that go to 10 s, `auto_zero` that takes any command as its end stop, reversals 25 (too much
// current), 12 (stall) and 26 (the brain's flag), after which it closes again by itself.
//
// Each start of the ESP32 is a process of its own, so that the firmware's variables start afresh; what outlives it
// (the door, the STM32, settings, RTC memory) is in `W`, shared by all of them.
#include "Arduino.h"
#include "Preferences.h"
#include "Wire.h"
#include <functional>
#include <vector>
#include <sys/mman.h>
#include <sys/wait.h>
#include <unistd.h>
#include MAIN_CPP

static constexpr int T = 13588;  // full travel. `at`: 0 = jammed into the frame, -70 = on the seal, -T = fully open
struct World {
  double at = -70;
  uint32_t ms = 0;  // since the scenario began
  // the STM32
  bool alive = true, zerod = false, profiled = false, safe = true, status_soon = false;
  bool cal_measured = false;  // auto_zero: the travel is measured, on its last passes
  int U = 4, K = 0, open_to = -6136, prof_at = -1, resets = 0;
  double enc = 0;  // the count at `at` = 0
  uint32_t since = 0, status_at = 0, rx_at = 0, blocked = 0, boot_in = 0;
  uint16_t prof[2][144] = {};
  char line[220] = "";
  // the doorway and the door's quirks
  double dog = 0, room = 20, block = 1e9, drift = 0;
  uint32_t cold_at = 0;
  bool sensor = true, starts = true, cal_hangs = false, cal_browns = false, no_profile = false;
  // what must not happen
  int cmd_in_cal = 0, zero_moving = 0, closed_lie = 0, on_dog = 0, autozeros = 0, quicks = 0;
  uint32_t dog_ms = 0, lie_ms = 0;
  // across restarts
  RtcState rtc_st;
  RtcRef rtc_ref;
  int nvs_n = 0, failed = 0;
  bool soft = false, done = false;
  struct { char k[16]; int n; uint8_t v[600]; } nvs[24];
};
static World *W;
static bool verbose = false;
static std::string said;  // everything the firmware printed in this start

namespace sim {
uint32_t now_ms = 0;
std::deque<char> to_esp;
bool ge_there = true;
std::map<std::string, std::vector<uint8_t>> nvs;
static uint32_t rnd = 1;
static double noise() { double s = 0; for (int i = 0; i < 6; i++) rnd = rnd * 1664525u + 1013904223u, s += (rnd >> 16) / 65536.0 - 0.5; return s * 0.17; }

static int p() { return (int)lround(W->at + W->enc) - W->K; }
static void say(const char *f, ...) {
  char b[300];
  va_list a;
  va_start(a, f), vsnprintf(b, sizeof b, f, a), va_end(a);
  for (char *c = b; *c; c++) to_esp.push_back(*c);
}
static void status() {
  say("%XU%XZ%X%%%XH0;1E0v0=%Xp%XK\r\n", W->U, W->zerod + 2 * W->profiled, 0, stm::moving(stm::phase(W->U)) ? 400 : 28, (unsigned)p(), W->K);
  W->status_at = W->ms;
}
static void go(int U, int why = 0, int cur = 400) {
  if (why) say("8C{%X^%X(%X)%X`%X#\r\n", (unsigned)p(), 200, 670, why, cur);
  W->U = U, W->since = W->ms, W->blocked = 0;
  say("8C{%X^%X(%X)%X`%X#\r\n", (unsigned)p(), 200, 670, U, cur);
}
static void boot() {
  W->U = 4, W->K = 0, W->enc = -W->at, W->zerod = W->profiled = false, W->safe = true, W->open_to = -6136, W->prof_at = -1;
  W->since = W->status_at = W->rx_at = W->ms, W->line[0] = 0, W->cal_measured = false;
  memset(W->prof, 0, sizeof W->prof);
  say("@@0U0Z0%%0H0;1E0v0=0p0K\r\n8C{0^0(0)4`0#\r\n");
}
void stmReset() { W->alive = false, W->resets++, W->boot_in = 10; }  // its first words come after a moment

static bool calibratingNow() { return W->U == 0x10 || W->U == 0x14 || W->U == 0x15; }
static void command(char *l) {
  char *w[12] = {};
  int n = 0;
  for (char *t = strtok(l, " "); t && n < 11; t = strtok(nullptr, " ")) w[n++] = t;
  if (!n) return;
  const std::string c = w[0];
  const int a = n > 1 ? atoi(w[1]) : 0;
  const bool moves = c == "open" || c == "close" || c == "stop" || c == "disengage" || c == "engage" || c == "auto_zero";
  if (calibratingNow() && (moves || c == "zero" || c == "set_obstruction")) {
    W->cmd_in_cal++;
    if (moves) { W->enc = -W->at; if (W->U == 0x10) go(0x14, 2); return; }  // taken as the end stop
  }
  if (c == "c") say("%d\r\n", stm::moving(stm::phase(W->U)) ? 400 : 28);
  else if (c == "set_profile" && n > 3) for (int i = 3; i < n; i++) W->prof[w[1][0] == 'c'][(atoi(w[2]) + i - 3) % 144] = atoi(w[i]);
  else if (c == "get_profile") W->prof_at = 0;
  else if (c == "profiled_state") W->profiled = a;
  else if (c == "set_open_to") W->open_to = a;
  else if (c == "set_dooroffset") W->K = a;
  else if (c == "reset_zero") W->zerod = false;
  else if (c == "zero" && n > 2) {
    if (stm::moving(stm::phase(W->U)) && !calibratingNow()) W->zero_moving++;
    W->zerod = true, W->enc = a + W->K - W->at;
    go(atoi(w[2]), 0, 28);
  }
  else if (c == "clear_obstruction") { W->safe = true; if (W->U == 7) go(0x0D); }
  else if (c == "set_obstruction") W->safe = false;
  else if (c == "auto_zero") { W->autozeros++, W->zerod = false, W->cal_measured = false, memset(W->prof, 0, sizeof W->prof), go(0x10); }
  else if (c == "disengage") {
    if (!W->zerod) W->quicks++, go(0x1B);
    else if (p() <= 50 - W->K) go(0x1D);
    else go(0x1A);
  }
  else if (c == "open" && W->zerod && W->U != 0x1D && W->U != 0x0C) go(0x0C);
  else if (c == "close" && W->zerod) go(0x0D);
  else if (c == "stop" && stm::moving(stm::phase(W->U))) go(W->zerod ? 0x0F : 4);
}
void stmRx(char ch) {
  if (!W->alive) return;
  W->rx_at = W->ms;
  if (ch != '\n' && ch != '\r') { size_t n = strlen(W->line); if (n < sizeof W->line - 1) W->line[n] = ch, W->line[n + 1] = 0; return; }
  char l[220];
  strcpy(l, W->line), W->line[0] = 0;
  command(l);
}
// A press of the door's own button.
static void button() {
  if (W->U == 0x0E) go(0x0C);
  else if (W->U == 0x0F || W->U == 7) go(0x0D);
}

static void stmTick() {
  if (W->boot_in && !--W->boot_in) W->alive = true, boot();
  if (!W->alive) return;
  if (W->ms - W->status_at >= (W->ms - W->rx_at < 25000 ? 1500u : 10000u)) status();
  if (W->prof_at >= 0 && W->ms % 25 == 0) {
    int i = W->prof_at++;
    say("%X%c", W->prof[i / 144][i % 144], i < 144 ? 'P' : 'g');
    if (W->prof_at == 288) W->prof_at = -1;
  }
  const uint32_t t = W->ms - W->since;
  auto opening = [&](double v, double target) {  // true = there
    if (p() <= target + 45) return true;
    W->at = max(W->at - v, (double)-T);
    return W->at <= -T && ++W->blocked > 150;
  };
  // Closing pushes up to `end`, or up to what is in the way.
  auto stuck = [&](double v, double end) {
    if (W->at <= W->block && W->block < end) end = W->block;
    if (W->at + v < end) { W->at += v, W->blocked = 0; return false; }
    if (W->at < end) W->at = end;
    return ++W->blocked > 350;
  };
  switch (W->U) {
    case 0x0C:
      if (!opening(1.25, W->open_to)) break;
      go(0x0F, 3);
      break;
    case 0x1A: if (opening(1.1, 50 - W->K)) go(0x1D, 3); break;
    case 0x1B: if (opening(0.96, -100000)) go(0x1D, 2, 28); break;
    case 0x0D:
      if (!W->safe) { go(0x26); break; }
      if (p() >= -60) { go(0x0E, 3); break; }
      if (stuck(0.95, -70)) {
        if (p() > -100) go(0x0E, 0, 330);
        else go(W->block < -100 && ((int)W->block & 1) ? 0x12 : 0x25, 1, 900);  // an odd place: a hard stop
      }
      break;
    case 0x25: case 0x12: case 0x26: {  // open, then close again by itself
      const double target = W->U == 0x26 ? W->open_to : -100000;
      if (!opening(1.25, target)) break;
      if (W->at <= -T) W->enc = -W->at;  // p = -K at the end stop
      if (!W->safe) go(7, 3);
      else go(0x0F, 3), go(0x0D);
      break;
    }
    case 0x10: if (t > 300 && opening(1.25, -100000)) W->enc = -W->at, W->K = 0, go(0x14, 2); break;
    case 0x14:
      if (W->cal_measured && p() >= -94) { for (int i = 0; i < 143; i++) W->prof[0][i] = 500 + i, W->prof[1][i] = 400 + i;
        W->zerod = true, W->profiled = !W->no_profile; go(0x0E, 3); break; }
      if (!stuck(0.95, W->cal_measured ? -70 : 0) || W->cal_hangs) break;
      if (W->cal_browns) { boot(); break; }
      W->K = (int)lround(W->at + W->enc), W->cal_measured = true, go(0x15, 2);
      break;
    case 0x15: if (opening(1.35, 50 - W->K)) go(0x14, 3); break;
    default: break;
  }
}

static double px[64];
int geByte(int reg) {
  int i = (reg - 0x80) / 2;
  int v = (int)lround(px[i & 63] * 4) & 0xFFF;
  return reg & 1 ? v >> 8 : v & 0xFF;
}
static void sceneTick() {
  if (W->ms % 100) return;
  const double warmup = 3 * (1 - exp(-(double)(W->ms - W->cold_at) / 25000));
  for (int i = 0; i < 64; i++) px[i] = W->room + W->drift + warmup + noise();
  if (W->dog > 0) for (int i : {34, 35, 42, 43, 44}) px[i] += W->dog;
  ge_there = W->sensor;
}
static void watch() {
  // Never still closing on a dog that has been in the doorway for 1.5 s (the calibration pushes gently and isn't stopped).
  W->dog_ms = W->dog >= 1.5 && W->U == 0x0D ? W->dog_ms + 1 : 0;
  if (W->dog_ms == 1500 && s_obst) W->on_dog++;
  // Never called closed when it isn't (more than 0.5 in open).
  W->lie_ms = !strcmp(api::snap.state, "closed") && W->at < -450 ? W->lie_ms + 1 : 0;
  if (W->lie_ms == 3000) W->closed_lie++;
}
void tick() { now_ms++, W->ms++, stmTick(), sceneTick(), watch(); }
void logged(const char *l) {
  said += l, said += '\n';
  if (verbose) printf("%7.1f %s\n", W->ms / 1000.0, l);
}
}  // namespace sim

// ---------- what a scenario says ----------
static void run(double s) { for (uint32_t end = sim::now_ms + (uint32_t)(s * 1000); (int32_t)(end - sim::now_ms) > 0;) loop(); }
static bool until(double s, const std::function<bool()> &f) {
  for (uint32_t end = sim::now_ms + (uint32_t)(s * 1000); (int32_t)(end - sim::now_ms) > 0;) { loop(); if (f()) return true; }
  return false;
}
static bool saw(const char *t) { return said.find(t) != std::string::npos; }
static const char *state() { return api::snap.state; }
static bool closed() { return !strcmp(state(), "closed") && W->at > -300; }
static bool open() { return !strcmp(state(), "open"); }
static bool known() { return !strcmp(api::snap.position, "known"); }
static bool ask(api::Cmd c, const char *body = "", bool arg = false) {
  api::Request r{};
  r.cmd = c, r.arg = arg;
  strlcpy(r.body, body, sizeof r.body);
  api::asked.push_back(&r);
  until(1, [&] { return r.done; });
  run(0.2);
  return r.ok;
}
static void type(const char *l) { net::typed += l, net::typed += '\n'; run(0.1); }
#define CHECK(x) do { if (!(x)) { W->failed++; printf("  FAILED line %d: %s\n    at %.1f s: door %s (%s), really at %.0f, STM U=%X p=%d, position %s, fault '%s'\n", __LINE__, #x, \
  W->ms / 1000.0, state(), api::snap.detail, W->at, W->U, sim::p(), api::snap.position, api::snap.fault); } } while (0)

struct Start { bool cold; std::function<void()> then; };
struct Scenario { const char *name; std::function<void()> before; std::vector<Start> starts; };

// A door set up and calibrated: closed, position known, auto-open on, the travel and the profile kept.
static void firstTime() {
  CHECK(ask(api::CMD_SETTINGS, "{\"expected_travel\":13588,\"auto_open\":true,\"open_inches\":8}"));
  CHECK(until(260, [] { return closed() && known(); }));
  run(30);
  CHECK(api::snap.profile_stored);
  CHECK(!api::snap.fault[0]);
}
static void dogComes() { W->dog = 2.5; }
static void dogGoes() { W->dog = 0; }

static const std::vector<Scenario> kScenarios = {
    {"a new door calibrates and closes", [] {}, {{true, [] {
       firstTime();
       CHECK(W->autozeros == 1);
       CHECK(api::snap.travel == T || abs(api::snap.travel - T) < 10);
     }}}},
    {"a new door opens 16 in, sees a dog, and never goes for the end stop", [] {}, {
       {true, [] {
          run(1);
          CHECK(api::snap.open_counts == -12272 && api::snap.cell_view == 1 && api::snap.muted_cells == 0);
          CHECK(ask(api::CMD_SETTINGS, "{\"auto_open\":true}"));
          CHECK(until(260, [] { return closed() && known(); }));
          run(30);
          CHECK(W->open_to == -12272);
          dogComes();
          CHECK(until(15, open));
          CHECK(fabs(W->at + 12272) < 60);
          dogGoes();
          CHECK(until(60, closed));
          for (const char *all : {"{\"open_inches\":28583}", "{\"open_percent\":100}", "{\"open_counts\":-1e30}"}) {
            CHECK(ask(api::CMD_SETTINGS, "{\"open_inches\":8}")); run(1);
            CHECK(W->open_to == -6136);
            CHECK(ask(api::CMD_SETTINGS, all)); run(1);
            CHECK(abs(W->open_to + 12909) < 12 && api::snap.open_counts == W->open_to);
          }
          CHECK(!ask(api::CMD_SETTINGS, "{\"open_inches\":2.5}") && !ask(api::CMD_SETTINGS, "{\"open_inches\":-8}"));
        }}}},
    {"set to open further than the door turns out to go", [] {}, {
       {true, [] {
          CHECK(ask(api::CMD_SETTINGS, "{\"open_inches\":28583,\"auto_open\":true}"));
          CHECK(until(260, [] { return closed() && known(); }));
          run(3);
          CHECK(abs(W->open_to + 12909) < 12 && fabs(api::snap.open_percent - 95) < 0.2);
          CHECK(ask(api::CMD_OPEN) && until(25, open));
          CHECK(W->at > -T + 500);
        }},
       {true, [] {  // after a power cut the kept travel does, before anything is measured
          CHECK(until(60, [] { return W->open_to != -6136; }));
          CHECK(abs(W->open_to + 12909) < 12);
        }}}},
    {"a calibration that ends without a profile: it opens, also when asked at once, and after a power cut", [] { W->no_profile = true; }, {
       {true, [] {
          CHECK(until(260, closed) && W->U == 0x0E);
          CHECK(ask(api::CMD_OPEN));
          CHECK(until(30, open));
          CHECK(ask(api::CMD_CLOSE) && until(40, closed));
          CHECK(known() && !api::snap.fault[0] && W->autozeros == 1 && W->cmd_in_cal == 0);
          CHECK(ask(api::CMD_SETTINGS, "{\"auto_open\":true}"));
          run(5), dogComes();
          CHECK(until(20, open));
          dogGoes();
          CHECK(until(60, closed));
        }},
       {true, [] {
          CHECK(until(260, [] { return closed() && known(); }));
          run(10);
          CHECK(W->autozeros == 2 && ask(api::CMD_OPEN) && until(20, open));
        }}}},
    {"settings saved before the cells could be moved keep the whole view", [] { bool on = true; sim::nvs["auto"].assign((uint8_t *)&on, (uint8_t *)&on + 1); }, {{true, [] {
       run(1);
       CHECK(api::snap.cell_view == 0);
     }}}},
    {"opens for a dog, closes behind it", [] {}, {{true, [] {
       firstTime();
       for (int i = 0; i < 6; i++) {
         dogComes();
         CHECK(until(8, open));
         run(6), dogGoes();
         CHECK(until(60, closed));
         run(40);
       }
       CHECK(known() && !api::snap.fault[0]);
     }}}},
    {"a dog comes while it closes: turns back, then closes", [] {}, {{true, [] {
       firstTime();
       ask(api::CMD_OPEN), until(10, open), run(3);
       CHECK(ask(api::CMD_CLOSE));
       run(3), dogComes(), run(8);
       CHECK(open());
       CHECK(saw("set_obstruction"));
       dogGoes();
       CHECK(until(60, closed));
       CHECK(!api::snap.fault[0]);
     }}}},
    {"Home Assistant's open holds; its close waits for the dog", [] {}, {{true, [] {
       firstTime();
       ask(api::CMD_OPEN);
       CHECK(until(10, open));
       run(120);
       CHECK(open() && api::snap.hold);
       dogComes(), run(3);
       CHECK(ask(api::CMD_CLOSE) && api::snap.close_pending);
       run(20);
       CHECK(open());
       dogGoes();
       CHECK(until(40, closed));
     }}}},
    {"muted cells: a dog there doesn't open the door or keep it open, also after a restart", [] {}, {
       {true, [] {
          firstTime();
          CHECK(!ask(api::CMD_SETTINGS, "{\"muted_cells\":65535}") && !ask(api::CMD_SETTINGS, "{\"muted_cells\":1.5}"));
          CHECK(ask(api::CMD_SETTINGS, "{\"cell_view\":0,\"muted_cells\":1536}"));  // where this dog stands
          dogComes(), run(20);
          CHECK(closed() && !api::snap.occupied && api::snap.cells.heat[9] > 1);
          dogGoes(), run(60);
          CHECK(ask(api::CMD_OPEN) && until(10, open));
          dogComes(), run(3);
          CHECK(ask(api::CMD_CLOSE) && !api::snap.close_pending);
          W->on_dog = 0;
          CHECK(until(20, closed));
          W->on_dog = 0;  // it was asked to
          dogGoes(), run(30);
        }},
       {false, [] {
          run(5);
          CHECK(closed() && api::snap.muted_cells == 1536);
          dogComes(), run(20);
          CHECK(closed());
          CHECK(ask(api::CMD_SETTINGS, "{\"muted_cells\":0}"));
          CHECK(until(8, open));  // the dog is still there
          CHECK(api::snap.cells.dogs[9] == 1);
          dogGoes();
          CHECK(until(60, closed));
          // The cells over one half: the mutes of the whole view go, unless new ones come with it.
          CHECK(!ask(api::CMD_SETTINGS, "{\"cell_view\":3}") && !ask(api::CMD_SETTINGS, "{\"cell_view\":0.5}"));
          CHECK(ask(api::CMD_SETTINGS, "{\"muted_cells\":5}") && ask(api::CMD_SETTINGS, "{\"cell_view\":0}"));
          run(1);
          CHECK(api::snap.muted_cells == 5);
          CHECK(ask(api::CMD_SETTINGS, "{\"cell_view\":1}"));
          run(1);
          CHECK(api::snap.muted_cells == 0 && api::snap.cell_view == 1);
          CHECK(ask(api::CMD_SETTINGS, "{\"muted_cells\":6,\"cell_view\":2}"));
          run(1);
          CHECK(api::snap.muted_cells == 6 && api::snap.cell_view == 2);
        }},
       {false, [] {
          run(5);
          CHECK(api::snap.muted_cells == 6 && api::snap.cell_view == 2);
        }}}},
    {"something in the way: three turns and it stays open", [] {}, {{true, [] {
       firstTime();
       ask(api::CMD_OPEN), until(10, open), run(3);
       W->block = -4000;
       ask(api::CMD_CLOSE);
       CHECK(until(120, [] { return api::snap.fault[0] != 0; }));
       CHECK(until(30, open));
       run(60);
       CHECK(open());
       CHECK(!ask(api::CMD_CLOSE));
       W->block = 1e9;
       ask(api::CMD_CLEAR_FAULT), run(2), ask(api::CMD_CLOSE);
       CHECK(until(120, closed));
     }}}},
    {"the door's button", [] {}, {{true, [] {
       firstTime();
       sim::button();
       CHECK(until(8, open));
       sim::button(), run(2), dogComes(), run(6);
       CHECK(open());
       dogGoes();
       CHECK(until(60, closed));
     }}}},
    {"the sensor dies: no close, opens still work", [] {}, {{true, [] {
       firstTime();
       ask(api::CMD_OPEN), until(10, open), run(2);
       W->sensor = false, run(3);
       CHECK(!ask(api::CMD_CLOSE));
       run(30);
       CHECK(open());
       W->sensor = true, run(5);
       CHECK(ask(api::CMD_CLOSE));
       CHECK(until(30, closed));
       W->sensor = false, run(3), ask(api::CMD_OPEN);
       CHECK(until(10, open));
     }}}},
    {"an ESP32 restart changes nothing", [] {}, {
       {true, [] { firstTime(); }},
       {false, [] { run(5); CHECK(closed() && known()); dogComes(); CHECK(until(8, open)); run(3), dogGoes(); CHECK(until(60, closed)); ask(api::CMD_OPEN), until(9, open); run(6); }},
       {false, [] { run(60); CHECK(open() && api::snap.hold && known()); CHECK(ask(api::CMD_CLOSE)); CHECK(until(30, closed)); CHECK(W->autozeros == 1); }}}},
    {"a restart, and the whole view comes back shifted: no dog, but a real one still opens", [] {}, {
       {true, [] { firstTime(); }},
       {false, [] { W->room += 0.6; run(20); CHECK(closed() && known()); dogComes(); CHECK(until(8, open)); run(3), dogGoes(); CHECK(until(60, closed)); run(20); }},
       {false, [] { W->room -= 0.6; run(20); CHECK(closed()); dogComes(), run(1); }},
       {false, [] { CHECK(until(8, open)); dogGoes(); CHECK(until(60, closed)); }}}},
    {"a power cut, door closed: finds the open end, no full calibration", [] {}, {
       {true, firstTime},
       {true, [] {
          CHECK(until(200, [] { return W->quicks || W->autozeros > 1; }));
          CHECK(until(90, [] { return closed() && known(); }));
          run(60);
          CHECK(closed() && known() && !api::snap.fault[0]);
          CHECK(W->quicks == 1 && W->autozeros == 1);
          dogComes(); CHECK(until(8, open)); run(3), dogGoes(); CHECK(until(60, closed));
        }}}},
    {"a power cut, door open", [] {}, {
       {true, [] { firstTime(); ask(api::CMD_OPEN), until(9, open); }},
       {true, [] {
          CHECK(until(260, [] { return closed() && known(); }));
          CHECK(W->quicks == 1 && W->autozeros == 1 && !api::snap.fault[0]);
        }}}},
    {"a power cut, auto-close off: stays open until asked", [] {}, {
       {true, [] { firstTime(); ask(api::CMD_SETTINGS, "{\"auto_close\":false}"); }},
       {true, [] {
          run(260);
          CHECK(open() && known());
          CHECK(ask(api::CMD_CLOSE));
          CHECK(until(40, closed));
          CHECK(W->quicks == 1 && W->autozeros == 1);
        }}}},
    {"a power cut, auto-open off (as a new door is)", [] {}, {
       {true, [] { firstTime(); ask(api::CMD_SETTINGS, "{\"auto_open\":false}"); }},
       {true, [] { CHECK(until(260, [] { return closed() && known(); })); CHECK(W->quicks == 1 && W->autozeros == 1); }}}},
    {"a power cut, an open from Home Assistant while it looks for the end: stays open", [] {}, {
       {true, firstTime},
       {true, [] {
          CHECK(until(200, [] { return W->quicks > 0; }));
          run(3), ask(api::CMD_OPEN);
          run(180);
          CHECK(open());
          CHECK(ask(api::CMD_CLOSE));
          CHECK(until(200, [] { return closed() && known(); }));
        }}}},
    {"a power cut, a dog in the doorway as it finds the end: waits, then closes", [] {}, {
       {true, firstTime},
       {true, [] {
          CHECK(until(200, [] { return W->quicks > 0; }));
          run(3), dogComes(), run(60);
          CHECK(open() && W->autozeros == 1);
          dogGoes();
          CHECK(until(60, [] { return closed() && known(); }));
          CHECK(W->autozeros == 1);
        }}}},
    {"a power cut, stopped while it looks for the end: calibrates", [] {}, {
       {true, firstTime},
       {true, [] {
          CHECK(until(200, [] { return W->quicks > 0; }));
          run(4), ask(api::CMD_STOP);
          CHECK(until(400, [] { return closed() && known(); }));
          CHECK(W->autozeros == 2 && !api::snap.fault[0]);
        }}}},
    {"a power cut, the kept travel is 100 short: the first close shows it, calibrates", [] {}, {
       {true, [] { firstTime(); type("travel set 13488"); }},
       {true, [] { CHECK(until(500, [] { return closed() && known() && W->autozeros == 2; })); run(20); CHECK(!api::snap.fault[0]); CHECK(W->at > -110); }}}},
    {"a power cut, the kept travel is 100 long: pushes on the seal, calibrates", [] {}, {
       {true, [] { firstTime(); type("travel set 13688"); }},
       {true, [] { CHECK(until(500, [] { return closed() && known() && W->autozeros == 2; })); run(20); CHECK(!api::snap.fault[0]); }}}},
    {"two power cuts, the second while it looks for the end", [] {}, {
       {true, firstTime},
       {true, [] { CHECK(until(200, [] { return W->quicks > 0; })); run(5); }},
       {true, [] { CHECK(until(300, [] { return closed() && known(); })); CHECK(W->autozeros == 1); }}}},
    {"an ESP32 restart between finding the end and the first close", [] {}, {
       {true, [] { firstTime(); ask(api::CMD_SETTINGS, "{\"auto_close\":false}"); }},
       {true, [] { run(200); CHECK(open() && known()); }},
       {false, [] { run(5); CHECK(open() && known()); CHECK(ask(api::CMD_CLOSE)); CHECK(until(40, closed)); }}}},
    {"the STM32 doesn't start by itself after a power cut", [] {}, {
       {true, [] { firstTime(); W->starts = false; }},
       {true, [] { CHECK(until(320, [] { return closed() && known(); })); CHECK(W->resets >= 1); }}}},
    {"the calibration hangs at the closed end", [] { W->cal_hangs = true; }, {{true, [] {
       ask(api::CMD_SETTINGS, "{\"expected_travel\":13588,\"stall_allowance\":30}");
       CHECK(until(260, [] { return closed() && known(); }));
       CHECK(!api::snap.fault[0]);
     }}}},
    {"the STM32 browns out at the closed end of a calibration", [] { W->cal_browns = true; }, {{true, [] {
       ask(api::CMD_SETTINGS, "{\"expected_travel\":13588,\"stall_allowance\":30}");
       CHECK(until(260, [] { return closed() && known(); }));
       CHECK(!api::snap.fault[0]);
     }}}},
    {"a new door without Expected travel, its calibration hangs: opens with a fault, and can be put right", [] { W->cal_hangs = true; }, {{true, [] {
       CHECK(until(1200, [] { return api::snap.fault[0] != 0; }));
       CHECK(until(60, open));
       run(300);
       CHECK(open() && !known());
       ask(api::CMD_SETTINGS, "{\"expected_travel\":13588,\"stall_allowance\":30}");
       ask(api::CMD_CLEAR_FAULT);
       CHECK(until(200, [] { return closed() && known(); }));
       run(60);
       CHECK(!api::snap.fault[0]);
     }}}},
    {"a calibration cut short by something in the way isn't believed", [] { W->block = -4000; }, {{true, [] {
       ask(api::CMD_SETTINGS, "{\"expected_travel\":13588}");
       run(400);
       CHECK(!known() && strcmp(state(), "closed"));
       W->block = 1e9;
       ask(api::CMD_CLEAR_FAULT);
       CHECK(until(200, [] { return closed() && known(); }));
     }}}},
    {"a whole day", [] {}, {{true, [] {
       firstTime();
       for (int i = 0; i < 60; i++) {
         sim::rnd = sim::rnd * 31 + i;
         W->room += (i % 7 - 3) * 0.1;
         dogComes(), run(2 + i % 9), dogGoes(), run(8 + i % 23);
         if (i % 5 == 0) dogComes(), run(4), dogGoes();
         run(60 + i);
       }
       CHECK(until(120, closed));
       CHECK(known() && !api::snap.fault[0]);
     }}}},
};

static void startEsp(const Start &s) {
  for (int i = 0; i < W->nvs_n; i++) sim::nvs[W->nvs[i].k].assign(W->nvs[i].v, W->nvs[i].v + W->nvs[i].n);
  if (s.cold) {
    W->cold_at = W->ms;
    if (W->starts) W->alive = true, sim::boot(); else W->alive = false;
  } else {
    rtc_st = W->rtc_st, rtc_ref = W->rtc_ref;
  }
  setup();
  s.then();
  W->rtc_st = rtc_st, W->rtc_ref = rtc_ref, W->nvs_n = 0;
  for (auto &e : sim::nvs) {
    auto &o = W->nvs[W->nvs_n++];
    strlcpy(o.k, e.first.c_str(), sizeof o.k), o.n = e.second.size(), memcpy(o.v, e.second.data(), e.second.size());
  }
  W->done = true;
}

int main(int argc, char **argv) {
  const char *only = argc > 1 ? argv[1] : "";
  verbose = argc > 2;
  int failed = 0, n = 0;
  setvbuf(stdout, nullptr, _IOLBF, 0);
  for (const Scenario &sc : kScenarios) {
    if (!strstr(sc.name, only)) continue;
    n++;
    W = new (mmap(nullptr, sizeof(World), PROT_READ | PROT_WRITE, MAP_SHARED | MAP_ANONYMOUS, -1, 0)) World();
    sc.before();
    for (const Start &s : sc.starts) {
      W->done = false;
      fflush(stdout);
      const pid_t child = fork();
      if (!child) { startEsp(s); fflush(stdout); _exit(0); }
      waitpid(child, nullptr, 0);
      if (!W->done) { printf("  the firmware crashed\n"); W->failed++; break; }
    }
    auto never = [&](int k, const char *what) { if (k) W->failed++, printf("  FAILED: %s, %d times\n", what, k); };
    never(W->cmd_in_cal, "a command during auto_zero (it takes it as the end stop)");
    never(W->zero_moving, "`zero` while the door moves");
    never(W->closed_lie, "called closed while open");
    never(W->on_dog, "went on closing on a dog");
    never(W->zerod && W->profiled && !W->prof[1][8], "the STM32 left without the learned motor currents");
    printf("%s  %s\n", W->failed ? "FAILED" : "ok    ", sc.name);
    failed += W->failed > 0;
  }
  printf("%d scenarios, %d failed\n", n, failed);
  return failed != 0;
}
