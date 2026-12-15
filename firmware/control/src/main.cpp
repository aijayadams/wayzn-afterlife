// Control board bring-up firmware (ESP32-C5 on hardware/control-board).
//
// - Motor stays off: the DRV8876's nSLEEP, EN and PH are driven low before anything else (they also have
//   10k pull-downs). Nothing in this firmware drives them high.
// - Joins Wi-Fi (secrets.ini), hostname wayzn-control, mDNS; ArduinoOTA (password OTA_PASS, port 3232).
// - Console on TCP 23 and UART0 (J1, 115200): first line "auth <api_token>" on TCP; "?" lists commands.
// - Status LED (WS2812B, GPIO25): blue blink = connecting, dim green = on Wi-Fi, magenta = OTA, red = no Wi-Fi.
//   Kept dim: its 3.6 V LDO dissipates ~0.3 W at full white.
#include <Arduino.h>
#include <ArduinoOTA.h>
#include <ESPmDNS.h>
#include <WiFi.h>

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
static uint8_t led_rgb[3];
static bool led_manual = false;  // set by the "led" console command: status colours stop until "led auto"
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
  if (led_manual) return;
  led_rgb[0] = r, led_rgb[1] = g, led_rgb[2] = b;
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

// ---------------------------------------------------------------- console
static void status() {
  say("fw %s %s  up %lus  chip %s rev %d  heap %u  psram %u (free %u)\n", __DATE__, __TIME__, millis() / 1000,
      ESP.getChipModel(), ESP.getChipRevision(), ESP.getFreeHeap(), ESP.getPsramSize(), ESP.getFreePsram());
  if (WiFi.status() == WL_CONNECTED)
    say("wifi %s  ip %s  rssi %d dBm  ch %d  bssid %s\n", WiFi.SSID().c_str(), WiFi.localIP().toString().c_str(),
        WiFi.RSSI(), WiFi.channel(), WiFi.BSSIDstr().c_str());
  else
    say("wifi not connected (status %d)\n", (int)WiFi.status());
  say("vm %.2f V  nFAULT %s  nSLEEP/EN/PH %d/%d/%d (held low)\n", vm_volts(),
      digitalRead(pin::DRV_NFAULT) ? "high (ok)" : "LOW (fault)", digitalRead(pin::DRV_NSLEEP),
      digitalRead(pin::DRV_EN), digitalRead(pin::DRV_PH));
}

static void command(String line) {
  line.trim();
  if (line.isEmpty()) return;
  if (line == "?" || line == "help") {
    say("commands: status, led <r> <g> <b> (0-64) | led auto, reboot\n");
  } else if (line.startsWith("led")) {
    int r, g, b;
    if (line == "led auto") {
      led_manual = false;
      say("led: status colours\n");
    } else if (sscanf(line.c_str(), "led %d %d %d", &r, &g, &b) == 3) {
      led_manual = true;
      led_rgb[0] = constrain(r, 0, 64), led_rgb[1] = constrain(g, 0, 64), led_rgb[2] = constrain(b, 0, 64);
      led_out();
      say("led %d %d %d\n", led_rgb[0], led_rgb[1], led_rgb[2]);
    } else {
      say("led <r> <g> <b> (0-64), or led auto\n");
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
  delay(2);
}
