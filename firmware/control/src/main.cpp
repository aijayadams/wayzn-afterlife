// Control board bring-up firmware (ESP32-C5 on hardware/control-board).
//
// - Motor stays off: the DRV8876's nSLEEP, EN and PH are driven low before anything else (they also have
//   10k pull-downs). Only the console's guarded test moves (motor pulse,
//   motor jog, home, measure, go) and the door itself (door.h, "door on") wake it.
// - The door: after a power-up it touches the open end to find its position; the button opens and closes it; it never
//   closes on a warm doorway (doorway.h) and opens again if one appears. With auto-open on it opens for a dog and
//   closes after it. Home Assistant drives it through the same local API as the ESP32 Add-on (api.h, docs/API.md).
// - Joins the Wi-Fi the owner set up (src/provision.h: a setup network when it has none), hostname wayzn-control, mDNS;
//   ArduinoOTA (password: the door's key, or a development build's OTA_PASS; port 3232).
// - Console on TCP 23 and UART0 (J1, 115200): first line "auth <api_token>" on TCP; "?" lists commands.
// - H2 (Thread radio): reset, download mode and a raw TCP bridge to its UART0 (C5 GPIO13 RX / GPIO14 TX) for
//   esptool, port 3334, enabled from the console only ("h2 bridge on", off again after 10 minutes). Otherwise
//   the H2's log lines are kept (last 64: "h2 log"; live: "h2 mon on"); "h2 send" types a line into its console.
//   The status LED mirrors the H2's Matter test light (LED set ...) or its simulated door (door: pos=...).
// - Matter tests: while the H2 runs the esp-matter light (built with no LED, so it logs "LED set ..."), the status
//   LED follows that light: on/off, brightness and colour temperature, from Home Assistant over Thread.
// - Status LED (WS2812B, GPIO25): blue blink = connecting, dim green = on Wi-Fi, magenta = OTA, red = no Wi-Fi.
//   Kept dim: its 3.6 V LDO dissipates ~0.3 W at full white.
#include <Arduino.h>
#include <ArduinoJson.h>
#include <ArduinoOTA.h>
#include <ESPmDNS.h>
#include <Preferences.h>
#include <WiFi.h>
#include <WiFiUdp.h>
#include <Wire.h>
#include <driver/pulse_cnt.h>
#include <hal/usb_serial_jtag_ll.h>
#include <esp_partition.h>
#include <esp_rom_sys.h>
#include <esp_timer.h>
#include <lwip/sockets.h>
#include <sys/time.h>
#include <time.h>
#include "esp32-hal-periman.h"
// First-time setup (src/provision.h): the door's own button gives the long holds (inputs_poll), not GPIO0.
#define PROV_BOOT_PIN -1
#define PROV_BUTTON_HINT "claimed: hold the door's button 5 s to claim it again"
#include "api.h"
#include "line.h"
#include "door.h"
#include "doorway.h"
#include "motion.h"
#include "tilt.h"

#ifndef OTA_PASS
#define OTA_PASS ""
#endif

namespace pin {  // hardware/control-board/design.py (U1)
constexpr int H2_BOOT = 2, H2_EN = 3;               // to the H2: open-drain, released = H2 runs normally
constexpr int VM_ADC = 1;                           // 12 V rail through a 1:11 divider
constexpr int IPROPI_ADC = 6;                       // motor current, 3.0 V/A
constexpr int DRV_NFAULT = 7, DRV_NSLEEP = 8, DRV_PH = 9, DRV_EN = 10;
constexpr int ENC_A = 4, ENC_B = 5;
constexpr int I2C_SDA = 27, I2C_SCL = 24, ACC_INT1 = 23;
constexpr int LED = 25, BTN = 26;
}  // namespace pin

static const char *HOSTNAME = "wayzn-control";

static WiFiServer telnet(23);
static Line console, log_reader;  // ../noise/line.h; the second has asked for the log
static String uart_line;
static bool ota_active = false;
#ifndef SYSLOG_HOST
#define SYSLOG_HOST ""
#endif
#ifndef SYSLOG_PORT
#define SYSLOG_PORT 5514
#endif
// Events also go to syslog (RFC 5424, sent by the API task): encrypted to whoever asked for it on the console
// (tools/door.py log), or over UDP when secrets.ini names a host and the door still takes its key in plain. Not the replies
// to console commands, nor indented detail lines. With nobody reading, the newest are kept.
struct LogLine { struct timeval at; char s[232]; };
static QueueHandle_t logq = nullptr;
static bool in_command = false;

// H2: UART1 on the RCP link. EN (10k/1u RC on the H2) and GPIO9 (10k pull-up) are pulled low open-drain by
// the C5 and released as inputs.
static HardwareSerial &h2 = Serial1;  // UART1 (Arduino's own object: a second HardwareSerial(1) clashes)
static WiFiServer h2_server(3334);
static WiFiClient h2_client;
static uint32_t h2_bridge_until = 0;  // millis(); 0 = bridge off
static bool usb_pad_was_on = false;

// ---------------------------------------------------------------- output to UART0 and the console client
static void say(const char *fmt, ...) {
  char buf[256];
  va_list ap;
  va_start(ap, fmt);
  vsnprintf(buf, sizeof buf, fmt, ap);
  va_end(ap);
  Serial.print(buf);
  // Never wait for the console: a client that stopped reading must not hold up a move.
  if (console.known()) console.write(buf, strlen(buf));
  if (logq && !in_command && buf[0] != ' ' && buf[0] != '\n' && strncmp(buf, "h2", 2) && strncmp(buf, "ge", 2) && strncmp(buf, "F ", 2)) {
    LogLine l;
    strlcpy(l.s, buf, sizeof l.s);
    l.s[strcspn(l.s, "\n")] = 0;
    gettimeofday(&l.at, nullptr);
    LogLine oldest;
    if (xQueueSend(logq, &l, 0) != pdTRUE) xQueueReceive(logq, &oldest, 0), xQueueSend(logq, &l, 0);
  }
}

// provision.h logs through a Print: lines to say(), without its "# " prefix.
class SayPrint : public Print {
  char b[200];
  size_t n = 0;
 public:
  size_t write(uint8_t c) override {
    if (c == '\r') return 1;
    if (c != '\n') { if (n < sizeof b - 1) b[n++] = (char)c; return 1; }
    b[n] = 0;
    say("%s\n", strncmp(b, "# ", 2) ? b : b + 2);
    n = 0;
    return 1;
  }
};
static SayPrint prov_out;

// Status LED: WS2812B-2020 frames on the RMT with our own timing. Not rgbLedWrite(): its 400 ns "0" pulse is
// above the 2020 part's 220-380 ns T0H, and on this board the LED then read some 0s as 1s (dim colours flashed
// bright on each frame; verified 2026-12-14: 400 ns flashes, 300 ns solid, independent of drive strength).
// 20 MHz RMT clock, 50 ns ticks. Rewritten every second, so a bad frame can't stick.
static constexpr int LED_T0H_NS = 300, LED_T1H_NS = 800, LED_BIT_NS = 1250;
static uint8_t led_rgb[3], status_rgb[3];
static bool led_manual = false;  // set by the "led" console command: status colours stop until "led auto"
static bool lamp_on = false;     // the H2's Matter light is on: the LED shows it instead of the status colour
static int lamp_level = 254, lamp_kelvin = 4000;  // Matter-side brightness 0..255 and colour temperature
// The H2's simulated door (firmware/h2-door), from its "door: pos=... main=... dog=..." lines: once seen, the
// LED shows the door instead of the status colour.
static bool door_seen = false, door_dog = false;
static char door_pos[12] = "", door_main[14] = "";
static bool led_rmt_ready = false;
// The door's own signals, over everything else. The colours and what they mean: firmware/control/README.md, "The light".
enum Light { L_NONE, L_WAITING, L_FAULT, L_STOWED, L_MOVING, L_PRESS };
static Light door_light = L_NONE;
static bool door_on = false;  // it moves by itself (power-up), for the button, for dogs. Needs everything measured and learned
static void led_out() {
  if (!led_rmt_ready) {
    led_rmt_ready = rmtInit(pin::LED, RMT_TX_MODE, RMT_MEM_NUM_BLOCKS_1, 20000000);
    if (!led_rmt_ready) return;
    rmtSetEOT(pin::LED, LOW);
  }
  rmt_data_t d[24];
  uint8_t grb[3] = {led_rgb[1], led_rgb[0], led_rgb[2]};
  if (door_on && !led_manual) {
    static const uint8_t c[][3] = {{0, 0, 0}, {48, 24, 0}, {48, 0, 0}, {16, 16, 16}, {48, 24, 0}, {24, 24, 24}};
    const uint8_t *want = door_light ? c[door_light] : status_rgb;  // the real door's light, not the H2's test door's
    const bool lit = (door_light != L_WAITING && door_light != L_FAULT && door_light != L_PRESS) || millis() / 400 % 2;
    for (int i = 0; i < 3; i++) grb[i] = lit ? want[i == 0 ? 1 : i == 1 ? 0 : 2] : 0;
  }
  for (int i = 0; i < 24; i++) {
    int th = ((grb[i / 8] & (0x80 >> (i % 8))) ? LED_T1H_NS : LED_T0H_NS) / 50;
    d[i].level0 = 1, d[i].duration0 = th, d[i].level1 = 0, d[i].duration1 = LED_BIT_NS / 50 - th;
  }
  rmtWrite(pin::LED, d, 24, 100);
}
static void led(uint8_t r, uint8_t g, uint8_t b) {
  status_rgb[0] = r, status_rgb[1] = g, status_rgb[2] = b;
  if (led_manual || lamp_on) return;
  led_rgb[0] = r, led_rgb[1] = g, led_rgb[2] = b;
  led_out();
}
// The Matter light on the LED: warm (2000 K) to cool (6500 K) white, at most 64 per channel like "led".
static void lamp_apply() {
  if (led_manual) return;
  if (false) {  // the H2's own door state; it now mirrors this board's door, whose light is set below
    // Door colours (0-64): what it's doing first, then where it is.
    static const struct { const char *key; uint8_t rgb[3]; } k[] = {
        {"error", {48, 0, 0}},       {"waiting", {32, 0, 32}},  {"calibrating", {40, 12, 0}},
        {"moving", {40, 20, 0}},     {"unknown", {24, 4, 4}},   {"open", {0, 10, 40}},
        {"partial", {0, 24, 24}},    {"closed", {12, 12, 12}},
    };
    const uint8_t *c = nullptr;
    for (auto &e : k)
      if (!strcmp(e.key, door_main) || !strcmp(e.key, door_pos)) { c = e.rgb; break; }
    static const uint8_t none[3] = {0, 0, 0};
    memcpy(led_rgb, c ? c : none, 3);
    led_out();
    return;
  }
  if (!lamp_on) {
    memcpy(led_rgb, status_rgb, 3);
  } else {
    float t = constrain((lamp_kelvin - 2000) / 4500.0f, 0.0f, 1.0f);
    const float warm[3] = {255, 120, 30}, cool[3] = {200, 220, 255};
    for (int i = 0; i < 3; i++) {
      float v = (warm[i] + (cool[i] - warm[i]) * t) * lamp_level * 64 / (255.0f * 255.0f);
      led_rgb[i] = lamp_level ? (uint8_t)constrain((int)(v + 0.5f), 1, 64) : 0;
    }
  }
  led_out();
}
static void led_refresh() {
  static uint32_t last = 0;
  static Light was = L_NONE;
  if (millis() - last < (door_light ? 100 : 1000) && was == door_light) return;
  last = millis(), was = door_light;
  led_out();
}

static void motor_off() {
  for (int p : {pin::DRV_NSLEEP, pin::DRV_EN, pin::DRV_PH}) {
    pinMode(p, OUTPUT);  // output latch resets low; the 10k pull-downs hold the pin until here
    digitalWrite(p, LOW);
  }
}

static float vm_volts() { return analogReadMilliVolts(pin::VM_ADC) * 11 / 1000.0f; }

// ---------------------------------------------------------------- motor bench test (resistor load only)
// One short pulse into a resistor on J6, to check wake-up, both directions, nFAULT and the IPROPI reading
// before a motor is ever connected. Needs "motor arm" first (one pulse, within 30 s). Full duty, at most
// 1000 ms; stops early on nFAULT or when the current passes the limit; the driver is asleep again after.
// DRV8876 PH/EN: PH high drives OUT1 high, OUT2 low. OUT2 is J6 OUT_A, OUT1 is J6 OUT_B.
static uint32_t motor_armed_until = 0;  // millis(); 0 = not armed

static uint32_t iprop_mv_avg(int n) {
  uint32_t sum = 0;
  for (int i = 0; i < n; i++) sum += analogReadMilliVolts(pin::IPROPI_ADC);
  return sum / n;
}

static void motor_pulse(char dir, int ms, int limit_ma) {
  if (!motor_armed_until || (int32_t)(millis() - motor_armed_until) > 0) {
    say("motor: not armed (motor arm, then pulse within 30 s)\n");
    return;
  }
  motor_armed_until = 0;  // one pulse per arm
  if (ota_active) { say("motor: refused, OTA in progress\n"); return; }
  float vm0 = vm_volts();
  if (vm0 < 9.0f) { say("motor: refused, VM %.2f V (< 9 V)\n", vm0); return; }
  if (!digitalRead(pin::DRV_NFAULT)) { say("motor: refused, nFAULT low before waking\n"); return; }

  uint32_t base_mv = iprop_mv_avg(64);  // driver asleep: the reading's zero
  digitalWrite(pin::DRV_PH, dir == 'b' ? HIGH : LOW);
  digitalWrite(pin::DRV_EN, LOW);
  digitalWrite(pin::DRV_NSLEEP, HIGH);
  delay(2);  // tWAKE <= 1 ms
  if (!digitalRead(pin::DRV_NFAULT)) {
    motor_off();
    say("motor: nFAULT low after wake, stopped before driving (base %u mV)\n", base_mv);
    return;
  }
  const char *why = "time";
  uint32_t n = 0, sum = 0, mn = UINT32_MAX, mx = 0, over = 0;
  float vm_min = 99;
  uint32_t t0 = millis();
  digitalWrite(pin::DRV_EN, HIGH);
  while (millis() - t0 < (uint32_t)ms) {
    uint32_t mv = analogReadMilliVolts(pin::IPROPI_ADC);
    int32_t ma = ((int32_t)mv - (int32_t)base_mv) * 1000 / 3000;  // 3.0 V/A = 3 mV/mA
    if (ma < 0) ma = 0;
    n++, sum += ma, mn = min(mn, (uint32_t)ma), mx = max(mx, (uint32_t)ma);
    over = ma > limit_ma ? over + 1 : 0;
    if (over >= 4) { why = "over the limit"; break; }
    if (!digitalRead(pin::DRV_NFAULT)) { why = "nFAULT"; break; }
    if ((n & 31) == 0) vm_min = min(vm_min, vm_volts());
  }
  uint32_t took = millis() - t0;
  motor_off();
  say("motor pulse %s: %lu ms, stop: %s; %lu samples, current min/avg/max %lu/%lu/%lu mA (limit %d mA, "
      "zero %u mV); VM %.2f V before, %.2f V lowest; nFAULT %s; driver asleep\n",
      dir == 'b' ? "B (OUT_B high)" : "A (OUT_A high)", (unsigned long)took, why, (unsigned long)n,
      (unsigned long)(n ? mn : 0), (unsigned long)(n ? sum / n : 0), (unsigned long)mx, limit_ma, base_mv, vm0,
      vm_min < 99 ? vm_min : vm0, digitalRead(pin::DRV_NFAULT) ? "high (ok)" : "LOW");
}

// ---------------------------------------------------------------- H2
// Started on first use: the same begin() in setup() left UART1 unattached (baud 0, pins unclaimed); from the
// console it works.
static void h2_uart() {
  if (h2.baudRate()) return;
  h2.begin(115200, SERIAL_8N1, 13, 14);  // RX = H2_TXD, TX = H2_RXD
}
static void h2_pull_low(int p) {
  pinMode(p, OUTPUT_OPEN_DRAIN);
  digitalWrite(p, LOW);
}
static void h2_reset(bool download) {
  h2_uart();
  if (download) h2_pull_low(pin::H2_BOOT);  // GPIO9 low at reset = UART download
  h2_pull_low(pin::H2_EN);
  delay(30);                                 // discharges the 1 uF on EN
  while (h2.available()) h2.read();
  pinMode(pin::H2_EN, INPUT);                // release: EN rises through 10k/1u (~10 ms)
  if (download) {
    delay(60);
    pinMode(pin::H2_BOOT, INPUT);
  // GPIO13/14 are also the C5's USB D-/D+: release them from the USB PHY before the UART takes them.
  usb_pad_was_on = usb_serial_jtag_ll_phy_is_pad_enabled();
  usb_serial_jtag_ll_phy_enable_pad(false);
  }
}
// Prints what the H2 sends for ms milliseconds: text as is, other bytes as '.'.
static void h2_capture(uint32_t ms) {
  char buf[200];
  size_t n = 0, shown = 0;
  uint32_t t0 = millis(), bytes = 0;
  while (millis() - t0 < ms) {
    while (h2.available()) {
      int c = h2.read();
      bytes++;
      if (shown >= 600) continue;  // a blank H2 boot-loops at full speed: show the start, count the rest
      shown++;
      buf[n++] = (c == '\n' || c == '\r' || (c >= 32 && c < 127)) ? (char)c : '.';
      if (n == sizeof buf - 1) {
        buf[n] = 0;
        say("%s", buf);
        n = 0;
      }
    }
    delay(2);
  }
  buf[n] = 0;
  if (n) say("%s", buf);
  say("\n[h2: %lu bytes in %lu ms]\n", (unsigned long)bytes, (unsigned long)ms);
}
// H2 log lines (ANSI colour codes stripped), kept when the bridge isn't using the UART.
static constexpr int H2_LINES = 64, H2_LINE_LEN = 160;
static char h2_ring[H2_LINES][H2_LINE_LEN + 1];
static uint32_t h2_ring_count = 0;  // lines ever stored; the newest is at (count - 1) % H2_LINES
static bool h2_mon = false;
static void matter_command(const char *what);
static char matter_qr[40] = "", matter_manual[16] = "";  // the H2's own pairing code; empty until it says
static bool matter_window = false;
static int matter_fabrics = -1;
static void h2_send(const char *line) {
  if (h2_client || h2_bridge_until || !h2.baudRate()) return;  // flashing the H2, or its UART not up yet
  h2.print(line);
  h2.print("\n");
}
static void h2_line(const char *ln) {
  const char *p;
  if (strstr(ln, "door set ") || !strcmp(ln, "Done") || !strncmp(ln, "> ", 2)) return;  // the H2's shell echoing our state line
  strlcpy(h2_ring[h2_ring_count++ % H2_LINES], ln, H2_LINE_LEN + 1);
  if (h2_mon) say("h2| %s\n", ln);
  if ((p = strstr(ln, "door cmd: "))) { matter_command(p + 10); return; }
  if (strstr(ln, "door: hello")) door_seen = false;  // the H2 restarted: send it the state now
  if ((p = strstr(ln, "door: pairing qr="))) {  // the H2's own Matter code (firmware/matter-door/pairing.h)
    char qr[40] = "", man[16] = "", win[8] = "";
    int fab = -1;
    const char *mq = strstr(p, "manual="), *w = strstr(p, "window="), *f = strstr(p, "fabrics=");
    sscanf(p + 17, "%39s", qr);
    if (mq) sscanf(mq + 7, "%15s", man);
    if (w) sscanf(w + 7, "%7[a-z]", win);
    if (f) fab = atoi(f + 8);
    bool was_open = matter_window;
    strlcpy(matter_qr, strcmp(qr, "-") ? qr : "", sizeof matter_qr);
    strlcpy(matter_manual, strcmp(man, "-") ? man : "", sizeof matter_manual);
    matter_window = !strcmp(win, "open"), matter_fabrics = fab;
    if (matter_window != was_open) say("matter: pairing %s (%d paired)\n", matter_window ? "open for 15 minutes" : "closed", fab);
    return;
  }
  bool changed = false;
  if ((p = strstr(ln, "LED set power: "))) lamp_on = atoi(p + 15) != 0, changed = true;
  else if ((p = strstr(ln, "LED set brightness: "))) lamp_level = constrain(atoi(p + 20), 0, 255), changed = true;
  else if ((p = strstr(ln, "LED set temperature: "))) lamp_kelvin = constrain(atoi(p + 21), 1000, 10000), changed = true;
  if ((p = strstr(ln, "door: pos="))) {
    char pos[12] = "", mainst[14] = "";
    int dog = 0;
    const char *m = strstr(p, "main="), *d = strstr(p, "dog=");
    sscanf(p + 10, "%11[a-z]", pos);
    if (m) sscanf(m + 5, "%13[a-z]", mainst);
    if (d) dog = atoi(d + 4);
    bool main_changed = strcmp(mainst, door_main) || dog != door_dog || !door_seen;
    if (main_changed || strcmp(pos, door_pos)) {
      bool moving = !strcmp(mainst, "moving") || !strcmp(mainst, "calibrating");
      door_seen = true, door_dog = dog;
      strlcpy(door_pos, pos, sizeof door_pos), strlcpy(door_main, mainst, sizeof door_main);
      if (main_changed || !moving)  // not every step of a move
        say("h2 door: %s, %s%s\n", door_pos, door_main, door_dog ? ", dog in the doorway" : "");
    }
  }
  if (changed) {
    say("h2 lamp: %s, level %d/255, %d K\n", lamp_on ? "on" : "off", lamp_level, lamp_kelvin);
    lamp_apply();
  }
}
static void h2_read_lines() {
  static char ln[H2_LINE_LEN + 1];
  static int n = 0;
  static bool esc = false;
  if (!h2.baudRate()) {
    if (millis() < 3000) return;
    h2_uart();
  }
  int budget = 512;
  while (budget-- > 0 && h2.available()) {
    int c = h2.read();
    if (esc) {
      if (c == 'm') esc = false;
      continue;
    }
    if (c == 0x1b) {
      esc = true;
    } else if (c == '\n' || n == H2_LINE_LEN) {
      ln[n] = 0;
      if (n) h2_line(ln);
      n = 0;
    } else if (c >= 32 && c < 127) {
      ln[n++] = (char)c;
    }
  }
}
static void h2_poll() {
  if (!h2_client) h2_read_lines();
  if (!h2_bridge_until) return;
  if ((int32_t)(millis() - h2_bridge_until) >= 0) {
    if (h2_client) h2_client.stop();
    h2_server.end();
    h2_bridge_until = 0;
    h2_reset(false);
    say("h2 bridge off (timeout)\n");
    return;
  }
  if (h2_server.hasClient()) {
    if (h2_client) h2_client.stop();
    h2_client = h2_server.accept();
    h2_client.setNoDelay(true);
    h2_reset(true);
    say("h2 bridge: client connected, H2 in download mode\n");
  }
  if (h2_client && !h2_client.connected()) {
    h2_client.stop();
    h2_reset(false);
    say("h2 bridge: client gone, H2 reset to normal boot\n");
  }
  if (!h2_client) return;
  uint8_t buf[256];
  int n;
  while ((n = h2_client.available()) > 0) {
    n = h2_client.read(buf, n < (int)sizeof buf ? n : sizeof buf);
    if (n > 0) h2.write(buf, n);
  }
  while ((n = h2.available()) > 0) {
    n = h2.readBytes(buf, n < (int)sizeof buf ? n : sizeof buf);
    if (n > 0) h2_client.write(buf, n);
  }
}

// ---------------------------------------------------------------- I2C: Grid-EYE 0x69 (J2), LIS2DH12 0x19 (U3)
static constexpr uint8_t ACC_ADDR = 0x19;
static SemaphoreHandle_t i2c_mutex = nullptr;  // the doorway task and the console share the bus
struct I2cLock {
  I2cLock() { xSemaphoreTakeRecursive(i2c_mutex, portMAX_DELAY); }
  ~I2cLock() { xSemaphoreGiveRecursive(i2c_mutex); }
};
static bool i2c_reg_read(uint8_t addr, uint8_t reg, uint8_t *buf, size_t n) {
  I2cLock lock;
  Wire.beginTransmission(addr);
  Wire.write(n > 1 ? reg | 0x80 : reg);  // LIS2DH12: bit 7 = address auto-increment
  if (Wire.endTransmission(false) != 0) return false;
  if (Wire.requestFrom(addr, (uint8_t)n) != n) return false;
  for (size_t i = 0; i < n; i++) buf[i] = Wire.read();
  return true;
}
static bool i2c_reg_write(uint8_t addr, uint8_t reg, uint8_t v) {
  I2cLock lock;
  Wire.beginTransmission(addr);
  Wire.write(reg);
  Wire.write(v);
  return Wire.endTransmission() == 0;
}
static void i2c_scan() {
  I2cLock lock;
  int found = 0;
  for (uint8_t a = 1; a < 127; a++) {
    Wire.beginTransmission(a);
    if (Wire.endTransmission() == 0) {
      const char *what = a == 0x19 ? " (LIS2DH12 accelerometer)" : a == 0x69 ? " (Grid-EYE)" : "";
      say("i2c 0x%02x%s\n", a, what);
      found++;
    }
  }
  say("i2c scan: %d device(s); SDA %d SCL %d idle (both should be 1)\n", found, digitalRead(pin::I2C_SDA),
      digitalRead(pin::I2C_SCL));
}
static void acc_read() {
  uint8_t who = 0;
  if (!i2c_reg_read(ACC_ADDR, 0x0F, &who, 1)) {
    say("acc: no answer at 0x19\n");
    return;
  }
  // CTRL_REG1: 100 Hz, normal mode, XYZ on. CTRL_REG4: block data update, +-2 g, high resolution (1 mg/LSB).
  i2c_reg_write(ACC_ADDR, 0x20, 0x57);
  i2c_reg_write(ACC_ADDR, 0x23, 0x88);
  delay(30);
  uint8_t d[6];
  if (!i2c_reg_read(ACC_ADDR, 0x28, d, 6)) {
    say("acc: WHO_AM_I 0x%02x, read of X/Y/Z failed\n", who);
    return;
  }
  int16_t x = (int16_t)(d[0] | d[1] << 8) >> 4, y = (int16_t)(d[2] | d[3] << 8) >> 4,
          z = (int16_t)(d[4] | d[5] << 8) >> 4;
  float g = sqrtf((float)x * x + (float)y * y + (float)z * z);
  say("acc: WHO_AM_I 0x%02x (%s)  x %d  y %d  z %d mg  |a| %.0f mg\n", who, who == 0x33 ? "LIS2DH12" : "unexpected",
      x, y, z, g);
}

// ---------------------------------------------------------------- Grid-EYE (AMG8833, J2): read only, never configured
// Thermistor: 12-bit sign and magnitude, 0.0625 C. Pixels: 12-bit two's complement, 0.25 C, low byte first.
static bool ge_mon = false;
static bool ge_frame(float *amb, float px[64]) {
  uint8_t lo, hi, d[128];
  if (!i2c_reg_read(0x69, 0x0E, &lo, 1) || !i2c_reg_read(0x69, 0x0F, &hi, 1)) return false;
  if (!i2c_reg_read(0x69, 0x80, d, sizeof d)) return false;
  *amb = ((hi & 7) << 8 | lo) * 0.0625f * (hi & 8 ? -1 : 1);
  for (int i = 0; i < 64; i++) px[i] = ((int16_t)((d[2 * i] | d[2 * i + 1] << 8) << 4) >> 4) * 0.25f;
  return true;
}
static void ge_show(bool grid) {
  float amb, px[64], sum = 0;
  if (!ge_frame(&amb, px)) {
    say("ge: no answer at 0x69, or the read failed\n");
    return;
  }
  int lo = 0, hi = 0;
  for (int i = 0; i < 64; i++) {
    sum += px[i];
    if (px[i] < px[lo]) lo = i;
    if (px[i] > px[hi]) hi = i;
  }
  say("ge: sensor %.2f C  pixels min %.2f  mean %.2f  max %.2f C (pixel %d: row %d col %d)\n", amb, px[lo], sum / 64,
      px[hi], hi, hi / 8, hi % 8);
  for (int i = 0; grid && i < 64; i += 8)
    say("  %6.2f %6.2f %6.2f %6.2f %6.2f %6.2f %6.2f %6.2f\n", px[i], px[i + 1], px[i + 2], px[i + 3], px[i + 4],
        px[i + 5], px[i + 6], px[i + 7]);
}

// ---------------------------------------------------------------- the doorway: is anything warm in it? (doorway.h)
// Its own task, so it keeps looking while a move runs. The rest of the firmware sees only the snapshot below.
// RTC memory keeps the learned background and the position over a software restart (an update, a crash), not a power
// cut. The drive is a screw: the door cannot move while the board restarts.
struct RtcKeep {
  uint32_t magic;
  float bg[64], var[64];
  uint32_t bg_ok, pos_ok;
  int32_t x;
  uint32_t hold;
  char fault[64];
  uint32_t sum;
};
RTC_NOINIT_ATTR static RtcKeep rtc;
// hold: bit 0 the door's hold, bit 1 stowed (the arm went up and the button hasn't been pressed since), so a restart in
// between still waits for the press. A bit, not a new field: the layout stays, and a restart after an update keeps the
// position (an older kept state reads as not stowed).
static constexpr uint32_t RTC_MAGIC = 0x57434232;
static portMUX_TYPE dw_mux = portMUX_INITIALIZER_UNLOCKED;
struct DoorwaySnap { bool clear, present, reading; const char *state; float peak, score; int peak_i, residue; uint32_t relearns, ms; bool first_close; ge2::CellView cells; };
static DoorwaySnap dw_snap = {false, false, false, "starting", 0, 0, -1, 0, 0, 0, false, {}};
static volatile bool dw_closed = false, dw_known = false, dw_still = true;
static volatile float dw_open_frac = -1;  // how far open, 0 closed .. 1 at the open position; < 0 unknown (presence2.h [7])
static uint32_t rtc_sum() {
  uint32_t h = 2166136261u;
  for (size_t i = 0; i < offsetof(RtcKeep, sum); i++) h = (h ^ ((const uint8_t *)&rtc)[i]) * 16777619u;
  return h;
}
static DoorwaySnap doorway() {
  portENTER_CRITICAL(&dw_mux);
  DoorwaySnap s = dw_snap;
  portEXIT_CRITICAL(&dw_mux);
  if (millis() - s.ms > 1000) s.clear = s.present = s.reading = s.first_close = s.cells.ok = false, s.state = "sensor task stopped";
  return s;
}
static Doorway dw;
static ArmTilt tilt;  // written by the doorway task, read by the loop
static volatile bool tilt_ok = false;
static void tilt_read() {
  static bool set_up = false;
  uint8_t d[6];
  if (!set_up) set_up = i2c_reg_write(ACC_ADDR, 0x20, 0x57) && i2c_reg_write(ACC_ADDR, 0x23, 0x88);
  tilt_ok = set_up && i2c_reg_read(ACC_ADDR, 0x28, d, 6);
  if (!tilt_ok) { set_up = false; return; }  // not answering: the arm stays as last seen
  const float a[3] = {(float)((int16_t)(d[0] | d[1] << 8) >> 4), (float)((int16_t)(d[2] | d[3] << 8) >> 4),
                      (float)((int16_t)(d[4] | d[5] << 8) >> 4)};
  if (a[0] || a[1] || a[2]) tilt.update(a, millis());
}
// Every thermal frame on the console ("ge raw on"), with where the panel is: for tuning the detector on real data.
static bool ge_raw = false;
static uint8_t raw_px[64];
static volatile uint32_t raw_seq = 0;
// Open/close recorder, in the ESP32 Add-on's format so its tools read it (../brain/tools/close_frames.py, test/data):
// the last REC_N frames (15 s) stay in RAM, one byte per pixel ((C + 16) x 4). Each capture ships the 10 s before it and
// every frame until the door has been closed, still and the doorway clear for 3 s (at most CAP_MAX_MS) to syslog as
// `frame e=<capture> t=<ms from its start> ph=<phase> p=<position> o=<bit0 present, bit1 occupied> <base64 of 64 bytes>`.
// A capture starts when the door moves, or when the doorway stops being clear while it is closed (with or without an
// open): the frames behind every decision to open, and behind every open that didn't happen.
static constexpr int REC_N = 150, REC_PRE = 100;
static constexpr uint32_t CAP_MAX_MS = 20UL * 60 * 1000;
struct RecFrame { uint8_t px[64]; uint32_t ms; int16_t p; char ph; uint8_t occ; };
static RecFrame rec[REC_N];
static volatile uint32_t rec_total = 0;  // frames recorded since boot (the doorway task writes, the loop reads)
static volatile char rec_ph = '?';       // the door, as the recorder labels it: C closed, O open, o opening, c closing
static volatile int16_t rec_p = 0;
static portMUX_TYPE rec_mux = portMUX_INITIALIZER_UNLOCKED;
static void rec_frame(const float px[64], bool present, bool occupied) {
  RecFrame f;
  for (int i = 0; i < 64; i++) f.px[i] = constrain((int)lroundf((px[i] + 16) * 4), 0, 255);
  f.ms = millis(), f.p = rec_p, f.ph = rec_ph, f.occ = (present ? 1 : 0) | (occupied ? 2 : 0);
  portENTER_CRITICAL(&rec_mux);
  rec[rec_total % REC_N] = f;
  rec_total = rec_total + 1;
  portEXIT_CRITICAL(&rec_mux);
}
static volatile bool dw_relearn = false;
static volatile bool dw_bg_fresh = false;  // dw_bg/dw_var hold a new background for the loop to keep
static float dw_bg[64], dw_var[64];
static void doorway_task(void *) {
  uint32_t bg_t = 0;
  TickType_t wake = xTaskGetTickCount();
  for (;;) {
    vTaskDelayUntil(&wake, pdMS_TO_TICKS(100));
    float amb, px[64];
    if (dw_relearn) dw_relearn = false, dw.relearn();
    if (ge_frame(&amb, px)) {
      dw.frame(px, millis(), dw_closed, dw_known, dw_still, dw_open_frac);
      for (int i = 0; i < 64; i++) raw_px[i] = constrain((int)lroundf(px[i] * 4), 0, 255);
      raw_seq = raw_seq + 1;
      rec_frame(px, dw.last.present && !dw.warming, dw.last.occupied);
    }
    tilt_read();
    uint32_t now = millis();
    DoorwaySnap s = {dw.clear(now), dw.last.present && dw.reading(now) && !dw.warming, dw.reading(now), dw.state(now), dw.last.peak, dw.last.score,
                     dw.last.peak_i, dw.last.residue, dw.relearns, now, dw.first_close(now), {}};
    s.cells.ok = dw.ready(now);
    memcpy(s.cells.heat, dw.last.heat, sizeof s.cells.heat), memcpy(s.cells.dogs, dw.det.dogs, sizeof s.cells.dogs);
    portENTER_CRITICAL(&dw_mux);
    dw_snap = s;
    portEXIT_CRITICAL(&dw_mux);
    if (s.clear && !dw_bg_fresh && now - bg_t > 5000) {
      bg_t = now;
      memcpy(dw_bg, dw.det.bg, sizeof dw_bg), memcpy(dw_var, dw.det.var, sizeof dw_var);
      dw_bg_fresh = true;
    }
  }
}
static void doorway_show() {
  DoorwaySnap s = doorway();
  say("doorway: %s (warmest pixel +%.2f C at row %d col %d, score %.2f, still-warm patches ignored %d, relearned %lu)\n",
      s.state, s.peak, s.peak_i < 0 ? 0 : s.peak_i / 8, s.peak_i < 0 ? 0 : s.peak_i % 8, s.score, s.residue,
      (unsigned long)s.relearns);
}
// Presence (what opens for a dog) as it starts and ends, with the most it reached: the record to tune it on.
static void presence_poll() {
  static bool on = false;
  static uint32_t t0 = 0;
  static float top_score = 0, top_peak = 0;
  const DoorwaySnap s = doorway();
  if (s.present && !on) {
    on = true, t0 = millis(), top_score = s.score, top_peak = s.peak;
    say("doorway: presence on (score %.2f, warmest pixel +%.2f C at row %d col %d)\n", s.score, s.peak,
        s.peak_i < 0 ? 0 : s.peak_i / 8, s.peak_i < 0 ? 0 : s.peak_i % 8);
  } else if (on && s.present) {
    top_score = max(top_score, s.score), top_peak = max(top_peak, s.peak);
  } else if (on) {
    on = false;
    say("doorway: presence off after %.1f s (highest score %.2f, warmest pixel up to +%.2f C)\n", (millis() - t0) / 1000.0f,
        top_score, top_peak);
  }
}
static void doorway_poll() {  // says it when it changes
  static const char *was = "";
  if (strcmp(doorway().state, was)) was = doorway().state, doorway_show();
  presence_poll();
}

// ---------------------------------------------------------------- encoder (J5): PCNT, full quadrature (x4)
// Counts since boot or "enc zero", not a door position. Direction "a" (PH low, J6 OUT_A high) opens and counts up;
// "b" closes and counts down (verified on the door 2026-12-19). Wayzn's STM32 counts the other way: open is negative.
static pcnt_unit_handle_t enc_unit = nullptr;
static bool enc_mon = false;
static bool enc_begin() {
  pcnt_unit_config_t uc = {};
  uc.low_limit = -30000, uc.high_limit = 30000;
  uc.flags.accum_count = 1;  // carries over the 16-bit limits, through the two watch points below
  pcnt_unit_handle_t u = nullptr;
  if (pcnt_new_unit(&uc, &u) != ESP_OK) return false;
  pcnt_glitch_filter_config_t fc = {};
  fc.max_glitch_ns = 1000;
  pcnt_chan_config_t a = {}, b = {};
  a.edge_gpio_num = pin::ENC_A, a.level_gpio_num = pin::ENC_B;
  b.edge_gpio_num = pin::ENC_B, b.level_gpio_num = pin::ENC_A;
  pcnt_channel_handle_t ca, cb;
  const auto UP = PCNT_CHANNEL_EDGE_ACTION_INCREASE, DOWN = PCNT_CHANNEL_EDGE_ACTION_DECREASE;
  const auto KEEP = PCNT_CHANNEL_LEVEL_ACTION_KEEP, INV = PCNT_CHANNEL_LEVEL_ACTION_INVERSE;
  bool ok = pcnt_unit_set_glitch_filter(u, &fc) == ESP_OK && pcnt_new_channel(u, &a, &ca) == ESP_OK &&
            pcnt_new_channel(u, &b, &cb) == ESP_OK && pcnt_channel_set_edge_action(ca, DOWN, UP) == ESP_OK &&
            pcnt_channel_set_level_action(ca, KEEP, INV) == ESP_OK &&
            pcnt_channel_set_edge_action(cb, UP, DOWN) == ESP_OK &&
            pcnt_channel_set_level_action(cb, KEEP, INV) == ESP_OK &&
            pcnt_unit_add_watch_point(u, uc.low_limit) == ESP_OK &&
            pcnt_unit_add_watch_point(u, uc.high_limit) == ESP_OK && pcnt_unit_enable(u) == ESP_OK &&
            pcnt_unit_clear_count(u) == ESP_OK && pcnt_unit_start(u) == ESP_OK;
  if (ok) enc_unit = u;
  return ok;
}
static int enc_count() {
  int c = 0;
  if (enc_unit) pcnt_unit_get_count(enc_unit, &c);
  return c;
}
static void enc_show() {
  if (!enc_unit) {
    say("enc: the counter did not start\n");
    return;
  }
  say("enc: count %d  A %d  B %d\n", enc_count(), digitalRead(pin::ENC_A), digitalRead(pin::ENC_B));
}

// ---------------------------------------------------------------- motor jog (real motor, drive disengaged from the panel)
// One short, ramped, low-duty move, watched by the encoder. Needs "motor arm" first, one move per arm. Stops on
// time, distance, current over the limit for 10 ms, nFAULT, low 12 V, or an encoder that isn't advancing. A
// separate timer puts the driver to sleep if this loop ever hangs; the DRV8876's 1.10 A cap is behind that.
static void jog_failsafe(void *) { gpio_set_level((gpio_num_t)pin::DRV_NSLEEP, 0); }

static void rtc_moving() {  // the kept position is void until the motor rests again
  rtc.pos_ok = 0, rtc.sum = rtc_sum();
  dw_still = false;
}
static void motor_jog(char dir, int duty_pct, int ms, int max_counts, int limit_ma) {
  if (!motor_armed_until || (int32_t)(millis() - motor_armed_until) > 0) {
    say("jog: not armed (motor arm, then jog within 30 s)\n");
    return;
  }
  motor_armed_until = 0;
  if (ota_active) { say("jog: refused, OTA in progress\n"); return; }
  if (!enc_unit) { say("jog: refused, no encoder counter\n"); return; }
  float vm0 = vm_volts();
  if (vm0 < 9.0f) { say("jog: refused, VM %.2f V (< 9 V)\n", vm0); return; }
  if (!digitalRead(pin::DRV_NFAULT)) { say("jog: refused, nFAULT low before waking\n"); return; }

  static esp_timer_handle_t guard = nullptr;
  if (!guard) {
    esp_timer_create_args_t ta = {};
    ta.callback = jog_failsafe, ta.name = "jog";
    if (esp_timer_create(&ta, &guard) != ESP_OK) { say("jog: refused, no failsafe timer\n"); return; }
  }
  constexpr uint32_t RAMP_MS = 120, STALL_MS = 120, BRAKE_MS = 100;
  constexpr int STALL_COUNTS = 5, FULL = 1023;
  struct Pt { uint16_t t, lo, avg, hi, smooth; int16_t n; uint8_t duty; };
  static Pt tr[48];
  int ntr = 0;

  rtc_moving();
  uint32_t base_mv = iprop_mv_avg(64);
  int c0 = enc_count();
  digitalWrite(pin::DRV_PH, dir == 'b' ? HIGH : LOW);
  if (!ledcAttach(pin::DRV_EN, 20000, 10)) { motor_off(); say("jog: refused, no PWM\n"); return; }
  ledcWrite(pin::DRV_EN, 0);
  if (esp_timer_start_once(guard, (ms + 250) * 1000ULL) != ESP_OK) {
    motor_off();
    say("jog: refused, failsafe timer did not start\n");
    return;
  }
  digitalWrite(pin::DRV_NSLEEP, HIGH);
  delay(2);
  const char *why = "time";
  uint32_t t0 = millis(), over_since = 0, prog_t = t0, next_tr = 0, peak = 0;
  int prog_c = c0;
  uint32_t s_n = 0, s_sum = 0, s_lo = UINT32_MAX, s_hi = 0, loops = 0;  // this trace slice
  float smooth = 0;                                                     // ~50 ms low-pass
  uint32_t us_prev = micros();
  float vm_min = vm0;
  for (;;) {
    uint32_t now = millis(), t = now - t0;
    if (t >= (uint32_t)ms) break;
    if (!digitalRead(pin::DRV_NFAULT)) { why = "nFAULT"; break; }
    int pct = t < RAMP_MS ? duty_pct * (int)t / (int)RAMP_MS : duty_pct;
    ledcWrite(pin::DRV_EN, FULL * pct / 100);
    int32_t ma = ((int32_t)iprop_mv_avg(16) - (int32_t)base_mv) / 3;  // 3.0 V/A; many 50 us PWM cycles
    if (ma < 0) ma = 0;
    peak = max(peak, (uint32_t)ma);
    uint32_t us = micros();
    float dt = (us - us_prev) / 1000.0f;
    us_prev = us;
    smooth += (ma - smooth) * dt / (50.0f + dt);
    loops++, s_n++, s_sum += ma, s_lo = min(s_lo, (uint32_t)ma), s_hi = max(s_hi, (uint32_t)ma);
    if (ma <= limit_ma) over_since = 0;
    else if (!over_since) over_since = now;
    else if (now - over_since >= 10) { why = "current over the limit"; break; }
    int c = enc_count();
    if (abs(c - c0) >= max_counts) { why = "distance"; break; }
    if (abs(c - prog_c) >= STALL_COUNTS) prog_c = c, prog_t = now;
    if (t > RAMP_MS + STALL_MS && now - prog_t > STALL_MS) { why = "encoder not advancing"; break; }
    float vm = vm_volts();
    vm_min = min(vm_min, vm);
    if (vm < 9.0f) { why = "12 V low"; break; }
    if (t >= next_tr && ntr < 48) {
      tr[ntr++] = {(uint16_t)t, (uint16_t)s_lo, (uint16_t)(s_sum / s_n), (uint16_t)s_hi, (uint16_t)smooth,
                   (int16_t)(c - c0), (uint8_t)pct};
      s_n = s_sum = s_hi = 0, s_lo = UINT32_MAX;
      next_tr = t + 25;
    }
    delayMicroseconds(200);
  }
  uint32_t took = millis() - t0;
  ledcWrite(pin::DRV_EN, 0);  // EN low while awake = brake
  int c1 = enc_count();
  delay(BRAKE_MS);
  bool fault = !digitalRead(pin::DRV_NFAULT);
  motor_off();  // asleep first, then EN and PH back to plain low outputs
  esp_timer_stop(guard);
  delay(200);
  int c2 = enc_count();
  for (int i = 0; i < ntr; i++)
    say("  %4u ms  duty %3u%%  count %+5d  mA min/avg/max %3u/%3u/%3u  smoothed %3u\n", tr[i].t, tr[i].duty, tr[i].n, tr[i].lo,
        tr[i].avg, tr[i].hi, tr[i].smooth);
  say("  %lu current readings, one per %.2f ms\n", (unsigned long)loops, loops ? (float)took / loops : 0.0f);
  say("jog %c %d%%: %lu ms, stop: %s; moved %+d counts, %+d more after the stop; peak %lu mA (limit %d); "
      "VM %.2f V, lowest %.2f V; nFAULT %s; driver asleep\n",
      dir, duty_pct, (unsigned long)took, why, c1 - c0, c2 - c1, (unsigned long)peak, limit_ma, vm0, vm_min,
      fault ? "LOW" : "high (ok)");
}

// ---------------------------------------------------------------- moves: home, measure, go (panel off the drive for now)
// Position is "x": counts from the open end, 0 = open (retracted), travel = the drive's extended end. The travel is
// measured once ("measure") and kept in flash; the position is not: after any restart it is unknown until "home"
// touches one end. Commands only get ready: a press and release of the door button starts them (within 5 minutes)
// and a press during a move stops it. The console must keep sending (an empty line will do): 1.5 s of silence stops
// the motor, and so does the character x. A failsafe timer sleeps the driver if the loop hangs. See motion.h.
enum class Op { NONE, HOME, MEASURE, GO, CLOSED, LEARN };
static Op op_wait = Op::NONE;
static char op_dir = 'a';
static int op_pct = 0;
static float op_speed = 800;
static uint32_t op_until = 0;
static Preferences prefs;
static int travel = 0;  // counts between the drive's ends; 0 = not measured
static bool homed = false;
static int door_closed = 0;  // x where the panel meets the frame (or the arm ends), found with "closed"; 0 = not found
static int open_count = 0;  // encoder count at the open end, once homed
static constexpr int END_NEAR = 40, TRAVEL_MIN = 10000, TRAVEL_MAX = 16000;
static int pos_x() { return open_count - enc_count(); }
static void pos_show() {
  int full = door_closed ? door_closed : travel;
  if (homed && travel) say("pos: %d counts from open, %.1f %% closed; %s %d, arm travel %d\n", pos_x(), pos_x() * 100.0f / full,
                           door_closed ? "door closed at" : "closed not found, using", full, travel);
  else say("pos: unknown (%s); travel %d%s\n", travel ? "home first" : "measure first", travel, travel ? " from flash" : " (not measured)");
}

// Current limit for "something in the way" (smoothed), set with "limit" and kept in flash. Then the current seen along
// the travel, per direction: what "normal" looks like. Recorded only (since boot or "prof clear"); not used to stop yet.
static int limit_ma = 850;  // the most any move may draw: past this something is wrong, however stiff the door
static constexpr int UNLEARNED_CLOSE_MA = 700;  // closing with no learned normal to compare with (home b, learn, closed)
static constexpr int LIMIT_MIN = 300, LIMIT_MAX = 900, PROF_N = 32;
struct ProfSlot { float sum; uint32_t n; uint16_t top; };
static int press_ma = 600;  // how firmly the panel is pressed home at the closed end, set by "closed <mA>"
static ProfSlot prof[2][PROF_N];  // [0] opening, [1] closing
static void prof_add(char dir, int x, float smooth) {
  if (!homed || !travel) return;
  ProfSlot &p = prof[dir == 'b'][constrain(x * PROF_N / travel, 0, PROF_N - 1)];
  p.sum += smooth, p.n++, p.top = max(p.top, (uint16_t)smooth);
}
static void prof_show() {
  say("current along the travel, smoothed mA (average/highest)\n  %% closed    opening    closing\n");
  for (int i = 0; i < PROF_N; i++) {
    const ProfSlot &o = prof[0][i], &c = prof[1][i];
    if (!o.n && !c.n) continue;
    say("  %5.1f      %3.0f/%3u    %3.0f/%3u\n", i * 100.0f / PROF_N, o.n ? o.sum / o.n : 0.0f, o.top, c.n ? c.sum / c.n : 0.0f,
        c.top);
  }
}

// The learned normal: average current per slot, direction and speed (400 and 800), from "learn", kept in flash. A move
// whose current rises margin_ma above that, after allowing for a door that is stiffer all the way, is blocked.
struct Learned { uint32_t magic; uint16_t ma[2][2][PROF_N]; };  // [speed][direction][slot]; 0 = not seen
static constexpr uint32_t LEARNED_MAGIC = 0x4C524E31;
static Learned learned = {};
static int margin_ma[2] = {150, 90};  // opening, closing: a rise above the move's own baseline (LoadWatch in motion.h)
// The last 15 mm of a close: the panel slows down and meets the seal, which looked like a 124 mA rise (2026-12-19).
static constexpr int FRAME_NEAR = 450, FRAME_EXTRA_MA = 70;
static void learn_take(int speed_i) {
  for (int d = 0; d < 2; d++)
    for (int i = 0; i < PROF_N; i++) learned.ma[speed_i][d][i] = prof[d][i].n ? prof[d][i].sum / prof[d][i].n : 0;
}
static float normal_ma(char dir, int x, float speed) {
  if (learned.magic != LEARNED_MAGIC || !homed || !travel) return 0;
  const int d = dir == 'b';
  float f = constrain(x * (float)PROF_N / travel - 0.5f, 0.0f, PROF_N - 1.0f), v[2];
  int i = f, j = min(i + 1, PROF_N - 1);
  for (int k = 0; k < 2; k++) {
    float a = learned.ma[k][d][i], b = learned.ma[k][d][j];
    if (!a) a = b;
    if (!b) b = a;
    if (!a) return 0;
    v[k] = a + (b - a) * (f - i);
  }
  return v[0] + (v[1] - v[0]) * constrain((speed - 400) / 400, 0.0f, 2.0f);
}

static volatile bool leg_guard_fired = false;
static void leg_failsafe(void *) {
  gpio_set_level((gpio_num_t)pin::DRV_NSLEEP, 0);
  leg_guard_fired = true;
}

// stopped: a safety stop, the user or the doorway, so do nothing more. how: the same in the door logic's words.
struct LegResult { Leg end; bool stopped; int moved; Ended how; };
static bool after_move = false;  // for the button: a press that stopped a move is not a new one
static Ended last_how = Ended::FAILED;  // how the last leg ended
static char leg_dir = 0;                // direction of the running leg, 0 = at rest
static int now_ma = 0, move_top_ma = -1, move_ma = 0, move_limit_ma = 0, move_effort = -1;  // for the API
static bool use_doorway = true;         // setting obstruction_detection
static bool doorway_ok() { DoorwaySnap s = doorway(); return use_doorway ? s.clear : s.reading; }
// Heat doesn't forbid closing here: the doorway is clear, or it is one of the door's own closes, in its last 5 cm
// (nearly_shut) or the first since a cold start (Doorway::first_close).
static bool only_current_stops() { return nearly_shut(pos_x(), door_closed, homed) || doorway().first_close; }
static bool heat_allows(bool own) { return (own && only_current_stops()) || doorway_ok(); }
static const char *service_move(char dir, Ended *how);  // answers the API during a move; a reason to stop, or null
static int soft_limit = 0;  // a lower limit for the whole operation (stowing the arm); 0 = none
static constexpr int STOW_MA = 450;
static bool attended = true;  // a console move: it stops if the console goes silent. The door's own moves don't need one

// watch: a closing leg that must not start, or go on, with the doorway not clear. Off only for the short back-offs and
// where heat_allows says so.
static LegResult run_leg(const char *name, char dir, int goal, float speed, int limit = 0, bool use_learned = false,
                         bool watch = true) {
  watch = watch && dir == 'b';
  if (soft_limit) limit = soft_limit;
  if (!limit) limit = dir == 'b' && !use_learned ? min(limit_ma, UNLEARNED_CLOSE_MA) : limit_ma;
  LegResult r = {Leg::RUNNING, true, 0, Ended::FAILED};
  last_how = Ended::FAILED;
  float vm = vm_volts();
  if (ota_active || !enc_unit || (attended && !console.connected()) || vm < 9.0f || !digitalRead(pin::DRV_NFAULT)) {
    say("%s: refused (OTA, encoder, console, VM %.2f V or nFAULT)\n", name, vm);
    return r;
  }
  if (watch && !heat_allows(use_learned)) {
    say("%s: not closing, doorway %s\n", name, doorway().state);
    r.how = last_how = Ended::DOORWAY;
    return r;
  }
  static esp_timer_handle_t guard = nullptr;
  if (!guard) {
    esp_timer_create_args_t ta = {};
    ta.callback = leg_failsafe, ta.name = "leg";
    if (esp_timer_create(&ta, &guard) != ESP_OK) { say("%s: refused, no failsafe timer\n", name); return r; }
  }
  LegConfig cfg;
  cfg.speed = speed;
  cfg.limit_ma = limit;
  cfg.push_ok = dir == 'a' && use_learned;  // the door's own opens: a dog may push (LegConfig)
  cfg.fast_ma = constrain(limit + 300, 850, 1050);  // under the driver's own 1.10 A cap.  // single readings swing far above the average
  LegControl ctl(cfg, goal);
  const int sign = dir == 'a' ? 1 : -1, c0 = enc_count();
  const uint32_t max_ms = goal * 1500.0f / speed + 4000;
  rtc_moving();
  uint32_t base_mv = iprop_mv_avg(64);
  digitalWrite(pin::DRV_PH, dir == 'b' ? HIGH : LOW);
  if (!ledcAttach(pin::DRV_EN, 20000, 10)) { motor_off(); say("%s: refused, no PWM\n", name); return r; }
  ledcWrite(pin::DRV_EN, 0);
  leg_guard_fired = false;
  if (esp_timer_start_once(guard, 400000) != ESP_OK) { motor_off(); say("%s: refused, failsafe timer\n", name); return r; }
  digitalWrite(pin::DRV_NSLEEP, HIGH);
  delay(2);

  const char *stop = nullptr;
  uint32_t t0 = millis(), rx_t = t0, btn_since = 0, vm_low_since = 0, next_say = 500;
  float rise = 0;
  leg_dir = dir;
  float peak = 0;
  while (!stop) {
    uint32_t now = millis(), t = now - t0;
    if (leg_guard_fired) { stop = "failsafe timer"; break; }
    esp_timer_restart(guard, 400000);
    if (t >= max_ms) stop = "too long";
    if (!digitalRead(pin::DRV_NFAULT)) stop = "nFAULT";
    if (digitalRead(pin::BTN)) btn_since = 0;
    else if (!btn_since) btn_since = now;
    else if (now - btn_since >= 5) stop = "button", r.how = Ended::USER;
    String said;
    while (console.known() && console.poll(said) == Line::SAID) {  // a new one waits: its handshake takes too long for here
      rx_t = now;
      if (said.startsWith("x")) stop = "console", r.how = Ended::USER;
      else if (said.startsWith("update ")) console.write("update: failed: the door is moving\n");
    }
    if (attended && (now - rx_t > 1500 || !console.connected())) stop = "console lost";
    if (watch && !stop && !heat_allows(use_learned)) stop = "doorway not clear", r.how = Ended::DOORWAY;
    if (!stop) stop = service_move(dir, &r.how);
    if ((vm = vm_volts()) >= 9.0f) vm_low_since = 0;
    else if (!vm_low_since) vm_low_since = now;
    else if (now - vm_low_since >= 20) stop = "12 V low", r.how = Ended::FAILED;  // held 20 ms: one noisy sample isn't
    feedLoopWDT();
    if (stop) break;

    float ma = max<int32_t>(0, ((int32_t)iprop_mv_avg(16) - (int32_t)base_mv) / 3);
    int moved = (enc_count() - c0) * sign;
    if (moved < -20) { stop = "moving the wrong way"; break; }
    float normal = use_learned ? normal_ma(dir, pos_x(), ctl.want) : 0;
    int margin = margin_ma[dir == 'b'] + (dir == 'b' && door_closed && pos_x() > door_closed - FRAME_NEAR ? FRAME_EXTRA_MA : 0);
    r.end = ctl.step(micros(), moved, ma, normal, margin);
    if (r.end == Leg::BLOCKED) say("  blocked at %d counts from open: %.0f mA; learned normal here %.0f, this move's baseline %+.0f\n", pos_x(),
                                   ctl.smooth_ma, normal, ctl.load.extra);
    ledcWrite(pin::DRV_EN, (uint32_t)(1023 * ctl.duty / 100));
    if (r.end != Leg::RUNNING) break;
    peak = max(peak, ma);
    now_ma = ctl.smooth_ma;
    if (t > 600) {  // not the start-up surge
      prof_add(dir, pos_x(), ctl.smooth_ma);
      move_top_ma = max(move_top_ma, now_ma);
      if (ctl.load.top > rise) {  // the closest this move came to "something in the way"
        rise = ctl.load.top;
        if (rise * 100 / margin > move_effort) move_effort = rise * 100 / margin, move_ma = now_ma, move_limit_ma = normal + ctl.load.extra + margin;
      }
    }
    if (t >= next_say) {
      say("  %4.1f s  moved %5d  speed %4.0f/%4.0f  duty %2.0f%%  %3.0f mA\n", t / 1000.0f, moved, ctl.speed, ctl.want,
          ctl.duty, ctl.smooth_ma);
      next_say += 500;
    }
    delay(1);
  }
  uint32_t took = millis() - t0;
  leg_dir = 0, now_ma = 0;
  ledcWrite(pin::DRV_EN, 0);  // brake
  int c1 = enc_count();
  delay(100);
  motor_off();
  esp_timer_stop(guard);
  delay(150);
  after_move = true;
  r.stopped = stop != nullptr;
  if (!stop) r.how = r.end == Leg::ARRIVED ? Ended::DONE : r.end == Leg::BLOCKED ? Ended::BLOCKED : Ended::FAILED;
  last_how = r.how;
  r.moved = (enc_count() - c0) * sign;
  say("%s: %s %d counts in %.1f s, %s%s; %+d after the stop, %.0f mA at the stop, peak %.0f mA\n", name,
      dir == 'a' ? "opened" : "closed", r.moved, took / 1000.0f, stop ? "STOPPED: " : "", stop ? stop : ctl.why,
      (enc_count() - c1) * sign, ctl.smooth_ma, peak);
  if (use_learned) say("  against the learned normal: baseline %+.0f mA, highest rise above it %.0f mA\n", ctl.load.extra, ctl.load.top);
  if (ctl.pushed_s > 0) say("%s: pushed while opening for %.1f s, up to %.0f mA above normal; %s\n", name, ctl.pushed_s, ctl.load.top,
                            r.end == Leg::BLOCKED ? "stopped" : "kept going");
  return r;
}

// Finds one end: run to it, back off, touch it again slowly. Backing off also proves the motor is connected: a
// loose wire looks like an end. True = found; *end_count is the encoder count there.
static Ended end_how = Ended::FAILED;  // why touch_end gave up
static bool touch_end(char dir, float speed, int *end_count) {
  char away = dir == 'a' ? 'b' : 'a';
  LegResult r = run_leg("to the end", dir, TRAVEL_MAX + 500, speed);
  end_how = r.how;
  if (!r.stopped && r.end == Leg::BLOCKED) {
    // Arriving at an end can show a short current peak (2026-12-19, open end, 1050 mA) that reads as an obstruction.
    // Push again, slowly: at an end nothing moves and no current flows; against anything else it does.
    delay(300);
    r = run_leg("end, or something in the way?", dir, 500, 250);
    if (!r.stopped && r.end == Leg::END && r.moved > END_NEAR) r.end = Leg::BLOCKED;
  }
  if (r.stopped || r.end != Leg::END) return false;
  int first = enc_count();
  r = run_leg("back off", away, 200, 300, 0, false, false);
  if (r.stopped) end_how = r.how;
  if (r.stopped || r.end != Leg::ARRIVED) {
    say("no movement away from the end: check the motor wire\n");
    return false;
  }
  r = run_leg("touch again", dir, 500, 250);
  if (r.stopped) end_how = r.how;
  if (r.stopped || r.end != Leg::END) return false;
  *end_count = enc_count();
  say("end found twice: counts %d and %d\n", first, *end_count);
  return abs(*end_count - first) <= END_NEAR;
}

static bool home_run(char dir, float speed) {
  if (dir == 'b' && !travel) { say("home b needs the travel: measure first\n"); return false; }
  homed = false;
  int end;
  if (!touch_end(dir, speed, &end)) return false;
  open_count = dir == 'a' ? end : end + travel;
  homed = true;
  return true;
}

static void measure_run() {
  if (!home_run('a', op_speed)) return;
  int end;
  bool ok = touch_end('b', op_speed, &end);
  int n = open_count - end;
  if (!ok || n < TRAVEL_MIN || n > TRAVEL_MAX) {
    homed = false;
    say("measure: failed (%d counts; expected %d to %d). The stored travel stays %d\n", ok ? n : 0, TRAVEL_MIN, TRAVEL_MAX, travel);
    return;
  }
  say("measure: travel %d counts (was %d), saved\n", n, travel);
  if (abs(n - travel) > END_NEAR) door_closed = 0, prefs.remove("closed");  // a different drive or door: find it again
  travel = n;
  prefs.putInt("travel", travel);  // flash write: the motor is asleep here
}

static int go_x = -1;  // a target in counts from open, in place of op_pct (the open position setting)
// react: what a console move does when something is in the way. The door logic decides for itself.
static Ended go_run(bool react = true) {
  if (!homed || !travel) { say("go: position unknown, home first\n"); return Ended::FAILED; }
  int x = pos_x(), to = constrain((door_closed ? door_closed : travel) * op_pct / 100, END_NEAR,
                                    door_closed ? door_closed : travel - END_NEAR);
  const bool shut = door_closed && op_pct == 100 && go_x < 0;
  if (go_x >= 0) to = go_x;
  constexpr int PRESS_FROM = 150;  // a full close stops short of the frame, then presses home slowly
  if (shut) to = door_closed - PRESS_FROM;
  if (!shut && abs(to - x) < 10) { say("go: already there\n"); return Ended::DONE; }
  char dir = to > x ? 'b' : 'a';
  LegResult r = {Leg::ARRIVED, false, 0, Ended::DONE};
  if (!shut || x < to) r = run_leg("go", dir, abs(to - x), op_speed, 0, true);
  if (shut && !r.stopped && r.end == Leg::ARRIVED && pos_x() >= door_closed - PRESS_FROM - END_NEAR) {
    dir = 'b';
    r = run_leg("press home", 'b', max(20, door_closed - pos_x() + 80), 200, press_ma, false, false);  // nearly shut
    if (!r.stopped && pos_x() >= door_closed - END_NEAR) {
      say("go: closed, %+d counts from where the frame was found%s\n", pos_x() - door_closed,
          r.end == Leg::ARRIVED ? ", but nothing stopped it there: find it again (closed)" : "");
      return Ended::DONE;
    }
  }
  if (r.end == Leg::END && pos_x() > END_NEAR && pos_x() < travel - END_NEAR) {
    homed = false;
    say("go: the motor cut out away from an end. Position unknown: check the motor wire, then home\n");
  } else if (react && r.how == Ended::DOORWAY && r.moved > 0 && pos_x() > END_NEAR + 10) {
    run_leg("open again", 'a', pos_x() - END_NEAR, 800, 0, true);
  } else if (react && r.end == Leg::BLOCKED && dir == 'b' && !r.stopped) {
    int back = min(800, pos_x() - END_NEAR);  // something in the way of a close: open a little, once, and stay
    say("go: something in the way\n");
    if (back > 10) run_leg("back off", 'a', back, 500);
  }
  return r.how;
}

static int32_t s_expected_travel = 0;  // setting: a check on what a calibration finds; 0 = none
// Finds the closed door: slowly, with a gentle limit, until the panel meets the frame or the arm runs out. Twice, and
// both must agree and be near the arm's end, or something else was in the way and nothing is saved.
static bool closed_run() {
  constexpr int GENTLE_MA = 480;  // on the way; press_ma for the touches
  if (!travel) { say("closed: measure the arm's travel first\n"); return false; }
  if (!homed && !home_run('a', 400)) { say("closed: no zero at the open end\n"); return false; }
  const int near = travel * 85 / 100;
  LegResult r;
  if (pos_x() < near) {
    r = run_leg("approach", 'b', near - pos_x(), 400, GENTLE_MA);
    if (r.stopped || r.end != Leg::ARRIVED) { say("closed: not found, something in the way\n"); return false; }
  }
  int at[2];
  for (int i = 0; i < 2; i++) {
    if (i) {
      r = run_leg("back off", 'a', 300, 300);
      if (r.stopped || r.end != Leg::ARRIVED) { say("closed: not saved, could not back off\n"); return false; }
    }
    r = run_leg("touch", 'b', travel - pos_x() + 500, 200, press_ma);
    if (r.stopped || (r.end != Leg::END && r.end != Leg::BLOCKED)) { say("closed: not saved\n"); return false; }
    at[i] = pos_x();
  }
  say("closed: touched at %d and %d, the second time %s\n", at[0], at[1],
      r.end == Leg::END ? "the arm ran out of travel" : "against something solid");
  if (abs(at[0] - at[1]) > END_NEAR || at[1] < near) { say("closed: not saved, the two disagree or it's too far from the end\n"); return false; }
  if (attended == false && s_expected_travel && abs(at[1] - s_expected_travel) > s_expected_travel / 50) {
    say("closed: not saved, %d is more than 2 %% off the expected travel of %d\n", at[1], (int)s_expected_travel);
    return false;
  }
  door_closed = at[1];
  prefs.putInt("closed", door_closed);
  prefs.putInt("press_ma", press_ma);
  say("closed: door closed at %d, saved\n", door_closed);
  return true;
}

// Learns the normal current: one full open and close at each speed, with nothing in the way. Any stop: nothing saved.
static bool learn_run() {
  if (!door_closed) { say("learn: find the closed door first\n"); return false; }
  if (!homed && !home_run('a', 400)) return false;
  const int shut = door_closed - 150;
  Learned keep = learned;
  for (int k = 0; k < 2; k++) {
    float v = k ? 800 : 400;
    LegResult r = {Leg::ARRIVED, false, 0, Ended::DONE};
    if (pos_x() > END_NEAR + 20) r = run_leg("learn: to open", 'a', pos_x() - END_NEAR, v);
    memset(prof, 0, sizeof prof);
    if (!r.stopped && r.end == Leg::ARRIVED) r = run_leg("learn: close", 'b', shut - pos_x(), v);
    if (!r.stopped && r.end == Leg::ARRIVED) r = run_leg("learn: open", 'a', pos_x() - END_NEAR, v);
    if (r.stopped || r.end != Leg::ARRIVED) {
      learned = keep;
      say("learn: stopped, nothing saved\n");
      return false;
    }
    learn_take(k);
  }
  learned.magic = LEARNED_MAGIC;
  prefs.putBytes("learned", &learned, sizeof learned);
  say("learn: saved\n");
  return true;
}

// ---------------------------------------------------------------- the door itself (door.h)
static DoorLogic door;
static bool door_ready() { return travel && door_closed && learned.magic == LEARNED_MAGIC; }
static constexpr float COUNTS_PER_INCH = 767.0f;
// The open position, as counts from the closed door like the ESP32 Add-on's open_counts (negative). Stored only once set: the
// default is as far as it goes.
static int32_t s_open_counts = 0;
static int32_t s_stall_allow = 0;  // The ESP32 Add-on's stall_allowance: kept and reported for the integration, not used here
static float s_presence = 1.0f, s_occupied = 0.6f;
static uint32_t s_muted = 0, s_view = 0;  // muted cells, bit c = cell c, and what the cells cover (presence2.h [5])
static constexpr uint32_t ALL_CELLS = (1u << ge2::kCells) - 1;
static int open_target() { return s_open_counts ? constrain(door_closed + (int)s_open_counts, END_NEAR, door_closed) : END_NEAR; }
static int open_counts() { return s_open_counts ? (int)s_open_counts : -door_closed; }
static bool door_is_open() { return homed && pos_x() <= open_target() + END_NEAR * 2; }
static bool door_is_closed() { return homed && door_closed && pos_x() >= door_closed - END_NEAR; }
static bool door_calibrating = false;

static void settings_load() {
  door.auto_open = prefs.getBool("auto", false);  // off until somebody turns it on
  door.auto_close = prefs.getBool("aclose", true);
  door.hold_s = prefs.getUInt("hold", 15);
  use_doorway = prefs.getBool("obst", true);
  s_open_counts = prefs.getInt("opento", 0);
  s_expected_travel = prefs.getInt("etravel", 0);
  s_stall_allow = prefs.getInt("stallal", 0);
  s_presence = constrain(prefs.getFloat("on2", 1.0f), 0.5f, 10.0f);
  s_occupied = constrain(prefs.getFloat("occ", 0.6f), 0.4f, ge2::kOccPeakMax);
  s_muted = prefs.getUInt("muted", 0);
  if (s_muted >= ALL_CELLS) s_muted = 0;
  s_view = prefs.getUInt("cellview", 0);
  if (s_view >= ge2::kViews) s_view = 0;
  dw.det.p.on_score = s_presence, dw.det.p.off_score = s_presence / 2;
  dw.det.p.occ_peak = s_occupied, dw.det.p.occ_peak_off = s_occupied * 0.75f;
  dw.det.p.muted = s_muted, dw.det.p.view = s_view;
  if (prefs.getBytesLength("arm_ref") == sizeof tilt.ref) prefs.getBytes("arm_ref", tilt.ref, sizeof tilt.ref);
}
// Settings take effect at once; they are written to flash only with the motor at rest: a flash write stalls the CPU
// (and the move's checks with it) for up to tens of ms, so one asked for during a move waits for its end (door_poll).
static bool settings_dirty = false;
static void settings_write() {
  settings_dirty = false;
  prefs.putBool("auto", door.auto_open), prefs.putBool("aclose", door.auto_close), prefs.putUInt("hold", door.hold_s);
  prefs.putBool("obst", use_doorway), prefs.putInt("opento", s_open_counts), prefs.putInt("etravel", s_expected_travel);
  prefs.putInt("stallal", s_stall_allow), prefs.putFloat("on2", s_presence), prefs.putFloat("occ", s_occupied);
  prefs.putUInt("muted", s_muted), prefs.putUInt("cellview", s_view);
}
static void settings_save() {
  if (dw_still) settings_write();
  else settings_dirty = true;
  dw.det.p.on_score = s_presence, dw.det.p.off_score = s_presence / 2;
  dw.det.p.occ_peak = s_occupied, dw.det.p.occ_peak_off = s_occupied * 0.75f;
  dw.det.p.muted = s_muted, dw.det.p.view = s_view;
}
// The ESP32 Add-on's rules and ranges (docs/API.md): every key is checked first, then all are applied, or none.
static bool settings_apply(const char *body, String &err) {
  JsonDocument doc;
  if (deserializeJson(doc, body) || !doc.is<JsonObject>()) { err = "body must be a JSON object"; return false; }
  bool a = door.auto_open, ac = door.auto_close, ob = use_doorway;
  float hold = door.hold_s, open = s_open_counts, et = s_expected_travel, st = s_stall_allow, pr = s_presence, oc = s_occupied, mu = s_muted, vi = s_view, unused;
  bool mutes = false;
  const float full = door_closed ? door_closed : 13424, inch = COUNTS_PER_INCH;
  for (JsonPair kv : doc.as<JsonObject>()) {
    const char *k = kv.key().c_str();
    JsonVariant v = kv.value();
    auto num = [&](float lo, float hi, float &out, float scale = 1) {
      if (!v.is<float>() && !v.is<int>()) { err = String(k) + " must be a number"; return false; }
      float f = v.as<float>();
      if (!(f >= lo && f <= hi)) { err = String(k) + " out of range " + String(lo, 2) + ".." + String(hi, 2); return false; }
      out = f * scale;
      return true;
    };
    auto flag = [&](bool &out) {
      if (!v.is<bool>()) { err = String(k) + " must be true or false"; return false; }
      out = v.as<bool>();
      return true;
    };
    bool ok;
    if (!strcmp(k, "auto_open")) ok = flag(a);
    else if (!strcmp(k, "auto_close")) ok = flag(ac);
    else if (!strcmp(k, "obstruction_detection")) ok = flag(ob);
    else if (!strcmp(k, "hold_s")) ok = num(3, 600, hold);
    else if (!strcmp(k, "open_percent")) ok = num(15, 100, open, -full / 100);
    else if (!strcmp(k, "open_inches")) ok = num(0.15f * full / inch, full / inch + 0.05f, open, -inch);
    else if (!strcmp(k, "open_counts")) ok = num(-full, -0.15f * full, open);
    else if (!strcmp(k, "expected_travel")) ok = num(0, 40000, et);
    else if (!strcmp(k, "expected_travel_inches")) ok = num(0, 40000 / inch, et, inch);
    else if (!strcmp(k, "stall_allowance")) ok = num(0, 200, st);
    else if (!strcmp(k, "stall_allowance_inches")) ok = num(0, 200 / inch, st, inch);
    else if (!strcmp(k, "presence_threshold")) ok = num(0.5f, 10, pr);
    else if (!strcmp(k, "occupied_threshold")) ok = num(0.4f, ge2::kOccPeakMax, oc);
    else if (!strcmp(k, "muted_cells")) {
      ok = mutes = num(0, ALL_CELLS, mu);
      if (ok && mu != floorf(mu)) err = "muted_cells must be a whole number", ok = false;
      if (ok && mu == ALL_CELLS) err = "muted_cells: at least one cell has to stay on", ok = false;
    }
    else if (!strcmp(k, "cell_view")) {
      ok = num(0, ge2::kViews - 1, vi);
      if (ok && vi != floorf(vi)) err = "cell_view must be a whole number", ok = false;
    }
    else if (!strcmp(k, "noise_c")) ok = num(0.2f, 2, unused);
    else { err = String("unknown setting ") + k; return false; }
    if (ok && et != 0 && et < 2000) { err = String(k) + ": 0 (no check) or at least 2000 counts"; ok = false; }
    if (!ok) return false;
  }
  if (vi != s_view && !mutes) mu = 0;  // the cells are other places now
  door.auto_open = a, door.auto_close = ac, use_doorway = ob, door.hold_s = lroundf(hold);
  s_open_counts = open <= -full + 40 ? 0 : lroundf(open);
  s_expected_travel = lroundf(et), s_stall_allow = lroundf(st), s_presence = pr, s_occupied = oc, s_muted = lroundf(mu), s_view = lroundf(vi);
  settings_save();
  say("setting: %s\n", body);
  if (!ob) say("setting: obstruction detection is OFF: only the motor current stops a close\n");
  return true;
}

static void door_show() {
  if (door.stowed) say("door: the arm %s\n", door.arm_up ? "is swung up and stowed: nothing moves" : "is down again: waiting for the button");
  say("door: %s, %s; auto-open %s; doorway %s%s%s%s%s\n", !door_ready() ? "not set up (measure, closed, learn)" : door_on ? "on" : "off",
      !homed ? "position unknown" : door_is_open() ? "open" : door_is_closed() ? "closed" : "partly open",
      door.auto_open ? "on" : "off", doorway().state, *door.fault ? "; FAULT: " : "", door.fault, door.hold ? "; held open" : "",
      door.waiting() ? "; a move is waiting" : "");
}
static void door_say() {
  if (*door.note && *door.fault) say("door: FAULT: %s; %s\n", door.fault, door.note);
  else if (*door.note) say("door: %s\n", door.note);
  door.note = "";
}

// ---------------------------------------------------------------- Home Assistant (api.h, docs/API.md)
// Answers what has come in. During a move (dir set), returns why it should stop, or null.
static const char *api_commands(char dir, Ended *how) {
  const char *stop = nullptr;
  const char *const UP = door.arm_up ? "the arm is swung up, off the panel" : "the arm was swung up: press the door's button first";
  for (api::Request *q; (q = api::next());) {
    const uint32_t t = millis();
    const DoorwaySnap d = doorway();
    const bool usable = door_on && door_ready();
    String err;
    bool ok = true;
    const char *why = nullptr;
    auto refuse = [&](const char *w) { ok = false, why = w; };
    switch (q->cmd) {
      case api::CMD_OPEN:
        if (!usable) { refuse("the door logic is off or not set up"); break; }
        if (door.arm_up) { refuse(UP); break; }
        op_wait = Op::NONE;
        door.open(t, homed || (dir && !door_calibrating), true);
        if (dir && (dir == 'b' || door_calibrating || attended)) stop = "open asked for", *how = Ended::REPLACED;
        break;
      case api::CMD_CLOSE:
        if (!usable) refuse("the door logic is off or not set up");
        else if (door.stowed) refuse(UP);
        else if (*door.fault) refuse("a fault is latched: clear it first");
        else if (!d.reading) refuse("Grid-EYE not reading");
        else if (dw.warming) refuse("Grid-EYE warming up after a cold start (90 s)");
        else if (door_calibrating) refuse("calibrating");
        else if (dir == 'b' || (!dir && door_is_closed())) { door.hold = false; why = "already closed or closing"; }
        else {
          door.close(t, homed || dir);
          if (!doorway_ok()) why = "waiting for the doorway to clear";
        }
        break;
      case api::CMD_STOP:
        if (dir) stop = "stop asked for", *how = Ended::USER;
        else if (door.waiting()) door.ended(Act::NONE, Ended::USER, t, homed);
        break;
      case api::CMD_AUTO:
        door.auto_open = q->arg;
        settings_save();
        break;
      case api::CMD_SETTINGS:
        ok = settings_apply(q->body, err);
        why = ok ? nullptr : err.c_str();
        break;
      case api::CMD_CLEAR_FAULT: door.clear_fault(); break;
      case api::CMD_CALIBRATE:
        if (!usable) refuse("the door logic is off or not set up");
        else if (door.stowed) refuse(UP);
        else if (*door.fault) refuse("a fault is latched: clear it first");
        else if (dir) refuse("door is moving");
        else if (!doorway().clear) refuse(doorway().state);
        else door.calibrate(t, true);
        break;
      case api::CMD_RELEARN:
        if (dir) refuse("door is moving");
        else dw_relearn = true;
        break;
      case api::CMD_MATTER_OPEN:
        if (!matter_qr[0]) refuse("the Thread radio hasn't answered yet");
        else h2_send("matter esp door pairing open");
        break;
      case api::CMD_UPDATE:  // from a web page: nothing moves until it is over (door_poll)
        if (!q->arg) ota_active = false;
        else if (dir || op_wait != Op::NONE) refuse("the door is moving");
        else if (ota_active) refuse("another update is coming in");
        else ota_active = true, motor_off(), led(16, 0, 16);
        break;
    }
    static const char *const names[] = {"open", "close", "stop", "auto", "settings", "clear_fault", "calibrate", "relearn", "matter_open", "update"};
    say("%s: %s%s%s%s\n", q->matter ? "matter" : "api", names[q->cmd], q->cmd == api::CMD_AUTO ? (q->arg ? " on" : " off") : q->cmd == api::CMD_UPDATE && !q->arg ? " over, not installed" : "", ok ? "" : " refused",
        why ? (String(": ") + why).c_str() : "");
    api::finish(q, ok, why);
  }
  return stop;
}
// ---------------------------------------------------------------- Matter (the H2, firmware/h2-door)
// The H2 runs Matter over Thread and shows this door as a Closure plus an occupancy sensor. It owns no door logic:
// this board sends it the door's state as a console line on every change and every 5 s, and it sends back
// "door cmd: open|close|stop|calibrate", which goes through the same queue and checks as the HTTP API.
static void matter_command(const char *what) {
  api::Cmd c;
  if (!strncmp(what, "open", 4)) c = api::CMD_OPEN;
  else if (!strncmp(what, "close", 5)) c = api::CMD_CLOSE;
  else if (!strncmp(what, "stop", 4)) c = api::CMD_STOP;
  else if (!strncmp(what, "calibrate", 9)) c = api::CMD_CALIBRATE;
  else { say("matter: unknown command \"%s\"\n", what); return; }
  if (!api::submit_matter(c)) say("matter: %s dropped, busy\n", what);
}
static void matter_sync(char dir) {
  if (h2_client || h2_bridge_until || !h2.baudRate()) return;  // flashing the H2, or its UART not up yet
  const DoorwaySnap d = doorway();
  const bool usable = door_on && door_ready();
  const char *pos = door.stowed || !homed ? "unknown" : door_is_closed() ? "closed" : door_is_open() ? "open" : "partial";
  // A close waiting for the doorway is "stopped": the door stands open, so "closing" would not be true.
  const char *mainst = *door.fault ? "error" : door.arm_up ? "disengaged" : door_calibrating ? "calibrating" : dir ? "moving" : "stopped";
  const char *err = !*door.fault ? "-" : strstr(door.fault, "in the way") || strstr(door.fault, "could not open") ? "blocked" : "internal";
  char acc[4] = "", *a = acc;
  if (usable && !door.arm_up) *a++ = 'o';
  if (usable && !door.stowed && !*door.fault && d.reading && !dw.warming && !door_calibrating) *a++ = 'c';
  if (usable && !door.stowed && !*door.fault && !dir) *a++ = 'k';
  *a = 0;
  char ln[120];
  snprintf(ln, sizeof ln, "matter esp door set pos=%s main=%s dir=%s dog=%d acc=%s err=%s", pos, mainst,
           dir == 'a' ? "open" : dir == 'b' ? "close" : "-", !d.clear, *acc ? acc : "-", err);
  static char last[120] = "";
  static uint32_t sent = 0, asked = 0;
  if (!matter_qr[0] && millis() - asked > 30000) {  // the pairing code: the H2 says it at start; ask if we missed it
    asked = millis();
    h2_send("matter esp door pairing");
  }
  if (!strcmp(ln, last) && millis() - sent < 5000 && door_seen) return;
  strlcpy(last, ln, sizeof last), sent = millis();
  h2.print(ln);
  h2.print("\n");
}
static void api_publish(char dir) {
  static uint32_t last = 0, seen_p = 0, seen_o = 0;
  static bool ever_p = false, ever_o = false;
  const uint32_t t = millis();
  if (t - last < 100 && !api::anyFinished()) return;
  last = t;
  const DoorwaySnap d = doorway();
  const bool occupied = !d.clear;
  if (d.present) seen_p = t, ever_p = true;
  if (occupied) seen_o = t, ever_o = true;
  api::Snapshot s;
  const bool wide = homed && pos_x() < door_closed * 85 / 100;  // at rest partway: only "open" if there's a real gap
  const char *st = dir == 'a' ? "opening" : dir == 'b' ? "closing" : door_is_closed() ? "closed" : door_is_open() || wide ? "open" : "unknown";
  if (door.stowed) st = "unknown";  // the panel is loose from the arm: where it is, nobody knows
  s.engaged = !door.stowed, s.can_stow = tilt.has_ref() && tilt_ok;
  strlcpy(s.state, st, sizeof s.state);
  strlcpy(s.detail, door.stowed ? (dir ? "stowing" : door.arm_up ? "stowed" : "press-button") : door_calibrating ? "calibrating" : dir ? st : !homed ? "position-unknown" : door_is_closed() ? "closed"
                    : door_is_open() ? "open" : "partly-open", sizeof s.detail);
  strlcpy(s.position, homed ? "known" : "unknown", sizeof s.position);
  strlcpy(s.fault, door.fault, sizeof s.fault);
  s.presence = d.present, s.occupied = occupied, s.grideye_ok = d.reading;
  s.presence_age_ms = ever_p ? (int32_t)(t - seen_p) : -1, s.occupied_age_ms = ever_o ? (int32_t)(t - seen_o) : -1;
  s.auto_mode = door.auto_open, s.auto_close = door.auto_close, s.obst = use_doorway, s.hold_s = door.hold_s;
  s.hold = door.hold, s.close_pending = door.waiting_to_close() && dir != 'b';
  s.open_counts = open_counts();
  s.open_inches = roundf(-open_counts() * 10 / COUNTS_PER_INCH) / 10;
  s.open_percent = door_closed ? roundf(-open_counts() * 1000.0f / door_closed) / 10 : 0;
  s.expected_travel = s_expected_travel, s.expected_travel_inches = roundf(s_expected_travel * 100 / COUNTS_PER_INCH) / 100;
  s.stall_allowance = s_stall_allow;
  s.travel = door_closed, s.travel_inches = door_closed ? roundf(door_closed * 100 / COUNTS_PER_INCH) / 100 : -1;
  s.motor_current = now_ma, s.last_move_peak = move_top_ma;
  s.last_move_effort = move_effort, s.effort_current = move_ma, s.effort_limit = move_limit_ma;
  s.profile_stored = learned.magic == LEARNED_MAGIC;
  s.presence_th = s_presence, s.occupied_th = s_occupied, s.muted_cells = s_muted, s.cell_view = s_view, s.cells = d.cells;
  s.p = homed ? pos_x() - door_closed : 0;  // as the ESP32 Add-on: about 0 closed, negative towards open
  s.uptime_s = t / 1000, s.ms = t ? t : 1;
  strlcpy(s.matter_qr, matter_qr, sizeof s.matter_qr), strlcpy(s.matter_manual, matter_manual, sizeof s.matter_manual);
  s.matter_window = matter_window, s.matter_fabrics = matter_fabrics;
  api::publish(s);
  api::release();
  matter_sync(dir);
}
static void raw_show() {
  static uint32_t was = 0;
  if (!ge_raw || was == raw_seq) return;
  was = raw_seq;
  char b[250];
  int n = snprintf(b, sizeof b, "F %lu %d", (unsigned long)millis(), homed ? pos_x() : -1);
  for (int i = 0; i < 64 && n < (int)sizeof b - 5; i++) n += snprintf(b + n, sizeof b - n, " %d", raw_px[i]);
  say("%s\n", b);
}
static uint32_t cap_boot = 0, cap_n = 0;  // captures are numbered <boot> * 1000 + n, so two never share a number
static uint32_t cap_evt = 0, cap_t0 = 0, cap_quiet = 0, cap_next = 0, cap_sent = 0, cap_lost = 0;
static bool cap_on = false;
static void capture_start(const char *why) {
  if (cap_on) return;  // a capture already running carries on through this
  cap_on = true, cap_t0 = millis(), cap_quiet = 0, cap_sent = cap_lost = 0;
  cap_evt = cap_boot * 1000 + (++cap_n % 1000);
  const uint32_t n = rec_total;
  cap_next = n > (uint32_t)REC_PRE ? n - REC_PRE : 0;
  say("capture e=%lu started (%s)\n", (unsigned long)cap_evt, why);
}
// Called often: starts a capture when needed, ships some frames, and ends it once all is quiet.
static void capture_poll(char dir) {
  rec_ph = dir == 'a' ? 'o' : dir == 'b' ? 'c' : !homed ? '?' : door_is_closed() ? 'C' : 'O';
  rec_p = homed ? constrain(pos_x() - door_closed, -32000, 32000) : 0;
  dw_known = homed, dw_closed = door_is_closed();  // during moves too (door_poll waits for the move to end)
  dw_open_frac = homed && door_closed && open_counts() < 0 ? constrain((door_closed - pos_x()) / (float)-open_counts(), 0.0f, 1.0f) : -1.0f;
  const DoorwaySnap d = doorway();
  static bool was_clear = true;
  if (dir) capture_start(dir == 'a' ? "opening" : "closing");
  else if (!d.clear && was_clear && d.reading && rec_ph == 'C') capture_start(d.present ? "presence" : "doorway not clear");
  was_clear = d.clear || !d.reading;
  if (!cap_on || !logq || !SYSLOG_HOST[0]) { cap_on = false; return; }
  const uint32_t now = millis();
  const bool quiet = !dir && rec_ph == 'C' && d.clear && !d.present;
  cap_quiet = !quiet ? 0 : cap_quiet ? cap_quiet : now;
  static const char *B64 = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
  for (int n = 0; n < 4 && cap_next < rec_total && uxQueueSpacesAvailable(logq) > 16; n++, cap_next++) {
    if (rec_total - cap_next > (uint32_t)REC_N - 2) {  // fell behind: those frames are overwritten
      const uint32_t to = rec_total - (REC_N - 2);
      cap_lost += to - cap_next, cap_next = to;
    }
    RecFrame f;
    portENTER_CRITICAL(&rec_mux);
    f = rec[cap_next % REC_N];
    portEXIT_CRITICAL(&rec_mux);
    LogLine l;
    int len = snprintf(l.s, sizeof l.s, "frame e=%lu t=%ld ph=%c p=%d o=%u ", (unsigned long)cap_evt, (long)(f.ms - cap_t0),
                       f.ph, f.p, f.occ);
    for (int k = 0; k < 64; k += 3) {
      const uint32_t v = (uint32_t)f.px[k] << 16 | (k + 1 < 64 ? (uint32_t)f.px[k + 1] << 8 : 0) | (k + 2 < 64 ? f.px[k + 2] : 0);
      l.s[len++] = B64[(v >> 18) & 63], l.s[len++] = B64[(v >> 12) & 63];
      l.s[len++] = k + 1 < 64 ? B64[(v >> 6) & 63] : '=', l.s[len++] = k + 2 < 64 ? B64[v & 63] : '=';
    }
    l.s[len] = 0;
    if (xQueueSend(logq, &l, 0) != pdTRUE) break;
    cap_sent++;
  }
  const bool done = (cap_quiet && now - cap_quiet >= 3000) || now - cap_t0 > CAP_MAX_MS;
  if (done && cap_next >= rec_total) {
    say("capture e=%lu done: %lu frames sent, %lu lost%s\n", (unsigned long)cap_evt, (unsigned long)cap_sent,
        (unsigned long)cap_lost, now - cap_t0 > CAP_MAX_MS ? " (20 min limit)" : "");
    cap_on = false;
  }
}
static const char *service_move(char dir, Ended *how) {
  raw_show();
  capture_poll(dir);
  presence_poll();
  led_refresh();
  if (!h2_client) h2_read_lines();  // Matter commands arrive from the H2 during a move too
  const char *stop = api_commands(dir, how);
  if (!stop && dir == 'b' && !attended && !door_calibrating && homed && door.auto_open && doorway().present &&
      !only_current_stops())
    stop = "a dog wants out", *how = Ended::DOORWAY;
  if (!attended && tilt.up != door.arm_up) {
    door.arm(millis(), tilt.up);
    stop = tilt.up ? "the arm was swung up" : "the arm came down", *how = Ended::REPLACED;
  }
  api_publish(dir);
  return stop;
}
static void api_poll() {
  api_commands(0, nullptr);
  door_say();
  raw_show();
  capture_poll(0);
  static uint32_t beat = 0;
  if (millis() - beat >= 30000) {  // the log's sign of life (an alert watches for its absence)
    beat = millis();
    const DoorwaySnap d = doorway();
    say("hb door=%s x=%d doorway=%s presence=%d auto=%d hold=%d fault=%s arm=%s up=%lu rssi=%d heap=%u\n",
        door.stowed ? "stowed" : !homed ? "unknown" : door_is_open() ? "open" : door_is_closed() ? "closed" : "partly-open",
        homed ? pos_x() : -1, d.state, d.present, door.auto_open, door.hold, *door.fault ? door.fault : "none", tilt.up ? "up" : "down",
        millis() / 1000, WiFi.RSSI(), ESP.getFreeHeap());
  }
  api_publish(0);
}

static uint32_t rtc_hold_bits() { return (door.hold ? 1u : 0u) | (door.stowed ? 2u : 0u); }
static void door_poll() {
  static bool begun = false;
  static bool told = false;
  if (dw.restore_checked && !told) {
    told = true;
    say("doorway: first frame against the kept background: mean %+.2f C, warmest %+.2f C at row %d col %d, %d pixels above +0.5 C; "
        "whole view shifted %+.2f C, taken out\n",
        dw.restore_mean, dw.restore_max, dw.restore_max_i / 8, dw.restore_max_i % 8, dw.restore_warm, dw.restore_shift);
  }
  dw_known = homed;
  dw_closed = door_is_closed();
  dw_still = true;
  if (settings_dirty) settings_write();  // asked for during a move
  static uint32_t kept = 0;
  if (rtc.pos_ok != homed || rtc.x != pos_x() || rtc.hold != rtc_hold_bits() || strcmp(rtc.fault, door.fault) || dw_bg_fresh ||
      millis() - kept > 60000) {  // at rest: keep it over a restart
    kept = millis();
    if (dw_bg_fresh) {
      memcpy(rtc.bg, dw_bg, sizeof dw_bg), memcpy(rtc.var, dw_var, sizeof dw_var), rtc.bg_ok = 1;
      dw_bg_fresh = false;
    }
    rtc.hold = rtc_hold_bits(), strlcpy(rtc.fault, door.fault, sizeof rtc.fault);
    rtc.pos_ok = homed, rtc.x = pos_x(), rtc.magic = RTC_MAGIC, rtc.sum = rtc_sum();
  }
  if (!door_on || !door_ready() || ota_active || op_wait != Op::NONE) { door_light = L_NONE; return; }
  if (!begun) begun = true, door.begin(millis(), homed);
  door.arm(millis(), tilt.up);
  DoorIn in;
  in.now = millis(), in.known = homed, in.open = door_is_open(), in.clear = doorway_ok(), in.present = doorway().present;
  Act a = door.next(in);
  door_light = *door.fault ? L_FAULT : door.arm_up ? L_STOWED : door.stowed ? L_PRESS : door.waiting_to_close() ? L_WAITING : L_NONE;
  door_say();
  if (a == Act::NONE) return;
  static const char *const doing[] = {"", "finding the open end", "opening", "closing", "calibrating", "retracting the arm"};
  say("door: %s\n", doing[(int)a]);
  attended = false;
  if (!*door.fault) door_light = L_MOVING;
  move_top_ma = move_effort = -1;
  const int from = enc_count();
  Ended e;
  last_how = end_how = Ended::FAILED;
  if (a == Act::HOME) {
    e = home_run('a', 400) ? Ended::DONE : last_how == Ended::DONE ? Ended::FAILED : last_how;
  } else if (a == Act::STOW) {
    // Hands are near and the arm carries nothing (about 250 mA): stop at the slightest resistance.
    soft_limit = STOW_MA;
    if (!homed) e = home_run('a', 400) ? Ended::DONE : last_how == Ended::DONE ? Ended::FAILED : last_how;
    else e = pos_x() <= END_NEAR + 20 ? Ended::DONE : run_leg("retract", 'a', pos_x() - END_NEAR, 400).how;
    soft_limit = 0;
  } else if (a == Act::CALIBRATE) {
    door_calibrating = true, homed = false;
    e = closed_run() && learn_run() ? Ended::DONE : last_how == Ended::DONE ? Ended::FAILED : last_how;
    door_calibrating = false;
  } else {
    op_pct = a == Act::CLOSE ? 100 : 0, op_speed = 800;
    go_x = a == Act::CLOSE ? -1 : min(open_target(), pos_x());  // opening never moves towards closed
    e = go_run(false);
    go_x = -1;
  }
  attended = true;
  door.ended(a, e, millis(), homed, abs(enc_count() - from) > END_NEAR);
  door_say();
  door_show();
}

static void op_run() {
  Op op = op_wait;
  op_wait = Op::NONE;
  if (op == Op::HOME) home_run(op_dir, op_speed);
  else if (op == Op::MEASURE) measure_run();
  else if (op == Op::GO) go_run();
  else if (op == Op::CLOSED) closed_run();
  else if (op == Op::LEARN) learn_run();
  pos_show();
  say("move done\n");
}
static void op_ready(Op op, const char *what) {
  op_wait = op, op_until = millis() + 300000;
  say("ready: %s at %.0f counts/s. Press and release the door button (or \"start\") to start; press to stop\n", what, op_speed);
}

// Door button edges (30 ms debounce), and the live views: encoder on change, Grid-EYE once a second.
static void inputs_poll() {
  static int btn = HIGH, last_enc = 0;
  static uint32_t btn_same = 0, btn_down = 0, enc_t = 0, ge_t = 0;
  static bool stopper = false;  // this press stopped a move: its release asks for nothing
  uint32_t t = millis();
  int b = digitalRead(pin::BTN);
  if (after_move) {
    after_move = false;
    btn = b, btn_same = t, stopper = b == LOW, btn_down = t;
  }
  if (b == btn) {
    btn_same = t;
  } else if (t - btn_same >= 30) {
    btn = b, btn_same = t;
    if (b == LOW) {
      btn_down = t;
      say("button: pressed\n");
    } else {
      say("button: released after %lu ms\n", (unsigned long)(t - btn_down));
      if (t - btn_down >= prov::HOLD_CLAIM_MS) {  // the setup holds: 5 s claim again, 15 s factory reset
        stopper = false;
        prov::held(t - btn_down, false);  // a press stops any move, so the door is still
        return;
      }
      if (stopper) {
        stopper = false;
      } else if (op_wait != Op::NONE) {
        op_run();
        return;
      } else if (door_on && door_ready() && t - btn_down < 3000) {
        say("door: button\n");
        door.press(t, homed, door_is_open());
        door_say();
      }
    }
  }
  if (btn == LOW && t - btn_down >= prov::HOLD_CLAIM_MS) {  // the hold's light: cyan from 5 s, red from 15 s
    if (t - btn_down >= prov::HOLD_RESET_MS) led(16, 0, 0);
    else led(0, 10, 10);
  }
  if (op_wait != Op::NONE && ((int32_t)(t - op_until) >= 0 || !console.connected())) {
    op_wait = Op::NONE;
    say("move done: cancelled, no button press in time or the console went away\n");
  }
  if (enc_mon && t - enc_t >= 200) {
    enc_t = t;
    int c = enc_count();
    if (c != last_enc) {
      say("enc: count %d (%+d)\n", c, c - last_enc);
      last_enc = c;
    }
  }
  if (ge_mon && t - ge_t >= 1000) {
    ge_t = t;
    ge_show(false);
  }
}

// ---------------------------------------------------------------- console
static void status() {
  say("fw %s (built %s %s)  up %lus  chip %s rev %d  heap %u  psram %u (free %u)\n", *FW_VERSION ? FW_VERSION : "dev", __DATE__, __TIME__, millis() / 1000,
      ESP.getChipModel(), ESP.getChipRevision(), ESP.getFreeHeap(), ESP.getPsramSize(), ESP.getFreePsram());
  if (WiFi.status() == WL_CONNECTED)
    say("wifi %s  ip %s  rssi %d dBm  ch %d  bssid %s\n", WiFi.SSID().c_str(), WiFi.localIP().toString().c_str(),
        WiFi.RSSI(), WiFi.channel(), WiFi.BSSIDstr().c_str());
  else
    say("wifi not connected (status %d)\n", (int)WiFi.status());
  say("button %s  motor current %.3f A (IPROPI %u mV, 3.0 V/A)\n", digitalRead(pin::BTN) ? "released" : "PRESSED",
      analogReadMilliVolts(pin::IPROPI_ADC) / 3000.0f, analogReadMilliVolts(pin::IPROPI_ADC));
  say("vm %.2f V  nFAULT %s  nSLEEP/EN/PH %d/%d/%d (held low)\n", vm_volts(),
      digitalRead(pin::DRV_NFAULT) ? "high (ok)" : "LOW (fault)", digitalRead(pin::DRV_NSLEEP),
      digitalRead(pin::DRV_EN), digitalRead(pin::DRV_PH));
}

struct InCommand {
  InCommand() { in_command = true; }
  ~InCommand() { in_command = false; }
};
// What the last Rust test image (../control-rs) found: text at the start of the unused spiffs partition.
static void rust_log() {
  const esp_partition_t *p = esp_partition_find_first(ESP_PARTITION_TYPE_DATA, ESP_PARTITION_SUBTYPE_DATA_SPIFFS, nullptr);
  char l[201];
  size_t n = 0;
  uint8_t c = 0xff;
  for (size_t i = 0; p && i < 8192 && esp_partition_read(p, i, &c, 1) == ESP_OK && c != 0xff; i++) {
    if (c != '\n' && n < sizeof l - 1) l[n++] = c;
    if (c == '\n') l[n] = 0, say("rust: %s\n", l), n = 0;
  }
  say("rust: end (last restart: reason %d, chip %d)\n", (int)esp_reset_reason(), (int)esp_rom_get_reset_reason(0));
}
static void command(String line) {
  line.trim();
  if (line.isEmpty()) return;
  InCommand quiet;
  if (line == "?" || line == "help") {
    say("commands: status, i2c scan, acc, ge | ge mon on|off, enc | enc zero | enc mon on|off, led <r> <g> <b> (0-64) | led auto\n");
    say("  h2 pins | h2 begin | h2 probe | h2 reset | h2 boot | h2 bridge on|off | h2 log [n] | h2 mon on|off | h2 send <line>\n");
    say("  motor arm | motor pulse <a|b> <ms> [limit mA] (resistor load only) | motor jog <a|b> <duty %%> <ms> [max counts] [limit mA] (drive disengaged) \n");
    say("  door | door on|off | door open|close | door auto on|off | door clear | doorway | arm | arm ref | arm ref clear | ge raw on|off\n");
    say("  pos | home <a|b> [speed] | measure [speed] | go <%% closed> [speed] | closed [mA] | learn | margin [open close] | start | cancel | limit [mA] | prof | prof clear (door button starts and stops moves), reboot\n");
  } else if (line == "i2c scan") {
    i2c_scan();
  } else if (line == "acc") {
    acc_read();
  } else if (line == "ge") {
    ge_show(true);
  } else if (line == "doorway") {
    doorway_show();
  } else if (line == "door") {
    door_show();
  } else if (line == "door on" || line == "door off") {
    door_on = line == "door on";
    prefs.putBool("door_on", door_on);
    door_show();
  } else if (line == "door open" || line == "door close") {
    if (!door_on || !door_ready()) door_show();
    else if (line == "door open") door.open(millis(), homed, false);
    else door.close(millis(), homed);
    door_say();
  } else if (line == "door auto on" || line == "door auto off") {
    door.auto_open = line == "door auto on";
    settings_save();
    door_show();
  } else if (line == "door clear") {
    door.clear_fault();
    door_show();
  } else if (line == "ge raw on" || line == "ge raw off") {
    ge_raw = line == "ge raw on";
    say("ge raw %s\n", ge_raw ? "on: every frame, as F <ms> <counts from open> <64 pixels, C x4>" : "off");
  } else if (line == "arm" || line == "arm ref" || line == "arm ref clear") {
    if (line != "arm") {
      for (int i = 0; i < 3; i++) tilt.ref[i] = line == "arm ref" ? roundf(tilt.g[i]) : 0;
      prefs.putBytes("arm_ref", tilt.ref, sizeof tilt.ref);
    }
    say("arm: %s, %.0f degrees from the reference (%.0f %.0f %.0f mg); now %.0f %.0f %.0f mg%s\n",
        !tilt.has_ref() ? "no reference: set it with the arm on the panel (arm ref)" : tilt.up ? "swung up" : "on the panel", tilt.angle,
        tilt.ref[0], tilt.ref[1], tilt.ref[2], tilt.g[0], tilt.g[1], tilt.g[2], tilt_ok ? "" : "; ACCELEROMETER NOT ANSWERING");
  } else if (line == "ge mon on" || line == "ge mon off") {
    ge_mon = line == "ge mon on";
    say("ge mon %s\n", ge_mon ? "on: one summary line a second" : "off");
  } else if (line == "enc") {
    enc_show();
  } else if (line == "enc zero") {
    if (enc_unit) pcnt_unit_clear_count(enc_unit);
    homed = false;
    enc_show();
  } else if (line == "enc mon on" || line == "enc mon off") {
    enc_mon = line == "enc mon on";
    say("enc mon %s\n", enc_mon ? "on: the count is shown when it changes" : "off");
  } else if (line == "h2 pins") {
    // Levels as the C5 sees them. H2 TX idles high when the H2 is powered and running its ROM or firmware.
    say("usb pad: %s now (was %s at boot)\n", usb_serial_jtag_ll_phy_is_pad_enabled() ? "ON" : "off",
        usb_pad_was_on ? "on" : "off");
    say("pin owners: GPIO13 %s, GPIO14 %s; h2 uart baud %lu, available %d\n",
        perimanGetTypeName(perimanGetPinBusType(13)), perimanGetTypeName(perimanGetPinBusType(14)),
        (unsigned long)h2.baudRate(), h2.available());
    say("H2 EN (GPIO3) %d, H2 GPIO9 (GPIO2) %d, H2 TX -> C5 GPIO13 %d\n", digitalRead(pin::H2_EN),
        digitalRead(pin::H2_BOOT), gpio_get_level(GPIO_NUM_13));
  } else if (line == "h2 begin") {
    h2.end();
    h2_uart();
    say("h2 uart: baud %lu, GPIO13 %s, GPIO14 %s\n", (unsigned long)h2.baudRate(),
        perimanGetTypeName(perimanGetPinBusType(13)), perimanGetTypeName(perimanGetPinBusType(14)));
  } else if (line == "h2 probe") {
    // GPIO-level look at the H2's TX line with a pull-down: high = the H2 is driving it.
    h2.end();
    pinMode(13, INPUT_PULLDOWN);
    delay(5);
    int running = digitalRead(13);
    h2_pull_low(pin::H2_EN);
    delay(30);
    int in_reset = digitalRead(13);
    pinMode(pin::H2_EN, INPUT);
    uint32_t t0 = micros(), edges = 0, first_edge_us = 0;
    int last = digitalRead(13), highs = 0, samples = 0;
    while (micros() - t0 < 300000) {
      int v = digitalRead(13);
      samples++;
      highs += v;
      if (v != last) {
        if (!edges) first_edge_us = micros() - t0;
        edges++;
        last = v;
      }
    }
    say("H2 TX with pull-down: running %d, in reset %d; after release: %lu edges (first at %lu us), high %d%% of "
        "%d samples, now %d\n", running, in_reset, (unsigned long)edges, (unsigned long)first_edge_us,
        samples ? highs * 100 / samples : 0, samples, digitalRead(13));
    h2_uart();
  } else if (line == "h2 reset" || line == "h2 boot") {
    bool dl = line == "h2 boot";
    say("h2: %s\n", dl ? "reset into download mode (GPIO9 low)" : "reset");
    h2_reset(dl);
    h2_capture(1500);
  } else if (line == "h2 bridge on") {
    h2_uart();
    if (!h2_bridge_until) h2_server.begin();
    h2_bridge_until = millis() + 10 * 60 * 1000UL;
    say("h2 bridge on, port 3334, for 10 minutes (connecting puts the H2 in download mode)\n");
  } else if (line == "h2 mon on" || line == "h2 mon off") {
    h2_mon = line == "h2 mon on";
    say("h2 mon %s\n", h2_mon ? "on: H2 log lines are shown as they arrive" : "off");
  } else if (line.startsWith("h2 log")) {
    int want = line.length() > 6 ? line.substring(7).toInt() : 30;
    uint32_t have = h2_ring_count < (uint32_t)H2_LINES ? h2_ring_count : H2_LINES;
    uint32_t k = constrain(want, 1, (int)have);
    for (uint32_t i = h2_ring_count - k; i < h2_ring_count; i++) say("h2| %s\n", h2_ring[i % H2_LINES]);
    say("[h2 log: %lu of %lu lines; lamp %s, level %d, %d K; door %s %s%s]\n", (unsigned long)k, (unsigned long)h2_ring_count,
        lamp_on ? "on" : "off", lamp_level, lamp_kelvin, door_seen ? door_pos : "-", door_main, door_dog ? " dog" : "");
  } else if (line.startsWith("h2 send ")) {
    // one line to the H2's console (the Matter example's shell: "matter esp ot_cli state" etc.)
    if (h2_client) {
      say("h2 send: the bridge is in use\n");
    } else {
      h2_uart();
      h2.print(line.substring(8));
      h2.print("\n");
      say("h2 send: sent %u bytes (replies: h2 log / h2 mon on)\n", line.length() - 8);
    }
  } else if (line == "h2 bridge off") {
    h2_bridge_until = millis();
    h2_poll();
  } else if (line.startsWith("led")) {
    int r, g, b;
    if (line == "led auto") {
      led_manual = false;
      lamp_apply();
      say("led: status colours\n");
    } else if (sscanf(line.c_str(), "led %d %d %d", &r, &g, &b) == 3) {
      led_manual = true;
      led_rgb[0] = constrain(r, 0, 64), led_rgb[1] = constrain(g, 0, 64), led_rgb[2] = constrain(b, 0, 64);
      led_out();
      say("led %d %d %d\n", led_rgb[0], led_rgb[1], led_rgb[2]);
    } else {
      say("led <r> <g> <b> (0-64), or led auto\n");
    }
  } else if (line == "motor arm") {
    motor_armed_until = millis() + 30000;
    say("motor: armed for one move within 30 s. pulse: only a resistor on J6! jog: drive disengaged from the panel\n");
  } else if (line == "prof") {
    prof_show();
  } else if (line == "prof clear") {
    memset(prof, 0, sizeof prof);
    say("prof: cleared\n");
  } else if (line.startsWith("limit")) {
    int v = 0;
    if (sscanf(line.c_str(), "limit %d", &v) == 1) {
      limit_ma = constrain(v, LIMIT_MIN, LIMIT_MAX);
      prefs.putInt("limit_ma", limit_ma);
    }
    say("limit: %d mA smoothed (%d to %d)\n", limit_ma, LIMIT_MIN, LIMIT_MAX);
  } else if (line == "pos") {
    pos_show();
  } else if (line == "learn") {
    op_speed = 800;
    op_ready(Op::LEARN, "learn the normal current, two full closes and opens, up to");
  } else if (line.startsWith("margin")) {
    int o = 0, c = 0;
    if (sscanf(line.c_str(), "margin %d %d", &o, &c) == 2) {
      margin_ma[0] = constrain(o, 50, 400), margin_ma[1] = constrain(c, 50, 400);
      prefs.putInt("margin_a", margin_ma[0]), prefs.putInt("margin_b", margin_ma[1]);
    }
    say("allowed rise above the move's baseline: opening %d mA, closing %d mA; %s\n", margin_ma[0], margin_ma[1],
        learned.magic == LEARNED_MAGIC ? "normal is learned" : "normal is NOT learned, only the fixed limit applies");
  } else if (line.startsWith("closed")) {
    int v = 0;
    if (sscanf(line.c_str(), "closed %d", &v) == 1) press_ma = constrain(v, LIMIT_MIN, 800);
    op_speed = 200;
    op_ready(Op::CLOSED, (String("find the closed door, pressing up to ") + press_ma + " mA,").c_str());
  } else if (line.startsWith("setup hold ")) {  // as if the door's button was let go after this many ms (bench/tests)
    long ms = line.substring(11).toInt();
    if (ms <= 0) say("setup hold: give the hold in ms (5000 = claim again for 2 min, 15000 = factory reset)\n");
    else prov::held((uint32_t)ms, false);
  } else if (line == "start") {  // in place of the button, only with someone watching the door
    if (op_wait == Op::NONE) say("start: nothing is ready\nmove done\n");
    else if (!digitalRead(pin::BTN)) say("start: the button is held\nmove done\n");
    else op_run();
  } else if (line == "cancel") {
    op_wait = Op::NONE;
    say("move done: cancelled\n");
  } else if (line.startsWith("home") || line.startsWith("measure") || line.startsWith("go ")) {
    int speed = 0;
    char d = 0;
    if (line.startsWith("go ") && sscanf(line.c_str(), "go %d %d", &op_pct, &speed) >= 1 && op_pct >= 0 && op_pct <= 100) {
      op_speed = constrain(speed ? speed : 800, 250, 1200);
      op_ready(Op::GO, (String("go to ") + op_pct + " % closed").c_str());
    } else if (sscanf(line.c_str(), "home %c %d", &d, &speed) >= 1 && (d == 'a' || d == 'b')) {
      op_dir = d, op_speed = constrain(speed ? speed : 500, 250, 800);
      op_ready(Op::HOME, d == 'a' ? "home at the open end" : "home at the extended end");
    } else if (line.startsWith("measure")) {
      sscanf(line.c_str(), "measure %d", &speed);
      op_speed = constrain(speed ? speed : 500, 250, 800);
      op_ready(Op::MEASURE, "measure both ends");
    } else {
      say("home <a|b> [speed], measure [speed], go <0-100 %% closed> [speed 250-1200]\n");
    }
  } else if (line.startsWith("motor jog")) {
    char d = 0;
    int duty = 0, ms = 0, counts = 400, limit = 500;
    if (sscanf(line.c_str(), "motor jog %c %d %d %d %d", &d, &duty, &ms, &counts, &limit) < 3 ||
        (d != 'a' && d != 'b') || duty < 1 || ms < 1) {
      say("motor jog <a|b> <duty 1-60 %%> <ms 1-1000> [max counts, default 400, max 1500] [limit mA, default 500, max 800]\n");
    } else {
      motor_jog(d, min(duty, 60), min(ms, 1000), constrain(counts, 10, 1500), constrain(limit, 50, 800));
    }
  } else if (line.startsWith("motor pulse")) {
    char d = 0;
    int ms = 0, limit = 50;
    if (sscanf(line.c_str(), "motor pulse %c %d %d", &d, &ms, &limit) < 2 || (d != 'a' && d != 'b') || ms < 1) {
      say("motor pulse <a|b> <ms 1-1000> [limit mA, default 50, max 300]\n");
    } else {
      motor_pulse(d, min(ms, 1000), constrain(limit, 5, 300));
    }
  } else if (line == "status") {
    status();
  } else if (line == "wifi drop") {  // for tests: a disconnect that Arduino never retries (reason 8)
    say("wifi: leaving the network\n");
    delay(100);
    WiFi.disconnect();
  } else if (line == "rust log") {
    rust_log();
  } else if (line == "reboot") {
    say("rebooting\n");
    delay(100);
    ESP.restart();
  } else {
    say("unknown: %s (? for commands)\n", line.c_str());
  }
}

// An update comes in, over either way: nothing moves until it is over.
static void ota_start() {
  ota_active = true;
  motor_off();
  disableLoopWDT();  // the update runs inside one pass of the loop
  led(16, 0, 16);
  say("OTA update starting\n");
}
static void ota_failed() {
  ota_active = false;
  enableLoopWDT();
}

static void poll_console() {
  while (Serial.available()) {
    char c = Serial.read();
    if (c == '\n' || c == '\r') {
      command(uart_line);
      uart_line = "";
    } else if (uart_line.length() < 200) {
      uart_line += c;
    }
  }
  if (telnet.hasClient()) console.attach(telnet.accept());  // newest wins
  String line;
  for (Line::Event e; (e = console.poll(line)) != Line::NONE;) {
    if (e == Line::GONE) break;
    if (e == Line::KNOWN) {
      console.write(String("ok, ") + HOSTNAME + "\n");
      continue;
    }
    const bool encrypted = console.encrypted();
    line.trim();
    if (encrypted && line.startsWith("update ") && ota_active) {
      console.write("update: failed: another update is coming in\n");
      console.end();
    } else if (encrypted && line.startsWith("update ")) {
      ota_start();
      const String why = console.update(line.substring(7), [] { return false; });  // nothing moves after ota_start()
      ota_failed();
      say("OTA error: %s\n", why.c_str());
    } else if (encrypted && line == "log") {
      if (log_reader.connected()) console.write("log: somebody else reads it\n");
      else console.write("log: go\n"), console.moveTo(log_reader);
    } else if (!line.isEmpty()) {
      command(line);
    }
  }
}

// ---------------------------------------------------------------- Wi-Fi + OTA
// The API server and syslog, in a task of their own: neither may hold up the door loop.
static volatile bool api_up = false;
static int syslog_text(const LogLine &l, char *msg, size_t size) {
  char ts[40] = "-";
  if (l.at.tv_sec > 1700000000) {
    struct tm t;
    gmtime_r(&l.at.tv_sec, &t);
    size_t k = strftime(ts, sizeof ts, "%Y-%m-%dT%H:%M:%S", &t);
    snprintf(ts + k, sizeof ts - k, ".%03ldZ", (long)(l.at.tv_usec / 1000));
  }
  const char *line = l.s;
  const int sev = strstr(line, "FAULT") ? 3 : strstr(line, "refused") || strstr(line, "not reading") ? 4
                  : !strncmp(line, "door", 4) || !strncmp(line, "api", 3) || !strncmp(line, "go", 2) ? 5 : 6;
  return min(snprintf(msg, size, "<%d>1 %s %s wayzn-control - - - %s", 16 * 8 + sev, ts, HOSTNAME, line), (int)size - 1);
}
static void api_task(void *) {
  WiFiUDP udp;
  bool begun = false;
  for (;;) {
    if (api_up && !begun) begun = true, api::begin();
    api::poll();
    LogLine l;
    char msg[320];
    String said;
    log_reader.poll(said);  // it says nothing: only to see that it is still there
    const bool plain = SYSLOG_HOST[0] && !prov::onlyEncrypted() && WiFi.status() == WL_CONNECTED;
    for (int i = 0; begun && i < 8 && (log_reader.known() ? log_reader.room(sizeof msg) : plain) && xQueueReceive(logq, &l, 0) == pdTRUE; i++) {
      int n = syslog_text(l, msg, sizeof msg - 1);
      if (log_reader.known()) {
        msg[n] = '\n';
        log_reader.write(msg, n + 1);
      } else if (udp.beginPacket(SYSLOG_HOST, SYSLOG_PORT)) {
        udp.write((const uint8_t *)msg, n);
        udp.endPacket();
      }
    }
    vTaskDelay(pdMS_TO_TICKS(5));
  }
}
static void net_begin() {
  WiFi.mode(WIFI_STA);
  WiFi.setHostname(HOSTNAME);
  WiFi.setAutoReconnect(true);
  WiFi.setSleep(false);  // answers in milliseconds, not up to a second
  // IPv6 too: a link-local address, and a global one from the router's advertisements, made from the MAC (EUI-64, so it
  // stays the same while the network's prefix does). No DHCPv6 lease: the network stack can't take one.
  WiFi.enableIPv6();
  WiFi.onEvent([](arduino_event_id_t, arduino_event_info_t) {
    say("wifi: IPv6 %s, link-local %s\n", WiFi.globalIPv6().toString().c_str(), WiFi.linkLocalIPv6().toString().c_str());
  }, ARDUINO_EVENT_WIFI_STA_GOT_IP6);
  prov::say = &prov_out;
  prov::on_hold_claim = [] { h2_send("matter esp door pairing open"); };  // a 5 s hold also opens Matter pairing
  prov::on_factory_reset = [] {  // and 15 s forgets every Matter pairing and the code, as well as Wi-Fi and the key
    h2_send("matter esp door pairing reset");
    h2.flush();
    delay(300);
  };
  prov::begin(HOSTNAME);  // the stored Wi-Fi, or the setup network

  ArduinoOTA.setHostname(HOSTNAME);
  // OTA's password: a development build's OTA_PASS, else the door's key (none, and no OTA, until it's claimed).
  // An empty OTA_PASS (a build without secrets.ini) counts as none: never an update without a password.
  if (strlen(OTA_PASS)) ArduinoOTA.setPassword(OTA_PASS);
  ArduinoOTA.setMdnsEnabled(false);  // MDNS is started below
  ArduinoOTA.onStart(ota_start);
  ArduinoOTA.onEnd([] { say("OTA update done, rebooting\n"); });
  ArduinoOTA.onError([](ota_error_t e) {
    ota_failed();
    say("OTA error %d\n", (int)e);
  });
}

static void net_poll() {
  static bool up = false;
  static uint32_t since = millis(), last_blink = 0;
  prov::poll(false);
  if (!strlen(OTA_PASS)) {
    static String ota_hash;
    if (prov::tmd5 != ota_hash) ota_hash = prov::tmd5, ArduinoOTA.setPasswordHash(ota_hash.c_str());
  }
  if (prov::ap_on) api_up = true;  // the setup page is served on the setup network too
  bool now_up = WiFi.status() == WL_CONNECTED;
  if (now_up && !up) {
    up = true;
    MDNS.begin(HOSTNAME);
    MDNS.enableArduino(3232, true);
    MDNS.addService("telnet", "tcp", 23);
    ArduinoOTA.begin();
    telnet.begin();
    telnet.setNoDelay(true);
    configTime(0, 0, WiFi.gatewayIP().toString().c_str(), "pool.ntp.org");  // timestamps for syslog
    api_up = true;
    say("wifi up: %s ip %s rssi %d ch %d. console: tools/door.py %s.local\n", WiFi.SSID().c_str(),
        WiFi.localIP().toString().c_str(), WiFi.RSSI(), WiFi.channel(), HOSTNAME);
    led(0, 6, 0);
  } else if (!now_up && up) {
    up = false;
    since = millis();
    say("wifi lost\n");
  }
  if (up) {
    // The way in plain. No updates until the owner has claimed the door.
    if ((strlen(OTA_PASS) || prov::claimed) && !prov::onlyEncrypted() && !ota_active) ArduinoOTA.handle();
    if (!prov::claimed) {  // unclaimed: blink yellow (docs/PAIRING.md)
      uint32_t t = millis();
      if (t - last_blink > 1000) last_blink = t, led(12, 8, 0);
      else if (t - last_blink > 500) led(0, 0, 0);
    }
    return;
  }
  if (ota_active) return;
  uint32_t t = millis();
  if (t - since > 60000 && !prov::settingUp()) {  // a minute without its Wi-Fi: red, keep trying
    if (t - last_blink > 1000) {
      last_blink = t;
      led(16, 0, 0);
    }
  } else if (t - last_blink > 250) {
    last_blink = t;
    static bool on = false;
    on = !on;
    on ? led(0, 0, 16) : led(0, 0, 0);
  }
}

void setup() {
  motor_off();  // first: the bridge must never wake
  pinMode(pin::DRV_NFAULT, INPUT);
  pinMode(pin::H2_EN, INPUT);  // released: the H2's own pull-up/RC runs it
  pinMode(pin::H2_BOOT, INPUT);
  pinMode(pin::BTN, INPUT_PULLUP);
  analogReadResolution(12);
  analogReadMilliVolts(pin::VM_ADC);  // configures the pin as an ADC channel (11 dB, full range)
  analogReadMilliVolts(pin::IPROPI_ADC);
  Wire.begin(pin::I2C_SDA, pin::I2C_SCL, 100000);
  pinMode(pin::ENC_A, INPUT);  // 10k pull-ups on the board
  pinMode(pin::ENC_B, INPUT);
  enc_begin();
  i2c_mutex = xSemaphoreCreateRecursiveMutex();
  prefs.begin("door", false);
  cap_boot = prefs.getUInt("boots", 0) + 1;  // once per start: no flash writes while the door moves
  prefs.putUInt("boots", cap_boot);
  travel = prefs.getInt("travel", 0);
  door_closed = prefs.getInt("closed", 0);
  if (prefs.getBytesLength("learned") == sizeof learned) prefs.getBytes("learned", &learned, sizeof learned);
  margin_ma[0] = prefs.getInt("margin_a", margin_ma[0]), margin_ma[1] = prefs.getInt("margin_b", margin_ma[1]);
  press_ma = constrain(prefs.getInt("press_ma", press_ma), LIMIT_MIN, 800);
  limit_ma = constrain(prefs.getInt("limit_ma", limit_ma), LIMIT_MIN, LIMIT_MAX);

  settings_load();
  logq = xQueueCreate(48, sizeof(LogLine));
  api::init();

  Serial.begin(115200);
  delay(100);
  say("\nwayzn-afterlife control board, firmware %s (built %s %s)\n", *FW_VERSION ? FW_VERSION : "dev", __DATE__, __TIME__);
  led(0, 0, 16);
  const esp_reset_reason_t why = esp_reset_reason();
  door_on = prefs.getBool("door_on", false);
  if (why != ESP_RST_POWERON && why != ESP_RST_BROWNOUT && rtc.magic == RTC_MAGIC && rtc.sum == rtc_sum()) {
    if (rtc.bg_ok) dw.restore(rtc.bg, rtc.var);
    door.hold = rtc.hold & 1;
    door.stowed = rtc.hold & 2;  // the arm went up and the button hasn't been pressed since
    strlcpy(door.fault, rtc.fault, sizeof door.fault);
    if (rtc.pos_ok && travel) open_count = rtc.x + enc_count(), homed = true;
    say("rtc: restored after a restart (reason %d): %s, %s\n", (int)why, homed ? "position kept" : "position unknown",
        rtc.bg_ok ? "doorway background kept" : "learning the doorway again");
  } else {
    memset(&rtc, 0, sizeof rtc);
    say("rtc: no saved door state (reason %d)\n", (int)why);
  }
  xTaskCreate(doorway_task, "doorway", 8192, nullptr, 2, nullptr);
  xTaskCreate(api_task, "api", 8192, nullptr, 1, nullptr);
  net_begin();
  status();
  enableLoopWDT();  // a hung loop restarts the board; the position is then found again at the open end
}

void loop() {
  net_poll();
  led_refresh();
  poll_console();
  h2_poll();
  inputs_poll();
  doorway_poll();
  door_poll();
  api_poll();
  delay(2);
}
