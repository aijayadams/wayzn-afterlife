// Local HTTP API for Home Assistant: the same contract as the ESP32 Add-on's (docs/API.md), from a copy of ../brain/src/api.h.
// Keep the two in step: the wayzn integration drives either board. Header-only; include once.
//
//   GET  /api/status   -> {"state":"open|closed|opening|closing|unknown", ...}
//   POST /api/open     -> {"ok":true}                     (always accepted: never lock a dog out)
//   POST /api/close    -> {"ok":false,"reason":"doorway not clear"}  when it isn't safe
//   POST /api/stop
//   POST /api/calibrate -> calibration now (409 with a reason unless still, clear and fault-free)
//   POST /api/relearn  -> the Grid-EYE detector relearns the background (doorway must be clear)
//   POST /api/auto     body {"on":true|false} -> Grid-EYE auto-open on or off (saved)
//   POST /api/settings body: any subset of the "settings" object in /api/status -> all or nothing
//   POST /api/claim    -> {"ok":true,"token":"..."} (no auth): open while the door is unclaimed, or 2 min after a
//                         5 s hold of the door's button; else 403 (docs/API.md)
//   GET  /             -> the setup page on the setup network; elsewhere a small page that can claim the door
// Every other request needs `Authorization: Bearer <the door's key>`; an unclaimed door answers 401 with
// "not claimed". LAN only, plain HTTP. mDNS: _wayzn-brain._tcp and _wayzn._tcp (TXT model, claimed) on port 80.
//
// Threading: the HTTP server runs in its own task. It never touches door state: it
// reads a snapshot the door loop publishes, and hands commands to the door loop through a
// queue, and waits for the verdict (the door loop answers within ~1 ms). So every command goes through the same checks
// (and the same single motion() path) as console commands.
#pragma once
#include <Arduino.h>
#include <WebServer.h>
#include "freertos/queue.h"

#include "provision.h"

namespace api {

struct Snapshot {
  char state[12] = "unknown";  // what HA sees
  char detail[24] = "";        // internal phase name
  char position[10] = "unknown";
  char fault[64] = "";
  bool presence = false, occupied = false, auto_mode = false, hold = false, grideye_ok = false;
  bool auto_close = true, obst = true, close_pending = false;
  int32_t presence_age_ms = -1, occupied_age_ms = -1;  // since last true; -1 = never
  uint32_t hold_s = 15;
  int open_counts = 0, expected_travel = 0, travel = 0, stall_allowance = 0;
  int closed_end_drift = 0;      // counts the closed end moved out (+) / in (-) since the calibration (closed_end.h)
  bool closed_end_limit = false;  // at its bound: the door needs a look and a calibration
  int motor_current = 0, last_move_peak = -1;  // mA (the STM's H / `c` / move summaries; docs/STM-FIRMWARE.md)
  int last_move_effort = -1, effort_current = 0, effort_limit = 0;  // % of the STM's limit; -1 = none yet
  float travel_inches = -1, expected_travel_inches = 0;
  bool profile_stored = false;
  float open_percent = 0, open_inches = 0, presence_th = 0, occupied_th = 0;
  int p = 0;
  uint32_t ms = 0;  // when the door loop published this
  // Only on this board (docs/API.md, "Board swap"):
  bool engaged = true;    // the arm is on the panel; false = swung up, so nothing here moves the door
  bool can_stow = false;  // the arm's reference is set, so it can tell
  uint32_t uptime_s = 0;
  // Matter pairing, from the Thread radio (H2): its own code (firmware/matter-door/pairing.h). Empty = not heard yet.
  char matter_qr[40] = "", matter_manual[16] = "";
  bool matter_window = false;
  int matter_fabrics = -1;
};

enum Cmd : uint8_t { CMD_OPEN, CMD_CLOSE, CMD_STOP, CMD_AUTO, CMD_SETTINGS, CMD_CLEAR_FAULT, CMD_CALIBRATE, CMD_RELEARN,
                    CMD_MATTER_OPEN };
struct Request {
  Cmd cmd;
  bool arg;
  char body[400];
  volatile bool done;
  volatile bool ok;
  char reason[128];
  bool matter;  // from the H2 (Matter over Thread), not HTTP
};

static portMUX_TYPE mux = portMUX_INITIALIZER_UNLOCKED;
static Snapshot snap;
static QueueHandle_t reqq;
static WebServer *web = nullptr;
static uint32_t n_requests = 0, n_denied = 0;

// Door loop side ------------------------------------------------------------
static void publish(const Snapshot &s) {
  portENTER_CRITICAL(&mux);
  snap = s;
  portEXIT_CRITICAL(&mux);
}
// Pops one pending request, if any. The door loop executes it, then calls finish().
static Request *next() {
  Request *r = nullptr;
  return xQueueReceive(reqq, &r, 0) == pdTRUE ? r : nullptr;
}
// A command from Matter (the H2): queued like an HTTP one, nobody waits for the answer. False if all are in use.
static bool submit_matter(Cmd c) {
  static Request pool[4];
  static bool init = false;
  if (!init) { for (auto &r : pool) r.done = true; init = true; }
  for (auto &r : pool) {
    if (!r.done) continue;
    r.cmd = c, r.arg = false, r.body[0] = 0, r.reason[0] = 0, r.matter = true;
    r.done = false;
    r.ok = false;
    Request *rp = &r;
    if (xQueueSend(reqq, &rp, 0) == pdTRUE) return true;
    r.done = true;
    return false;
  }
  return false;
}
// Requests are answered only after the next snapshot is published (release()), so a status read
// straight after any reply already shows what the request changed.
static Request *finished[8];
static int n_finished = 0;
static void finish(Request *r, bool ok, const char *reason) {
  r->ok = ok;
  strlcpy(r->reason, reason ? reason : "", sizeof r->reason);
  if (n_finished < 8) finished[n_finished++] = r;
  else r->done = true;
}
static bool anyFinished() { return n_finished > 0; }
static void release() {
  for (int i = 0; i < n_finished; i++) finished[i]->done = true;
  n_finished = 0;
}

// HTTP side (net task) -------------------------------------------------------
// A web page served from somewhere else (docs/API.md, "From a web page") may call the API: the browser asks
// first (an OPTIONS "preflight", which carries no token) and then wants this header on every reply. The token
// is still what lets a request in.
static void cors() { web->sendHeader("Access-Control-Allow-Origin", "*"); }

static bool bearerOk() {
  String h = web->header("Authorization");
  return h.startsWith("Bearer ") && prov::check(h.substring(7));
}
static bool authorized() {
  cors();
  if (bearerOk()) return true;
  n_denied++;
  web->send(401, "application/json",
            prov::claimed ? "{\"ok\":false,\"reason\":\"unauthorized\"}" : "{\"ok\":false,\"reason\":\"not claimed\"}");
  return false;
}
static void updateTxt() { MDNS.addServiceTxt("wayzn", "tcp", "claimed", prov::claimed ? "1" : "0"); }
static void handleClaim() {
  cors();
  const char *why = "";
  String t = prov::claim(&why);
  if (!t.length()) {
    web->send(403, "application/json", String("{\"ok\":false,\"reason\":\"") + why + "\"}");
    return;
  }
  updateTxt();
  web->send(200, "application/json", String("{\"ok\":true,\"token\":\"") + t + "\"}");
}
static const char kHome[] PROGMEM = R"HTML(<!DOCTYPE html><html><head><meta name=viewport content='width=device-width,initial-scale=1'>
<title>Dog door</title><style>body{font-family:sans-serif;max-width:28em;margin:2em auto;padding:0 1em}
button{font-size:1.1em;width:100%;padding:.4em}code{word-break:break-all;font-size:1.1em}</style></head><body>
<h1>Dog door</h1><p>Add it in Home Assistant (Settings, Devices &amp; services), or claim it here to get its key.</p>
<button onclick=claim()>Claim this door</button><p id=out></p>
<script>async function claim(){const r=await fetch('/api/claim',{method:'POST'});const j=await r.json();
document.getElementById('out').innerHTML=j.ok?'Your key (shown once, copy it now):<br><code>'+j.token+'</code>'
:'Not claimed: '+j.reason;}</script></body></html>)HTML";

static String jsonEscape(const char *s) {
  String o;
  for (; *s; s++) {
    if (*s == '"' || *s == '\\') o += '\\';
    if ((uint8_t)*s >= 0x20) o += *s;
  }
  return o;
}

static void handleStatus() {
  if (!authorized()) return;
  Snapshot s;
  portENTER_CRITICAL(&mux);
  s = snap;
  portEXIT_CRITICAL(&mux);
  const uint32_t age = s.ms ? millis() - s.ms : 0xFFFFFFFF;  // the door loop stopped: don't go on repeating its last word
  if (age > 15000) strlcpy(s.state, "unknown", sizeof s.state);
  static char b[2000];  // net task only; kept off its 6 KB stack
  snprintf(b, sizeof b,
           "{\"device\":\"control-board\",\"version\":\"" FW_VERSION "\",\"firmware\":\"" __DATE__ " " __TIME__ "\",\"features\":[%s],\"engaged\":%s,"
           "\"state\":\"%s\",\"detail\":\"%s\",\"position\":\"%s\",\"p\":%d,\"fault\":%s%s%s,"
           "\"presence\":%s,\"occupied\":%s,\"presence_age_ms\":%ld,\"occupied_age_ms\":%ld,\"auto\":%s,\"hold\":%s,\"close_pending\":%s,\"grideye_ok\":%s,"
           "\"status_age_ms\":%lu,\"uptime_s\":%lu,\"motor_current\":%d,\"last_move_peak_current\":%d,\"travel_counts\":%d,"
           "\"travel_inches\":%.2f,\"last_move_effort\":%d,\"effort_current\":%d,\"effort_limit\":%d,\"profile_stored\":%s,"
           "\"closed_end_drift\":%d,\"closed_end_drift_inches\":%.3f,\"closed_end_limit\":%s,"
           "\"motor_current_a\":%.3f,\"last_move_current_a\":%.3f,\"last_move_current_limit_a\":%.3f,"
           "\"settings\":{\"auto_open\":%s,\"auto_close\":%s,\"obstruction_detection\":%s,\"hold_s\":%lu,"
           "\"open_percent\":%.1f,\"open_inches\":%.1f,\"open_counts\":%d,\"expected_travel\":%d,\"expected_travel_inches\":%.2f,\"stall_allowance\":%d,\"stall_allowance_inches\":%.3f,\"presence_threshold\":%.2f,\"occupied_threshold\":%.2f}}",
           s.can_stow ? "\"stow\"" : "", s.engaged ? "true" : "false", s.state, s.detail, s.position, s.p, s.fault[0] ? "\"" : "", s.fault[0] ? jsonEscape(s.fault).c_str() : "null",
           s.fault[0] ? "\"" : "", s.presence ? "true" : "false", s.occupied ? "true" : "false", (long)s.presence_age_ms, (long)s.occupied_age_ms,
           s.auto_mode ? "true" : "false", s.hold ? "true" : "false", s.close_pending ? "true" : "false",
           s.grideye_ok ? "true" : "false",
           (unsigned long)age, (unsigned long)s.uptime_s, s.motor_current, s.last_move_peak, s.travel,
           s.travel_inches, s.last_move_effort, s.effort_current, s.effort_limit, s.profile_stored ? "true" : "false",
           s.closed_end_drift, s.closed_end_drift / 767.0f, s.closed_end_limit ? "true" : "false",
           s.motor_current / 1000.0f, s.last_move_peak < 0 ? -1.0f : s.last_move_peak / 1000.0f,
           s.effort_limit > 0 ? s.effort_limit / 1000.0f : -1.0f,
           s.auto_mode ? "true" : "false", s.auto_close ? "true" : "false", s.obst ? "true" : "false",
           (unsigned long)s.hold_s, s.open_percent, s.open_inches, s.open_counts, s.expected_travel, s.expected_travel_inches, s.stall_allowance, s.stall_allowance / 767.0f, s.presence_th, s.occupied_th);
  web->send(200, "application/json", b);
}

static void handleCmd(Cmd c, bool arg = false, const String *body = nullptr) {
  if (!authorized()) return;
  n_requests++;
  Request r;
  r.matter = false;
  r.cmd = c;
  r.arg = arg;
  r.body[0] = 0;
  if (body) {
    if (body->length() >= sizeof r.body) {
      web->send(413, "application/json", "{\"ok\":false,\"reason\":\"body too long\"}");
      return;
    }
    strlcpy(r.body, body->c_str(), sizeof r.body);
  }
  r.done = false;
  r.ok = false;
  r.reason[0] = 0;
  Request *rp = &r;
  if (xQueueSend(reqq, &rp, 0) != pdTRUE) {
    web->send(503, "application/json", "{\"ok\":false,\"reason\":\"busy\"}");
    return;
  }
  // The door loop answers within a pass (~1 ms). Wait for it: it holds a pointer to r.
  while (!r.done) vTaskDelay(pdMS_TO_TICKS(2));
  String resp = String("{\"ok\":") + (r.ok ? "true" : "false");
  if (r.reason[0]) resp += String(",\"reason\":\"") + jsonEscape(r.reason) + "\"";
  resp += "}";
  web->send(r.ok ? 200 : (c == CMD_SETTINGS ? 400 : 409), "application/json", resp);
}

// Called from the net task once Wi-Fi is up, and then every pass.
static void begin() {
  web = new WebServer(80);
  const char *hdrs[] = {"Authorization"};
  web->collectHeaders(hdrs, 1);
  web->on("/api/status", HTTP_GET, handleStatus);
  web->on("/api/claim", HTTP_POST, handleClaim);
  web->on("/api/matter", HTTP_GET, [] {
    // This door's Matter pairing code, behind the key (docs/API.md).
    if (!authorized()) return;
    Snapshot s;
    portENTER_CRITICAL(&mux);
    s = snap;
    portEXIT_CRITICAL(&mux);
    if (!s.matter_qr[0]) {
      web->send(503, "application/json", "{\"ok\":false,\"reason\":\"the Thread radio hasn't given its pairing code yet\"}");
      return;
    }
    char b[200];
    snprintf(b, sizeof b, "{\"ok\":true,\"qr\":\"%s\",\"manual\":\"%s\",\"window_open\":%s,\"fabrics\":%d}", s.matter_qr,
             s.matter_manual, s.matter_window ? "true" : "false", s.matter_fabrics);
    web->send(200, "application/json", b);
  });
  web->on("/api/matter/open", HTTP_POST, [] { handleCmd(CMD_MATTER_OPEN); });
  web->on("/", HTTP_GET, [] {
    if (prov::ap_on && WiFi.status() != WL_CONNECTED) web->send(200, "text/html", prov::setupPage());
    else web->send_P(200, "text/html", kHome);
  });
  web->on("/setup/scan", HTTP_POST, [] {
    if (!prov::ap_on) { web->send(403, "text/plain", "only on the setup network"); return; }
    web->send(200, "text/html", prov::scanPage());
  });
  web->on("/setup/wifi", HTTP_POST, [] {
    // Only on the setup network (the door has no working Wi-Fi), or with the door's key.
    if (!prov::ap_on && !bearerOk()) { web->send(403, "text/plain", "only on the setup network"); return; }
    String s = web->arg("other").length() ? web->arg("other") : web->arg("ssid");
    if (!s.length() || s.length() > 32 || web->arg("psk").length() > 63) { web->send(400, "text/plain", "network name or password not valid"); return; }
    prov::saveWifi(s, web->arg("psk"));
    web->send(200, "text/html", "<!DOCTYPE html><meta name=viewport content='width=device-width'><p>Joining " + s +
                                    ". This network goes away once the door is on it.</p>");
  });
  web->on("/api/open", HTTP_POST, [] { handleCmd(CMD_OPEN); });
  web->on("/api/close", HTTP_POST, [] { handleCmd(CMD_CLOSE); });
  web->on("/api/stop", HTTP_POST, [] { handleCmd(CMD_STOP); });
  web->on("/api/clear_fault", HTTP_POST, [] { handleCmd(CMD_CLEAR_FAULT); });
  web->on("/api/calibrate", HTTP_POST, [] { handleCmd(CMD_CALIBRATE); });
  web->on("/api/relearn", HTTP_POST, [] { handleCmd(CMD_RELEARN); });
  web->on("/api/settings", HTTP_POST, [] {
    String b = web->arg("plain");
    handleCmd(CMD_SETTINGS, false, &b);
  });
  web->on("/api/auto", HTTP_POST, [] {
    // Body {"on":true} / {"on":false}. Anything else is rejected rather than guessed.
    String b = web->arg("plain");
    b.replace(" ", "");
    if (b.indexOf("\"on\":true") >= 0) handleCmd(CMD_AUTO, true);
    else if (b.indexOf("\"on\":false") >= 0) handleCmd(CMD_AUTO, false);
    else if (authorized()) web->send(400, "application/json", "{\"ok\":false,\"reason\":\"body must be {\\\"on\\\":true|false}\"}");
  });
  web->onNotFound([] {
    cors();
    if (web->method() == HTTP_OPTIONS) {  // a browser's preflight: say what a page may send, nothing else
      web->sendHeader("Access-Control-Allow-Methods", "GET, POST, OPTIONS");
      web->sendHeader("Access-Control-Allow-Headers", "Authorization, Content-Type");
      web->sendHeader("Access-Control-Allow-Private-Network", "true");
      web->sendHeader("Access-Control-Max-Age", "600");
      web->send(204);
      return;
    }
    if (prov::ap_on && !web->uri().startsWith("/api/")) {  // the setup network: every address leads to the setup page
      web->sendHeader("Location", "http://" + WiFi.softAPIP().toString() + "/");
      web->send(302, "text/plain", "");
      return;
    }
    web->send(404, "application/json", "{\"ok\":false,\"reason\":\"not found\"}");
  });
  web->begin();
  MDNS.addService("wayzn-brain", "tcp", 80);
  MDNS.addService("wayzn", "tcp", 80);  // the integration's discovery (docs/API.md)
  MDNS.addServiceTxt("wayzn", "tcp", "model", "boardswap");
  updateTxt();
}
static void poll() {
  if (web) web->handleClient();
}
static void init() { reqq = xQueueCreate(4, sizeof(Request *)); }

}  // namespace api
