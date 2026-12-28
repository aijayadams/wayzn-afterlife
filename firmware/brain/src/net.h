// Wi-Fi console + OTA for wayzn-brain (forked from tools/uart-sniffer/src/net.h). Header-only; include once.
//
// - Joins the Wi-Fi the owner set up (src/provision.h; a setup network when it has none), hostname wayzn-esp.
// - Console on port 23, encrypted (tools/door.py; ../noise/line.h): the same output as USB serial, and it takes the same
//   commands, an update, and gives the log to whoever stores it. In plain (nc wayzn-esp.local 23, first line `auth <the
//   door's token>`) only for a key that still works in plain. One client at a time; a new one replaces the old.
// - ArduinoOTA (password: the door's token; a development build's OTA_PASS), for a key that still works in plain. Updates
//   only while disarmed, so none can start while motion commands are allowed.
//
// All network work runs in its own task on core 0 (with the Wi-Fi stack). The sniffer
// loop on core 1 only touches two stream buffers and never waits on the network: a
// slow loop would break the idle-gap framing of UART bytes. Output that doesn't fit in
// the buffer is dropped from telnet (USB serial still gets it) and counted.
// No I2C sniffing in this build: that poller disables interrupts on core 1, which
// would stall the flash writes an OTA update needs.
#pragma once
#include <Arduino.h>
#include <WiFi.h>
#include <ESPmDNS.h>
#include <ArduinoOTA.h>
#include "freertos/stream_buffer.h"
#include <WiFiUdp.h>
#include <lwip/sockets.h>
#include <sys/time.h>
#include <time.h>

// Syslog (RFC 5424) of every event line ("# ..."), except raw Grid-EYE frames and the Grid-EYE debug stream: encrypted to
// whoever asked for it on the console, or over UDP if the door still takes its key in plain. SYSLOG_HOST is an IP (no DNS dependency); empty disables it.
#ifndef SYSLOG_HOST
#define SYSLOG_HOST ""
#endif
#ifndef SYSLOG_PORT
#define SYSLOG_PORT 5514
#endif

#ifndef OTA_PASS
#define OTA_PASS ""
#endif
#ifndef HOSTNAME
#define HOSTNAME "wayzn-esp"
#endif
#include "provision.h"
#include "line.h"

namespace net {

static StreamBufferHandle_t txbuf, rxbuf;  // to telnet / from telnet
static SemaphoreHandle_t txlock;           // stream buffers allow one writer at a time
static volatile bool up = false, connected = false, armed = false;
static uint32_t dropped = 0;  // approximate (two writers)
static void (*on_disconnect)() = nullptr;
struct LogLine { struct timeval at; char s[232]; };
static QueueHandle_t logq;
static uint32_t log_dropped = 0, log_sent = 0;
static char linebuf[sizeof(LogLine::s)];
static size_t linelen = 0;

// Severity by content: faults err(3), STM reboots/resets warning(4), actions/door changes notice(5), else info(6).
static int severity(const char *l) {
  if (strstr(l, "FAULT")) return 3;
  if (strstr(l, "v2 WOULD")) return 4;  // shadow detector disagreed about a close
  if (strstr(l, "STM BOOT") || strstr(l, "reset pulse") || strstr(l, "refused") || strstr(l, "not responding") ||
      strstr(l, "OTA error"))
    return 4;
  if (!strncmp(l, "action:", 7) || !strncmp(l, "door:", 5) || !strncmp(l, "api:", 4) || strstr(l, "obstruction")) return 5;
  return 6;
}

// Called with the tx lock held: collect output into lines, queue the event lines for syslog.
static void collect(const uint8_t *b, size_t n) {
  for (size_t i = 0; i < n; i++) {
    char c = (char)b[i];
    if (c == '\r') continue;
    if (c != '\n') {
      if (linelen < sizeof linebuf - 1) linebuf[linelen++] = c;
      continue;
    }
    linebuf[linelen] = 0;
    bool event = linelen > 2 && linebuf[0] == '#' && linebuf[1] == ' ' && strncmp(linebuf, "# F ", 4) != 0 &&
                 strncmp(linebuf, "# ge ", 5) != 0;
    if (event && logq) {
      LogLine ll;
      strlcpy(ll.s, linebuf + 2, sizeof ll.s);
      gettimeofday(&ll.at, nullptr);
      LogLine oldest;  // with nobody reading, the newest are kept
      if (xQueueSend(logq, &ll, 0) != pdTRUE) xQueueReceive(logq, &oldest, 0), xQueueSend(logq, &ll, 0), log_dropped++;
    }
    linelen = 0;
  }
}
static void (*on_up)() = nullptr;    // once Wi-Fi is up (in the net task)
static void (*on_poll)() = nullptr;  // every net-task pass

// Everything printed goes to USB serial and (buffered) to the telnet client.
class Tee : public Print {
 public:
  size_t write(uint8_t c) override { return write(&c, 1); }
  size_t write(const uint8_t *b, size_t n) override {
    Serial.write(b, n);
    if (!txlock) return n;
    xSemaphoreTake(txlock, portMAX_DELAY);
    if (connected && txbuf) {
      if (xStreamBufferSpacesAvailable(txbuf) >= n) xStreamBufferSend(txbuf, b, n, 0);
      else dropped++;
    }
    collect(b, n);
    xSemaphoreGive(txlock);
    return n;
  }
};
static Tee out;

static int syslogText(const LogLine &ll, char *msg, size_t size) {
  char ts[40] = "-";
  const struct timeval &tv = ll.at;
  if (tv.tv_sec > 1700000000) {  // NTP has set the clock
    struct tm t;
    gmtime_r(&tv.tv_sec, &t);
    size_t k = strftime(ts, sizeof ts, "%Y-%m-%dT%H:%M:%S", &t);
    snprintf(ts + k, sizeof ts - k, ".%03ldZ", (long)(tv.tv_usec / 1000));
  }
  int pri = 16 * 8 + severity(ll.s);  // local0
  return min(snprintf(msg, size, "<%d>1 %s %s wayzn-brain - - - %s", pri, ts, HOSTNAME, ll.s), (int)size - 1);
}

static void task(void *) {
  WiFiServer server(23);
  static Line console, log_reader;  // the second has asked for the log
  WiFiUDP syslog_udp;
  constexpr size_t kChunk = 1024;
  static char *chunk = (char *)malloc(kChunk);  // heap, not static RAM (the Matter build has none to spare)
  while (!chunk) vTaskDelay(pdMS_TO_TICKS(100)), chunk = (char *)malloc(kChunk);
  for (;;) {
    prov::poll(armed);
    static bool said_wifi = false;
    bool linked = WiFi.status() == WL_CONNECTED;
    if (linked && !said_wifi) {
      said_wifi = true;
      out.printf("# wifi %s ip %s  console: nc %s.local 23\n", prov::ssid.c_str(), WiFi.localIP().toString().c_str(),
                 HOSTNAME);
      // Clock for syslog timestamps: the router first, a public pool as fallback.
      configTime(0, 0, WiFi.gatewayIP().toString().c_str(), "pool.ntp.org");
    }
    if (!linked) said_wifi = false;
    // OTA's password: a development build's OTA_PASS, else the door's key (none, and no OTA, until it's claimed).
    // An empty OTA_PASS (a build without secrets.ini) counts as none: never an update without a password.
    static const bool dev_ota = strlen(OTA_PASS) > 0;
    static String ota_hash;
    if (!dev_ota && prov::tmd5 != ota_hash) { ota_hash = prov::tmd5; ArduinoOTA.setPasswordHash(ota_hash.c_str()); }
    if (!up && (linked || prov::ap_on)) {
      up = true;
      WiFi.setSleep(false);
      MDNS.begin(HOSTNAME);
      server.begin();
      server.setNoDelay(true);
      ArduinoOTA.setHostname(HOSTNAME);
      if (dev_ota) ArduinoOTA.setPassword(OTA_PASS);
      ArduinoOTA.setMdnsEnabled(false);  // MDNS is ours
      ArduinoOTA.onStart([] { out.println("# OTA update starting"); });
      ArduinoOTA.onEnd([] { out.println("# OTA update done, rebooting"); });
      ArduinoOTA.onError([](ota_error_t e) { out.printf("# OTA error %d\n", (int)e); });
      ArduinoOTA.begin();
      MDNS.enableArduino(3232, true);
      if (on_up) on_up();
    }
    if (up) {
      if (!armed && !Update.isRunning() && (dev_ota || prov::claimed) && !prov::onlyEncrypted()) ArduinoOTA.handle();  // no updates until the owner has claimed the door
      if (server.hasClient()) {
        connected = false;  // no output and no commands until it has shown the door's key
        console.attach(server.accept());
      }
      // Never waits for the console: a client that stops reading (a laptop asleep) must not stall this task, which also
      // serves the HTTP API. Line sends what the socket takes, and drops a client that has taken nothing for 30 s.
      while (connected && console.room(kChunk)) {
        const size_t n = xStreamBufferReceive(txbuf, chunk, kChunk, 0);
        if (!n) break;
        console.write(chunk, n);
      }
      String said;
      for (Line::Event e; (e = console.poll(said)) != Line::NONE;) {
        if (e == Line::KNOWN) {
          console.write("ok, " HOSTNAME "\n");
          xSemaphoreTake(txlock, portMAX_DELAY);
          xStreamBufferReset(txbuf);  // under the lock: the door loop writes it
          connected = true;
          xSemaphoreGive(txlock);
          out.printf("# console: somebody with the key is here%s\n", console.encrypted() ? ", encrypted" : "");
        } else if (e == Line::GONE) {
          if (connected && on_disconnect) on_disconnect();
          connected = false;
          break;
        } else if (console.encrypted() && said.startsWith("update ")) {
          connected = false;
          if (armed || Update.isRunning()) {
            console.write(armed ? "update: failed: the door is moving\n" : "update: failed: another update is coming in\n");
            console.end();
          } else {
            // The door still opens for a dog meanwhile: the STM32 moves it, and the restart waits for that.
            out.println("# OTA update starting");
            const String why = console.update(said.substring(7), [] { return (bool)armed; });  // restarts the board if it worked
            out.printf("# OTA error: %s\n", why.c_str());
          }
        } else if (console.encrypted() && said == "log") {
          if (log_reader.connected()) {
            console.write("log: somebody else reads it\n");
          } else {
            connected = false;
            console.write("log: go\n");
            console.moveTo(log_reader);
          }
        } else {
          said += '\n';
          xStreamBufferSend(rxbuf, said.c_str(), said.length(), 0);
        }
      }
      log_reader.poll(said);  // it says nothing: only to see that it is still there
    }
    if (up && on_poll) on_poll();
    LogLine ll;
    char msg[320];
    const bool plain = up && SYSLOG_HOST[0] && !prov::onlyEncrypted();
    for (int i = 0; i < 8 && (log_reader.known() ? log_reader.room(sizeof msg) : plain) && xQueueReceive(logq, &ll, 0) == pdTRUE; i++) {
      const int n = syslogText(ll, msg, sizeof msg - 1);
      if (log_reader.known()) {
        msg[n] = '\n';
        if (log_reader.write(msg, n + 1)) log_sent++;
      } else if (syslog_udp.beginPacket(SYSLOG_HOST, SYSLOG_PORT)) {
        syslog_udp.write((const uint8_t *)msg, n);
        if (syslog_udp.endPacket()) log_sent++;
      }
    }
    vTaskDelay(pdMS_TO_TICKS(5));
  }
}

static void begin(void (*onDisconnect)()) {
  on_disconnect = onDisconnect;
#ifdef WAYZN_MATTER
  txbuf = xStreamBufferCreate(3072, 1);  // Matter leaves little memory: a burst on the console may lose lines
#else
  txbuf = xStreamBufferCreate(16384, 1);
#endif
  rxbuf = xStreamBufferCreate(1024, 1);
  txlock = xSemaphoreCreateMutex();
  logq = xQueueCreate(48, sizeof(LogLine));
  prov::say = &out;
  prov::begin(HOSTNAME);  // the stored Wi-Fi, or the setup network
  xTaskCreatePinnedToCore(task, "net", 6144, nullptr, 2, nullptr, 0);
}

// From the sniffer loop: next byte typed on telnet, or -1.
static int read() {
  uint8_t c;
  return xStreamBufferReceive(rxbuf, &c, 1, 0) == 1 ? c : -1;
}

}  // namespace net
