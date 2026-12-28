// An update over the encrypted web requests (docs/API.md, "Updates from a web page"): a browser can't open the console's
// connection. Only the web server's task uses this. Include after talks.h.
#pragma once
#include <Arduino.h>
#include <Update.h>

namespace web_update {

constexpr size_t PART = 2048;           // of the program, in one request
constexpr uint32_t PATIENCE = 20000;    // ms without a part: whoever sent it is gone
// The board says: nothing moves from now on, or why not now; that this is over; and whether something moves.
static bool (*hold)(String &why) = nullptr;
static void (*release)() = nullptr;
static bool (*moving)() = nullptr;

static size_t size = 0, at = 0;  // size 0 = none is coming in
static String md5;
static uint32_t heard = 0, restart_ms = 0;

static void drop() {
  if (!size) return;
  if (Update.isRunning()) Update.abort();
  size = 0;
  if (release) release();
}
static String refused(const String &why) { return "{\"ok\":false,\"reason\":\"" + why + "\"}"; }
static String so_far(bool done) {
  return "{\"ok\":true,\"part\":" + String((unsigned)PART) + ",\"at\":" + String((unsigned)at) + (done ? ",\"done\":true}" : "}");
}

// Body {"size":<bytes>,"md5":"<32 digits>"}. The same one again goes on where it was; another one takes its place.
static int begin(String body, String &answer) {
  body.replace(" ", "");
  const int s = body.indexOf("\"size\":"), m = body.indexOf("\"md5\":\"");
  const long n = s < 0 ? 0 : body.substring(s + 7).toInt();
  const String sum = m < 0 ? String() : body.substring(m + 7, m + 39);
  bool good = n > 0 && sum.length() == 32;
  for (char c : sum) good = good && isxdigit((unsigned char)c);
  if (!good) return answer = refused("body must be {\\\"size\\\":<bytes>,\\\"md5\\\":\\\"<32 digits>\\\"}"), 400;
  if (restart_ms) return answer = refused("the door is restarting"), 409;
  if (size == (size_t)n && md5 == sum) return heard = millis(), answer = so_far(false), 200;
  drop();
  String why;
  if (Update.isRunning()) why = "another update is coming in";
  else if (hold && !hold(why)) why = why.length() ? why : String("the door is moving");
  else if (!Update.begin(n)) { why = Update.errorString(); if (release) release(); }
  if (why.length()) return answer = refused(why), 409;
  Update.setMD5(sum.c_str());
  size = n, at = 0, md5 = sum, heard = millis();
  return answer = so_far(false), 200;
}

// Body: where this part begins, a line break, and up to PART bytes.
static int part(const String &body, String &answer) {
  if (!size) return answer = refused("no update is coming in"), 409;
  const char *b = body.c_str(), *line = (const char *)memchr(b, '\n', body.length());
  const size_t n = line ? body.length() - (line + 1 - b) : 0;
  if (!n || n > PART || n > size - at) return answer = refused("not a part of it"), 400;
  heard = millis();
  if (strtoul(b, nullptr, 10) != at)  // it has that one already, or misses one
    return answer = "{\"ok\":false,\"reason\":\"not the next part\",\"at\":" + String((unsigned)at) + "}", 409;
  const uint8_t *p = (const uint8_t *)line + 1;
  String why;
  if (!at && (n < 16 || p[0] != 0xE9 || (p[12] | p[13] << 8) != CONFIG_IDF_FIRMWARE_CHIP_ID)) why = "this firmware isn't for this board";
  else if (Update.write((uint8_t *)p, n) != n) why = Update.errorString();
  if (!why.length()) {
    at += n;
    if (at < size) return answer = so_far(false), 200;
    if (Update.end()) return restart_ms = millis() | 1, answer = so_far(true), 200;
    why = Update.errorString();
  }
  drop();
  return answer = refused(why), 409;
}

// Every pass of the web server's task.
static void poll() {
  if (restart_ms) {
    static uint32_t moved = 0;
    if (moving && moving()) moved = millis();
    if (millis() - restart_ms > 500 && millis() - moved > 200) ESP.restart();
  } else if (size && millis() - heard > PATIENCE) {
    drop();
  }
}

}  // namespace web_update
