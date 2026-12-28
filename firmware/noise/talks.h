// Encrypted requests over the ordinary web server (docs/API.md, "Encrypted"): the conversations going on. Each has a
// number, and its messages come as hexadecimal text. Only the web server's task uses this. Include after provision.h.
#pragma once
#include <Arduino.h>

#include "noise.h"

namespace talks {

constexpr int MOST = 10;  // Home Assistant, a few browsers, and phones setting it up
constexpr size_t TEXT_MAX = 4300;  // hexadecimal digits in a request: a part of an update is the longest (web_update.h)

struct Conversation {
  uint32_t id = 0;  // 0 = free
  noise::Kind kind;
  uint8_t key[32];
  noise::Talk talk;
  bool proven;  // it has said something, so it isn't somebody else's first message sent once more
  uint32_t used;
};
static Conversation all[MOST];

// Starts one: its number and the door's answer. "" = the first message is broken, or made with another key.
static String hello(noise::Kind kind, const uint8_t *key, const String &text) {
  uint8_t in[48], secret[32], to[noise::ANSWER];
  if (text.length() > 96) return "";
  const int n = noise::unhex(text.c_str(), text.length(), in);
  if (n < 0) return "";
  noise::Talk talk;
  esp_fill_random(secret, sizeof secret);  // true random with the radio on
  // The Add-on's web server runs at idle priority, where this takes twice as long (a tenth of a second is enough).
  const UBaseType_t prio = uxTaskPriorityGet(nullptr);
  if (prio < 2) vTaskPrioritySet(nullptr, 2);
  const bool ok = noise::answer(kind, key, in, n, secret, to, talk);
  if (prio < 2) vTaskPrioritySet(nullptr, prio);
  sodium_memzero(secret, sizeof secret);
  if (!ok) return "";
  // The place of a free one, else of an unproven one, else of the one unused for the longest.
  Conversation *c = nullptr;
  const uint32_t now = millis();
  auto rank = [&](const Conversation &x) { return !x.id ? UINT64_MAX : ((uint64_t)!x.proven << 32) + (now - x.used); };
  for (auto &x : all)
    if (!c || rank(x) > rank(*c)) c = &x;
  do c->id = esp_random();
  while (!c->id);
  c->kind = kind, c->talk = talk, c->proven = false, c->used = now;
  if (key) memcpy(c->key, key, 32);
  char out[8 + 2 * sizeof to + 1];
  snprintf(out, sizeof out, "%08lx", (unsigned long)c->id);
  noise::hex(to, sizeof to, out + 8);
  return out;
}

// What came in one. Null = unknown, or it can't be opened: then nothing changes, anybody could have sent it.
static Conversation *open(const String &text, String &said) {
  if (text.length() < 8 || text.length() > 8 + TEXT_MAX) return nullptr;
  const uint32_t id = strtoul(text.substring(0, 8).c_str(), nullptr, 16);
  static uint8_t in[TEXT_MAX / 2 + 1];
  const int n = noise::unhex(text.c_str() + 8, text.length() - 8, in);
  if (!id || n < (int)noise::SEAL) return nullptr;
  for (auto &c : all) {
    if (c.id != id) continue;
    if (!c.talk.open(in, n, in)) return nullptr;
    c.proven = true, c.used = millis();
    said = "";
    said.concat((const char *)in, n - noise::SEAL);
    sodium_memzero(in, n);
    return &c;
  }
  return nullptr;
}

static String seal(Conversation &c, const String &text) {
  const size_t n = text.length() + noise::SEAL;
  char *b = (char *)malloc(3 * n + 1);  // the text first, its digits after that
  if (!b) return "";
  c.talk.seal((const uint8_t *)text.c_str(), text.length(), (uint8_t *)b);
  noise::hex((const uint8_t *)b, n, b + n);
  String to = b + n;
  free(b);
  return to;
}

static void endAll() {
  for (auto &c : all) c.id = 0, c.talk = noise::Talk();
}

}  // namespace talks
