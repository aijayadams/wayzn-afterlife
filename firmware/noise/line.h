// The console's connection (port 23), encrypted or in plain (docs/API.md, "The console, updates and the log").
// Encrypted it also takes an update, and gives the log to whoever stores it. Include after provision.h.
#pragma once
#include <Arduino.h>
#include <Update.h>
#include <WiFi.h>
#include <lwip/sockets.h>

#include "noise.h"

class Line {
 public:
  enum Event { NONE, KNOWN, SAID, GONE };

  Line() : lock(xSemaphoreCreateRecursiveMutex()) {}

  void attach(WiFiClient c) {
    end();
    xSemaphoreTakeRecursive(lock, portMAX_DELAY);
    client = c;
    client.setNoDelay(true);
    buffer = (uint8_t *)malloc(IN + OUT);
    in_n = out_n = 0;
    state = NEW;
    since = read_at = millis();
    if (!buffer) client.stop();
    xSemaphoreGiveRecursive(lock);
  }
  // The same connection, elsewhere: this one is free again.
  void moveTo(Line &to) {
    to.end();
    xSemaphoreTakeRecursive(lock, portMAX_DELAY);
    xSemaphoreTakeRecursive(to.lock, portMAX_DELAY);
    to.client = client, to.buffer = buffer, to.in_n = in_n, to.out_n = out_n, to.state = state, to.talk = talk, to.since = since, to.read_at = read_at;
    memcpy(to.key, key, sizeof key);
    client = WiFiClient(), buffer = nullptr, state = OFF;
    xSemaphoreGiveRecursive(to.lock);
    xSemaphoreGiveRecursive(lock);
  }
  void end() {
    xSemaphoreTakeRecursive(lock, portMAX_DELAY);
    if (buffer) client.stop(), free(buffer);
    buffer = nullptr, state = OFF, talk = noise::Talk();
    xSemaphoreGiveRecursive(lock);
  }
  bool known() const { return state == PLAIN || state == SEALED; }  // it has the door's key
  bool encrypted() const { return state == SEALED; }
  bool connected() { return buffer && client.connected(); }
  // One more message of this many bytes fits.
  bool room(size_t n) const { return buffer && out_n + n + 2 + noise::SEAL <= OUT; }

  // Never waits. What doesn't fit is dropped, a whole message at a time.
  bool write(const char *text, size_t n) {
    xSemaphoreTakeRecursive(lock, portMAX_DELAY);
    bool ok = known();
    while (ok && n) {
      const size_t part = min(n, (size_t)PART);
      if (!room(part)) flush();
      if (!room(part)) { ok = false; break; }
      uint8_t *to = buffer + IN + out_n;
      if (state == SEALED) {
        const size_t len = part + noise::SEAL;
        to[0] = len >> 8, to[1] = len & 255;
        talk.seal((const uint8_t *)text, part, to + 2);
        out_n += 2 + len;
      } else {
        memcpy(to, text, part);
        out_n += part;
      }
      text += part, n -= part;
    }
    flush();
    xSemaphoreGiveRecursive(lock);
    return ok;
  }
  bool write(const String &text) { return write(text.c_str(), text.length()); }
  void flush() {
    xSemaphoreTakeRecursive(lock, portMAX_DELAY);
    if (buffer && out_n && client.connected()) {
      const int r = send(client.fd(), buffer + IN, out_n, MSG_DONTWAIT);
      if (r > 0) memmove(buffer + IN, buffer + IN + r, out_n -= r), read_at = millis();
    } else {
      read_at = millis();
    }
    xSemaphoreGiveRecursive(lock);
  }

  // Often. KNOWN once: it has shown the door's key. SAID: `said` has a line, or an encrypted message. GONE once, when it
  // is over: also for a wrong key.
  Event poll(String &said) {
    xSemaphoreTakeRecursive(lock, portMAX_DELAY);
    const Event e = look(said);
    xSemaphoreGiveRecursive(lock);
    return e;
  }

  // `update <size> <MD5>` was said. Takes the program that follows: waits for it, and restarts the board with it, once
  // the door is still: `moving` says whether it isn't.
  // Returns why not, and the connection is over.
  String update(const String &args, bool (*moving)()) {
    int size = args.toInt();
    String md5 = args.substring(args.indexOf(' ') + 1), why;
    md5.trim();
    if (size <= 0 || md5.length() != 32) why = "update <size> <MD5>";
    else if (!Update.begin(size)) why = Update.errorString();
    else {
      Update.setMD5(md5.c_str());
      write("update: go\n");
      String part;
      uint32_t heard = millis();
      while (size > 0 && !why.length()) {
        const Event e = poll(part);
        if (e == SAID) {
          heard = millis();
          if ((int)part.length() > size) why = "more came than was said";
          else if (Update.write((uint8_t *)part.c_str(), part.length()) != part.length()) why = Update.errorString();
          size -= part.length();
        } else if (e == GONE || millis() - heard > 15000) {
          why = "the connection broke";
        } else {
          vTaskDelay(1);
        }
      }
      if (why.length()) Update.abort();
      else if (!Update.end()) why = Update.errorString();
    }
    write(why.length() ? "update: failed: " + why + "\n" : String("update: ok\n"));
    for (int i = 0; i < 50 && buffer && out_n; i++) flush(), delay(10);
    delay(300);
    if (!why.length()) {
      for (int still = 0; still < 20; delay(10)) still = moving() ? 0 : still + 1;
      ESP.restart();
    }
    end();
    return why;
  }

 private:
  static constexpr size_t PART = 1024, IN = 2100, OUT = 4096;
  enum State : uint8_t { OFF, NEW, PLAIN, GREET, SEALED } state = OFF;
  WiFiClient client;
  noise::Talk talk;
  uint8_t key[32];
  uint8_t *buffer = nullptr;  // IN bytes that have come, OUT that are to go
  size_t in_n = 0, out_n = 0;
  uint32_t since = 0, read_at = 0;
  SemaphoreHandle_t lock;

  Event look(String &said) {
    if (!buffer) return NONE;
    flush();
    const uint32_t now = millis();
    // Gone, silent before it has shown its key, reading nothing for 30 s, or with a key that no longer works.
    if ((!client.connected() && !client.available()) || (!known() && now - since > 30000) || now - read_at > 30000 ||
        (state == SEALED && (!prov::claimed || memcmp(key, prov::tsha, 32))) || (state == PLAIN && prov::onlyEncrypted())) {
      end();
      return GONE;
    }
    const uint8_t *m;
    size_t n;
    if (!next(m, n)) {
      const int room = IN - in_n;
      if (room <= 0) { end(); return GONE; }
      const int got = client.available() ? client.read(buffer + in_n, room) : 0;
      if (got > 0) in_n += got;
      if (!next(m, n)) return NONE;
    }
    if (n == SIZE_MAX) { end(); return GONE; }  // it makes no sense
    said = "";
    if (state >= GREET) {
      if (n < noise::SEAL || !talk.open(m, n, buffer + 2)) { end(); return GONE; }
      n -= noise::SEAL;
      said.concat((const char *)buffer + 2, n);
      drop(2 + n + noise::SEAL);
    } else {
      said.concat((const char *)m, n);
      drop(n + 1);
      said.trim();
    }
    if (known()) return SAID;
    if (state == NEW && said.startsWith("noise ") && greet(said.substring(6))) return NONE;
    const bool plain = state == NEW && said.startsWith("auth ") && prov::check(said.substring(5));
    // Only who has the key can write this; an old first message sent once more ends here.
    if (plain || (state == GREET && said == "hello")) {
      state = plain ? PLAIN : SEALED;
      return KNOWN;
    }
    const char *no = prov::claimed ? "auth required\n" : "not claimed yet: claim the door first (docs/PAIRING.md)\n";
    client.write((const uint8_t *)no, strlen(no));
    end();
    return GONE;
  }
  void drop(size_t n) { memmove(buffer, buffer + n, in_n -= n); }
  // The next whole line or message in the buffer.
  bool next(const uint8_t *&m, size_t &n) const {
    if (state >= GREET) {
      if (in_n < 2) return false;
      n = buffer[0] << 8 | buffer[1];
      if (n + 2 > IN) { n = SIZE_MAX; return true; }
      m = buffer + 2;
      return in_n >= 2 + n;
    }
    const uint8_t *end = (const uint8_t *)memchr(buffer, '\n', in_n);
    if (!end) return false;
    m = buffer, n = end - buffer;
    return true;
  }
  bool greet(const String &text) {
    uint8_t in[48], secret[32], to[noise::ANSWER];
    if (!prov::claimed || text.length() != 2 * sizeof in || noise::unhex(text.c_str(), text.length(), in) < 0) return false;
    memcpy(key, prov::tsha, 32);
    esp_fill_random(secret, sizeof secret);
    const bool ok = noise::answer(noise::LINE, key, in, sizeof in, secret, to, talk);
    sodium_memzero(secret, sizeof secret);
    if (!ok) return false;
    char out[2 * sizeof to + 2];
    noise::hex(to, sizeof to, out);
    strcat(out, "\n");
    client.write((const uint8_t *)out, strlen(out));
    state = GREET;
    return true;
  }
};
