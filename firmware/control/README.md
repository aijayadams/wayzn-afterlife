# Board swap firmware

Runs on the ESP32-C5 of our [control board](../../hardware/control-board/). It drives the motor, watches the doorway, answers
the button and serves the same [API](../../docs/API.md) as the ESP32 Add-on. How it moves and what stops it:
[CONTROL-BOARD.md](../../docs/CONTROL-BOARD.md#motor-control).

## Build and flash

```
pio run -e control -t upload --upload-port <port>                       # first flash, serial on J1
WAYZN_DOOR_KEY=<the door key> python3 ../../tools/door.py wayzn-control.local update .pio/build/control/firmware.bin  # over Wi-Fi, with the door still
```

First flash in detail: [CONTROL-BOARD.md](../../docs/CONTROL-BOARD.md#first-flash). Then set the door up with the
[setup guide](../../docs/PAIRING.md).

**First time in a door,** on the console, with the arm on the panel and the doorway clear: `measure`, `closed` and `learn`
(each waits for a press of the door's button), then `arm ref` and `door on`. Turn opening for a dog on with `door auto on` or
from Home Assistant.

## What it does

- **For a dog** (auto-open on): opens, then closes once the doorway has been clear for the hold time (15 s by default).
- **A close waits** for 3 clear seconds, for up to 5 minutes.
- **A close that meets warmth** opens again. If somebody asked for it, it tries again once the doorway is clear.
- **A close that meets something solid** opens again and stays open until asked to close.
- **Faults hold the door open** until cleared by the button or Home Assistant: it couldn't open in 3 tries, 3 reversals in
  2 minutes, 3 closes stopped by something solid in 10 minutes, or 10 openings for a dog in 15 minutes.
- **After a power cut** it touches the open end to find its position, and doesn't close until the sensor has warmed up for
  90 s. After an update it keeps its position, hold and faults.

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
| Blinking blue | Connecting to Wi-Fi, or waiting to be set up on its own `wayzn-door-…` network. The button and the doorway sensor work without it | |
| Steady red, dim | No Wi-Fi for over a minute. The button and the doorway sensor still work | Check the network |
| Steady green, dim | All is well | |

## Swinging the arm up

Swing the arm up off the panel to use the door by hand. After a second the arm retracts and stays there: Home Assistant,
dogs and the button can't extend it. Home Assistant shows "Arm engaged" off and the door as unknown.

To use the door again, swing the arm down onto the panel and press the button. That press doesn't move the door. An open from
Home Assistant works too.

The board learns what "down" looks like once, after the case is mounted: with the arm on the panel, send `arm ref` on the
console. Until then this feature is off.

## Recordings of the doorway

The [log](../../docs/API.md#the-console-updates-and-the-log) has the thermal frames behind every decision, each time the door moves, and each time the doorway stops being clear while it is closed, from 10 seconds before until the
door has been closed and the doorway clear for 3 seconds. The lines read `frame e=<capture> t=<ms> ph=<door> p=<position>
o=<presence, occupied> <64 pixels>`. [`../brain/tools/close_frames.py`](../brain/tools/close_frames.py) turns them into
files the detector tests replay. Presence is also logged as it starts and ends, with the highest score it reached.

## Console

`WAYZN_DOOR_KEY=<the door key> python3 tools/door.py wayzn-control.local`, encrypted (`pip install noiseprotocol`). `?` lists everything.

| Command | |
|---|---|
| `status`, `door`, `doorway`, `pos`, `arm` | Board, door, doorway sensor, position and arm |
| `door on\|off`, `door auto on\|off`, `door clear` | Door logic, opening for a dog, clear a fault |
| `door open\|close` | **Moves the door** |
| `measure`, `closed [mA]`, `learn` | Both ends of the arm, the closed door, the normal current. **Moves the door** after a press of the button |
| `home <a\|b>`, `go <% closed> [speed]` | Touch the open (`a`) or closed (`b`) end, go to a position. **Moves the door** after a press of the button |
| `start`, `cancel` | In place of that button press, only with someone watching the door; or forget it |
| `margin [open close]`, `limit [mA]`, `prof` | How far above normal means blocked, the overall current limit, currents seen |
| `arm ref`, `arm ref clear` | Store or forget how the board hangs with the arm down |
| `ge`, `ge mon on\|off`, `enc`, `acc`, `i2c scan`, `led <r> <g> <b>`, `led auto` | Hardware checks |
| `motor pulse`, `motor jog` (each after `motor arm`) | Bench only: a resistor on J6 for `pulse`, the arm off the panel for `jog` |
| `h2 log [n]`, `h2 mon on\|off`, `h2 send <line>`, `h2 reset`, `h2 bridge on` | The Thread radio: its log, console, reset, and a port for flashing it |
| `setup hold <ms>` | Act as a hold of the door's button |

A move started from the console stops if the console goes quiet for 1.5 s.

## Tests

Run from this folder before every flash. They cover the motion against a simulated drive, the door logic, and the
detector. `src/presence2.h` and `src/drift.h` must stay identical to those in `../brain/src`.

```
c++ -std=c++17 -O2 -Wall -I src test/motion_test.cpp -o /tmp/motion_test && /tmp/motion_test
c++ -std=c++17 -O2 -Wall -I src test/door_test.cpp -o /tmp/door_test && /tmp/door_test
c++ -std=c++17 -O2 -I src ../brain/test/detector_test.cpp -o /tmp/det && (cd ../brain && /tmp/det)
```
