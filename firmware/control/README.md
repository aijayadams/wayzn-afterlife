# wayzn-control firmware (Board swap)

**Board swap.** This runs on the ESP32-C5 of our replacement control board
([hardware/control-board](../../hardware/control-board/)). It is not the ESP32 Add-on firmware: for an
ESP32 added to Wayzn's existing board, see [../brain](../brain/) ([which is which](../README.md)).

It runs a real door since 2026-12-19: the motor, finding its position after a power-up, the door button, opening
for a dog, not closing on a warm doorway, Wi-Fi updates, a network console with hardware checks, and the
same local API as the ESP32 Add-on ([docs/API.md](../../docs/API.md)), so the `wayzn` Home Assistant integration drives
it. The door logic is off until `door on`, and opening for a dog until `door auto on`. The commands, every check and its result are in
[docs/CONTROL-BOARD-BRINGUP.md](../../docs/CONTROL-BOARD-BRINGUP.md).

## The button

One button, on the front of the case. It acts when you let go.

| When you press it | What happens |
|---|---|
| The door is closed | It opens |
| The door is open | It closes, once the doorway has been clear for 3 seconds. The light blinks amber while it waits |
| The door is moving | It stops where it is, and stays there until somebody asks for something |
| A close is waiting (light blinking amber) | The close is cancelled and the door stays open |
| There is a fault (light blinking red) | The fault is cleared, and the door opens if it isn't open |
| The arm is back down after being swung up (light blinking white) | The door is back in use. It doesn't move; the next press does that |
| The arm is swung up (light steady white) | The arm retracts again, if it didn't get all the way |
| Held 3 to 5 seconds | Nothing |
| Held 5 seconds (light turns cyan), let go | The door can be claimed again for 2 minutes ([setup guide](../../docs/PAIRING.md)) |
| Held 15 seconds (light turns red), let go | Factory reset: Wi-Fi and key forgotten, the door's learned travel kept |

## The light

The light shows through the case. The first row that applies wins.

| Light | Meaning | What to do |
|---|---|---|
| Blinking red, about once a second | A fault: the door stays open and won't close until it is cleared | Look at the doorway, then press the button |
| Steady white, dim | The arm is swung up and stowed. The door ignores Home Assistant and dogs; move the panel by hand | Swing the arm back onto the panel when you want the door to work again |
| Blinking white | The arm is back down and the board waits for you | Press the button once the arm is on the panel and your hands are clear |
| Blinking amber | It wants to close and is waiting for a clear doorway | Step away, or press the button to keep it open |
| Steady amber | The door is moving | |
| Steady purple | New firmware is being installed | Leave it powered |
| Blinking blue | Connecting to Wi-Fi. The button and the doorway sensor work without it | |
| Steady red, dim | No Wi-Fi for over a minute. The button and the doorway sensor still work | Check the network |
| Steady green, dim | All is well | |

## Recordings of the doorway

With `syslog_host` set, the board sends the thermal frames behind every decision to syslog, in the ESP32 Add-on's format:
each time the door moves, and each time the doorway stops being clear while it is closed, from 10 seconds before until the
door has been closed and the doorway clear for 3 seconds. The lines read `frame e=<capture> t=<ms> ph=<door> p=<position>
o=<presence, occupied> <64 pixels>`. [`../brain/tools/close_frames.py`](../brain/tools/close_frames.py) turns them into
files the detector tests replay. Presence is also logged as it starts and ends, with the highest score it reached.

## Swinging the arm up

Swing the arm up off the panel to use the door by hand. After a second the board notices the angle, retracts the arm and
keeps it there. From then on nothing extends it: not Home Assistant, not a dog, not the button. Home Assistant shows
"Arm engaged" off and the door as unknown, because with the arm off the panel the board can't know where the panel is.

Swing it back down onto the panel and press the button: the door is back in use. Until that press nothing moves, so an
automation that closes the door can't start the arm while your hands are at it. (An open from Home Assistant works too.)

The board has to know what "down" looks like once, after the case is mounted: with the arm on the panel, send `arm ref` on
the console. Until then this feature is off. `arm` shows the angle.

Before flashing, run the host tests (from this folder): the motion against a simulated drive, the door logic, and Phase
A's detector test against our copy of its detector (`src/presence2.h` and `src/drift.h` stay identical to `../brain/src`):

```
c++ -std=c++17 -O2 -Wall -I src test/motion_test.cpp -o /tmp/motion_test && /tmp/motion_test
c++ -std=c++17 -O2 -Wall -I src test/door_test.cpp -o /tmp/door_test && /tmp/door_test
c++ -std=c++17 -O2 -I src ../brain/test/detector_test.cpp -o /tmp/det && (cd ../brain && /tmp/det)
```

Build: `pio run -e control`; over Wi-Fi: `WAYZN_DOOR_KEY=<the door key> pio run -e control-ota -t upload`. The door
gets its Wi-Fi and key from the [setup guide](../../docs/PAIRING.md); a developer's optional `secrets.ini` (top of
the repo, from the `.example`) is still read if it's there. Console: `setup hold <ms>` acts as a hold of the button.
