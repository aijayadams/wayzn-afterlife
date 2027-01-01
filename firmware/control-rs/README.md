# Board swap firmware

Runs on the ESP32-C5 of our [control board](../../hardware/control-board/). It drives the motor, watches the doorway, answers
the button and serves the same [API](../../docs/API.md) as the ESP32 Add-on. How it moves and what stops it:
[CONTROL-BOARD.md](../../docs/CONTROL-BOARD.md#motor-control). It is written in Rust.

| Folder | What it is |
|---|---|
| [logic/](logic/) | Everything the door decides, without any hardware: detector, motion, door rules, settings, network packets |
| [control/](control/) | The firmware: motor, sensors, light, Wi-Fi and storage around that logic |
| [noise/](noise/), [setup-page/](setup-page/) | The [encryption](../../docs/ENCRYPTION.md), and the same for browsers |
| [against-cpp/](against-cpp/) | Checks that both kinds of door see dogs the same way: this detector against the ESP32 Add-on's |
| [pwm-check/](pwm-check/), [net-check/](net-check/) | Programs that check a board, or the network, on their own. They report over the serial port on J1 |

## Put it on a door

[Ready-made firmware](../README.md#ready-made-firmware) has the files and how to send them. Then set the door up with the
[setup guide](../../docs/PAIRING.md).

**First time in a door,** the door page shows **Set up this door**: two buttons teach it how far the arm goes, then where the
door is closed and what motor current is normal ([setup guide](../../docs/PAIRING.md#step-3-teach-it-your-door-board-swap)).

**After an update** the new firmware confirms itself once it has been on the network for 20 s; until then a restart brings back
the one before it. `go back` on the console does that later too. After a crash, `status` there says what happened.

A door with the firmware in C++ (releases up to 2026.12.28) takes this one as an ordinary update, and keeps its settings and key.

## What it does

- **For a dog** (auto-open on): opens, then closes once the doorway has been clear for the hold time (15 s by default).
- **A close waits** for 3 clear seconds, for up to 5 minutes.
- **A close that meets warmth** opens again. If somebody asked for it, it tries again once the doorway is clear.
- **A close that meets something solid** opens again and stays open until asked to close.
- **Faults hold the door open** until cleared by the button or Home Assistant: it couldn't open in 3 tries, 3 reversals in
  2 minutes, 3 closes stopped by something solid in 10 minutes, or 10 openings for a dog in 15 minutes.
- **After a power cut** it touches the open end to find its position, and doesn't close until the sensor has warmed up for
  90 s. It closes again by itself only with auto-open and auto-close both on; otherwise it stays open until
  somebody, or Home Assistant, closes it. After an update it keeps its position, hold and faults.

Two settings are for doors that are mostly worked from afar. A new door does neither, and the button works with both:

- **Stay put after a power cut** (`move_after_power_cut` off): the door doesn't move until somebody asks. It doesn't know
  where it is then, so it opens all the way first, also when asked to close.
- **Only move with the arm sensor working** (`need_arm_sensor`): if the accelerometer stops answering, nothing but the button
  starts a move. Without this setting the door goes on with what the sensor last said. It can't notice a sensor that goes on
  saying something believable but wrong.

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
| Blinking white, with the arm never moved | One of the [two settings](#what-it-does) keeps the door still: after a power cut, or without the arm's sensor | Press the button: it opens. After a power cut Home Assistant can move it too |
| Blinking amber | It wants to close and is waiting for a clear doorway | Step away, or press the button to keep it open |
| Steady amber | The door is moving | |
| Steady purple | New firmware is being installed | Leave it powered |
| Blinking blue | Connecting to Wi-Fi, or waiting to be set up on its own `wayzn-door-…` network. The button and the doorway sensor work without it | |
| Steady red, dim | No Wi-Fi for over a minute. The button and the doorway sensor still work | Check the network |
| Blinking yellow, dim | On the network, but nobody has claimed the door yet | Follow the [setup guide](../../docs/PAIRING.md) |
| Flashing blue and white | There is a dog, but auto-open is off, so the door stays as it is | Open it yourself, or turn auto-open on |
| Steady blue, dim | All is well; auto-open is off | |
| Steady green, dim | All is well; auto-open is on | |

## Swinging the arm up

Swing the arm up off the panel to use the door by hand. After a second the arm retracts and stays there: Home Assistant,
dogs and the button can't extend it. Home Assistant shows "Arm engaged" off and the door as unknown.

To use the door again, swing the arm down onto the panel and press the button. That press doesn't move the door. An open from
Home Assistant works too.

The board learns what "down" looks like when the door is set up. If the case is mounted differently later, send `arm ref` on
the console with the arm on the panel.

## Recordings of the doorway

The [log](../../docs/API.md#the-console-updates-and-the-log) has the thermal frames behind every decision, each time the door moves, and each time the doorway stops being clear while it is closed, from 10 seconds before until the
door has been closed and the doorway clear for 3 seconds. The lines read `frame e=<capture> t=<ms> ph=<door> p=<position>
o=<presence, occupied> <64 pixels>`. [`../brain/tools/close_frames.py`](../brain/tools/close_frames.py) turns them into
files the detector tests replay. Presence is also logged as it starts and ends, with the highest score it reached.

## Console

`WAYZN_DOOR_KEY=<the door key> python3 tools/door.py wayzn-control.local`, encrypted (`pip install noiseprotocol`). `?` lists everything. How to use it to find a problem: [DEBUGGING.md](../../docs/DEBUGGING.md).

| Command | |
|---|---|
| `status` | Firmware, memory, the door's whole state, and the last crash if there was one |
| `door open\|close\|stop`, `calibrate` | **Moves the door** |
| `door on\|off`, `door auto on\|off`, `door clear` | Door logic, opening for a dog, clear a fault |
| `door measure`, `door set up` | The door page's two buttons for a new door, with everything they find in the log: for when that goes wrong. **Moves the door** |
| `ge`, `relearn` | What the doorway's sensor sees; learn the empty doorway again |
| `arm`, `arm ref`, `arm ref clear` | How the board hangs; store or forget how it hangs with the arm down |
| `h2 watch on\|off`, `h2 send <line>`, `h2 reset` | The Thread radio: its log, its shell, restart it |
| `h2 forget` | Forget every Matter pairing, restart the radio and open pairing |
| `h2 bridge on\|off` | Open port 3334 for 10 minutes to flash the radio ([how](../README.md#ready-made-firmware)) |
| `log to <address>`, `log off` | A log in plain, on a door whose key still works in plain |
| `go back`, `reboot` | To the firmware before this one; restart |
| `wifi drop`, `setup hold <ms>`, `web` | For tests: off the network for 40 s, act as a hold of the button, the last connections |

## Build it

It takes [Rust](https://rustup.rs) with the targets `riscv32imac-unknown-none-elf` and `wasm32-unknown-unknown` (for the setup page), and
[espflash](https://github.com/esp-rs/espflash) to make the file. From `control/`:

```
cargo build --release --features motor
espflash save-image --chip esp32c5 --flash-size 8mb --flash-mode dio target/riscv32imac-unknown-none-elf/release/control update.bin
cat boot/boot.bin update.bin > factory.bin      # only for a new board
```

- Without `--features motor` the motor driver stays asleep, whatever is asked for.
- `control/boot/boot.bin` is the first 64 KB of flash: the ESP-IDF bootloader ([Apache 2.0](https://github.com/espressif/esp-idf/blob/master/LICENSE),
  as built for Arduino-ESP32 4.0), the flash layout and empty settings.
- The PWM for the ESP32-C5 and two network fixes come from forks of esp-hal and smoltcp, named in [control/Cargo.toml](control/Cargo.toml).
- `tools/page_module.py` puts a change of [setup-page/](setup-page/), [noise/](noise/) or the setup page's script into the door page
  and the ESP32 Add-on.

## Tests

`cargo test` runs all of these in about half a minute. Run it before every flash.

- **Recorded on a real door:** cold mornings, a cold start and whole moves, with and without something in the way.
- **Against the Add-on's detector:** both on the same recordings and made-up scenes, bit for bit.
- **One thing at a time:** what the door does about a dog, a pillow, a power cut, the button, a loose wire and so on, with a
  simulated motor, panel and frame.
- **Random days:** hours in which anything happens at any moment: dogs, things in the way, power cuts, a hung program, a dead
  sensor, requests. Every simulated millisecond is checked against the rules: never into a dog, never blind, never on after the
  button, never locks a dog out, never reports what isn't so. `DAYS=1000` runs longer, `DAY=<n>` repeats one.
- **Packets:** a hundred thousand broken ones for everything that reads from the network. Nothing may crash.

`cargo kani -p door-logic` ([Kani](https://model-checking.github.io/kani/)) proves the most important rules for every possible
state, not only the ones a test reaches:

- It closes only with the doorway clear for 3 s, the position known, no fault, and the panel on the arm.
- An open is never refused or delayed, whatever state the door is in, unless the arm is swung up.
- A dog that arrives at a shut door gets it opened at once, also after a fault or a stop.
- A close that fails always opens the door again; three within 2 minutes are a fault.
- However stiff the door has been, 400 mA above its learned current always counts as something in the way.
