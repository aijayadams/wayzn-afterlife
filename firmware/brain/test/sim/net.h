// Stands in for src/net.h (Wi-Fi, console, log): what the firmware prints goes to the test, the test types on the console.
#pragma once
#include "Arduino.h"
namespace prov { inline void held(uint32_t, bool) {} }
namespace net {
static bool armed = false, connected = false;
static uint32_t dropped = 0, log_dropped = 0, log_sent = 0;
static void (*on_up)() = nullptr, (*on_poll)() = nullptr;
static std::string typed;
struct Tee : Print {
  std::string line;
  size_t write(uint8_t c) override {
    if (c == '\n') { sim::logged(line.c_str()); line.clear(); }
    else if (c != '\r') line += (char)c;
    return 1;
  }
};
static Tee out;
static int read() {
  if (typed.empty()) return -1;
  int c = typed[0];
  typed.erase(0, 1);
  return c;
}
static void begin(void (*)()) {}
static bool logOnly(const char *) { return true; }
static int logSpace() { return 48; }
}  // namespace net
#ifndef FW_VERSION
#define FW_VERSION "sim"
#endif
