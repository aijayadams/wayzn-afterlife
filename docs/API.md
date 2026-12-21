# wayzn-brain local API (for Home Assistant)

Served by the door's ESP32 (`firmware/brain/src/api.h`) on port 80, LAN only, plain HTTP.
mDNS services `_wayzn-brain._tcp` and `_wayzn._tcp` (TXT `model=addon|boardswap`, `claimed=0|1`), host
`wayzn-esp.local`. Every request needs `Authorization: Bearer <the door key>`; otherwise `401` with
`{"ok":false,"reason":"unauthorized"}`, or `"not claimed"` while the door has no key yet.

## Setup and the key

How an owner gets the key: [PAIRING.md](PAIRING.md). The design: [SETUP-DESIGN.md](SETUP-DESIGN.md).

- `POST /api/claim`, no `Authorization`: `200 {"ok":true,"token":"<52 characters>"}` while the door is unclaimed (new,
  or after a factory reset), or for 2 minutes after a 5 s hold of the setup button. Otherwise
  `403 {"ok":false,"reason":"claimed: hold the ... button 5 s to claim it again"}`. A claim replaces the key: the old
  one gets `401` from then on. Firmware from before this answers `404`; its token is the `api_token` it was built with.
- `GET /`: on the setup network, the Wi-Fi setup page; otherwise a small page that can claim the door.
- `POST /setup/wifi` (form fields `ssid` or `other`, and `psk`): only on the setup network, or with the key.
- The key is also the over-the-air update password and the console's `auth` line.

## Matter pairing (Board swap)

- `GET /api/matter`: `200 {"ok":true,"qr":"MT:...","manual":"<11 digits>","window_open":false,"fabrics":1}`, the
  door's own pairing code (made by its Thread radio, `firmware/matter-door/pairing.h`), whether pairing is open, and
  how many controllers it is paired with. `503` with a reason until the radio has said its code. The ESP32 Add-on
  has no Matter: `404` (its experimental Matter build answers the same as the Board swap).
- `POST /api/matter/open`: opens pairing for 15 minutes (as a 5 s hold of the door's button does). Over Bluetooth
  and the network while unpaired; over the network (Thread) once paired, for a second controller.

## Board swap: the same API on our own control board

The [control board firmware](../firmware/control/) serves this same API, field for field, so the `wayzn` integration and
the web page drive either board. This document stays the contract for both: change them together, and keep new fields
additive. The board's host is `wayzn-control.local`. What differs there, because it drives the motor itself:

| | On the control board |
|---|---|
| `p` | 0 = closed, negative towards open (fully open is about -13,400) |
| `position` | `known` or `unknown`, never `inferred`. After a power cut it touches the open end and knows again |
| `POST /api/close` with the position unknown | Finds the open end first, then closes |
| `POST /api/calibrate` | Finds the open end and the closed door again and learns the normal current: about 3 minutes, two full closes and opens, then closes. Refused as on the ESP32 Add-on |
| `open_percent`, `open_inches`, `open_counts` | Up to fully open (100 %), which is also the default |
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

Fields only the control board sends. A client must treat a missing one as "ESP32 Add-on":

| Field | |
|---|---|
| `device` | `control-board`. The ESP32 Add-on doesn't send it |
| `firmware` | When the firmware was built |
| `features` | What this door can do beyond the ESP32 Add-on, as a list. `stow` = it can tell that the arm is swung up |
| `engaged` | `false` from when the arm is swung up until it is down and the button is pressed: `state` is then `unknown` and `detail` is `stowing`, `stowed` or `press-button`. The status is fresh all the same, so settings and sensors stay valid |

## From a web page

**[aijayadams.github.io/wayzn-afterlife/door](https://aijayadams.github.io/wayzn-afterlife/door/)** is a control page
for the door: open, close, stop, auto open, the sensors, the settings and a recalibrate button. It is one HTML
file ([tools/door-app](../tools/door-app/index.html)) that talks to this API from your browser. The door's
address and token are kept in that browser and sent only to the door. Add `?demo` to try it on a simulated door.

- The firmware answers a browser's cross-origin check: every reply carries `Access-Control-Allow-Origin: *`,
  and an `OPTIONS` request to any path gets `204` saying that `GET` and `POST` with the `Authorization` and
  `Content-Type` headers are allowed. The token is still required for everything else.
- The page is served over HTTPS and the door speaks plain HTTP. Chrome and Edge (142 or later) allow that for
  a device on your own network, after asking for the "local network" permission. Safari and Firefox block
  it; there, save the page and open the saved copy.

In Home Assistant, the [`wayzn`](https://github.com/aijayadams/wayzn) integration's local mode turns this
API into a door with its controls, sensors and settings:

<p align="center"><img src="images/ha-controls.png" width="380" alt="The door in Home Assistant. Controls: open and close, auto open, clear fault. Sensors: fault, obstruction, presence. Configuration: auto close, expected travel, hold open time, obstruction detection, occupied threshold, open position in inches, presence threshold. Diagnostic: last move effort, travel"></p>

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

Commands are acknowledged in ~0.1-0.2 s (measured); the move itself takes ~5-8 s (open to
-6193 in ~6 s, close to -73 in ~8 s). Poll `/api/status` to follow it.

`/api/status`:

```json
{"state":"closed","detail":"closed","position":"known","p":-75,"fault":null,
 "presence":false,"occupied":false,"auto":true,"hold":false,"grideye_ok":true,
 "status_age_ms":6847,"uptime_s":14,
 "settings":{"auto_open":true,"auto_close":true,"obstruction_detection":true,"hold_s":15,
  "open_percent":45.2,"open_inches":8.0,"open_counts":-6136,"presence_threshold":1.00,"occupied_threshold":0.60}}
```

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
  `occupied` (doorway not clear; blocks closing, reverses a close: the detector's occupied level, or
  the sensor's 90 s warm-up after a cold start), `auto` (local Grid-EYE auto-open/close), `hold`
  (opened by HA, held), `grideye_ok`. Both come from one detector (`firmware/brain/src/presence2.h`,
  docs/DETECTION-RESEARCH.md); `presence` implies `occupied`.
- `last_move_effort`: the highest motor effort of the last move, in % of the STM's own current
  limit at that moment (from its move summaries; the limit follows the learned profile). Over 100 %
  for ~350 ms is the STM's own overcurrent reversal. -1 until a move. `effort_current`,
  `effort_limit`: the raw values behind it.
- `motor_current`: live motor current in mA (the STM's `H` / `c`; decoded from its firmware, 1.1 V/A
  sense chain, docs/STM-FIRMWARE.md; ~30 at rest, ~450-800 while moving). `last_move_peak_current`:
  peak of the last move, mA (-1 until a move). `effort_current`, `effort_limit` are mA too.
- `motor_current_a`, `last_move_current_a` (peak of the last move), `last_move_current_limit_a` (the
  STM's limit at the move's highest effort): the same in amps (-1 until a move). A normal close ends
  ~0.40 A; the STM's obstruction limit is ~0.67 A; the highest seen 0.747 A (2026-11-22 reversal).
- `status_age_ms`: age of the last STM status line. `uptime_s`: ESP32 uptime.
- `settings`: the current settings, below.

`settings` (in `/api/status`, writable with `POST /api/settings`):

| Key | Type, range | Meaning |
|---|---|---|
| `auto_open` | bool | Grid-EYE auto-open (same as `/api/auto`) |
| `auto_close` | bool | after a presence open, close once the doorway has been clear for `hold_s` (only while `auto_open` is on) |
| `obstruction_detection` | bool | Grid-EYE "occupied" blocks closing and reverses a close. Off leaves only the STM's motor-current limit (logged as a warning) |
| `hold_s` | 3..600 | seconds the doorway must be clear before an auto-close |
| `open_percent` | 15..95 | open position as % of full travel (as measured; 13588 counts on our door); 45.2 = the imp's "8 inch" |
| `open_inches` | 2.7..16.8 | the same, in inches of door opening (767 counts per inch; 8.0 = -6136) |
| `open_counts` | -12908..-2038 | the same, in encoder counts (exact) |
| `presence_threshold` | 0.5..10 | detector score (summed smoothed rise over the per-pixel floor, in reference-pixel °C) that means "a dog wants out" (lower = more sensitive); presence drops at half of it. Default 1.0: dogs at the door score 1.5-7, a person 9-17, the empty doorway <= 0.25 (hence the 0.5 floor: noise must not open the door) |
| `occupied_threshold` | 0.4..0.6 | the safety level: the smoothed rise of a single pixel (reference-pixel °C) that means the doorway is not clear; cleared at 3/4 of it after 3 s quiet. Default **and maximum** 0.6: a setting can only make the safety level more sensitive, never less (in replay of the labelled captures 0.8 loses 1761 of 5993 dog frames, 0.6 none). The 0.4 floor: the empty doorway's smoothed pixels reach 0.45, so a lower on level (and its off level at 3/4) would sit in the noise and never clear. Values outside are rejected; a stored value from older firmware (which took 0.2..5) is clamped on boot and the clamp logged. A spread-out rise (summed excess >= 0.4, not settable) also counts as occupied |
| `noise_c` | 0.2..2 | accepted and ignored (the write is logged as unused). It was the original detector's fixed noise floor; the current detector learns each pixel's noise itself. No longer reported in `settings` |
| `expected_travel` | 0, or 2000..40000 | the door's full travel in encoder counts: a calibration measuring more than 2 % off is rejected and retried, and the travel used to zero as closed when the STM restarts at the closed end mid-calibration (0 = none: no check, and that zero isn't inferred) |
| `expected_travel_inches` | 0, or 2.6..52.1 | the same, in inches (767 counts per inch) |
| `stall_allowance`, `stall_allowance_inches` | 0..200 counts, 0..0.26 in | when a calibration ends by stalling at the closed end, that spot is zeroed this far further closed than a normal close's end (-72), so later closes stop short of it. 0 = zero it at -72 (closes then reversed at the very end on our door; 30 = 0.039 in fixed it) |
| `closed_end_drift`, `closed_end_drift_inches`, `closed_end_limit` | read-only, 0..230 counts, 0..0.30 in, bool | how far the closed end has been moved out since the last calibration, following the motor effort at the closed rest (`src/closed_end.h`); under ~14 counts the door still closes onto the seal, only pushing less; above that it rests about (drift - 14) counts short of it and still reads closed. `closed_end_limit` true = at 230: the door needs a look and a calibration |

The earlier rule that `occupied_threshold` must not exceed `presence_threshold` is gone: the two are
different units now, and presence always implies occupied.

Console only (`nc wayzn-esp.local 23`, first line `auth <the door key>`): calibration, fault clear, raw STM commands
(`on <score>` / `occ <level>` take the same ranges as the API).
