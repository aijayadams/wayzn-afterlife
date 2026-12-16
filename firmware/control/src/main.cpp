// Control board bring-up firmware (ESP32-C5 on hardware/control-board).
//
// - Motor stays off: the DRV8876's nSLEEP, EN and PH are driven low before anything else (they also have
//   10k pull-downs). Nothing in this firmware drives them high.
// - Joins Wi-Fi (secrets.ini), hostname wayzn-control, mDNS; ArduinoOTA (password OTA_PASS, port 3232).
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
#include <ArduinoOTA.h>
#include <ESPmDNS.h>
#include <WiFi.h>
#include <Wire.h>
#include <hal/usb_serial_jtag_ll.h>
#include "esp32-hal-periman.h"

#ifndef WIFI_SSID
#error "WIFI_SSID not set: copy tools/uart-sniffer/secrets.ini.example to secrets.ini"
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
static WiFiClient client;
static bool client_auth = false;
static String uart_line, net_line;
static bool ota_active = false;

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
  if (client && client.connected() && client_auth) client.print(buf);
}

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
static void led_out() {
  if (!led_rmt_ready) {
    led_rmt_ready = rmtInit(pin::LED, RMT_TX_MODE, RMT_MEM_NUM_BLOCKS_1, 20000000);
    if (!led_rmt_ready) return;
    rmtSetEOT(pin::LED, LOW);
  }
  rmt_data_t d[24];
  const uint8_t grb[3] = {led_rgb[1], led_rgb[0], led_rgb[2]};
  for (int i = 0; i < 24; i++) {
    int th = ((grb[i / 8] & (0x80 >> (i % 8))) ? LED_T1H_NS : LED_T0H_NS) / 50;
    d[i].level0 = 1, d[i].duration0 = th, d[i].level1 = 0, d[i].duration1 = LED_BIT_NS / 50 - th;
  }
  rmtWrite(pin::LED, d, 24, 100);
}
static void led(uint8_t r, uint8_t g, uint8_t b) {
  status_rgb[0] = r, status_rgb[1] = g, status_rgb[2] = b;
  if (led_manual || lamp_on || door_seen) return;
  led_rgb[0] = r, led_rgb[1] = g, led_rgb[2] = b;
  led_out();
}
// The Matter light on the LED: warm (2000 K) to cool (6500 K) white, at most 64 per channel like "led".
static void lamp_apply() {
  if (led_manual) return;
  if (door_seen) {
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
  if (millis() - last < 1000) return;
  last = millis();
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
static void h2_line(const char *ln) {
  strlcpy(h2_ring[h2_ring_count++ % H2_LINES], ln, H2_LINE_LEN + 1);
  if (h2_mon) say("h2| %s\n", ln);
  const char *p;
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
      lamp_apply();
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
static bool i2c_reg_read(uint8_t addr, uint8_t reg, uint8_t *buf, size_t n) {
  Wire.beginTransmission(addr);
  Wire.write(n > 1 ? reg | 0x80 : reg);  // LIS2DH12: bit 7 = address auto-increment
  if (Wire.endTransmission(false) != 0) return false;
  if (Wire.requestFrom(addr, (uint8_t)n) != n) return false;
  for (size_t i = 0; i < n; i++) buf[i] = Wire.read();
  return true;
}
static bool i2c_reg_write(uint8_t addr, uint8_t reg, uint8_t v) {
  Wire.beginTransmission(addr);
  Wire.write(reg);
  Wire.write(v);
  return Wire.endTransmission() == 0;
}
static void i2c_scan() {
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

// ---------------------------------------------------------------- console
static void status() {
  say("fw %s %s  up %lus  chip %s rev %d  heap %u  psram %u (free %u)\n", __DATE__, __TIME__, millis() / 1000,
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

static void command(String line) {
  line.trim();
  if (line.isEmpty()) return;
  if (line == "?" || line == "help") {
    say("commands: status, i2c scan, acc, led <r> <g> <b> (0-64) | led auto, h2 pins | h2 begin | h2 probe | h2 reset | h2 boot | h2 bridge on|off | h2 log [n] | h2 mon on|off | h2 send <line>, motor arm | motor pulse <a|b> <ms> [limit mA] (resistor load only), reboot\n");
  } else if (line == "i2c scan") {
    i2c_scan();
  } else if (line == "acc") {
    acc_read();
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
    say("motor: armed for one pulse within 30 s. Only a resistor on J6!\n");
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
  } else if (line == "reboot") {
    say("rebooting\n");
    delay(100);
    ESP.restart();
  } else {
    say("unknown: %s (? for commands)\n", line.c_str());
  }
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
  if (telnet.hasClient()) {
    if (client && client.connected()) client.stop();  // newest wins
    client = telnet.accept();
    client_auth = false;
    net_line = "";
  }
  while (client && client.connected() && client.available()) {
    char c = client.read();
    if (c != '\n' && c != '\r') {
      if (net_line.length() < 200) net_line += c;
      continue;
    }
    String line = net_line;
    net_line = "";
    line.trim();
    if (line.isEmpty()) continue;
    if (!client_auth) {
      if (line == String("auth ") + API_TOKEN) {
        client_auth = true;
        client.printf("ok, %s\n", HOSTNAME);
      } else {
        client.print("auth required\n");
        client.stop();
      }
      continue;
    }
    command(line);
  }
}

// ---------------------------------------------------------------- Wi-Fi + OTA
static void net_begin() {
  WiFi.mode(WIFI_STA);
  WiFi.setHostname(HOSTNAME);
  WiFi.setAutoReconnect(true);
  WiFi.begin(WIFI_SSID, WIFI_PSK);

  ArduinoOTA.setHostname(HOSTNAME);
  ArduinoOTA.setPassword(OTA_PASS);
  ArduinoOTA.setMdnsEnabled(false);  // MDNS is started below
  ArduinoOTA.onStart([] {
    ota_active = true;
    motor_off();
    led(16, 0, 16);
    say("OTA update starting\n");
  });
  ArduinoOTA.onEnd([] { say("OTA update done, rebooting\n"); });
  ArduinoOTA.onError([](ota_error_t e) {
    ota_active = false;
    say("OTA error %d\n", (int)e);
  });
}

static void net_poll() {
  static bool up = false;
  static uint32_t since = millis(), last_blink = 0;
  bool now_up = WiFi.status() == WL_CONNECTED;
  if (now_up && !up) {
    up = true;
    MDNS.begin(HOSTNAME);
    MDNS.enableArduino(3232, true);
    MDNS.addService("telnet", "tcp", 23);
    ArduinoOTA.begin();
    telnet.begin();
    telnet.setNoDelay(true);
    say("wifi up: %s ip %s rssi %d ch %d. console: nc %s.local 23\n", WiFi.SSID().c_str(),
        WiFi.localIP().toString().c_str(), WiFi.RSSI(), WiFi.channel(), HOSTNAME);
    led(0, 6, 0);
  } else if (!now_up && up) {
    up = false;
    since = millis();
    say("wifi lost\n");
  }
  if (up) {
    ArduinoOTA.handle();
    return;
  }
  if (ota_active) return;
  uint32_t t = millis();
  if (t - since > 60000) {  // a minute without Wi-Fi: red, keep trying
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

  Serial.begin(115200);
  delay(100);
  say("\nwayzn-afterlife control board, bring-up firmware %s %s\n", __DATE__, __TIME__);
  led(0, 0, 16);
  net_begin();
  status();
}

void loop() {
  net_poll();
  led_refresh();
  poll_console();
  h2_poll();
  delay(2);
}
