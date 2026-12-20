// What the door does by itself: find its position after a power-up, answer the button and Home Assistant, open for a
// dog and close after it, and react when a move ends early. It only decides; main.cpp makes the moves and reports
// back. No hardware here: test/door_test.cpp runs it. The rules are the ESP32 Add-on's (docs/API.md) unless noted.
//
// - Opening always wins, and is never refused. Position unknown: touch the open end (3 tries), never the closed one.
// - A close waits until the doorway has been clear for 3 s (gives up after 5 min).
// - Auto: open when the detector says a dog wants out; close once clear for hold_s, unless the door is held open
//   (opened from Home Assistant, or its last close met something).
// - A close that meets heat opens again, and a requested one tries again once clear for hold_s. A close that meets
//   something solid opens again and is held open until someone asks for a close.
// - The arm swung up off the panel: retract it once and keep it there. Once it is down
//   again it waits for the button (or an open): hands are at the arm, and Home Assistant may ask for a close by itself.
// - 3 of those in 2 minutes (or 3 solid ones in 10: Home Assistant may ask again every minute), or 10 openings for a dog in 15: a fault. The door opens, stays open and won't close until
//   the fault is cleared (Home Assistant, or a press of the button).
// - A stop leaves the door where it is until asked again, or a dog newly arrives.
#pragma once
#include <stdint.h>
#include <string.h>

enum class Act { NONE, HOME, OPEN, CLOSE, CALIBRATE, STOW };
// How a move ended. REPLACED: a new request came in during it, already told to the logic.
enum class Ended { DONE, USER, DOORWAY, BLOCKED, FAILED, REPLACED };

struct DoorIn {
  uint32_t now;
  bool known = true;     // position known
  bool open = false;     // at the open position, or further
  bool clear = true;     // the doorway, for closing
  bool present = false;  // a dog wants out
};

class DoorLogic {
 public:
  static constexpr uint32_t BOOT_MS = 5000, RETRY_MS = 10000, CLEAR_MS = 3000, PENDING_MS = 300000;
  static constexpr uint32_t REVERSAL_MS = 120000, SOLID_MS = 600000, CYCLE_MS = 900000;
  static constexpr int TRIES = 3, REVERSALS = 3, CYCLES = 10;
  // settings
  bool auto_open = false, auto_close = true;
  uint32_t hold_s = 15;
  // state, kept over a restart by main.cpp
  bool hold = false;
  bool stowed = false;  // the arm went up: this board doesn't move the panel until it is down and the button is pressed
  bool arm_up = false;
  char fault[64] = "";
  const char *note = "";  // why, for the log

  void begin(uint32_t now, bool known) {
    want = known ? Act::NONE : Act::HOME;
    at = now + BOOT_MS, tries = 0, clear_since = open_since = now;
  }
  void open(uint32_t now, bool known, bool held) {  // somebody asked: also ends a waiting close
    if (arm_up) { note = "the arm is swung up: nothing to open"; return; }
    stowed = close_want = stopped = false, hold = held;
    go_open(now, known);
    note = known ? "open asked for" : "open asked for, position unknown: finding the open end";
  }
  // false = refused, see note. Whether the sensor works is the caller's to check.
  bool close(uint32_t now, bool known) {
    if (stowed) { note = arm_up ? "the arm is swung up" : "the arm was swung up: press the button first"; return false; }
    if (*fault) { note = "a fault is latched: clear it first"; return false; }
    hold = stopped = false;
    if (want == Act::OPEN) want = Act::NONE;  // an open waiting for its next try
    close_want = true, asked = now, need = CLEAR_MS;
    if (!known && want == Act::NONE) go_open(now, false);
    note = known ? "will close once the doorway has been clear for 3 s" : "will find the open end, then close";
    return true;
  }
  void calibrate(uint32_t now, bool then_close) {
    want = Act::CALIBRATE, at = now, cal_close = then_close, close_want = stopped = hold = false;
    note = "calibrating";
  }
  void press(uint32_t now, bool known, bool is_open) {
    if (arm_up) { want = Act::STOW, at = now, note = "arm swung up: retracting it again"; return; }
    if (stowed) {  // only takes over again: the next press moves the door
      stowed = false, hold = true, want = known ? Act::NONE : Act::HOME, at = now;
      note = "arm back on the panel: in charge again, staying put until asked";
      return;
    }
    if (*fault) {
      clear_fault();
      if (!known || !is_open) open(now, known, false);
      note = "fault cleared by the button";
    } else if (close_want) {
      close_want = false, hold = true;
      if (!known || !is_open) go_open(now, known);
      note = "close cancelled, staying open";
    } else if (known && is_open) {
      close(now, known);
    } else {
      open(now, known, false);
    }
  }
  // The arm went up or came down.
  void arm(uint32_t now, bool up) {
    if (up == arm_up) return;
    arm_up = up, stowed = true, close_want = stopped = false, hold = true, tries = 0;
    want = up ? Act::STOW : Act::NONE, at = now;
    note = up ? "arm swung up: retracting it and keeping it there" : "arm down again: press the button to use the door";
  }
  void clear_fault() { fault[0] = 0, n_rev = n_sol = n_cyc = 0, tries = 0; }
  bool waiting_to_close() const { return close_want; }
  bool waiting() const { return close_want || want != Act::NONE; }

  // Call often while nothing moves. Anything but NONE: make that move now, then call ended().
  Act next(const DoorIn &in) {
    const uint32_t now = in.now;
    if (!in.clear) clear_since = now;
    if (!in.open || !in.known) open_since = now;
    const bool arrived = in.present && !was_present;
    was_present = in.present;
    if (stowed) {
      if (want != Act::STOW) return Act::NONE;
      want = Act::NONE;
      return Act::STOW;
    }
    if (arrived) stopped = false;
    if (auto_open && in.present && !in.open && !stopped) {
      if (want == Act::NONE && (!*fault || arrived)) {
        go_open(now, in.known);
        note = "a dog wants out";
        if (count(cyc, n_cyc, CYCLES, now, CYCLE_MS)) set_fault("cycling: 10 openings for a dog in 15 min");
      } else if (arrived && want != Act::CALIBRATE) {
        at = now;  // don't make it wait for the next try
      }
    }
    if (want != Act::NONE) {
      if ((int32_t)(now - at) < 0) return Act::NONE;
      if (want == Act::OPEN && !in.known) want = Act::HOME;
      Act a = want;
      want = Act::NONE;
      return a;
    }
    if (close_want) {
      if (now - asked >= PENDING_MS) { close_want = false, note = "not closing: doorway not clear for 5 minutes"; return Act::NONE; }
      if (!in.known) { go_open(now, false); return Act::NONE; }
      if (now - clear_since < need) return Act::NONE;
      closing_auto = false;
      return Act::CLOSE;
    }
    if (auto_open && auto_close && in.known && in.open && !hold && !*fault && now - clear_since >= hold_s * 1000 &&
        now - open_since >= hold_s * 1000) {
      closing_auto = true, note = "doorway clear, closing";
      return Act::CLOSE;
    }
    return Act::NONE;
  }

  // moved: the door left its place. A close refused at the start is not a reversal.
  void ended(Act a, Ended e, uint32_t now, bool known, bool moved = true) {
    note = "";
    clear_since = open_since = now;
    if (e == Ended::REPLACED) return;
    if (a == Act::STOW) { note = e == Ended::DONE ? "arm retracted and stowed" : "the arm did not retract fully: press the button to try again"; return; }
    if (stowed) return;
    if (e == Ended::USER) { want = Act::NONE, close_want = false, stopped = true, note = "stopped"; return; }
    if (e == Ended::DONE) {
      tries = 0;
      if (a == Act::CLOSE) close_want = hold = false;
      if (a == Act::CALIBRATE && cal_close) close(now, known);
      return;
    }
    if (a == Act::CLOSE) {
      if (e == Ended::DOORWAY && !moved) return;  // still waiting
      go_open(now, known);
      if (e == Ended::DOORWAY) {
        if (!closing_auto) need = hold_s * 1000 > CLEAR_MS ? hold_s * 1000 : CLEAR_MS;
        note = "doorway not clear: opening again";
      } else {
        close_want = false, hold = true;
        note = e == Ended::BLOCKED ? "something in the way: opening again, and staying open" : "the close failed: opening, and staying open";
      }
      if (count(rev, n_rev, REVERSALS, now, REVERSAL_MS)) set_fault("oscillation: 3 reversals in 2 min");
      else if (e != Ended::DOORWAY && count(sol, n_sol, REVERSALS, now, SOLID_MS)) set_fault("something is in the way: 3 closes stopped in 10 min");
      return;
    }
    if (a == Act::CALIBRATE) {
      go_open(now, known);
      note = "the calibration did not finish: opening";
      return;
    }
    if (++tries >= TRIES) { set_fault("could not open"); return; }
    want = known ? Act::OPEN : Act::HOME, at = now + RETRY_MS;
    note = "did not finish opening: trying again in 10 s";
  }

 private:
  void go_open(uint32_t now, bool known) { want = known ? Act::OPEN : Act::HOME, at = now, tries = 0; }
  void set_fault(const char *w) {
    strncpy(fault, w, sizeof fault - 1);
    close_want = false, note = "staying open until it is cleared";
  }
  // Remembers this moment; true if it is the n-th within ms.
  static bool count(uint32_t *t, int &have, int n, uint32_t now, uint32_t ms) {
    int k = 0;
    for (int i = 0; i < have; i++) if (now - t[i] < ms) t[k++] = t[i];
    if (k == n) memmove(t, t + 1, --k * sizeof *t);
    t[k++] = now;
    have = k;
    return k >= n;
  }
  Act want = Act::NONE;
  uint32_t at = 0, asked = 0, clear_since = 0, open_since = 0, need = CLEAR_MS;
  uint32_t rev[REVERSALS] = {}, sol[REVERSALS] = {}, cyc[CYCLES] = {};
  int tries = 0, n_rev = 0, n_sol = 0, n_cyc = 0;
  bool close_want = false, stopped = false, was_present = false, closing_auto = false, cal_close = false;
};
