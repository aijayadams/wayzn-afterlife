// What the door does by itself: find its position after a power-up, answer the button, and react when a move ends
// early. It only decides; main.cpp makes the moves and reports back. No hardware here: test/door_test.cpp runs it.
//
// - Position unknown: touch the open end (3 tries), never the closed one, so a power cut ends with the door open.
// - Button: open if it isn't open; if it is, close once the doorway has been clear for 3 s. A second press cancels.
// - A close that meets a dog (heat) or anything else (current) opens fully again, once, and stays open.
// - A press during a move stops it, and the door stays there until asked again.
#pragma once
#include <stdint.h>

enum class Act { NONE, HOME, OPEN, CLOSE };
enum class Ended { DONE, USER, DOORWAY, BLOCKED, FAILED };  // how a move ended

class DoorLogic {
 public:
  static constexpr uint32_t BOOT_MS = 5000, RETRY_MS = 10000, CLEAR_MS = 3000, PENDING_MS = 300000;
  static constexpr int TRIES = 3;
  const char *note = "";  // why, for the log: set by next(), press() and ended()
  bool fault = false;     // gave up; a press (or an open request) tries again

  void begin(uint32_t now, bool known) {
    want = known ? Act::NONE : Act::HOME;
    at = now + BOOT_MS, tries = 0;
  }
  void press(uint32_t now, bool known, bool open) {
    if (want == Act::CLOSE) want = Act::NONE, note = "close cancelled, staying open";
    else if (known && open) close(now);
    else this->open(now, known);
  }
  void open(uint32_t now, bool known) {
    want = known ? Act::OPEN : Act::HOME, at = now, tries = 0, fault = false;
    note = known ? "opening" : "position unknown: opening to find it";
  }
  void close(uint32_t now) {
    want = Act::CLOSE, asked = now, clear_since = now, fault = false;
    note = "will close once the doorway has been clear for 3 s";
  }
  // Call often while nothing moves. Anything but NONE: make that move now, then call ended().
  Act next(uint32_t now, bool known, bool clear) {
    if (!clear) clear_since = now;
    if (want == Act::NONE) return Act::NONE;
    if (want == Act::CLOSE) {
      if (!known) { want = Act::NONE, note = "not closing: position unknown"; return Act::NONE; }
      if (now - asked >= PENDING_MS) { want = Act::NONE, note = "not closing: doorway not clear for 5 minutes"; return Act::NONE; }
      if (now - clear_since < CLEAR_MS) return Act::NONE;
    } else if ((int32_t)(now - at) < 0) {
      return Act::NONE;
    }
    if (want == Act::OPEN && !known) want = Act::HOME;
    Act a = want;
    want = Act::NONE;
    return a;
  }
  void ended(Act a, Ended e, uint32_t now, bool known) {
    note = "";
    if (e == Ended::DONE) { tries = 0; return; }
    if (e == Ended::USER) { note = "stopped by the button"; return; }
    if (a == Act::CLOSE) {
      open(now, known);
      note = e == Ended::DOORWAY ? "doorway not clear: opening again" : e == Ended::BLOCKED ? "something in the way: opening again"
                                                                      : "the close failed: opening";
      return;
    }
    if (++tries >= TRIES) { fault = true, note = "could not open: giving up until the button is pressed"; return; }
    want = known ? Act::OPEN : Act::HOME, at = now + RETRY_MS;
    note = "did not finish opening: trying again in 10 s";
  }
  bool waiting() const { return want != Act::NONE; }

 private:
  Act want = Act::NONE;
  uint32_t at = 0, asked = 0, clear_since = 0;
  int tries = 0;
};
