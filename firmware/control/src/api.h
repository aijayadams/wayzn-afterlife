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
//   POST /api/key      -> {"ok":true,"token":"..."}: a new key, only encrypted. It replaces the old one when first used
//   POST /api/claim    -> {"ok":true,"token":"..."} (no auth, only encrypted): open while the door is unclaimed, or 2 min after a
//                         5 s hold of the door's button; else 403 (docs/API.md)
//   GET  /             -> the setup page on the setup network; elsewhere where to claim the door
//   POST /api/update, /api/update/part -> new firmware, only encrypted (web_update.h)
//   POST /noise/...    -> the same requests encrypted (docs/API.md, "Encrypted"; ../noise)
// Every other request needs `Authorization: Bearer <the door's key>`; an unclaimed door answers 401 with
// "not claimed". A key that was given out encrypted is only
// taken encrypted. LAN only. mDNS: _wayzn-brain._tcp and _wayzn._tcp (TXT model, claimed) on port 80.
//
// Threading: the HTTP server runs in its own task. It never touches door state: it
// reads a snapshot the door loop publishes, and hands commands to the door loop through a
// queue, and waits for the verdict (the door loop answers within ~1 ms). So every command goes through the same checks
// (and the same single motion() path) as console commands.
#pragma once
#include "presence2.h"
#include <Arduino.h>
#include <WebServer.h>
#include "freertos/queue.h"


#include "provision.h"
#include "talks.h"
#include "web_update.h"
#include "page.h"
#include <miniz.h>  // in the ROM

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
  uint16_t muted_cells = 0;
  uint8_t cell_view = 0;
  ge2::CellView cells;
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
                    CMD_MATTER_OPEN, CMD_UPDATE };  // CMD_UPDATE: arg = nothing moves from now on; or it is over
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

// A request that came encrypted: its body, and the answer until that is encrypted too. Null = in plain.
struct Sealed {
  String body;
  int code = 404;
  String answer = "{\"ok\":false,\"reason\":\"not found\"}";
};
static Sealed *sealed = nullptr;
static void reply(int code, const char *type, const String &body) {
  if (sealed) sealed->code = code, sealed->answer = body;
  else web->send(code, type, body);
}
static String body() { return sealed ? sealed->body : web->arg("plain"); }

static bool bearerOk() {
  if (sealed) return true;
  String h = web->header("Authorization");
  return h.startsWith("Bearer ") && prov::check(h.substring(7));
}
static bool authorized() {
  if (sealed) return true;
  cors();
  if (bearerOk()) return true;
  n_denied++;
  if (prov::claimed && prov::onlyEncrypted()) {
    reply(401, "application/json", "{\"ok\":false,\"reason\":\"this door only takes encrypted requests\",\"noise\":1}");
    return false;
  }
  reply(401, "application/json",
            prov::claimed ? "{\"ok\":false,\"reason\":\"unauthorized\"}" : "{\"ok\":false,\"reason\":\"not claimed\"}");
  return false;
}
static void updateTxt() { MDNS.addServiceTxt("wayzn", "tcp", "claimed", prov::claimed ? "1" : "0"); }
static void giveKey(const String &key, const char *why) {
  if (key.length()) reply(200, "application/json", String("{\"ok\":true,\"token\":\"") + key + "\"}");
  else reply(403, "application/json", String("{\"ok\":false,\"reason\":\"") + why + "\"}");
}
static void handleClaim() {
  if (sealed) {
    const char *why = "";
    giveKey(prov::claim(&why), why);
    updateTxt();
    return;
  }
  cors();
  prov::say->println("# setup: somebody asked for the key without encryption: refused");
  giveKey("", "only encrypted: update what you claim the door with");
}
static void handleNewKey() {
  if (sealed) giveKey(prov::replaceToken(), "");
  else if (authorized()) reply(403, "application/json", "{\"ok\":false,\"reason\":\"only encrypted\"}");
}
static const char kHome[] PROGMEM = R"HTML(<!DOCTYPE html><html><head><meta name=viewport content='width=device-width,initial-scale=1'>
<title>Dog door</title><style>body{font-family:sans-serif;max-width:28em;margin:2em auto;padding:0 1em}</style></head><body>
<h1>Dog door</h1><p>Add it in Home Assistant (Settings, Devices &amp; services), or open the
<a href=https://aijayadams.github.io/wayzn-afterlife/door/>door page</a> and type this door's address there.
Both claim it and talk to it encrypted.</p></body></html>)HTML";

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
  static char b[2300];  // net task only; kept off its 6 KB stack
  static char cells[240];
  ge2::cellsJson(cells, sizeof cells, s.cells);
  snprintf(b, sizeof b,
           "{\"device\":\"control-board\",\"build\":\"board-swap-c5\",\"version\":\"" FW_VERSION "\",\"firmware\":\"" __DATE__ " " __TIME__ "\",\"features\":[%s],\"engaged\":%s,"
           "\"state\":\"%s\",\"detail\":\"%s\",\"position\":\"%s\",\"p\":%d,\"fault\":%s%s%s,"
           "\"presence\":%s,\"occupied\":%s,\"presence_age_ms\":%ld,\"occupied_age_ms\":%ld,\"auto\":%s,\"hold\":%s,\"close_pending\":%s,\"grideye_ok\":%s,"
           "\"status_age_ms\":%lu,\"uptime_s\":%lu,\"motor_current\":%d,\"last_move_peak_current\":%d,\"travel_counts\":%d,"
           "\"travel_inches\":%.2f,\"last_move_effort\":%d,\"effort_current\":%d,\"effort_limit\":%d,\"profile_stored\":%s,"
           "\"closed_end_drift\":%d,\"closed_end_drift_inches\":%.3f,\"closed_end_limit\":%s,"
           "\"motor_current_a\":%.3f,\"last_move_current_a\":%.3f,\"last_move_current_limit_a\":%.3f,"
           "%s,\"settings\":{\"auto_open\":%s,\"auto_close\":%s,\"obstruction_detection\":%s,\"hold_s\":%lu,"
           "\"open_percent\":%.1f,\"open_inches\":%.1f,\"open_counts\":%d,\"expected_travel\":%d,\"expected_travel_inches\":%.2f,\"stall_allowance\":%d,\"stall_allowance_inches\":%.3f,\"presence_threshold\":%.2f,\"occupied_threshold\":%.2f,\"muted_cells\":%u,\"cell_view\":%u}}",
           s.can_stow ? "\"stow\"" : "", s.engaged ? "true" : "false", s.state, s.detail, s.position, s.p, s.fault[0] ? "\"" : "", s.fault[0] ? jsonEscape(s.fault).c_str() : "null",
           s.fault[0] ? "\"" : "", s.presence ? "true" : "false", s.occupied ? "true" : "false", (long)s.presence_age_ms, (long)s.occupied_age_ms,
           s.auto_mode ? "true" : "false", s.hold ? "true" : "false", s.close_pending ? "true" : "false",
           s.grideye_ok ? "true" : "false",
           (unsigned long)age, (unsigned long)s.uptime_s, s.motor_current, s.last_move_peak, s.travel,
           s.travel_inches, s.last_move_effort, s.effort_current, s.effort_limit, s.profile_stored ? "true" : "false",
           s.closed_end_drift, s.closed_end_drift / 767.0f, s.closed_end_limit ? "true" : "false",
           s.motor_current / 1000.0f, s.last_move_peak < 0 ? -1.0f : s.last_move_peak / 1000.0f,
           s.effort_limit > 0 ? s.effort_limit / 1000.0f : -1.0f, cells,
           s.auto_mode ? "true" : "false", s.auto_close ? "true" : "false", s.obst ? "true" : "false",
           (unsigned long)s.hold_s, s.open_percent, s.open_inches, s.open_counts, s.expected_travel, s.expected_travel_inches, s.stall_allowance, s.stall_allowance / 767.0f, s.presence_th, s.occupied_th, (unsigned)s.muted_cells, (unsigned)s.cell_view);
  reply(200, "application/json", b);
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
      reply(413, "application/json", "{\"ok\":false,\"reason\":\"body too long\"}");
      return;
    }
    strlcpy(r.body, body->c_str(), sizeof r.body);
  }
  r.done = false;
  r.ok = false;
  r.reason[0] = 0;
  Request *rp = &r;
  if (xQueueSend(reqq, &rp, 0) != pdTRUE) {
    reply(503, "application/json", "{\"ok\":false,\"reason\":\"busy\"}");
    return;
  }
  // The door loop answers within a pass (~1 ms). Wait for it: it holds a pointer to r.
  while (!r.done) vTaskDelay(pdMS_TO_TICKS(2));
  String resp = String("{\"ok\":") + (r.ok ? "true" : "false");
  if (r.reason[0]) resp += String(",\"reason\":\"") + jsonEscape(r.reason) + "\"";
  resp += "}";
  reply(r.ok ? 200 : (c == CMD_SETTINGS ? 400 : 409), "application/json", resp);
}

// For the door loop, from this task but not from a request.
static bool tell(Cmd c, bool arg, String *why) {
  Request r;
  r.matter = false, r.cmd = c, r.arg = arg, r.body[0] = 0, r.done = false, r.ok = false, r.reason[0] = 0;
  Request *rp = &r;
  if (xQueueSend(reqq, &rp, pdMS_TO_TICKS(1000)) != pdTRUE) return false;
  while (!r.done) vTaskDelay(pdMS_TO_TICKS(2));
  if (why) *why = r.reason;
  return r.ok;
}

// New firmware, only encrypted.
template <typename F> static void handleUpdate(F take) {
  if (!sealed) { cors(); reply(403, "application/json", "{\"ok\":false,\"reason\":\"only encrypted\"}"); return; }
  String answer;
  const int code = take(sealed->body, answer);
  reply(code, "application/json", answer);
}

struct Route {
  const char *path;
  HTTPMethod method;
  void (*handle)();
};
static const Route kRoutes[] = {
    {"/api/status", HTTP_GET, handleStatus},
    {"/api/claim", HTTP_POST, handleClaim},
    {"/api/key", HTTP_POST, handleNewKey},
    {"/api/matter", HTTP_GET, [] {
    // This door's Matter pairing code, behind the key (docs/API.md).
    if (!authorized()) return;
    Snapshot s;
    portENTER_CRITICAL(&mux);
    s = snap;
    portEXIT_CRITICAL(&mux);
    if (!s.matter_qr[0]) {
      reply(503, "application/json", "{\"ok\":false,\"reason\":\"the Thread radio hasn't given its pairing code yet\"}");
      return;
    }
    char b[200];
    snprintf(b, sizeof b, "{\"ok\":true,\"qr\":\"%s\",\"manual\":\"%s\",\"window_open\":%s,\"fabrics\":%d}", s.matter_qr,
             s.matter_manual, s.matter_window ? "true" : "false", s.matter_fabrics);
    reply(200, "application/json", b);
    }},
    {"/api/matter/open", HTTP_POST, [] { handleCmd(CMD_MATTER_OPEN); }},
    {"/api/open", HTTP_POST, [] { handleCmd(CMD_OPEN); }},
    {"/api/close", HTTP_POST, [] { handleCmd(CMD_CLOSE); }},
    {"/api/stop", HTTP_POST, [] { handleCmd(CMD_STOP); }},
    {"/api/clear_fault", HTTP_POST, [] { handleCmd(CMD_CLEAR_FAULT); }},
    {"/api/calibrate", HTTP_POST, [] { handleCmd(CMD_CALIBRATE); }},
    {"/api/relearn", HTTP_POST, [] { handleCmd(CMD_RELEARN); }},
    {"/api/settings", HTTP_POST, [] {
    String b = body();
    handleCmd(CMD_SETTINGS, false, &b);
    }},
    {"/api/update", HTTP_POST, [] { handleUpdate(web_update::begin); }},
    {"/api/update/part", HTTP_POST, [] { handleUpdate(web_update::part); }},
    {"/api/auto", HTTP_POST, [] {
    // Body {"on":true} / {"on":false}. Anything else is rejected rather than guessed.
    String b = body();
    b.replace(" ", "");
    if (b.indexOf("\"on\":true") >= 0) handleCmd(CMD_AUTO, true);
    else if (b.indexOf("\"on\":false") >= 0) handleCmd(CMD_AUTO, false);
    else if (authorized()) reply(400, "application/json", "{\"ok\":false,\"reason\":\"body must be {\\\"on\\\":true|false}\"}");
    }},
};

// `noise`: this comes from a door that speaks encrypted, not from old firmware that doesn't know the path.
static void notIn(const char *why) {
  web->send(401, "application/json", String("{\"ok\":false,\"reason\":\"") + why + "\",\"noise\":1}");
}
// Encrypted conversations: `claim` and `key` start one, `talk` goes on. Inside is a request as without encryption, and
// back comes the code, a line break, and the answer.
static void handleHello(noise::Kind kind) {
  cors();
  if (kind == noise::KEY && !prov::claimed) return notIn("not claimed");
  const String text = web->arg("plain");
  String to = talks::hello(kind, kind == noise::KEY ? prov::tsha : nullptr, text);
  // Or with the key that is to replace it.
  if (!to.length() && kind == noise::KEY && prov::nextHash()) to = talks::hello(kind, prov::nextHash(), text);
  if (to.length()) web->send(200, "text/plain", to);
  else notIn("unauthorized");
}
static void handleTalk() {
  cors();
  String said;
  talks::Conversation *c = talks::open(web->arg("plain"), said);
  if (!c || c->kind == noise::SETUP) {
    web->send(410, "application/json", "{\"ok\":false,\"reason\":\"start again\"}");
    return;
  }
  const int line = said.indexOf('\n'), space = said.indexOf(' ');
  const String method = said.substring(0, space), path = said.substring(space + 1, line < 0 ? said.length() : line);
  Sealed s;
  if (line >= 0) s.body = said.substring(line + 1);
  talks::Conversation mine = *c;  // a new key ends them all, but this one has its answer to come
  if (c->kind == noise::KEY && !prov::used(c->key)) {
    s.code = 409, s.answer = "{\"ok\":false,\"reason\":\"this key no longer works\"}";
  } else if (c->kind == noise::CLAIM && path != "/api/claim") {
    s.code = 401, s.answer = "{\"ok\":false,\"reason\":\"not in this conversation\"}";
  } else {
    sealed = &s;
    for (const Route &r : kRoutes)
      if (path == r.path && method == (r.method == HTTP_GET ? "GET" : "POST") && (c->kind == noise::CLAIM || strcmp(r.path, "/api/claim"))) {
        r.handle();
        break;
      }
    sealed = nullptr;
  }
  const String to = talks::seal(mine, String(s.code) + "\n" + s.answer);
  if (mine.kind == noise::KEY && (!memcmp(mine.key, prov::tsha, 32) || (prov::nextHash() && !memcmp(mine.key, prov::nextHash(), 32)))) *c = mine;
  else c->id = 0;
  web->send(200, "text/plain", to);
}

// The page's encryption, unpacked by the chip's ROM and sent as base64, and then its script. False = no memory.
static bool sendPage() {
  static const char kMiddle[] = "';\n";
  constexpr size_t OUT = TINFL_LZ_DICT_SIZE, TEXT = 1536;
  tinfl_decompressor *z = (tinfl_decompressor *)malloc(sizeof *z);
  uint8_t *out = (uint8_t *)malloc(OUT);
  char *text = (char *)malloc(TEXT + 8);
  const uint8_t *in = kPage, *end = kPage + sizeof kPage;
  uint8_t three[3];
  size_t at = 0, n3 = 0, n = 0, done = 0;
  tinfl_status st = z && out && text ? TINFL_STATUS_HAS_MORE_OUTPUT : TINFL_STATUS_FAILED;
  if (z) tinfl_init(z);
  auto flush = [&] { if (n) web->sendContent(text, n), n = 0; };
  auto four = [&] {  // three bytes as four letters; what is missing at the end as "="
    static const char A[] = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    for (size_t i = n3; i < 3; i++) three[i] = 0;
    text[n++] = A[three[0] >> 2];
    text[n++] = A[(three[0] & 3) << 4 | three[1] >> 4];
    text[n++] = n3 > 1 ? A[(three[1] & 15) << 2 | three[2] >> 6] : '=';
    text[n++] = n3 > 2 ? A[three[2] & 63] : '=';
    n3 = 0;
  };
  while (st == TINFL_STATUS_HAS_MORE_OUTPUT) {
    size_t from = end - in, to = OUT - at;
    st = tinfl_decompress(z, in, &from, out, out + at, &to, 0);
    in += from;
    for (size_t i = at; i < at + to; i++) {
      if (done++ < PAGE_MODULE) {
        three[n3++] = out[i];
        if (n3 == 3 || done == PAGE_MODULE) four();
        if (done == PAGE_MODULE) memcpy(text + n, kMiddle, 3), n += 3;
      } else {
        text[n++] = out[i];
      }
      if (n >= TEXT) flush();
    }
    at = (at + to) % OUT;
  }
  flush();
  free(z), free(out), free(text);
  return st == TINFL_STATUS_DONE;
}
// For a test without leaving the network: -DSETUP_AT_HOME serves the setup page there too.
static bool settingUp() {
#ifdef SETUP_AT_HOME
  return true;
#else
  return prov::ap_on;
#endif
}
// The setup network's page, and what it sends: the network's name, a zero byte and the password, encrypted.
static void setupPage() {
  static const char kEnd[] = "</script></body></html>";
  const String head = prov::setupPage();
  web->setContentLength(head.length() + (PAGE_MODULE + 2) / 3 * 4 + 3 + PAGE_SCRIPT + strlen(kEnd));
  web->send(200, "text/html", head);
  if (sendPage()) web->sendContent(kEnd);
  else web->client().stop();  // half a page: the phone says so, and loads it again
}
static void handleJoin() {
  String said;
  talks::Conversation *c = settingUp() ? talks::open(web->arg("plain"), said) : nullptr;
  if (!c || c->kind != noise::SETUP) { web->send(400, "text/plain", "The encryption failed. Reload the page and try again."); return; }
  const int zero = said.indexOf('\0');
  const String name = said.substring(0, zero), password = zero < 0 ? "" : said.substring(zero + 1);
  const bool good = zero > 0 && name.length() <= 32 && (!password.length() || (password.length() >= 8 && password.length() <= 63));
  web->send(200, "text/plain", talks::seal(*c, good ? "ok" : "This network name or password can't be right: a password has 8 to 63 characters."));
  c->id = 0;
  if (!good) return;
  delay(300);  // the answer goes out before the radio changes channel
  prov::say->println("# setup: a network came encrypted");
  prov::saveWifi(name, password);
}

// Called from the net task once Wi-Fi is up, and then every pass.
static void begin() {
  web = new WebServer(80);
  web_update::hold = [](String &why) { return tell(CMD_UPDATE, true, &why); };
  web_update::release = [] { tell(CMD_UPDATE, false, nullptr); };
  prov::on_new_key = talks::endAll;
  const char *hdrs[] = {"Authorization"};
  web->collectHeaders(hdrs, 1);
  for (const Route &r : kRoutes) web->on(r.path, r.method, r.handle);
  web->on("/noise/key", HTTP_POST, [] { handleHello(noise::KEY); });
  web->on("/noise/claim", HTTP_POST, [] { handleHello(noise::CLAIM); });
  web->on("/noise/talk", HTTP_POST, handleTalk);
  web->on("/", HTTP_GET, [] {
#ifdef SETUP_AT_HOME
    if (web->hasArg("setup")) return setupPage();
#endif
    if (prov::ap_on && WiFi.status() != WL_CONNECTED) setupPage();
    else web->send_P(200, "text/html", kHome);
  });
  web->on("/setup/scan", HTTP_POST, [] {
    if (!prov::ap_on) { web->send(403, "text/plain", "only on the setup network"); return; }
    web->send(200, "text/html", prov::scanPage());
  });
  web->on("/setup/hello", HTTP_POST, [] {
    const String to = settingUp() ? talks::hello(noise::SETUP, nullptr, web->arg("plain")) : String();
    web->send(to.length() ? 200 : 400, "text/plain", to);
  });
  web->on("/setup/join", HTTP_POST, handleJoin);
  web->on("/setup/says", HTTP_POST, [] {  // how the page gets on in this phone
    String said = web->arg("plain").substring(0, 180);
    for (unsigned i = 0; i < said.length(); i++)
      if (said[i] < ' ' || said[i] > '~') said.setCharAt(i, '?');
    if (settingUp()) prov::say->printf("# setup: page: %s\n", said.c_str());
    web->send(200, "text/plain", "");
  });
  web->on("/setup/wifi", HTTP_POST, [] {  // the older page's form
    web->send(403, "text/plain", "a network is only taken encrypted here: use the page");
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
  MDNS.addServiceTxt("wayzn", "tcp", "noise", "1");
  updateTxt();
}
static void poll() {
  if (!web) return;
  web_update::poll();
  web->handleClient();
}
static void init() { reqq = xQueueCreate(4, sizeof(Request *)); }

}  // namespace api
