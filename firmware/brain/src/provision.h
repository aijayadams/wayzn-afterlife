// First-time setup (docs/PAIRING.md): the Wi-Fi network from a setup network the door starts
// itself, the door's own token (claimed once, no button needed while unclaimed), and a factory reset, both from a
// long hold of the setup button. Header-only, include once. Identical in firmware/brain and firmware/control.
// PROV_BOOT_PIN: a button this file reads itself (the Add-on's BOOT button, GPIO0); -1 (Board swap) = the firmware
// calls held() with its own button's holds.
//
// The door only gives out its key encrypted (../noise), and such a key is only taken encrypted ("enc" in NVS). One from
// older firmware goes on working in plain until it is replaced.
//
// Kept in NVS namespace "setup" (a factory reset clears it): ssid, psk, tsha (SHA-256 of the token), tmd5 (its MD5 in
// hex, the form ArduinoOTA takes). The token itself is never stored. Namespace "setupm" (kept by a factory reset)
// remembers that a development build's secrets.ini values were copied in once, so a reset really goes back to a new
// door even on a build that has them.
#pragma once
#include <Arduino.h>
#include <Preferences.h>
#include <WiFi.h>
#include <DNSServer.h>
#include <MD5Builder.h>
#include <SHA2Builder.h>
#include <esp_random.h>
#include <esp_mac.h>

namespace prov {

static constexpr uint32_t CLAIM_WINDOW_MS = 120000;  // a claimed door can be claimed again this long after a 5 s hold
static constexpr uint32_t AP_AFTER_MS = 60000;       // a network never joined, not joined this long: setup network again
static constexpr uint32_t SCAN_MAX_MS = 15000;       // the setup network comes up without a list if a scan takes longer
static constexpr uint32_t HOLD_CLAIM_MS = 5000, HOLD_RESET_MS = 15000;
#ifndef PROV_BOOT_PIN
#define PROV_BOOT_PIN 0  // the ESP32 dev board's BOOT button (low when pressed)
#endif

static Preferences st;
static String ssid, psk, tmd5;
static uint8_t tsha[32];
static volatile bool claimed = false;
static volatile bool enc = false;  // the key is only taken encrypted
// A key to replace the present one, from when it is given out until it is first used: if it got lost on the way, the old
// one still works.
static String next_key;
static uint8_t next_hash[32];
static uint32_t next_since = 0;
static void (*on_new_key)() = nullptr;  // conversations with the old one end
static uint32_t claim_until = 0;  // 0 = closed (only matters once claimed)
static bool ap_on = false;
// The networks nearby are looked up before the setup network starts, and the page shows that list. A scan takes the one
// radio off the setup network's channel for seconds (longest on the C5, with 5 GHz too), so none runs while a phone
// loads the page; only its "Look again" button starts one.
static bool ap_pending = false, scanning = false;
static volatile uint32_t scan_ask = 0;  // millis() of a "Look again", 0 = none
static uint32_t scan_since = 0;
static String nets;                     // the list, as <option>s; the net task writes it, the web server reads it
static SemaphoreHandle_t nets_mutex = nullptr;
// The stored network has been joined at least once (NVS "wok"). The setup network comes up by itself only for a door
// with no network, or one whose network has never worked (a mistyped password); a door that loses a network it has
// joined before just keeps retrying it, and the setup network takes a 5 s hold of the setup button.
static bool wifi_ok = false;
static DNSServer *dns = nullptr;
static char ap_name[24] = "wayzn-door";
static uint32_t sta_since = 0;    // when the station last started trying (or lost its link)
static bool wifi_changed = false;
// Arduino retries only after some kinds of disconnect. After the others (the access point sent it away, for one) it stops
// for good, so a lost network is also asked for again here.
static constexpr uint32_t RETRY_MS = 30000;
static uint32_t retry_at = 0;               // when it was last asked for, or linked
static volatile uint8_t lost_reason = 0;    // ESP-IDF's wifi_err_reason_t of the last disconnect
static Print *say = &Serial;      // set to the console tee by the caller
// Board swap: the holds also reach the Thread radio (Matter pairing opens on 5 s; forgotten on 15 s). Null elsewhere.
static void (*on_hold_claim)() = nullptr, (*on_factory_reset)() = nullptr;

static bool claimOpen();
static void hash(const String &t, uint8_t out[32]) {
  SHA256Builder h;
  h.begin();
  h.add((const uint8_t *)t.c_str(), t.length());
  h.calculate();
  h.getBytes(out);
}
static String md5hex(const String &t) {
  MD5Builder m;
  m.begin();
  m.add(t);
  m.calculate();
  return m.toString();
}
// Is this the door's token? Constant time over the hash.
static bool onlyEncrypted() { return enc; }
// For a key that came in plain.
static bool check(const String &t) {
  if (!claimed || enc || !t.length()) return false;
  uint8_t h[32], d = 0;
  hash(t, h);
  for (int i = 0; i < 32; i++) d |= h[i] ^ tsha[i];
  return d == 0;
}
static void setToken(const String &t) {
  hash(t, tsha);
  tmd5 = md5hex(t);
  st.putBytes("tsha", tsha, 32);
  st.putString("tmd5", tmd5);
  claimed = true;
}
// 32 bytes from the hardware RNG (true random with the radio on), base32 without padding: 52 characters.
static String newToken() {
  uint8_t b[32];
  esp_fill_random(b, sizeof b);
  static const char *A = "abcdefghijklmnopqrstuvwxyz234567";
  String s;
  uint32_t acc = 0;
  int bits = 0;
  for (uint8_t v : b) {
    acc = (acc << 8) | v;
    bits += 8;
    while (bits >= 5) { s += A[(acc >> (bits - 5)) & 31]; bits -= 5; }
  }
  if (bits) s += A[(acc << (5 - bits)) & 31];
  return s;
}
// Before the key: the old one then only works encrypted should the power go in between.
static void setEncryptedToken(const String &t) {
  st.putBool("enc", true);
  enc = true;
  setToken(t);
  claim_until = 0;
  next_key = "";
  if (on_new_key) on_new_key();
}
// Another key for somebody who has the present one, which goes on working until the new one is used.
static String replaceToken() {
  next_key = newToken();
  hash(next_key, next_hash);
  next_since = millis();
  say->println("# setup: a new key was asked for: it counts from its first use, within 2 minutes");
  return next_key;
}
// The hash of the key that waits for its first use, or null.
static const uint8_t *nextHash() {
  if (next_key.length() && millis() - next_since > CLAIM_WINDOW_MS) next_key = "";
  return next_key.length() ? next_hash : nullptr;
}
// Somebody has proven to have this key: if it is the new one, it replaces the old one now. False = it no longer works.
static bool used(const uint8_t h[32]) {
  if (claimed && !memcmp(h, tsha, 32)) return true;
  if (!nextHash() || memcmp(h, next_hash, 32)) return false;
  const String t = next_key;
  setEncryptedToken(t);
  say->println("# setup: the new key is in use; the old one no longer works");
  return true;
}
// A claim: open while unclaimed, or in the window after a 5 s hold. Returns the new token, or "" with why.
#ifndef PROV_BUTTON_HINT
#define PROV_BUTTON_HINT "claimed: hold the BOOT button 5 s to claim it again"
#endif
static String claim(const char **why) {
  if (!claimOpen()) {
    *why = PROV_BUTTON_HINT;
    return "";
  }
  String t = newToken();
  bool again = claimed;
  setEncryptedToken(t);
  say->printf("# setup: door %s; the old token no longer works\n", again ? "claimed again" : "claimed");
  return t;
}

static bool settingUp() { return ap_on || ap_pending; }
static void raiseAp() {
  ap_pending = false;
  WiFi.mode(WIFI_AP_STA);
  WiFi.softAP(ap_name);  // open: it only takes a Wi-Fi network and password, and only while the door has none working
  if (!dns) dns = new DNSServer();
  dns->start(53, "*", WiFi.softAPIP());  // every name answers with the door: phones open the setup page by themselves
  ap_on = true;
  say->printf("# setup: no Wi-Fi: setup network %s is on (http://%s)\n", ap_name, WiFi.softAPIP().toString().c_str());
}
static void startScan() {
  if (ssid.length()) {  // the radio can't scan while it is trying to join
    WiFi.setAutoReconnect(false);
    WiFi.disconnect();
  }
  WiFi.scanDelete();
  WiFi.scanNetworks(true, false, false, 120);  // in the background, 120 ms a channel (networks announce every ~100 ms)
  scanning = true;
  scan_since = millis();
}
// The scan is over (or took too long): keep its list, then start the setup network and go back to trying the Wi-Fi.
static void scanPoll() {
  int n = WiFi.scanComplete();
  if (n == WIFI_SCAN_RUNNING && millis() - scan_since < SCAN_MAX_MS) return;
  scanning = false;
  String opts;
  for (int i = 0; i < n; i++) {
    String s = WiFi.SSID(i);
    s.replace("&", "&amp;"), s.replace("<", "&lt;"), s.replace("\"", "&quot;");
    if (!s.length() || opts.indexOf(">" + s + "<") >= 0) continue;
    opts += "<option value=\"" + s + "\">" + s + "</option>";
  }
  WiFi.scanDelete();
  say->printf("# setup: %d networks found in %lu ms\n", n, (unsigned long)(millis() - scan_since));
  if (opts.length()) {  // a failed scan keeps the last list
    xSemaphoreTake(nets_mutex, portMAX_DELAY);
    nets = opts;
    xSemaphoreGive(nets_mutex);
  }
  if (ap_pending) raiseAp();
  if (ssid.length() && !wifi_changed) wifi_changed = true;  // join again
}
static void startAp() {
  if (settingUp()) return;
  ap_pending = true;
  startScan();
}
static void stopAp() {
  if (!ap_on) return;
  if (dns) dns->stop();
  WiFi.softAPdisconnect(true);
  WiFi.mode(WIFI_STA);
  ap_on = false;
  say->println("# setup: on Wi-Fi: setup network off");
}
static void saveWifi(const String &s, const String &p) {
  ssid = s, psk = p;
  st.putString("ssid", s);
  st.putString("psk", p);
  wifi_ok = false;
  st.putBool("wok", false);
  wifi_changed = true;  // the net task joins it on its next pass
  say->printf("# setup: Wi-Fi set to %s\n", s.c_str());
}

// Before the net task starts.
static void begin(const char *hostname) {
  uint8_t mac[6];
  esp_read_mac(mac, ESP_MAC_WIFI_STA);  // works before Wi-Fi starts
  snprintf(ap_name, sizeof ap_name, "wayzn-door-%02x%02x", mac[4], mac[5]);
#if PROV_BOOT_PIN >= 0
  pinMode(PROV_BOOT_PIN, INPUT_PULLUP);
#endif
  nets_mutex = xSemaphoreCreateMutex();
  st.begin("setup", false);
  ssid = st.getString("ssid", "");
  psk = st.getString("psk", "");
  tmd5 = st.getString("tmd5", "");
  wifi_ok = st.getBool("wok", false);
  claimed = st.getBytes("tsha", tsha, 32) == 32 && tmd5.length() == 32;
  enc = st.getBool("enc", false);
  // A development build (secrets.ini) starts from its values, once: the door keeps its network and token across the
  // update to this firmware, and a factory reset afterwards still gives a new, unclaimed door.
  Preferences m;
  m.begin("setupm", false);
  if (!m.getBool("done", false)) {
#ifdef WIFI_SSID
    if (!ssid.length() && strlen(WIFI_SSID)) {
      ssid = WIFI_SSID, psk = WIFI_PSK;
      st.putString("ssid", ssid);
      st.putString("psk", psk);
    }
#endif
#ifdef API_TOKEN
    if (!claimed && strlen(API_TOKEN)) setToken(API_TOKEN);
#endif
    m.putBool("done", true);
  }
  m.end();
  WiFi.persistent(false);
  WiFi.onEvent([](arduino_event_id_t, arduino_event_info_t i) { lost_reason = i.wifi_sta_disconnected.reason; },
               ARDUINO_EVENT_WIFI_STA_DISCONNECTED);
  WiFi.setScanMethod(WIFI_ALL_CHANNEL_SCAN);  // the strongest access point, not the first one found (a few seconds more)
  WiFi.setSortMethod(WIFI_CONNECT_AP_BY_SIGNAL);
  WiFi.setHostname(hostname);  // (the caller may enable IPv6 etc. before this)
  WiFi.setAutoReconnect(true);
  if (ssid.length()) {
    WiFi.mode(WIFI_STA);
    WiFi.begin(ssid.c_str(), psk.c_str());
    sta_since = millis();
  } else {
    startAp();
  }
}

// A hold of the setup button ended after held_ms. busy: the door is moving or calibrating (no factory reset then).
static void held(uint32_t held_ms, bool busy) {
  uint32_t now = millis();
  if (held_ms >= HOLD_RESET_MS) {
    if (busy) { say->println("# setup: factory reset refused: the door is moving"); return; }
    say->println("# setup: FACTORY RESET (setup button held 15 s): forgetting Wi-Fi and key, restarting");
    if (on_factory_reset) on_factory_reset();
    st.clear();
    delay(200);
    ESP.restart();
  } else if (held_ms >= HOLD_CLAIM_MS) {
    claim_until = now + CLAIM_WINDOW_MS;
    if (!claim_until) claim_until = 1;
    say->println("# setup: setup button held 5 s: the door can be claimed again for 2 minutes");
    if (on_hold_claim) on_hold_claim();
    if (WiFi.status() != WL_CONNECTED) startAp();  // and, while it can't reach its Wi-Fi, the setup network
  }
}
static bool claimOpen() { return !claimed || (claim_until && (int32_t)(millis() - claim_until) < 0); }

// Often (the net task, or the door loop). busy: as for held().
static void poll(bool busy) {
  uint32_t now = millis();
  if (scan_ask && !scanning && now - scan_ask > 500) {  // once the page that asked has been sent
    scan_ask = 0;
    if (ap_on) startScan();
  }
  if (scanning) scanPoll();
  if (wifi_changed && !scanning) {
    wifi_changed = false;
    WiFi.setAutoReconnect(true);
    WiFi.disconnect();
    WiFi.begin(ssid.c_str(), psk.c_str());
    sta_since = retry_at = now;
  }
  bool linked = WiFi.status() == WL_CONNECTED;
  if (linked && !wifi_ok) { wifi_ok = true; st.putBool("wok", true); }
  if (!linked && ssid.length() && !settingUp() && !scanning && now - retry_at > RETRY_MS) {
    retry_at = now;
    say->printf("wifi: not on the network for %lu s (last reason %u): asking again\n", (unsigned long)((now - sta_since) / 1000),
                (unsigned)lost_reason);
    WiFi.disconnect();
    WiFi.begin(ssid.c_str(), psk.c_str());
  }
  if (linked) {
    sta_since = retry_at = now;
    if (ap_on) stopAp();
  } else if (!settingUp() && !wifi_ok && now - sta_since > AP_AFTER_MS) {
    startAp();  // a network that has never worked (a wrong password?): keeps trying it meanwhile
  }
  if (ap_on && dns) dns->processNextRequest();
#if PROV_BOOT_PIN >= 0
  // BOOT button. A hold counts only when it starts with the firmware running: held at power-up it starts the ESP32's
  // flash loader instead, and then this never runs.
  static bool seen_up = false;
  static uint32_t down_at = 0;
  bool down = digitalRead(PROV_BOOT_PIN) == LOW;
  if (!down) seen_up = true;
  if (!seen_up) return;
  if (down && !down_at) down_at = now ? now : 1;
  if (!down && down_at) {
    uint32_t h = now - down_at;
    down_at = 0;
    held(h, busy);
  }
#else
  (void)busy;
#endif
}

// The setup page for the setup network: pick a network, type its password, which is sent encrypted or not at all. This is
// the first part; the rest is in ../noise/page.h.
static String setupPage() {
  xSemaphoreTake(nets_mutex, portMAX_DELAY);
  String opts = nets;
  xSemaphoreGive(nets_mutex);
  return String("<!DOCTYPE html><html><head><meta charset=utf-8><meta name=viewport content='width=device-width,initial-scale=1'>"
                "<title>Dog door setup</title><style>body{font-family:sans-serif;max-width:28em;margin:2em auto;padding:0 1em}"
                "input,select,button{box-sizing:border-box;font-size:1.1em;width:100%;margin:.4em 0;padding:.4em}</style></head>"
                "<body><h1>Dog door setup</h1><div id=state><p>Getting the encryption ready… If this doesn't go away, open "
                "http://192.168.4.1 in Safari or Chrome.</p></div>"
                "<noscript><p><b>This needs JavaScript.</b> Open http://192.168.4.1 in an ordinary browser.</p></noscript>"
                "<div id=ask hidden><p>Pick your home Wi-Fi and type its password.</p><form id=form><select id=ssid>") +
         opts +
         "</select><input id=other placeholder='or type a network name' autocapitalize=off autocorrect=off>"
         "<input id=psk type=password placeholder='Wi-Fi password'><button id=go>Connect</button></form>"
         "<form id=again method=post action=/setup/scan><button>My Wi-Fi isn't listed: look again</button></form>"
         "<p>The door joins it and this network goes away. If the password was wrong, it comes back within about a "
         "minute. Then add the door in Home Assistant, or open http://" + String(WiFi.getHostname()) + ".local.</p></div>"
         "<script>const MODULE='";
}
// "Look again": the scan starts once this page is out.
static String scanPage() {
  scan_ask = millis() | 1;
  return "<!DOCTYPE html><html><head><meta name=viewport content='width=device-width,initial-scale=1'>"
         "<meta http-equiv=refresh content='12;url=/'><title>Dog door setup</title></head>"
         "<body style='font-family:sans-serif;max-width:28em;margin:2em auto;padding:0 1em'><h1>Looking for networks</h1>"
         "<p>The list comes back in about 12 seconds. If your phone leaves the <b>" + String(ap_name) +
         "</b> network meanwhile, join it again.</p></body></html>";
}

}  // namespace prov
