# Local API

The door serves a small HTTP API on your own network, on port 80. The [`wayzn`](https://github.com/aijayadams/wayzn) Home
Assistant integration and the [door page](https://aijayadams.github.io/wayzn-afterlife/door/) both use it. The ESP32 Add-on
and the Board swap serve the same API; [the differences](#differences-on-the-board-swap) are listed below. New fields are only
ever added.

- **Address:** `wayzn-esp.local` (ESP32 Add-on) or `wayzn-control.local` (Board swap). The door announces itself as
  `_wayzn._tcp` with `model=addon|boardswap` and `claimed=0|1`, and with `noise=1` if it can talk
  [encrypted](#encrypted).
- **Key:** every request needs the door's key, and goes [encrypted](#encrypted). Without the key: `401` with
  `{"ok":false,"reason":"unauthorized"}`, or `"not claimed"` while the door has no key yet.
- **In plain:** a key from firmware that couldn't encrypt (up to 2026.12.23) also works in an ordinary request, with
  `Authorization: Bearer <the door key>`, until it is replaced. A key that was given out encrypted never does: `401` with
  `"noise":1`.

In this page, *the STM* is the motor controller on Wayzn's board, *the brain* is the ESP32 wired to it, and *the Grid-EYE* is
the thermal sensor.

## Requests

| Request | Reply | Notes |
|---|---|---|
| `GET /api/status` | `200` JSON, below | |
| `POST /api/open` | `200 {"ok":true}` | **Always accepted** (never lock a dog out). Holds the door open (no auto-close) until `/api/close` or a close from the door's button; the hold survives an ESP32 software reset. Unknown position: drives fully open (`disengage`). |
| `POST /api/close` | `200 {"ok":true}`, `200 {"ok":true,"reason":"waiting for the doorway to clear"}`, or `409 {"ok":false,"reason":"…"}` | If the doorway is occupied, the close is accepted and runs once the doorway has been clear for 3 s; it expires after 5 min and is cancelled by any open or a fault (`close_pending` in the status). Refused (409) when a fault is latched, the position is only inferred, or the Grid-EYE isn't reading (or is warming up, 90 s after a cold start). With the position unknown it runs the calibration instead (`/api/calibrate` checks), which ends closed. Closed or closing already: `200` with a reason. |
| `POST /api/stop` | `200 {"ok":true}` | |
| `POST /api/clear_fault` | `200 {"ok":true}` | Clears a latched fault (the door holds itself open until then). |
| `POST /api/calibrate` | `200 {"ok":true}` or `409 {"ok":false,"reason":"…"}` | Runs the calibration (`auto_zero`) now: ~90 s, the door moves (retracts fully, then closes). Refused when a fault is latched, the doorway isn't clear, the Grid-EYE isn't reading, or the door is moving, calibrating or being configured. Releases an HA hold. |
| `POST /api/relearn` | `200 {"ok":true}` or `409` while the door moves | The Grid-EYE detector takes the next 2 s of frames as the empty doorway. Use only with the doorway clear. The door does this itself when the whole view drifts warm while reading occupied (closed or position unknown only). |
| `POST /api/settings` body: any subset of `settings` below | `200 {"ok":true}` or `400 {"ok":false,"reason":"…"}` | All keys are validated first, then all are applied (or none). Unknown keys, wrong types and out-of-range values are rejected, never clamped. Saved on the door; every change is logged. |
| `POST /api/auto` body `{"on":true}` / `{"on":false}` | `200 {"ok":true}`, `400` on any other body | Grid-EYE auto-open (and its auto-close) on/off. Saved on the door. HA's open/close work either way. |

Commands are acknowledged in 0.1-0.2 s, before the door has moved. Poll `/api/status` to follow the move.

## Status

`GET /api/status`:

```json
{"version":"2026.12.21","state":"closed","detail":"closed","position":"known","p":-75,"fault":null,
 "presence":false,"occupied":false,"auto":true,"hold":false,"grideye_ok":true,
 "status_age_ms":6847,"uptime_s":14,
 "settings":{"auto_open":true,"auto_close":true,"obstruction_detection":true,"hold_s":15,
  "open_percent":45.2,"open_inches":8.0,"open_counts":-6136,"presence_threshold":1.00,"occupied_threshold":0.60,"muted_cells":0,"cell_view":0,
  "move_after_power_cut":true,"need_arm_sensor":false},
 "cell_heat":[0.05,0.11,0.00,0.08,0.02,0.10,0.07,0.00,1.32,0.84,0.09,0.03,0.12,0.06,0.00,0.04],
 "cell_dogs":[0,0,0,0,0,0,0,0,7,9,0,0,1,2,0,0]}
```

- `version`: the release this firmware is, such as `2026.12.21`; empty if it was built from source.
- `build`: which firmware this is, as its release files are named: `esp32-addon` or `board-swap-c5` (up to 2026.12.28 also `board-swap-c5-rust`). A door that
  says it takes [updates from a web page](#updates-from-a-web-page).
- `state`: `open` | `closed` | `opening` | `closing` | `unknown`. `unknown` when there is
  no STM status in the last 15 s, or the STM is unconfigured/calibrating/failed: never a guess.
  An obstruction reversal reads `opening`.
- `detail`: the brain's internal phase (`reversing`, `calibrating`, `open-failed`, …).
- `position`: `known` (zeroed) | `inferred` | `unknown`. `p`: encoder position (closed ≈ -73,
  open ≈ -6190).
- `presence_age_ms`, `occupied_age_ms`: milliseconds since presence / occupied was last true; `-1` if not since boot. A poller can use these to see a visit shorter than its poll interval.
- `close_pending`: a close is waiting for the doorway to clear.
- `travel_counts`, `travel_inches`: full travel as the motor controller last measured it (`travel_inches` -1 if none).
- `profile_stored`: the brain has a copy of the STM's learned effort profile (read back after a good calibration, kept in NVS, sent after every STM boot).
- `fault`: `null` or the latched fault (the door is then held open).
- `presence` (someone wants out: the Grid-EYE detector's presence level, what auto-open acts on),
  `occupied` (doorway not clear; blocks closing and reverses a close; also true during the sensor's 90 s warm-up),
  `auto` (auto-open on or off), `hold` (opened on request, so it stays open), `grideye_ok` (the sensor is reading).
  `presence` implies `occupied`. How they work: [DETECTION.md](DETECTION.md).
- `last_move_effort`: the highest motor effort of the last move, in % of the STM's own current
  limit at that moment (from its move summaries; the limit follows the learned profile). Over 100 %
  for ~350 ms is the STM's own overcurrent reversal. -1 until a move. `effort_current`,
  `effort_limit`: the raw values behind it.
- `motor_current`: live motor current in mA (~30 at rest, ~450-800 while moving). `last_move_peak_current`:
  peak of the last move, mA (-1 until a move). `effort_current`, `effort_limit` are mA too.
- `motor_current_a`, `last_move_current_a` (peak of the last move), `last_move_current_limit_a` (the
  STM's limit at the move's highest effort): the same in amps (-1 until a move). A normal close ends
  ~0.40 A; the STM's obstruction limit is ~0.67 A.
- `cell_heat`: how much warmer than the empty doorway each of the 16 cells is (its warmest pixel, smoothed, in reference-pixel °C),
  muted ones too, without warmth that is only left behind. `[]` while the sensor isn't reading or is still learning.
- `cell_dogs`: how often each cell was warm when `presence` began, since the ESP32 started. Muted cells don't count.
- `status_age_ms`: age of the last STM status line. `uptime_s`: ESP32 uptime.
- `settings`: the current settings, below.

## Settings

In `/api/status` under `settings`; written with `POST /api/settings`:

| Key | Type, range | Meaning |
|---|---|---|
| `auto_open` | bool | Grid-EYE auto-open (same as `/api/auto`) |
| `auto_close` | bool | after a presence open, close once the doorway has been clear for `hold_s` (only while `auto_open` is on) |
| `obstruction_detection` | bool | Grid-EYE "occupied" blocks closing and reverses a close. On the Board swap not in the last 5 cm, nor in the first close after a power cut, where only the motor current stops the door. Off leaves only the motor-current limit (logged as a warning) |
| `hold_s` | 3..600 | seconds the doorway must be clear before an auto-close |
| `open_percent` | 15 or more | open position as % of full travel. More than the door can do is as far as it goes: 95 % on the ESP32 Add-on. A new door starts at 16 in, or as far as it goes if that is less |
| `open_inches` | 15 % of the travel or more | the same, in inches of door opening (767 counts per inch; 8.0 = -6136) |
| `open_counts` | the same, negative | the same, in encoder counts (exact) |
| `presence_threshold` | 0.5..10 | detector score (summed smoothed rise over the per-pixel floor, in reference-pixel °C) that means "a dog wants out" (lower = more sensitive); presence drops at half of it. Default 1.0: dogs at the door score 1.5-7, a person 9-17, the empty doorway <= 0.25 (hence the 0.5 floor: noise must not open the door) |
| `occupied_threshold` | 0.4..0.6 | the safety level: the smoothed rise of a single pixel (reference-pixel °C) that means the doorway is not clear; cleared at 3/4 of it after 3 s quiet. Default **and maximum** 0.6: it can only be made more sensitive. Other values are rejected ([why](DETECTION.md#the-two-levels)) |
| `muted_cells` | whole number, 0..65534 | cells of the thermal sensor's view that count for nothing: heat there neither opens the door nor holds back or reverses a close ([what to know first](DETECTION.md#muted-cells)). Bit c = cell c, 4 to a row, numbered row by row like the pixels. 0 = none. All 16 (65535) is rejected |
| `cell_view` | 0, 1 or 2 | what the 16 cells cover. 0: the whole view, 2 x 2 pixels a cell. 1 or 2: only the sensor's pixel columns 0-3 or 4-7, 1 wide and 2 high, and the other half counts for nothing, for a sensor half of whose view the door fills. A new door starts with 1: columns 4-7 see the door itself. A change turns every cell back on unless `muted_cells` comes with it, and starts `cell_dogs` anew |
| `move_after_power_cut` | bool | Board swap only. On (the default): after a power cut the door opens all the way by itself, to find its position, and closes again only if `auto_open` and `auto_close` are both on, or when asked. Off: it stays where it is, with `position` `unknown`, until somebody asks for a move or presses the button, or a dog wants out while `auto_open` is on. That first move still opens it all the way, also when it was asked to close |
| `need_arm_sensor` | bool | Board swap only. Off (the default): if the tilt sensor stops answering, the door goes on as if the arm were where it was last seen. On: once the sensor has said nothing believable for 3 s, the door's button is the only thing that starts a move. `open`, `close` and `calibrate` get `409`, **also with a dog outside**, and a close that was waiting is off. A move under way is finished, and a close that meets something still opens again |
| `noise_c` | 0.2..2 | accepted for old clients and ignored |
| `expected_travel` | 0, or 2000..40000 | the door's full travel in encoder counts: a calibration measuring more than 2 % off is rejected and retried, and the travel used to zero as closed when the STM restarts at the closed end mid-calibration (0 = none: no check, and that zero isn't inferred) |
| `expected_travel_inches` | 0, or 2.6..52.1 | the same, in inches (767 counts per inch) |
| `stall_allowance`, `stall_allowance_inches` | 0..200 counts, 0..0.26 in | when a calibration ends by stalling at the closed end, that spot is zeroed this far further closed than a normal close's end (-72), so later closes stop short of it. 0 = zero it at -72, which can make closes reverse at the very end |
| `closed_end_drift`, `closed_end_drift_inches`, `closed_end_limit` | read-only, 0..230 counts, 0..0.30 in, bool | how far the closed end has been moved out since the last calibration, following the motor effort at the closed rest (`src/closed_end.h`); under ~14 counts the door still closes onto the seal, only pushing less; above that it rests about (drift - 14) counts short of it and still reads closed. `closed_end_limit` true = at 230: the door needs a look and a calibration |

## Setup and the key

For owners: [PAIRING.md](PAIRING.md).

- `POST /api/claim`, only [encrypted](#encrypted): `200 {"ok":true,"token":"<52 characters>"}` while the door is unclaimed (new,
  or after a factory reset), or for 2 minutes after a 5 s hold of the setup button. Otherwise
  `403 {"ok":false,"reason":"claimed: hold the ... button 5 s to claim it again"}`. A claim replaces the key: the old
  one gets `401` from then on. In plain it answers `403`.
- `POST /api/key`, only encrypted and with the present key: `200 {"ok":true,"token":"<52 characters>"}`, a new key. The old one
  works until the new one is first used, which has to be within 2 minutes; so a new key that got lost on the way changes
  nothing. Store it before using it.
- `GET /`: on the setup network, the Wi-Fi setup page; otherwise a page that says where to claim the door.
- The setup page sends the network's name and password [encrypted](#encrypted), or not at all.
- The key is also what updates and the [console](#the-console-updates-and-the-log) need.
- The door makes the key with its hardware random number generator and stores only a hash of it.
- Until the door is claimed, it takes no updates over the air.

## Encrypted

Requests go encrypted with [Noise](https://noiseprotocol.org): neither the key nor anything else can be read on the way
([how it works, with pictures](ENCRYPTION.md)). A
door that can announces `noise=1`; older firmware answers `404` to `/noise/...`. Messages go as the bodies of ordinary `POST`
requests, written in hexadecimal. [`tools/door.py`](../tools/door.py) does it from a computer:
`tools/door.py <door address> ask GET /api/status`.

1. **Start.** `POST /noise/key` with the first handshake message. The answer is 8 digits, the conversation's number, and then
   the door's handshake message. Both messages carry no payload. `401` with `"noise":1` = another key,
   or the door has none yet (`not claimed`).
2. **Ask.** `POST /noise/talk` with the number and then the encrypted request: `POST /api/settings`, a line break, and the
   body. The answer, encrypted, is the code, a line break, and the body, as in the tables above.
3. One request at a time: each message counts. `410` = the door doesn't know the conversation any more (it restarted, or a
   message got lost): start again. It keeps the last 10.

| Start with | Noise protocol | Prologue | For |
|---|---|---|---|
| `/noise/key` | `Noise_NNpsk0_25519_ChaChaPoly_SHA256`, the pre-shared key is the SHA-256 of the door key's text | `wayzn door key 1` | Everything under `/api/` |
| the [console](#the-console-updates-and-the-log) | the same | `wayzn door line 1` | The console, updates and the log |
| `/noise/claim` | `Noise_NN_25519_ChaChaPoly_SHA256` | `wayzn door claim 1` | Only `POST /api/claim` |
| `/setup/hello`, on the setup network | `Noise_NN_25519_ChaChaPoly_SHA256` | `wayzn door setup 1` | The setup page: `/setup/join` takes the network's name, a zero byte, and the password |

- With the key, both sides prove that they have it. Without one (claiming and setup) nobody can listen in, but somebody
  who sits between the two and pretends to each to be the other isn't noticed.
- Once a door has answered encrypted, a client should never send it the key in plain again: something that pretends to be an
  older door would get it.
- A key has to be long and random, as the door makes them: a short one could be guessed from a recorded handshake.

## The console, updates and the log

One connection to port 23 does all three. `tools/door.py` is the other side of it:

```
pip install noiseprotocol
export WAYZN_DOOR_KEY=<the door key>
tools/door.py <door address>                       # the console; ? lists the commands
tools/door.py <door address> update <file>.bin     # new firmware
tools/door.py <door address> log --to 127.0.0.1    # its log, passed on to a syslog server
```

- The first line is `noise ` and the first handshake message in hexadecimal. The door answers with a line: its own.
- After that both sides send messages: two bytes for the length (the high one first), then that many encrypted bytes, at most
  2064. The first is `hello`; the door greets, and from then on each message is a command, and what comes back is text.
- `update <size> <MD5>`: the door says `update: go`, takes the firmware in the messages that follow, checks it, says `update: ok`
  and restarts. Otherwise `update: failed: ` and why. Refused while the door moves.
- `log`: the door says `log: go`, and then sends every event as a line of syslog (RFC 5424). One reader at a time.
- With a key that still works in plain, `nc <door address> 23` and `auth <the door key>` is the console too, ArduinoOTA's
  `espota.py` can update it, and the log can go to a syslog server over UDP.

## Updates from a web page

A browser can't open the console's connection, so an update can also come in [encrypted](#encrypted) requests. In plain they get `403`.

- `POST /api/update` body `{"size":<bytes>,"md5":"<32 digits>"}`: `200 {"ok":true,"part":2048,"at":0}`, or `409` with a reason, as while the
  door moves. The same update again goes on where it was (`at`); another one takes its place.
- `POST /api/update/part`, the body: where the part begins, a line break, and up to `part` bytes of the file as they are. `200` with the new
  `at`. After the last one the door checks everything, says `"done":true`, and restarts with it. `409` with `at` = go on there; `409`
  without = it is over, and `reason` says why.
- A door that hears nothing for 20 s forgets it, and goes on with the firmware it has.
- On the Board swap nothing moves meanwhile, also not for a dog. On the ESP32 Add-on the door goes on working, and the restart waits for
  it to be still.

The files for this are on the branch [`latest-firmware`](https://github.com/aijayadams/wayzn-afterlife/tree/latest-firmware), as a web
page may not load them from a release. `latest.json` there says which release they are, and each file's size and MD5 by `build`.

## Matter pairing (Board swap)

- `GET /api/matter`: `200 {"ok":true,"qr":"MT:...","manual":"<11 digits>","window_open":false,"fabrics":1}`, the
  door's own pairing code (made by its Thread radio, `firmware/matter-door/pairing.h`), whether pairing is open, and
  how many controllers it is paired with. `503` with a reason until the radio has said its code. The ESP32 Add-on
  has no Matter: `404` (its experimental Matter build answers the same as the Board swap).
- `POST /api/matter/open`: opens pairing for 15 minutes (as a 5 s hold of the door's button does). Over Bluetooth
  and the network while unpaired; over the network (Thread) once paired, for a second controller.
- `POST /api/matter/forget`: forgets every Matter pairing and the Thread network, restarts the Thread radio and opens pairing
  for 15 minutes, over Bluetooth. The pairing code stays the same. It answers at once and takes some seconds: `GET /api/matter` then says
  `"fabrics":0`. `409` until the radio has said its code; `404` on older firmware and on the ESP32 Add-on.

## Differences on the Board swap

The Board swap drives the motor itself, so some things differ:

| | On the control board |
|---|---|
| `p` | 0 = closed, negative towards open (fully open is about -13,400) |
| `position` | `known` or `unknown`, never `inferred`. After a power cut it touches the open end and knows again, by itself or when asked (`move_after_power_cut`) |
| `POST /api/close` with the position unknown | Finds the open end first, then closes |
| `POST /api/calibrate` | Finds the open end and the closed door again and learns the normal current: about 3 minutes, two full closes and opens, then closes. Refused as on the ESP32 Add-on |
| `open_percent`, `open_inches`, `open_counts` | As far as it goes is fully open (100 %) |
| `last_move_effort` | How close the move came to "something in the way": the highest rise in current, in % of the rise that would have stopped it. 100 = it stopped. A door open on the Board swap keeps going through a push (a dog shoving the panel), so there it can be over 100 without stopping. `effort_current` and `effort_limit` are the mA at that moment and the mA that would have stopped it |
| `expected_travel` | Checked by a calibration started from Home Assistant: a closed position more than 2 % off is not saved |
| `stall_allowance` | Stored and reported, not used |
| `closed_end_drift`, `closed_end_limit` | Always 0 and false |
| A close that meets heat | Opens again; if it was asked for, it tries again once the doorway has been clear for `hold_s`, within the same 5 minutes |
| A close that meets something solid | Opens again and sets `hold`: it stays open until somebody asks for a close |
| Stopped partway | `open` with `detail` `partly-open` if the gap is over 15 % of the travel, else `unknown` |
| `fault` | Could not open after 3 tries; 3 reversals in 2 minutes; 10 openings for a dog in 15 minutes. A press of the door's button clears it too |
| `POST /api/open`, `close`, `calibrate` with the arm swung up | Refused (409, with the reason). Once the arm is down again, `close` and `calibrate` stay refused until the button is pressed or an `open` comes |
| `status_age_ms` | Time since the door's control loop last reported (normally under 0.2 s) |

A new Board swap door first has to learn the door it is in. The [door page](#from-a-web-page) does it with two buttons, `arm` and `door`. **Both
move the door at once.** They answer when it starts (`200`) or won't (`409` with the reason: the arm is in the
wrong place, or the door is set up already). The doorway's sensor doesn't count here, because it turns with the arm: whoever
starts them has to watch the doorway; the fields below say how it goes.

| Request | |
|---|---|
| `POST /api/setup/arm` | With the arm swung **up**, off the panel: finds how far the arm goes. Refused with the arm down |
| `POST /api/setup/again` | Turns the door off, so that it can be taught again. It doesn't move, not even for a dog, until `setup/door` is done or `setup/cancel` |
| `POST /api/setup/cancel` | Turns it back on with what it knew. Refused if the arm turned out to go a different way: teach it then. The door may move, to find its place |
| `POST /api/setup/door` | Then, with the arm **down** on the panel: finds the closed door, learns the normal motor current and how the arm hangs, and turns the door on |

Fields only the Board swap sends. If one is missing, the door is an ESP32 Add-on:

| Field | |
|---|---|
| `device` | `control-board`. The ESP32 Add-on doesn't send it |
| `firmware` | When the firmware was built |
| `features` | What this door can do beyond the ESP32 Add-on, as a list. `stow` = it can tell that the arm is swung up |
| `set_up` | `false` = a new door that hasn't learned the door it is in, or one that is to be taught again. It then refuses every move except the two below |
| `arm_measured` | The first half of that is done |
| `setting_up` | Which half goes on now, `"arm"` or `"door"`, else `null`. `detail` is `calibrating` meanwhile, and `POST /api/stop` ends it |
| `arm` | `"up"` = swung up, off the panel; `"down"`; `null` = the tilt sensor doesn't answer. Works on a new door too |
| `setup_failed` | Why the last try gave no result, in words for the owner, else `null`. Forgotten at a restart |
| `staying_put` | Why the door doesn't move by itself now, in words for the owner, if `move_after_power_cut` or `need_arm_sensor` is what keeps it; else `null` |
| `engaged` | `false` from when the arm is swung up until it is down and the button is pressed: `state` is then `unknown` and `detail` is `stowing`, `stowed` or `press-button`. The status is fresh all the same, so settings and sensors stay valid |

## From a web page

**[aijayadams.github.io/wayzn-afterlife/door](https://aijayadams.github.io/wayzn-afterlife/door/)** is a control page
for the door: open, close, stop, auto open, the sensors, the settings and a recalibrate button. It is one HTML
file ([tools/door-app](../tools/door-app/index.html)) that talks to this API from your browser. The door's
address and token are kept in that browser and sent only to the door. Add `?demo` to try it on a simulated door.

- The firmware answers a browser's cross-origin check: every reply carries `Access-Control-Allow-Origin: *`,
  and an `OPTIONS` request to any path gets `204` saying that `GET` and `POST` with the `Authorization` and
  `Content-Type` headers are allowed. The token is still required for everything else.
- What it sends to the door is encrypted (above), with [this module](../firmware/control-rs/setup-page).
- The page is served over HTTPS and the door speaks HTTP. Chrome and Edge (142 or later) allow that for
  a device on your own network, after asking for the "local network" permission. Safari and Firefox block
  it; there, save the page and open the saved copy.

## In Home Assistant

In Home Assistant, the [`wayzn`](https://github.com/aijayadams/wayzn) integration's local mode turns this
API into a door with its controls, sensors and settings:

<p align="center"><img src="images/ha-controls.png" width="380" alt="The door in Home Assistant. Controls: open and close, auto open, clear fault. Sensors: fault, obstruction, presence. Configuration: auto close, expected travel, hold open time, obstruction detection, occupied threshold, open position in inches, presence threshold. Diagnostic: last move effort, travel"></p>
