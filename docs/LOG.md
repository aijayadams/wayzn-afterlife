# Lab log

Newest first. One entry per session: what was done, what was learned, links.

## Open items

- The calibration usually ends at the closed-end stall instead of the STM's own measured end, so the
  closed position is inferred (`position: inferred`) rather than measured. Closes are fine with
  `stall_allowance` set, but the inferred zero is only as good as `expected_travel`.
- Idea, not built: after an inferred zero, run one measured calibration automatically once the doorway
  is clear.
- A close with the position unknown runs the calibration instead. That path is host-tested but has not
  yet happened on the door.

## 2026-12-21 (afternoon): Matter on the ESP32 Add-on, and a web server restart

On the bench: an ESP32 dev board on USB alone, no Wayzn board or sensor.

- **One incomplete web request restarted the Add-on (verified, fixed).** `GET /api/st` with the connection held open:
  Arduino's WebServer waits up to 5 s in a loop that only yields, the idle task starves and the watchdog restarts the
  board. Every try did it. Requests are now served at idle priority; the same request no longer restarts it. The normal
  build had the same code. The Board swap's core doesn't watch the idle task and serves requests from their own task,
  so it shouldn't be affected (inferred from its settings, not tested).
- **Matter over Wi-Fi works on a classic ESP32, but only just: experimental, not released.** It paired with Apple Home
  in about 17 s with the door's own code. Usable memory is then about 13 KB, 3 KB at the lowest, and an update over
  Wi-Fi broke off. Use Home Assistant to bring an Add-on door into Apple Home.
  - `ESP.getFreeHeap()` misled us: on this chip it counts about 48 KB that only code can use. Count
    `MALLOC_CAP_8BIT`.
  - Made room: console buffer 16 KB to 3 KB, Wi-Fi buffers capped, the thermal frame recorder removed. Matter starts
    only once the door is on Wi-Fi, as it takes the radio from the setup network.
- **"Matter Accessory" can't be changed from the door.** Apple Home takes the name from Matter's product registry
  (Espressif, esp-matter issue 246). Bridged devices do keep their own names (matter.js known issues). A trial with the
  door behind a bridge didn't pair on the Add-on (cause not found); to try on the Board swap.
- **Removing the door from Apple Home left one of Apple's two pairings behind**, so the door stayed closed to pairing
  until it was opened by hand. In the setup guide now.

## 2026-12-21 (morning): Matter pairing with Apple Home

- **Apple Home pairs the door with its own code**, after a fight, and now reliably (two back to back, each about 5 s
  after the phone's setup). Seven attempts had timed out the same way: the door took the code and Apple's credentials,
  joined Thread and registered with the Apple TV (the only border router), but nothing started from the LAN reached it,
  so Apple's final connection (CASE Sigma1) never arrived, while the door's own pings out and their replies got through.
  - **Cause (inferred, strong):** the H2 has one radio for Bluetooth and Thread, and ESP-IDF's default gives Thread
    the lowest priority while it is only listening (`IEEE802154_IDLE`). During pairing the phone holds its Bluetooth
    link open, so unannounced Thread frames lose the radio; replies to the door's own sends are heard at a higher
    priority. With no Bluetooth link the LAN reached the door every time (verified: two silent leave-and-rejoin tests,
    and after pairing). The two earlier successes connected within 2 s of joining, before the losses added up.
  - **Fix:** the H2 raises Thread's listening priority to LOW at start (`coex_set`, tunable with
    `matter esp door coex <idle> <txrx> <txrx_at>`).
  - **Ruled out (verified):** the routes to Thread on the LAN (correct, through the Apple TV's current address), the
    door becoming a Thread router (failed the same way kept as a child), and the Apple TV remembering a stale
    location (rejoin tests). A Wi-Fi access point's multicast enhancement was turned off on the way; the result didn't
    depend on it.
- **Apple still calls it "Matter Accessory"**, though it shows "WAL" and "Pet Door" as maker and model. The H2 sets
  its Node Label to "Pet Door" once (Home Assistant and others show it), but Apple seems to name from Matter's
  product registry, where a test vendor ID isn't listed (inferred). Rename it once in Apple Home.
- **Apple Home doesn't know Matter's Closure type yet**: it showed only the dog sensor. The H2 now also presents the
  door as a Window Covering (sliding shutter) on endpoint 3, and calls itself "Pet Door" by "WAL".
- Fixed: "open pairing" while a controller was part way through pairing closed the window under it.
- The door page and Home Assistant show the pairing QR code.## 2026-12-21: each door's own Matter code

- **The Thread radio makes its own pairing code** (`firmware/matter-door/pairing.h`): a random passcode and
  discriminator on first start, the SPAKE2+ verifier made on the H2, kept in NVS; Matter's test passcode is gone.
  The C5 reads it from the H2 (`door: pairing qr=... manual=... window=... fabrics=...`, asked every 30 s until
  known) and serves `GET /api/matter` and `POST /api/matter/open` behind the key. A 5 s hold opens pairing for
  15 minutes; the 15 s factory reset forgets every pairing and the code.
- **Door page:** a Matter pairing card. **Integration:** Configure → Show the Matter pairing code, with a box to open
  pairing.
- **Verified on the door:** after both updates the H2 gives its own code (not 3497-011-2332), keeps its two
  pairings (`fabrics: 2`), and Home Assistant's Matter door entity updates as before. Not yet tried: pairing a new
  controller with the new code. The integration also became installable from HACS (custom repository).

## 2026-12-20: setting up a door without editing files

Nothing personal needs building into the firmware any more ([setup guide](PAIRING.md), [design](SETUP-DESIGN.md)).
A door with no Wi-Fi starts an open `wayzn-door-XXXX` network with a setup page; a door with no key gives one to the
first claim (`POST /api/claim`); after that a claim needs a 5 s hold of the setup button (Add-on: BOOT; Board swap:
the door's button), and 15 s is a factory reset that keeps the learned travel. The key is also the OTA password.
The `wayzn` integration finds doors (`_wayzn._tcp`), claims them, asks again when the key stops working, and shows
the key under Configure; the door page claims with an empty key, keeps the key in the browser, and shows it.

- **Verified on the bench Add-on:** factory reset from the BOOT button; the setup network joined from a phone and
  given the home Wi-Fi; unclaimed (`401 not claimed`, TXT `claimed=0`); claimed with no button; a second claim
  refused; `setup hold 5000` (the console's stand-in for the button) then a claim by the integration's own config
  flow code and by the door page; the old key refused after each; an update from a build with no `secrets.ini`,
  then the old OTA password refused and an update with only the door key accepted.
- **Verified on the Board swap door:** the update kept its Wi-Fi, key and position, with Home Assistant unaffected;
  a claim is refused while claimed; TXT `model=boardswap claimed=1`. Not yet run there: a factory reset and setup
  from new.
- **Not built:** a per-door Matter pairing code; the H2 still uses its fixed code.
- **Later the same evening:** the setup network no longer comes up after a minute without Wi-Fi. Only a door with
  no network, a network it has never joined (a wrong password), or a 5 s hold while offline starts it; an outage just
  means retrying. Both boards updated; on the bench a hold while on Wi-Fi opened claiming and no setup network.

## 2026-12-20: Matter on the real door, a cold morning, and a dog who pushes

- **ESP32 Add-on: a quick re-zero after a power cut (bench-verified, no motor).** Like the Board swap, it now
  keeps the travel a calibration measured and next time only finds the open end: `disengage` sends an STM with no
  position to its end stop (1B, then 1D at rest), and the brain declares `zero -K 15`. On the bench the STM took it
  (`U=F Z=3 p=-13588 K=13588`). A close that couldn't reach the seal (no motor) reversed on effort; the brain dropped
  the position, refused another quick re-zero and asked for the full calibration. Not yet run on a door.
- **Matter over Thread drives and reports the real door (verified).** The H2 mirrors the door's state from the C5, and
  Home Assistant's Matter door closed it. Open and stop from Matter are not yet tested on the door.
- **A cold morning (verified, capture e5001).** With the door open ~10 min the scene cooled ~1.5 °C, the doorway column
  ~3 °C. The long "occupied" was a dog's warm pixel (r4c2) fading slowly; the draft adds no flicker. The panel itself reads
  +0.45–0.6 °C at rows 5–7, cols 3–5 near closed after a long cold open, close to the 0.6 limit: the background needs to
  know where the panel is.
- **Labels from the deck camera (verified).** The G6's recording shows the dog door through the glass. In captures
  e5006/e5007 a dog is one row tall (row 4) and a person walking past is four rows tall in one column. One person event:
  a cue to test, not a rule yet.
- **A dog pushes the panel while it opens (verified on camera).** At 08:23:07 a dog put his head into the half-open gap;
  the current rose 270 mA over normal and the open stopped and waited 10 s. Opens now keep going through a push, with the
  current limit, the peak, no movement and a 2 s push cap still stopping a real jam. Host-tested; flashed 08:50.
- **The background knows where the panel is (inferred from replays).** In the last 30 % of a close the detector expects
  the closed-door scene less the room's cooling (the median of rows 0–1 and cols 5–7). Replayed on today's 13 inside
  events: e5001's three false "occupied" stretches after the cold open are gone (highest reading while closing 0.65 → 0.52)
  and every labelled dog is caught as before. A first version also ran while the door sat closed, which could hide
  warmth up to an old snapshot; caught on review and limited to a moving panel before it mattered.
- **Five fixes from the review (flashed 20:35; position kept over the update).** The sensor is told the door's state
  during moves too, so the closed-door snapshot is taken as an open starts (as in the replays). Settings changed during
  a move are written to flash only at rest. "Arm up, waiting for the button" survives a software restart (bit 1 of the
  kept hold). The 12 V-low stop needs 20 ms below 9 V, not one sample. "Could not open" reaches Matter as blocked and
  the cycling fault as internal. None of these is host-tested (main.cpp); each is small and read twice.
- **The panel rule is off again (verified in simulation, review 2026-12-20 evening).** An independent review found
  that lifting the background to the closed scene near closed also hides a dog standing in the doorway column that
  cooled most (col 3): with the position known, a dog at +1.0 to +2.0 °C there was seen in 0 of 20 frames, against 20
  of 20 without the rule. Our test only put the dog in columns that hadn't cooled. A false "occupied" keeps the door
  open; a missed dog in the pinch zone doesn't, so the firmware no longer passes the position (flashed 20:21). It
  comes back only capped per pixel and with that case in the tests.
- **Two false opens straight after an update (verified).** At 10:13:27 and 10:18:27, 4 s after the restart, presence
  came on with no dog the camera could see. The scene hadn't changed (±0.1 °C against the frames just before), but
  the kept background no longer matched it: the next restart showed the whole view 0.44 °C off. The restart now takes
  that shift out on the first frame (the median over the 64 pixels); a host test covers ±0.6 °C, empty and with a dog.
  The deck camera saw a dog go out at 10:14:34, so the door was used while open.

## 2026-12-19: the board runs the door 🎉

- **Home Assistant runs the door through the new board (verified).** It took over the old controller's place on the network,
  and the `wayzn` integration carried on with the same entities. The integration now recognises the board and adds an "Arm
  engaged" sensor. Home Assistant's own automations close the door again.
- **The doorway sensor needs no new tuning (verified).** Four openings and closes with an empty doorway: the moving panel
  changes the average view by less than 0.1 °C, and closing is only refused from 0.6 °C. No reversals
  ([recording](../captures/2026-12-19_control_thermal-cycles.log)). The reversals earlier in the day, at 0.57 and 0.70 °C, were
  therefore probably somebody nearby (inferred); Phase A had the same kind.
- **Swinging the arm up stows it.** The board retracts the arm and ignores commands and dogs until it is down again.
  Tried on the door (verified): lifted during an opening, it stopped, retracted 12,053 counts in 30 s and stayed there. But
  3 s after the arm came down, Home Assistant's own automation asked for a close. So now the board waits for a press of the
  button after the arm comes down (host-tested).
- **The board records the doorway (verified).** Every move, and every time the doorway stops being clear while the door
  is closed, ships its thermal frames to syslog in the ESP32 Add-on's format: 339 frames for one open and close, none lost,
  read back by `close_frames.py`. The first false open (warmth from a person far away, 19:23) came before this, so it has
  no frames; the next one will. It also answers over IPv6 now (an address made from its MAC).
- **Every light colour and button press is now listed** in the [firmware README](../firmware/control/README.md#the-button).
- **Control board in the door, panel off the drive: Grid-EYE, encoder, button and the real motor all work
  (verified).** New console commands `ge`, `enc`, `motor jog` and `seek` (the button starts and stops a run; replaced the same day, below). Both ends
  of the drive found at 30 % duty: 13,557 counts apart (Wayzn: 13,588). At both ends the motor current falls to
  about 10 mA, so the drive probably cuts it with end switches (inferred). Direction `a` opens and counts up. Details:
  [bring-up, the real motor](CONTROL-BOARD-BRINGUP.md#the-real-motor-both-ends-of-the-drive).
- **Decision: the firmware remembers the door's limits.** Once the panel is on, a full calibration finds where the door
  is fully open and fully closed, and keeps both in flash. A normal power-up assumes the same door and the same
  travel, and touches one end only to learn where it is; until then the position is unknown. The full
  calibration stays available on request. The arm's own travel (13,558 counts) is a check, not the door's limits.
- **Speed control (verified, panel off):** new `motion.h` with a host test, and `measure`, `home`, `go`, `pos` in place of
  `seek`. Holds 500 and 800 counts/s, ends repeat within 5 counts, re-zero after a restart in 2.9 s, `go 50` lands 4
  counts from its target. Details: [bring-up, speed control](CONTROL-BOARD-BRINGUP.md#speed-control-and-remembering-the-travel).
- **Planned feature: stow the arm.** The accelerometer should tell whether the arm is swung up off the panel. Mounted in
  its case with the panel attached, board 1 reads x -1020, y -10, z -46 mg (verified). The two readings logged here
  earlier were taken with the board hanging loose and mean nothing; swung up has to be read again.
  Swung up: retract the arm and keep it stowed, and don't report a door position, since the arm no longer moves the panel.
- **First blocked move (verified, panel off):** a soft block at 400 counts/s; the smoothed current passed the 500 mA
  limit, the arm stopped within about 0.7 s and backed off 799 counts.
- **Panel on: full closes and opens at 400 and 800 counts/s (verified).** Closing takes 290-390 mA at 400 and 330-425 at
  800; opening 425-510 and 490-570. So one fixed limit fits neither: `learn` records the normal current along the
  travel, and a move that draws more than a set margin above it counts as blocked.
- **Closed is springy, not a hard stop (verified):** pressing to 480 / 600 / 650 / 700 mA ends at 13,270 / 13,360 / 13,388
  / 13,424 counts, each touched twice within 5. At 700 the latch still needs a slight push; accepted for now, to
  revisit once the housing is mounted properly.
- **A pillow in the doorway stops the closing panel gently at both speeds (verified, one run each).** Margin 120 mA over
  the learned normal. At 400 counts/s it stopped at 468 mA (normal there 348), about 4.6 cm into the pillow; at 800, 453 mA
  (normal 332), about 3.6 cm. It backed off once and stayed. The owner called the slow one "super super soft". No false
  stops in four full free runs at 600 and 800. Raw: captures/2026-12-19_control_panel-pillow.log.
- **First door logic, in `firmware/control` only.** The doorway sensor (exact copies of Phase A's detector, which pass
  Phase A's camera-labelled recordings), power-up homing at the open end, and the button. Verified on the door, board in
  its case: it finds the open end by itself when its position is unknown, and keeps its position over a software
  restart. Reopening for heat (verified): 3.4 s into a close it saw +0.96 C, stopped and opened fully. Raw: captures/2026-12-19_control_door-logic.log.
- **Arriving at the open end can look like an obstruction (verified, once):** a 1,050 mA peak while the average current
  was already falling. `home` now pushes once more, slowly, before it believes that; not seen again yet, so untested.
- **A stiffer door is not an obstruction (verified).** Mounted in its case, the door drew about 60 mA more closing and 50
  more opening along its whole length, and the first button close stopped after 1 s (536 mA; the old rule allowed 529).
  Each move now takes that steady extra as its own baseline and stops on a *rise* above it: 90 mA closing (160 in the
  last 15 mm, where the panel meets its seal), 150 opening. The overall limit went from 700 to 850 mA; closing without
  a learned normal keeps 700. Replaying today's recordings, both pillows still stop it and a door 80 mA stiffer again
  runs free (host-tested). On the door: one full close from the door logic at 800, highest rise 54 mA, no false stop.
  Then a real pillow at 800: stopped by a 91 mA rise (536 mA, learned normal 442), about 2 cm after the current began
  to climb, and opened fully. Something leaning on the panel from the very start of a move counts as
  stiffness, up to 150 mA.
- **Closing waits for a clear doorway (verified):** it held for 67 s on a warm patch, then closed 3 s after that cleared.
- Wi-Fi power saving is off: ping went from 251 ms average (1,115 worst) to 41 (125). A 4.5 s silence before that
  had stopped a console move part-way, as designed.
- **Home Assistant can drive the board (verified over the network, not yet from Home Assistant itself).** It serves Phase
  A's HTTP API; [API.md](API.md) lists what differs. The integration's own coordinator code, unmodified, opened, closed,
  stopped, and turned a close round with an open: opening again within about 0.5 s of the command. Every setting reads
  back, and bad values are refused. Status takes about 50 ms, 170 at worst. Raw: captures/2026-12-19_control_ha-api.log.
- **Two closes in that run turned round for heat** (+0.70 C at row 4 col 0, 10 s in; and at 96 % closed, cause unknown:
  the logged frame is after the fact). Each tried again after 15 clear seconds and the third closed. To watch: whether
  the panel itself, coming into view, can read as heat.
- **Auto-open for a dog, closing after it, and the oscillation and cycling faults are built, host-tested only, and off.**
- The integration warns "didn't reach the commanded state" 30 s after a close that is only waiting to try again. True
  at that moment, but it should use its longer check while `close_pending` is set.
- Not done: auto-open with a real dog, a blocked opening, stowing the arm, how the learned normal drifts over days.

## 2026-12-15 (evening)

- **Control board: first drive of the DRV8876,** into a 1 kΩ resistor on J6 (no motor). New guarded console
  commands `motor arm` / `motor pulse <a|b> <ms> [limit mA]`. Both directions drive with nFAULT high; IPROPI
  reads 8–10 mA for 11.5 mA expected (low end of the ADC); a 5 mA limit cut the pulse in under 1 ms.
  [Bring-up](CONTROL-BOARD-BRINGUP.md#motor-driver-into-a-1-kω-test-load).
- Docs: Phase B is controlled two ways, Matter over Thread for everyday use and Wi-Fi with the integration for
  everything; new diagram `docs/control-paths.svg`.

## 2026-12-15 (later)
- **Simulated door on the H2 as a Matter Closure, paired from the phone, works in Home Assistant
  (verified).** New `firmware/h2-door` (ESP-IDF + esp-matter): a timer door as a Matter 1.5 Closure tagged
  Door, plus an occupancy sensor. Home Assistant 2026.12 shows a `door` cover and an occupancy sensor;
  `unknown` after power-up and after a stall; commands arrive in ~0.5 s; a dog mid-close reverses it within
  0.2 s; a close waits while the dog is in the doorway. Normal pairing from the phone worked (light and door),
  with no hand-loaded Thread credentials. Control returns ~36 s after an H2 reboot. Open: Matter's Error
  state refuses open; Home Assistant shows "closing" while a close waits. New `tools/h2-pairing/h2test.py`
  (flash, pair, reboot timing). Details:
  [bring-up, Matter door](CONTROL-BOARD-BRINGUP.md#matter-door-a-simulated-door-in-home-assistant).

## 2026-12-15
- **H2 on Thread, paired into Home Assistant as a Matter test light (verified).** esp-matter's light example
  on the H2 (ESP-IDF v5.5.5), flashed through the C5. New C5 console commands `h2 log`, `h2 mon` and
  `h2 send`; the C5 mirrors the light on its status LED. Pairing from the iPhone failed twice (the H2's
  replies to a sleepy Thread neighbour, probably the phone, never acknowledged); after putting the H2 on the
  Thread network by hand, Home Assistant's Matter server paired it over the network in 3 s, and on/off,
  brightness and colour temperature work end to end. The H2's radio checks out (20 dBm, link quality 3/3,
  no retries). A border router restart changed its link-local address and left a stale Thread route on the
  Home Assistant host for up to 30 minutes. Details:
  [bring-up, Thread and Matter](CONTROL-BOARD-BRINGUP.md#thread-and-matter-a-test-light).

## 2026-12-14
- **Control board v1, first board assembled: C5 programmed, on Wi-Fi, updating over the air (bench, 12 V
  supply, motor unplugged).** 3V3 rail healthy (verified, owner's meter). ESP32-C5 ROM talks on J1 at
  115200; BOOT + RESET gives `boot:0x2f (DOWNLOAD(UART0/USB))`, so the GPIO27 strap fix holds (verified).
  Chip ESP32-C5HR8 rev v1.2, 48 MHz crystal; flash ID 0x20/0x4017, 8 MB; PSRAM 8 MB detected (verified).
  First flash went through an Arduino UNO Q as the serial bridge (a pass-through sketch on its STM32 between
  the router's monitor and D0/D1; 128-byte chunks, since larger router RPC replies are dropped with
  "Response exceeded buffer limit"; ROM loader only, ~39 kbit/s). New `firmware/control`: bring-up firmware
  that holds the DRV8876's nSLEEP/EN/PH low, joins Wi-Fi, takes ArduinoOTA and has a console on port 23
  (`status`, `led`, `reboot`). OTA verified several times. Readings: VM 11.48 V through the SS54 on a ~12 V
  supply (verified), nFAULT high (verified).
- **Status LED: the WS2812B-2020 needs a shorter "0" pulse than `rgbLedWrite()` sends (verified).** With
  400 ns T0H (Arduino's value) dim colours flashed bright on some frames; 300 ns is solid, at either drive
  strength. The 2020 part's datasheet T0H is 220-380 ns (marking: datasheet). The firmware sends its own RMT
  frames at 300/800/1250 ns.
- **H2 contact and first firmware, all through the C5 (verified).** The C5 resets the H2 (EN, open-drain),
  puts it in download mode (GPIO9 low: `boot:0x4 (DOWNLOAD(USB/UART0))`) and reads its UART0 on GPIO13/14.
  ESP32-H2FH4S rev v1.2, ROM eco5, 32 MHz crystal, 4 MB embedded flash (GD, 0xc8/0x4016). `h2 bridge on`
  opens TCP 3334 to the H2 UART, so esptool on a PC flashes it over Wi-Fi (stub works: 383 KB in 17.6 s). A
  test program printed "H2 alive" back to the C5. Firmware trap: `Serial1.begin()` on GPIO13/14 in
  `setup()` left UART1 unattached (baud 0, pins unclaimed; cause not found); the same call later works, so
  the firmware starts it on first use. A second `HardwareSerial(1)` object also failed; use `Serial1`.
- **Accelerometer and idle readings (verified).** I2C scan finds only the LIS2DH12 at 0x19 (no daughterboards
  connected); WHO_AM_I 0x33; ~1 g on Z with the board flat. Button reads released; IPROPI 0 mV at rest. The
  board-by-board status now lives in [CONTROL-BOARD-BRINGUP.md](CONTROL-BOARD-BRINGUP.md).
- Build gotchas: pioarduino's `esp32-c5-devkitc-1` is "4MB no PSRAM": its bootloader rejected the 8 MB
  partition table (boot loop). Use `esp32-c5-devkitc1-n8r4` with 8 MB flash, DIO (matches the bootloader
  already flashed). The C5 still logs `psram_mspi: Failed to allocate dummy cacheline` at boot; PSRAM works.

## 2026-12-10
- **Residue rule in v2, original detector removed (built and host-tested on a branch; not flashed).** v2 held "occupied" for minutes after a dog lay by the door and left: the floor stays 0.4-0.7 reference-C warm on 1-2 pixels, and rule 4 (warm pixels learn at ~8 min) keeps it. One day of the door's open/close recorder (22 periods, 44k frames) was labelled against the doorway camera (52 intervals: dog, mixed, none, person...). On this sensor that patch and a dog holding still are indistinguishable by level, shape or flicker, so the rule trades time: a warm pixel whose fast value never reached 1.1 and has not re-warmed for 90 s is residue and counts for nothing; a dog arriving on a released pixel (fast value stepping 0.4 above the 5 s trend) counts at once, as fast as on a clean pixel; each release is logged (docs/DETECTION-RESEARCH.md section 7). Review fixes on the branch: the guard moved from the 5 s trend (0.8) to the fast value (1.1: on the fast value a 0.7 patch's noise peaks reach ~1.0), the step rule added (arrival on a released pixel: 1.4 s mean / 2.3 s worst before, 0.23 s / 0.3 s after), the occupied setting bounded. The longest a labelled dog sat still was ~65 s, so 90 s is the shortest safe value; at 90 s none of 5997 labelled dog frames is lost, the two long false holds drop 126 → 88 s and 173 → 34 s, the e12 reversal on two dogs is caught at the same frame. 21 of the captures are committed (firmware/brain/test/data, 0.9 MB gzipped, offsets only) with the labels, and `test/detector_test.cpp` asserts the result (plus the 12 synthetic tests) with plain `c++`. With that, the original detector is gone: `src/presence.h` moved to `research/`; auto-open presence and occupied both come from v2; `presence_threshold` → v2 `on_score` (off at half; range 0.5..10, the floor keeps noise from opening the door), `occupied_threshold` → `occ_peak` (off at 3/4; range 0.4..0.6 with the default as the maximum, since 0.8 or 1.0 lose 1761 of 5997 labelled dog frames in replay: a setting can only make the safety level more sensitive; stored values outside are clamped on boot and logged), `noise_c` accepted and ignored, the pixel mask dropped, the occupied <= presence check dropped; NVS values from older firmware (1.0 / 0.6, the v2 defaults) load unchanged; RTC state keeps only v2's background (magic WST3: the first OTA to this build loses a held hold/fault/obstruction flag across its reboot); `frame e=` lines' `o` bit 0 is now v2 present (bit 1 occupied, as before); `hb` line gains `peak= warm= residue=` and loses the `| v2 ...` half; console `off`/`noise`/`mask` replaced by `occ <level>`. Build: RAM 77168 B (+544), flash 1152277 B (-692), no warnings.

## 2026-11-24
- **Bounce at the end of the close after an inferred calibration; fixed (deployed ~14:55).** Every first close after a calibration that ended at the closed stall (13:48, 13:57, 14:03 inferred zeros; also 2026-11-23 13:21) overcurrent-reversed at p=-80 (103-118 %, limit 630 mA), ran to full open, and the STM's own reclose ended at -73/-74 at 63-80 %. Closes after a measured calibration (the morning, ~25 of them) ended at -68..-71, 28-53 %, never reversed. Reading: the stall spot is the door jammed into the frame; zeroed as -72, every close tried to reach it. New setting `stall_allowance` (counts, HA "Calibration stall allowance" in inches): the stall spot is zeroed at -72 + allowance. 30 (0.039 in): calibration stalled (STM browned out at p=12343), zeroed at -42; two HA open/close cycles closed at -72, 52 % and 54 %, no bounce (owner watching).
- **Second power-up (board resoldered, door open at power-up): drove fully open and stuck; fixed (deployed ~09:50).** Wiring checked and fine: STM UART both ways (setup taken, moves run, status flowing), NRST (25 s pulse rebooted the silent STM), motor and driver (open peak 673 mA), Grid-EYE (frames), Wi-Fi. Within 25 s every pixel read +0..+2.9 C (presence score 19); with auto-open on, presence from the unknown position sent `disengage` and the door drove fully open (p=-8222). There it stuck: HA closes were refused ("position unknown"), the calibration waited for a clear doorway, and the drift watch didn't act while open. `gebg` cleared it; auto_zero recalibrated and closed (p=-72, 17.72 in). Fixes: (1) Grid-EYE warm-up after a cold start: 90 s unused, counted as occupied but never presence; (2) drift relearn also while open when the position is unknown (no close is possible then); (3) a close with the position unknown runs the calibration (ends closed) instead of being refused.
- **Motor current in amps (deployed 08:59).** The STM's current values are mA (decoded from its firmware by the hardware session: `c` = ADC x 3300/4096 mV x 1000/1100 = mA, 1.1 V/A sense chain; `c` ~451 matches move-summary H 0x1B8 = 440; docs/STM-FIRMWARE.md "Motor driver"). API: `motor_current_a`, `last_move_current_a` (peak), `last_move_current_limit_a`; console logs mA. HA: Motor current, Last move current, Last move current limit (A); Last move effort (%) unchanged, its attributes now `current_ma` / `limit_ma`. At rest 0.028 A.
- **Power cycle after the board was apart: drift held the doorway "occupied"; fixed (deployed 07:20).** Up at ~06:58 (cold, ~16 C). The STM was unconfigured (as expected after a power cut) and the profile was stored, but both detectors read occupied for 3+ min with nobody there: every pixel +0.3..+2.1 C over the background learned at boot, warmest at the bottom rows (frames 07:02). Both detectors stop learning while occupied, so it could not clear, and the automatic calibration waits for a clear doorway. `gebg` (07:04) cleared it; auto_zero ran by itself, its first closing pass ended on its own this time (13550, no brownout), K=13550 (17.7 in, 0.3 % from expected), profile re-read and stored (open[8]=803 close[8]=532). Fix: `src/drift.h` keeps the smoothed scene as it was when last clear; while occupied, if 3/4 of the pixels are >= 0.25 C over it for 60 s (a dog warms 1-6 px, a person ~10), both detectors relearn; door closed or position unknown, nothing moving (never while open). Host tests: synthetic warm-up drift relearns after 203 s, a 6-pixel dog held 10 min never does; the 89 min 2026-11-21 capture relearns once (17:58:27, empty doorway, v2 held by after-open warming in a replay without door state). HA: `POST /api/calibrate` ("Recalibrate", refused unless still, clear, sensor reading, no fault) and `POST /api/relearn` ("Relearn doorway background"). Relearn verified on the door 07:22; Recalibrate not pressed (it moves the door).

## 2026-11-22
- **Door values out of the firmware; effort in % (deployed 14:47).** `door_config.h` is gone. The learned profile is read back from the STM (`get_profile`, ~7 s, queue held) after a good calibration, or at start-up when none is stored, kept in NVS and sent after each STM boot (first read 14:43; open[8]=754, close[8]=469, as in the 2026-11-20 table). `set_dooroffset` is sent only before an inferred zero, with the STM's last K (reboot while closing near closed) or `expected_travel` (reboot in auto_zero pass 14 past 85 % of it: the last status lags the stall by up to 1.5 s, seen p 12333 and 12553 for 13588). calStall no longer needs a position threshold (still 5 s after the pass has moved). Effort = move-summary current / limit: a normal close ends ~60 % (0x18E/0x29C), the 13:21:06 STM reversal at p=-80 was 112 % (0x2EB/0x29C; install 17:34:16 was 103 %, 0x2AD). HA: Expected travel and Travel in inches; Last move effort (%) replaces the raw current sensors (the current's scale in amps wasn't known then; 2026-11-24: it is mA, see that day).
- **Second cold-boot test (12:51:48).** NRST at 25 s, config 12:52:23; v2 held a false occupied from boot (r7c7) until 12:56:14, then auto_zero. Pass 14 reached the closed end (p=12333, user: fully closed) and then sent no status for 7+ min while pushing (H 0x1B8, `c` replies ~451), ignoring `stop` and `zero`. The brain's 3 min cal timeout sent `stop` and latched a stop-fault, and left `calibrating` set: opens deferred, auto-open and OTA off (a lock-out). Recovered by console `stop` (clears the flag) and `sreset` (NRST): onBoot's closed-stall rule (U=14, p>12000) zeroed it closed, K=13588. Fix (13:06): pass 14 near the closed end and still 5 s -> NRST (same path); a cal timeout clears the flag, resets the STM and opens (fault).
- **Cold-boot test (12:39:52) found a calibration bug.** NRST at 25 s started the STM, config done 12:40:27, automatic auto_zero 12:40:37. A v2 false alarm on the returning panel (r6c5) made the brain send `stop` at 12:40:59; the STM took it as the closed end stop (`pos=0`), finished its passes from there and measured K=11137/11218 instead of 13588: door 3.2" short of closed while reporting closed. Fix (12:50): nothing is sent during auto_zero (an open waits for the end); the measured travel is checked against the `expected_travel` setting (HA, 13588 set; 2 %): a wrong one is rejected (position unknown) and retried; 3 failures = fault. `TRAVEL_COUNTS` constant replaced by the STM's measured K. Status has `travel_counts`.
- **Supervised motion tests with the user (11:48-12:29).** Verified: a button close is recognised and gets HA-close rules; a close into an occupied doorway reverses at once; in state 7 the STM waits indefinitely while the obstruction is set (95 s seen) and recloses on `clear_obstruction` (11:49:05.966, 11:58:16.123, 12:29:25). Mistake on the way: the test logger and Loki queries filtered `stm< c` (the keepalive), which also hid `stm< clear_obstruction`/`close`; that led to a wrong "STM recloses by itself after ~5 s" conclusion and a state-7 "takeover" (`open` in 7 goes 7 -> 3 -> 7, not F), since removed. Fixed: presence during a reversal no longer keeps the door open (user: once clear the close continues; explicit open/hold/fault still keep it; 5 min limit kept); no open on top of a reversal (it ran the STM to the open end stop at 11:54:17, and v2 then saw the panel's new place as occupied); after a reversal a close sends only `clear_obstruction` (from 7) or clear-then-close (from F): close-before-clear at 12:25:00 reversed and ran to the end stop, and with the test reversal and a v2 false alarm it latched an oscillation fault (held open; restored across a reboot; HA fault and command-failed notifications fired; cleared from HA, closed cleanly at 12:29:25). `gebg` relearns both detectors. HA got a Fault binary sensor.
- **Safety batch from the Fable and Gemini 4 Argon reviews (deployed 11:22).** After a reversal the obstruction stays set (door stays open) if an open, HA hold or fault comes in, or the doorway stays occupied 5 min; a close clears it. A close the brain didn't command (door button) gets HA-close rules. Fault opens bypass the 4 s dedupe and are retried 3x/15 s; state 27 uses disengage. Hold, fault, obstruction flag and both detectors' empty-doorway backgrounds kept in RTC memory across software resets (verified 11:23: `rtc: restored ... backgrounds=yes`). Presence opens from unknown/unconfigured/failed states. No zero-as-closed if the door moves during post-brownout setup. STM boot reset repeats each minute. Frozen Grid-EYE (20 identical frames) = not reading. Telnet needs `auth <api_token>` first (verified). `POST /api/clear_fault` + HA "Clear fault" button; HA alerts on fault / lost position / sensor down, replacing the open/closed-count oscillation heuristic. The 11:22 update itself dropped an HA hold (old firmware kept none); auto-close was off. Motion paths (reversal hold, button close, fault retry) not yet exercised on the door.
- **False obstruction after a reboot while open (07:58-08:04).** The 07:54 OTA rebooted the ESP32 with the door open, so v2 had no closed-door snapshot (and after a reset it took one of the open door at the first transition); after the 07:58 close the scene warmed back and v2 read it as occupied (score 0.3 -> 1.7 over 2 min, original detector 0.03), held by its slow occupied-time learning. Fix (08:05): v2 transitions count only between known door states and not before the first one; the snapshot is kept in RTC memory across software resets; with no snapshot at all, bg follows slow warming (<= 0.002 C/frame) for 3 min after a close. replay2 tests 8-9 (test 8 fails without the fix: 1052 false frames).
- **Door left open after an HA close was refused (07:49:11).** HA opened at 07:44:42; its automation's close came while a dog was in the doorway (both detectors occupied), the door refused ("doorway not clear") and the automation, written for the cloud that accepted every close, never retried. Fix (deployed 07:51): an API close while the doorway is occupied is accepted as pending and runs once the doorway has been clear for 3 s (expires after 5 min; cancelled by any open or a fault); the integration verifies such a close over 5 min instead of 30 s.
- **The smallest dog not seen by the live detector during a close (07:29:59); v2 caught him.** The HA close was allowed with the live score at 0.00; v2's peak pixel was ~1.0-1.1 C (left edge, r4c0-c1) from 07:28:19, dropped to 0.10 by 07:29:56 (heat left the view: probably standing where the sensor doesn't see) and flagged `v2 WOULD REVERSE` 3.3 s into the close (07:30:03), ~3 s before the door shut. No frames recorded (raw capture was off). **Deployed 07:37: stage 2 (occupied = live OR v2) and a close recorder** (15 s ring of frames in RAM, 1 byte/pixel; every close ships the 10 s before it and all frames until 3 s after the door stops to syslog as base64 `frame e=... t=... ph=... p=... o=...` lines; decode with firmware/brain/tools/close_frames.py).
- **HA timeouts overnight traced to the telnet console; fixed.** From the 23:19 deploy, HA logged `door unreachable: TimeoutError` 35-84 times an hour (about every 30 s), while the door's syslog heartbeat never stopped. Cause: the capture logger on the laptop stayed connected to the telnet console while the laptop slept; the net task (which also serves HTTP) blocked in NetworkClient::write (retries up to ~10 s) on each 30 s heartbeat. The logger was stopped (Loki has the log) and the console write is now non-blocking (raw send with MSG_DONTWAIT, remainder kept, client dropped after 30 s without progress). Test: a console client that requested the raw frame stream and never read, for 75 s: HTTP 70/70, p50 53 ms, max 316 ms.

## 2026-11-21
- **Motor current: visible yes, cappable no.** The brain now reports live motor current (`H`, plus `c` polled ~4x/s while moving) and each move's peak (API, HA sensors, syslog `move peak current`). A `current_cap` setting sending the STM's `limit` was built and tested on the door: baseline at 1030 open peaks 730-793 / close 485-539; cap 700: 720, 696 / 581, 452; 550: 774, 730 / 467, 625; 400: 705 / 445; then alternating 1030/400 x3: 1030 open 760, 768, 704 / close 528, 464, 451 (mean 481), 400 open 729, 752, 739 / close 538, 570, 440 (mean 516). No measurable effect on motor current in either direction, speeds or end positions unchanged. The cap was removed from the firmware, API and HA (not a safety feature); the sensors stay. Next candidate for a real closing-force limit: scaling the close profile, which drives the STM's own overcurrent reversal.
- **v2 detector in shadow mode (stage 1 of docs/DETECTION-RESEARCH.md), deployed 21:58.** `src/presence2.h` (moved from research/) runs on every frame next to the live detector and only logs: `v2 presence/occupied ON/off` (with the peak cell and the live detector's state), `v2 WOULD BLOCK this close` (a close the live detector allowed while v2 saw the doorway occupied) and `v2 WOULD REVERSE` (door closing while v2 occupied), both at syslog warning; the 30 s heartbeat carries v2's state and both counters. Nothing acts on v2. Review after a few days of real traffic, then stage 2 (occupied = live OR v2).
- **Door settings exposed to Home Assistant.** Brain `POST /api/settings` (all-or-nothing validation, saved on the door, every change logged): auto_open, auto_close, obstruction_detection, hold_s, open_percent/open_counts, presence_threshold, occupied_threshold, noise_c; status JSON has a `settings` block. The wayzn integration (local mode) adds switches Auto close and Obstruction detection and numbers Hold open time, Open position (%), Presence threshold and Occupied threshold (config entities; writes confirmed by re-reading the door). Verified: 7 invalid inputs rejected with nothing changed; HA set hold 16 → door 16 → back to 15; HA refuses 99 % open; changes appear in Loki. Detection-algorithm research running separately (raw frames, docs/DETECTION-RESEARCH.md when done).
- **Door events to the home log stack (syslog).** The brain sends every event line as RFC 5424 UDP (local0; err faults, warning STM reboots/resets/refusals, notice actions and door changes, info the rest; NTP time). The home monitoring host accepts it from the door's reserved address and labels it `job=syslog-dogdoor`; verified in Loki 20:05. The OTA reboot also moved the door to its reserved address; the HA entry now uses the DNS name (recreated with the same unique id: entity ids, name, area and the auto-open switch restored).
- **Auto-open switch and schedule in Home Assistant.** Brain `POST /api/auto` (saved on the door); wayzn `local-brain` cfa70ee adds an auto-open switch. A home HA automation turns auto-open off during an evening and a morning window and on otherwise; re-applied at each boundary, on HA start and when the switch returns from unavailable/unknown. Verified: boundary template (each window edge), HA off → door auto false, HA on → door auto true. Off also stops the door's own auto-close; HA open/close still work.
- **Static address for the door:** a DHCP reservation and a DNS name on the home router. The door picks it up on its next DHCP renewal or restart; then the HA entry moves from the DHCP address to the name.
- **Home Assistant now drives the door through the brain (local mode).** aijayadams/wayzn branch `local-brain` (83181fe, pushed, not merged to main): config-flow choice local/cloud and `LocalBrainCoordinator` for docs/API.md, 29 tests incl. a live status read. The home HA deployment was switched to that branch (HA restarted). The dead cloud entry was deleted and a local entry added with the old unique id, so HA restored the cover entity, its name and area. End-to-end from HA: `cover.open_cover` 19:10:43 → opening within 1 s → open 19:10:50; `cover.close_cover` 19:11:03 → closed 19:11:08; no command failures. Open: the door's IP is DHCP (192.168.2.184, no reservation yet); HA's existing door automations now act on the real door alongside the brain's own auto mode.
- **First auto-mode run (17:41-17:43): opened for the dog, then a DANGEROUS close; fixed.** Presence at 17:41:45.7 opened the door. Two bugs: (1) auto logic re-issued `open`/`close` every loop pass until the next status line, queuing hundreds of commands; the queued `close`s kept re-closing for 45 s, over the STM's reversal logic and over the fault handler's `open`/`stop`. (2) The dogs standing next to the panel during the final close scored only 0.8-1.3 (smoothed) at the edge of the view, under the 1.0 presence threshold, so the doorway looked clear. Also: `set_obstruction` sent while the door was OPENING (17:42:04) made the STM drive fully open (-13569). The user stopped it; `sreset` (17:43:31) stopped the motor. Fixes (deployed 17:50): all motion goes through `motion()` (cancels queued motion commands, at most one pending, 4 s dedupe); a separate, more sensitive "occupied" level (smoothed >= 0.6, clear only after 3 s < 0.35) blocks closing, holds the background still, and drives `set_obstruction`, which is now sent only while CLOSING (user's rule) and held until clear; phase updates from move summaries (no 1.5 s lag); a move timeout while closing fails open, others stop. Replay of the 17:42 frames: the dogs register as occupied at 17:42:43.2, so the close would have reversed (marginal: 0.61 vs 0.6). False "occupied" on the empty doorway: once in 23 min.
- **Door motion through the brain firmware (captures/…brain-door.log).** Six `open`/`close` cycles 17:33-17:36: open to about -6110 (F) in about 5 s, close to -73 (E) in about 7 s. One close (17:34:16) reversed at p -80: final squeeze 0x2AD over the 0x29C limit → state 25, full open to -13588, then the STM retried by itself and closed (17:34:41). Later closes squeezed 0x162-0x191. **Obstruction test 17:38:** close started 17:38:40; user stepped into view; presence ON and `set_obstruction` 17:38:42.81 in the same ms; STM state 26 at p -3960 and back open (state 7) by 17:38:46. Presence off 17:38:51.6 → `clear_obstruction` → the STM reclosed immediately and was closed by 17:38:59.
- **Grid-EYE presence tuned on real dog visits (captures/…brain-door.log, raw frames `# F`).** Empty doorway: summed excess over a 0.7 C noise floor 0.0-0.6. Person at the door: 9-17. Dog: 1.5-3.3 (17:25, at the left edge of the view, rows 4-6 / cols 0-2) to 4-7 (17:31:59, closer). Detector now: smoothed summed excess, on >= 1.0 for 0.3 s, off < 0.6 for 2 s; background ~50 s while clear, ~8 min while present. 17:31:59 visit: heat appears 17:31:59.5, presence ON 17:31:59.97 (~0.4 s), off 17:32:05.3; user confirmed the dog was there ~5 s. Replay over 38 min of mostly empty doorway: 11 episodes, 4 of which the strict old detector also saw (someone passing) and 2 faint ones (smoothed 1.1) unlabelled.
- **First `auto_zero` in the door from the ESP32: the STM rebooted at the closed stall (16:20, captures/…net-console.log).** Arm fully retracted (16:10 `disengage` with no zero: 0 → −13409 to the end stop, state 1D). Then setup, `clear_obstruction`, `arm`, `reset_zero`, `auto_zero` (16:20:26): state 10, then 14 driving toward closed at 0x17B–0x24E current, p 264 → 12311 by 16:20:40. At 16:20:41.9 the STM printed `@@` (rebooted, lost profile and zero) as the door reached fully closed (user confirmed). The ESP32 did not reboot or pulse NRST. The imp's identical run on 2026-11-20 went 14 → 15 at the same stall. **Inferred:** the stall current at closed, plus the ESP32 on the shared 3V3 rail, browns out the STM. Not yet verified (the reboot reason is printed only on USART2, JP300-3).
- **Pre-door connection check (16:07, after closing up).** All OK except the accelerometer: Wi-Fi/OTA; STM TX/RX (`1E0v`, `quad` 0, 11620 mV, `c` 28); NRST on GPIO27 (reads 1, `sreset` → `@@`); I2C both idle high and quiet; Grid-EYE 0x69 (21.0 °C). **KXTJ3 (U50, 0x0F) no longer answers** (also not 0x0E, at 100 or 10 kHz) since the rework near the STM+IMP header (last seen 14:56); no visible damage, caps C50–C53 reflowed, still absent. Bus to the TPs is intact (the Grid-EYE answers on the same wires), so it's local to U50. The sniffer now drives the STM's RX line from the first STM byte it hears (it floated until our first command).
- **STM doesn't start on a cold power-up without the imp; the ESP32 now drives NRST (GPIO27 → SW300 NRST pad).** After the rewire for the door, the imp's hold came loose at power-up (14:44): it configured the STM (K 13565), sent `set_obstruction` + `engage` and drove the arm ~9000 counts. Then the STM went silent and stayed silent after a 12 V cycle with the imp held again (15:00, and again 15:12: >70 s, no `@@`, no reply to `reset` or a read-only bootloader probe); pressing EXP RST brought it back each time. So the imp has been masking an unreliable STM power-on start (likely the ESP32's Wi-Fi start-up surge on the shared 3V3). env esp32dev-net now has PIN_STM_RST=27 (replacing the unused imp-hold pin): open-drain with input on, a 20 ms pulse 2 s after boot, again after 30 s of STM silence (≤1/min), and `sreset`. First solder landed on SW300's GND side (line read 0 while the STM ran); moved diagonally across: reads 1, `sreset` → `@@` at once, and the STM came up by itself after a cold power-up. ESP32 power-up reset reason on the board rail is RTC-WDT (rom 16), which is normal for a slow ramp. The I2C wires came loose again during this work (both lines floating at 15:33).
- **ESP32 is I2C master on the sensor bus, imp held in reset (captures/…net-console.log, 14:09–14:34).** New `i2c` commands in env esp32dev-net (tools/uart-sniffer/src/i2c_master.h): lv, pu, mon, clk, f, scan, rd, wr. At first SCL floated (reads 1 only with the ESP's internal pull-up, drifts low without; no device answered): the TP1 wire was loose. After a first resolder both lines floated (mains pickup, ~300 random edges/s). After the connection was remade: both idle high on the board's 4.7 kΩ pull-ups, scan finds **0x0F and 0x69**. Accelerometer WHO_AM_I (0x0F) = 0x35 → **Kionix KXTJ3** confirmed; it powers up in standby (CTRL_REG1 0x1B = 0x00, since the imp never initialises it). Writing 0xC0 (operating, 12-bit, ±2 g) gives X −0.12 g, Y +0.02 g, Z +1.00 g (flat). Grid-EYE: power control 0x00 = normal, thermistor 0x0139 = 19.6 °C, 64 pixels 0x3C–0x4E = 15–19.5 °C. **So the ESP32 can read both sensors on the existing bus; no rewiring of the IR board needed.**
- **Wi-Fi console + OTA (uart-sniffer env esp32dev-net; captures/…net-console.log).** Joins the home Wi-Fi (credentials in gitignored tools/uart-sniffer/secrets.ini) as wayzn-esp.local. Telnet console on port 23 with the same commands as USB; `capture.py --port socket://wayzn-esp.local:23` logs it. Three OTA updates (13:47, 13:49, 13:51) all OK; the console comes back ~8 s after each. STM queries over Wi-Fi work (`version`, `quad` −6143, `vsense` 11613). First version did network work in the sniffer loop, which made every UART byte its own frame (loop slower than the 300 µs gap); moved to a separate task on core 0. OTA only while disarmed; a lost telnet client disarms.
- **First motion driven by the ESP32 alone, on the bench (captures/…bench-open-close.log).** Imp held in reset, STM configured by the ESP32 (paced profile push, read back exactly). The first `open` (13:31) didn't move: we had zeroed it as closed (`zero -72 14`), but the arm was fully retracted (fully open), so it pushed into the end stop. The STM called a stall after ~1 s and went to state 0x27 ("open failed near closed"). Re-zeroed as open (`zero -6136 15`): `close` 13:38:22 drove −6136 → −50 in ~6.5 s (current 0x176–0x187), settling in E at −18; `open` 13:38:45 drove back to −6136 in ~5 s (current up to 0x1EC), settling in F at −6143. Disarmed after. Holding the imp in reset does not block the motor driver. Lessons: **the STM only knows the position we give it**; and sending dozens of lines at once overflows the ESP32's USB input buffer, so pace them (~0.4 s per line). The `#` field in move summaries is a motor-current sample, not a fault code.
- **First two-way talk with the STM32, from the ESP32 alone; no motion (captures/…stm-shell-probe.log).** New uart-sniffer env `esp32dev-host`: `> <line>` sends one line to the STM32 on channel A, and the firmware refuses anything not on a no-motion allowlist unless `arm` is given (not used). `version` → `1E0v`, `quad` → 0, `c` → 28, `vsense` → 11620 mV. Pushed our door's 2×144 profile (from the 20:08 `get_profile`) and read it back exactly; then `set_open_to/open_wait/button_op 0/profiled_state 1/set_dooroffset 13588` (→ `Z`=2, `K`=3514) and `zero -72 14` → `EU3`, p=-72: the configured closed-idle state the imp leaves it in. `reset_zero` → `Z`=2; `reset` reboots it (`@@`), so no NRST wire is needed. The first line after attaching TX was lost to a glitch byte; the sniffer now sends a bare `\n` right after attaching (verified below).
- **STM32 firmware decompiled (Ghidra 12 headless, tools/ghidra; findings in docs/STM-FIRMWARE.md).** 45-command shell table with handlers. All motion commands set a code that the 10 ms control step acts on. `open/close/open_and_close/engage` need zerod; **`disengage` and `auto_zero` always move**: un-zerod `disengage` drives to the end stop, which explains the 7404-count bench run. `Z` = zerod + 2×profiled. Status every 1.5 s if a line arrived in the last 25 s, else every 10 s. USART1 = our header (imp link); USART2 = a separate debug console (`getstate`, reboot reason). The STM handles overcurrent (35 ticks), stall, target windows and the button by itself, and has no host-silence timeout. A button event wipes the calibration (`~`).
- **Imp reset hard-wired: verified (captures/…imp-hardwired-reset.log).** 12 V power-up at 11:18:36 with the imp wire to ground: no imp traffic on channel A, no I2C transactions, no reset at ~18 s. The STM32 boots alone and sends `4U` every 1.5 s, slowing to every 10 s after ~25 s.
- **ESP32 runs fine from the board 3V3 (tools/power-test, captures/2026-11-21_power-3v3.log).** On board power 09:21–09:44: 30 s full Wi-Fi TX (~1,360 pkt/s, ~15 Mbit/s) alternating with 30 s idle, brownout detector at level 7 (~2.8 V), imp running, door open/close cycles: boot count unchanged, 0 brownouts. The only low-rate seconds were the first second of each load phase, plus one 8 s TCP stall at 09:44 (same boot; Wi-Fi congestion, not power). First attempt failed because the wire was on **VIN** instead of 3V3. Decision: drop the separate buck.
- **STM32 flash dumped (P3).** RDP0, 64 KiB read twice over SWD with a bit-banged ESP32 (tools/swd-dump), identical; kept privately in firmware-dumps/ (never published). Strings show a full debug shell with help text (`getstate`, `start_log`, `set_button_op`, `get voltage/current`, motor speed/target, `reset_motor`/`sleep_motor`, `get_fake_data`, echo), `engage refused, position unknown`, button events `+`/`~` ("STM Sending + for BT"), and fault names (STALLED_STATUS, OVERCURRENT_STATUS, CURRENT_LIMIT_HIT_CLOSING_S, CONTROL_STALLED_S). Two images at 0x0000 and 0x8000. Details in docs/PROBING.md P3.

## 2026-11-20
- **Motor bench run, then re-zero in the door (captures/…bench-motor.log; in-door from 20:05:47).** On the bench, the STM32 drove 7404 counts in ~6 s right after a tilt-triggered `disengage` (19:58:59; the cause is unclear). After that, and after an imp reset, the imp no longer sent `set_dooroffset`/`zero`: the STM32 stayed `4U` and the app asked for a re-zero. In the door: `reset_zero` + `auto_zero` (20:07:25) gave a full travel of ~13,500 counts (matches the old dooroffset 13588), then `get_profile` and `poke_dog`. End state `EU3`, status every 10 s. App open → -6098 (target -6136), close → -69. Installed and engaged, the accelerometer reads x=+0.95 g, y≈0, z≈0. The combined sniffer's watchdog-error flood splits B lines (fix before the next capture).
- **Tilt test (combined UART+I2C sniffer): the accelerometer drives engage/disengage.** It's on the main board (tilting the IR board alone changes nothing). Flat and ~75° about y count as engaged; poses in between count as disengaged. `disengage` is sent instantly, `engage` after ~1–2 s still. Table in docs/hardware/ir-sensor-board.md. Combined-mode I2C decode misses or shifts ~15% of reads (to fix).
- **I2C sniffed (TP1/TP2, ~100 kHz, tools/i2c-sniffer).** The imp reads the Grid-EYE at 0x69 (128 B from 0x80 every ~100 ms) and never configures it, so it runs at power-on defaults. Hand wave: +8 to +12 °C over up to all 64 pixels. Also on the bus: an accelerometer at 0x0F (likely Kionix KXTJ3, read ~2.3 Hz) and one boot write to 0x3C. The classic ESP32 now runs the I2C sniffer (reflash uart-sniffer to sniff the UART again).
- **Continuity map + imp-held bench test: Plan A hardware proven.** STM pin map in docs/hardware/STM32-PINMAP.md: header TX/RX = PA9/PA10 (pins 19/20, direct, 0.2 Ω); encoder on TIM3 (PA6/PA7); DRV8828 on PA4/PA5/PB0/PB1; ADC on PA0 (divider) and PA1 (C308); SWD + USART2 on JP300; BOOT0 tied to GND; NRST = SW300 top pad. Grid-EYE I2C = TP1/TP2, not on the STM (imp owns it), 4.7 kΩ pull-ups. IMP_RST only reachable at SW1. Bench (captures/…bench-imp-held-reset2.log, run 3 from 16:55:52): SW1 held → imp silent, STM boots and reports `4U` unconfigured; SW300 → clean STM reboot; SW1 released → imp resets the STM after ~18 s and pushes config. Runs 1–2 unreliable (tap wires broken by the probing).
- Session 2: detection settings confirmed imp-side; disengage/engage recaptured; `zero <pos> <state>` decoded from closed/open power cycles; `engage` makes the STM close by itself; obstruction = imp thermal interlock + STM effort detection with auto reverse/retry. Door left engaged and closed. **Plan A has everything it needs except the hold-open timer.** The internet-blocked test is deferred (user: plan A removes the imp first).
- **In-door session: full command set for driving the STM captured.** open/close/open_and_close, set/clear_obstruction, auto_zero + get_profile, engage/disengage, every settings setter. The STM handles the button itself; detection policy, obstruction detection and schedule live on the imp. Spec drafted in docs/STM-PROTOCOL.md ("Driving the STM").
- Gotchas: the drive was disengaged after reinstall (the door wouldn't move until the app engaged it and recalibrated); the ESP32 reset over USB when the motor started (logger now auto-reconnects; run the laptop on battery).
- **First P1 capture: the STM+IMP link is 115200 8N1 plain ASCII.** imp→STM text commands (`set_profile`, `set_open_to -6136`, `set_dooroffset 13572`, `engage`, `set/clear_obstruction`); STM→imp status every 1.5 s with `v`=480 (= cloud STM_V) and `p`/`K` = position/DoorOffset. Header names are from the STM's side. Details: docs/STM-PROTOCOL.md. Option A looks very feasible.
- Repo created. Wayzn's site shows a closing notice; Chewy lists the door as discontinued.
- Photographed the main board (WYP-BC-100 Rev 2.6) and the IR sensor board. Parts identified
  from the photos: imp004m (U200), STM32F051K8T6 (U300), DRV8828 (U1), AT25SF161B (U210),
  Grid-EYE thermal array. See docs/hardware/.
- Correction to our earlier assumption: J6 is 2-pin and the DRV8828 is a single H-bridge, so
  the motor is most likely a brushed DC gear motor with a quadrature encoder (J5), not a stepper.
- Bench photos: confirmed the physical button (taped, by J6), IR connector = J2, input diode = D250; STM+IMP square pad = 3V3. GPS stripped from all photos before commit.
- Wrote tools/uart-sniffer (ESP32, listen-only, two channels); builds for esp32dev. Chosen over Uno/Nano (5 V, one UART) and Uno Q (works, but new toolchain, no benefit here).
- Sniffer flashed to the classic ESP32 (ESP32-D0WDQ6, CP210x, /dev/cu.usbserial-0001); boots and responds. The ESP32-C3 (only 2 UARTs) is a spare.
- Probe #1: the unpopulated "STM+IMP" GND/RX/TX/3V3 header.
