# ESP32 Add-on firmware

Runs on an ESP32 dev board wired to Wayzn's control board ([wiring](../../docs/ADD-ON.md)). It replaces the cloud module:
Wayzn's STM32 still runs the motor, and this firmware decides when, by sending it commands
([protocol](../../docs/STM-PROTOCOL.md)).

## Build and flash

```
pio run -e brain -t upload                                                                  # USB, on the bench
WAYZN_DOOR_KEY=<the door key> python3 ../../tools/door.py wayzn-esp.local update .pio/build/brain/firmware.bin  # over Wi-Fi
```

Never connect USB while the ESP32 is powered from the door. An update over Wi-Fi is refused while the door is moving.

## What it does

### Opening and closing

- **For a dog** (auto-open on): opens from any state, then closes once the doorway has been clear for the hold time
  (15 s by default). Auto-open is off by default.
- **On request:** an open is always accepted, and holds the door open until a close. With the position unknown it opens
  all the way.
- **A close** needs a known position, a clear doorway, a working sensor and no fault. If the doorway is occupied, the close
  waits up to 5 minutes for 3 clear seconds. With the position unknown it runs a calibration, which ends closed.
- **The door's own button** follows the same closing rules. Its opens are never restricted.

### When something is in the way

- **Warmth in the doorway** reverses a close. The door closes again once the doorway has been clear for 3 s. If it stays
  occupied for 5 minutes, or an open or a fault comes in, it stays open until asked to close.
- **Too much motor current** is caught by the STM32, which reverses by itself.
- **Faults hold the door open** until cleared from Home Assistant, the API or the console: 3 reversals in 2 minutes, a move
  that takes too long, a failed open, or 3 failed calibrations. If the door isn't open, it retries the open 3 times.

### Finding its position

The STM32 forgets its position whenever it restarts. Then, once the doorway has been clear for 10 s:

- **Quick re-zero,** if a calibration has stored the travel: finds the open end only, then closes once the STM32 has
  confirmed the position (unless auto-close is off or an open came in). That close has to end on the seal; if it doesn't,
  the door opens and a full calibration runs.
- **Full calibration** otherwise, about 90 s: opens fully, closes fully and learns the normal motor current. The measured
  travel must be within 2 % of the `expected_travel` setting, if that is set.
- **Three failed calibrations** are a fault, with the door open. Clearing the fault gives it three more tries.

If a calibration ends by stalling against the closed frame, the position is reported as `inferred`. `stall_allowance`
sets how far short of that spot later closes stop. This only works with `expected_travel` set: without it such a
calibration counts as failed.

### Starting and restarting

- **After a power cut:** the sensor warms up for 90 s, with no auto-open and no closing.
- **After an ESP32 restart or update:** the hold, a fault and the sensor's background are kept, and the STM32 isn't
  disturbed.
- **If the STM32 goes quiet:** it is reset, at most once a minute. It doesn't always start by itself after a power cut.
- **State** is `unknown` when the STM32 hasn't reported for 15 s.

### Setup button

The ESP32's BOOT button: 5 s allows a new claim for 2 minutes, 15 s is a factory reset ([setup guide](../../docs/PAIRING.md)).
Only holds that start after power-up count.

## Console

`WAYZN_DOOR_KEY=<the door key> python3 tools/door.py wayzn-esp.local`, encrypted (`pip install noiseprotocol`). `?` lists everything. How to use it to find a problem: [DEBUGGING.md](../../docs/DEBUGGING.md).

| Command | |
|---|---|
| `status` | Everything the firmware knows |
| `ge` / `gebg` | One sensor frame / relearn the empty doorway |
| `open`, `close`, `stop` | As from the API (**moves the door**) |
| `cal` / `quick` | Full calibration / quick re-zero (**both move the door**) |
| `fault clear` | Clear a fault |
| `auto on\|off`, `hold <s>`, `on <score>`, `occ <level>` | Settings, with the same limits as the [API](../../docs/API.md#settings) |
| `cfg`, `profile` | Resend the STM32's setup / show its learned motor current |
| `setup hold <ms>` | Act as a hold of the BOOT button |
| `travel set <counts>` | Set the remembered travel (expert) |
| `raw <line>` | Send a line to the STM32 (expert; **can move the door**) |

`tools/door.py <door address> log` reads every event as syslog (name `wayzn-brain`), and `--to <host>` passes it on to a syslog server.
With `syslog_host` set in `secrets.ini`, a door whose key still works in plain sends it there itself (UDP 5514).

## Tests

Run all three from this folder before every flash. They need no hardware.

```
c++ -std=c++17 -O2 -I src test/detector_test.cpp -o /tmp/detector_test && /tmp/detector_test
c++ -std=c++17 -O2 -I src test/host_test.cpp -o /tmp/host_test && /tmp/host_test [capture.log ...]
test/sim/run.sh ["part of a scenario's name" [v]]
```

The first replays [camera-labelled recordings](test/data/README.md) through the detector. The second covers the STM32
parser, the drift watch and the quick re-zero, and can replay a capture. The third runs the whole of `main.cpp` against a
simulated door: Wayzn's STM32 as recorded on a real one, the panel, the sensor, power cuts and restarts (`v` prints the
firmware's log). It needs the ArduinoJson that a build downloads.

## Matter (experimental)

`pio run -e brain-matter -t upload` builds the firmware with Matter over Wi-Fi. It pairs with Apple Home, but leaves only
about 13 KB of memory (3 KB at the lowest) and can't be updated over Wi-Fi, so don't use it on a door. For Apple Home,
share the door from Home Assistant instead.

## Files

| | |
|---|---|
| `src/main.cpp` | Door logic, safety, console |
| `src/stm_parse.h` | Reads the STM32's output |
| `src/quick_zero.h`, `src/closed_end.h` | Quick re-zero; following the closed end from the motor effort there |
| `src/presence2.h`, `src/drift.h` | Dog detector ([Detection](../../docs/DETECTION.md)); whole-room warming |
| `src/api.h`, `src/provision.h`, `src/net.h` | API; Wi-Fi setup and claiming; console and updates |
| `src/matter_*` | The experimental Matter build |
| `research/`, `tools/` | Detector comparison tools; recordings from syslog to test files |
