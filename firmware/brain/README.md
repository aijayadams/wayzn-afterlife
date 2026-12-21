# wayzn-brain firmware (production)

**ESP32 Add-on.** This runs on an ESP32 dev board wired to Wayzn's existing control board. For our
own control board (the Board swap), see [../control](../control/) ([which is which](../README.md)).

ESP32 firmware that replaces the imp. The STM32 keeps Wayzn's motor firmware; the ESP32 drives
its shell and reads the Grid-EYE. Principles: AGENTS.md. STM details: docs/STM-FIRMWARE.md.

- `src/stm_parse.h`: STM output parser (status, move summaries, boot `@@`, replies, `~`).
- `src/presence2.h`: the Grid-EYE detector ("v2": per-pixel smoothing and noise normalisation,
  cooling clamp, residue release; docs/DETECTION-RESEARCH.md). `present` opens the door in auto
  mode, `occupied` is the safety level.
- `src/drift.h`: scene-wide drift watch (relearns the background when drift reads as occupied).
- `src/api.h`: HTTP API for Home Assistant (docs/API.md).
- `src/matter_*.cpp`, `../matter-door/`: an **experimental** Matter-over-Wi-Fi build (`pio run -e brain-matter`, USB
  only), for the bench and not for a door in use: it leaves too little memory ([log](../../docs/LOG.md)). The normal
  build has no Matter; use Home Assistant to bring an Add-on door into Apple Home.
- `src/main.cpp`: supervisor, safety, console. `src/net.h`: Wi-Fi console + OTA.
- Host tests (no hardware; run both from this directory before every flash):
  - `c++ -std=c++17 -O2 -I src test/detector_test.cpp -o /tmp/detector_test && /tmp/detector_test`:
    the detector on synthetic frames, then on the committed real captures in `test/data`
    (camera-labelled; `test/data/README.md`): no labelled dog frame may be lost against the
    detector without the residue rule, the two long false holds must be cut, the dogs caught while
    the door was closing must still be caught, the empty-doorway controls must stay clear.
    `gzip` must be on the PATH (the captures are gzipped). Pass another data directory as the argument.
  - `c++ -std=c++17 -I src test/host_test.cpp -o /tmp/host_test && /tmp/host_test [capture.log ...]`:
    the STM parser on known lines and on captures, the detector and drift watch on synthetic frames,
    and a replay of a capture's `# F` Grid-EYE frames (a log recorded with
    `tools/uart-sniffer/capture.py`, or a gunzipped `test/data` file).
- `research/`: Grid-EYE detector research (docs/DETECTION-RESEARCH.md): Python reference
  detectors, a capture parser, `replay2.cpp` (unit tests and capture replay, also of the original
  detector) and `presence.h`, the original detector, kept for historical replays only (not built
  into the firmware).

Build: `pio run -e brain -t upload` (USB), then set the door up from a phone ([setup guide](../../docs/PAIRING.md)).
Over Wi-Fi: `WAYZN_DOOR_KEY=<the door key> pio run -e brain-ota -t upload --upload-port <door>`. A developer's optional
`secrets.ini` (top of the repo, from `secrets.ini.example`) still sets the first Wi-Fi and token, the OTA password
and a syslog host.

Behaviour:
- On ESP boot: adopt the STM's state (no reset) if it talks within 25 s; else pulse NRST.
- STM boot (`@@`): position UNKNOWN, resend the setup. If it rebooted at the closed stall
  (closing near closed, or auto_zero pass 14 near the end), zero as closed, marked inferred.
- STM silent 30 s: NRST pulse (≤1/min). Keepalive `c` every 20 s keeps the 1.5 s status rate.
- Grid-EYE presence → `set_obstruction` (the STM reverses a close); sensor failure counts
  as not clear. Close is refused unless position is known, the doorway is clear and the
  sensor is reading.
- `auto on`: presence opens the door from any state that isn't open or opening (with the
  position unknown, by `disengage`); it closes after `hold` seconds with the doorway clear.
  Default off.
- After a reversal the STM waits (state 7) and recloses by itself on `clear_obstruction`, sent
  once the doorway has been clear ~3 s. If an open, an HA hold or a fault comes in meanwhile, or
  the doorway stays occupied 5 min, the obstruction stays set and the door stays open until a close.
- The door's button: a close it starts gets the same rules as an HA close (releases the hold;
  reversed and held open on a fault, unknown position or sensor not reading; reversed and
  reclosed once clear if the doorway is occupied). Its open is unrestricted.
- Faults latch OPEN (3 reversals in 2 min, move timeout, STM state 27, failed calibration); the
  open is retried (3 times, 15 s apart) if the door isn't open. Clear with `POST /api/clear_fault`
  or `fault clear`.
- Kept across ESP32 software resets (RTC memory): the HA hold, a fault, the obstruction flag, the
  detector's last empty-doorway background and pixel noise (so a dog in the doorway at boot isn't
  learned as background), and its closed-door snapshot. A power cut clears them.
- STM silent since ESP boot: NRST pulse at 25 s, then once a minute until it talks.
- Grid-EYE returning 20 identical frames counts as not reading.
- Drift: the detector's warm pixels stop learning while the doorway reads occupied, so a scene that
  warms as a whole (seen after a cold power-up: every pixel +0.3..+2.1 C) stays "occupied" for good
  and blocks the calibration. When 3/4 of the pixels have warmed >= 0.25 C over the last clear scene
  for 60 s while occupied (a dog warms 1-6 pixels, a person ~10), the detector relearns the
  background. Only with the door closed or its position unknown and nothing moving: never while
  open with a known position (a stuck "occupied" there only keeps the door open).
- Sensor warm-up: after a cold start (no background in RTC memory) the Grid-EYE is not used for
  90 s: the doorway counts as occupied (no closing, no calibration) but never as presence (no
  auto-open). Both power-ups on 2026-11-24 drifted +1..+3 C within 25 s, read as a dog.
- A close with the position unknown runs the calibration (it ends closed) under the same checks as
  `POST /api/calibrate`; "doorway not clear" becomes a pending close for HA. `gebg` / `POST /api/relearn` do it by hand.
- `POST /api/calibrate` (HA "Recalibrate"): auto_zero now; refused unless the door is still, the
  doorway clear, the Grid-EYE reading and no fault latched.
- Telnet console: the first line must be `auth <the door key>`; anything else disconnects.
- Setup (src/provision.h, [design](../../docs/SETUP-DESIGN.md)): Wi-Fi and a hash of the key in NVS; the setup
  network `wayzn-door-XXXX` when there's no Wi-Fi; `POST /api/claim`; the BOOT button's 5 s and 15 s holds, which
  the console's `setup hold <ms>` stands in for on the bench.
- Open with unknown position uses `disengage` (always drives fully open).
- Quick re-zero after a power cut ([`src/quick_zero.h`](src/quick_zero.h)): once a calibration has
  measured the travel, the brain keeps it (NVS) and next time only finds the open end. `disengage`
  makes an STM with no position drive gently to its open end stop, where the brain declares the
  position (`set_dooroffset K`, `zero -K 15`): seconds, no push into the closed end. The next close
  is checked: it must end on the seal (-99..-60, as a close after a calibration does, -68..-71).
  One that arrives at the -50 target unstalled, ends elsewhere or reverses on effort drops the
  position and the full calibration runs. It also runs with no travel stored, after the STM's
  button wiped its calibration, and on request (`cal`, HA Recalibrate). Bench-tested 2026-12-20
  with no motor (the seek, the declared position and the failed check all as designed); on a door,
  where the end-seek's stop lands against a calibration's is not measured yet (inferred: the same
  stall rule finds the same end stop). Console: `quick` runs one now, `travel set <counts>` sets the
  remembered travel (expert, bench).
- Position recovery otherwise: when the STM has no position after a start (power cut, STM reboot), the full
  calibration (`auto_zero`) runs by itself once the doorway has been clear 10 s. Nothing is sent to the STM
  during the run (it takes any command as the end stop, giving a wrong zero); an open waits for
  the end. The measured travel is checked against `expected_travel` (a setting, from HA; 2 %);
  a wrong one is rejected and the calibration retried. 3 failures latch a fault (door open).
  auto_zero's first closing pass doesn't end by itself at the closed end (it keeps pushing at
  reduced force, or browns the STM out): still for 5 s, the brain resets the STM. A reboot in that
  pass past 85 % of `expected_travel` is the closed end: zeroed as closed with that travel
  (inferred); otherwise (or with no `expected_travel`) the position stays unknown and the
  calibration is retried. A calibration timeout resets the STM and opens. The stall spot is zeroed
  `stall_allowance` counts further closed than a normal close's end (-72): the pass had jammed the
  door into the frame, and zeroing it at -72 made the next closes overcurrent-reverse at p=-80
  (103-118 %). 30 on our door: closes then end at -72, 52-54 %.
- No door constants in the firmware. STM setup after every STM boot: the learned effort profile
  (read back with `get_profile` after each good calibration, kept in NVS; none stored = the STM's
  default margins), the open position, `set_open_wait 15`, `set_button_op 1`, `profiled_state 1`.
  The travel comes from the STM's own measurement, or `expected_travel` for an inferred zero.
- Effort: each STM move summary gives the current and the STM's current limit at that moment;
  `last_move_effort` is the highest current/limit (%) of a move.
- Currents are mA (the STM's `H`, `c` and move summaries; decoded from its firmware, 1.1 V/A sense
  chain). The API also gives them in amps (`motor_current_a`, `last_move_current_a`, `last_move_current_limit_a`).
- No OTA while the door is moving.
- Detection (`src/presence2.h`, docs/DETECTION-RESEARCH.md): the doorway is occupied (no closing; a
  close reverses) when one smoothed, noise-normalised pixel rises >= `occupied_threshold` (0.6
  reference-C; cleared at 3/4 of it after 3 s) or a little warmth spreads over several; presence
  (auto-open) when the summed excess >= `presence_threshold` (1.0; off at half) for 0.2 s. Warmth a
  dog left on the floor is released after 90 s without re-warming if its fast value never reached
  1.1 (residue rule), so the door no longer stays open for minutes after a dog lies by it and
  leaves; a dog arriving on a released pixel counts at once. `occupied_threshold` can only make the
  safety level more sensitive than the default (0.4..0.6). Console: `v2 presence ON/off`,
  `v2 occupied ON/off`, `v2 residue: rXcY released (...)` lines; `status` shows the peak cell.
- Syslog: every event line goes as RFC 5424 UDP to `syslog_host:5514` (secrets.ini; empty = off),
  APP-NAME `wayzn-brain`, facility local0; err = fault, warning = STM reboot/reset/refusal, notice =
  action/door change, info = the rest. Thermal frames aren't sent (the close recorder that shipped them
  was removed in December 2026; the Board swap keeps one). Clock from NTP (router first).
