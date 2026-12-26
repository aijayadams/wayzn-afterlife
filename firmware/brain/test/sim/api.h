// Stands in for src/api.h (HTTP): the same Snapshot, commands and queue, asked by the test.
// Snapshot and Request have to match src/api.h; a field the door code sets and this lacks doesn't compile.
#pragma once
#include "Arduino.h"
#include "presence2.h"
namespace api {
struct Snapshot {
  char state[12] = "unknown", detail[24] = "", position[10] = "unknown", fault[64] = "";
  bool presence = false, occupied = false, auto_mode = false, hold = false, grideye_ok = false;
  bool auto_close = true, obst = true, close_pending = false;
  int32_t presence_age_ms = -1, occupied_age_ms = -1;
  uint32_t hold_s = 15;
  int open_counts = 0, expected_travel = 0, travel = 0, stall_allowance = 0, closed_end_drift = 0;
  bool closed_end_limit = false;
  int motor_current = 0, last_move_peak = -1, last_move_effort = -1, effort_current = 0, effort_limit = 0;
  float travel_inches = -1, expected_travel_inches = 0;
  bool profile_stored = false;
  float open_percent = 0, open_inches = 0, presence_th = 0, occupied_th = 0;
  uint16_t muted_cells = 0;
  uint8_t cell_view = 0;
  ge2::CellView cells;
  int p = 0;
  uint32_t status_age_ms = 0xFFFFFFFF, uptime_s = 0;
};
enum Cmd : uint8_t { CMD_OPEN, CMD_CLOSE, CMD_STOP, CMD_AUTO, CMD_SETTINGS, CMD_CLEAR_FAULT, CMD_CALIBRATE, CMD_RELEARN };
struct Request { Cmd cmd; bool arg; char body[400]; bool done, ok; char reason[128]; };
static Snapshot snap;
static uint32_t n_requests = 0, n_denied = 0;
static std::deque<Request *> asked;
static void init() {}
static void begin() {}
static void poll() {}
static void publish(const Snapshot &s) { snap = s; }
static Request *next() {
  if (asked.empty()) return nullptr;
  Request *r = asked.front();
  asked.pop_front();
  return r;
}
static void finish(Request *r, bool ok, const char *why) { r->ok = ok; strlcpy(r->reason, why ? why : "", sizeof r->reason); r->done = true; }
static bool anyFinished() { return false; }
static void release() {}
}  // namespace api
