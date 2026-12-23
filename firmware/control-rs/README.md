# The Board swap's firmware in Rust

It does the same as the C++ firmware in [control/](../control/): the same door logic and dog detection, [API](../../docs/API.md),
door page, Wi-Fi setup, Matter through the H2, and updates over Wi-Fi. It keeps its settings in the same place, so a door can
go from one to the other and back.

| Folder | What it is |
|---|---|
| [logic/](logic/) | Everything the door decides, without any hardware: detector, motion, door rules, settings, network packets |
| [control/](control/) | The firmware: motor, sensors, light, Wi-Fi and storage around that logic |
| [noise/](noise/), [setup-page/](setup-page/) | The [encryption](../../docs/API.md#encrypted), and the same for browsers |
| [against-cpp/](against-cpp/) | Runs the C++ and the Rust logic on the same inputs and compares every output |
| [pwm-check/](pwm-check/), [net-check/](net-check/) | Programs that check a board, or the network, on their own |

## Put it on a door

Send the `rust` file of a [release](https://github.com/aijayadams/wayzn-afterlife/releases/latest) to a Board swap that is already set
up, with the door still:

```
WAYZN_DOOR_KEY=<the door key> python3 tools/door.py wayzn-control.local update wayzn-board-swap-c5-rust-<version>-update.bin
```

It confirms itself once it has been on the network for 20 s; until then a restart brings back the firmware before it. `go back` on
the [console](../../docs/API.md) does that later too. After a crash, `status` there says what happened.

A new board takes the `rust` `factory` file, [over J1](../README.md#ready-made-firmware) like the C++ one.

## Build it

It takes [Rust](https://rustup.rs) with the targets `riscv32imac-unknown-none-elf` and `wasm32-unknown-unknown` (for the setup page), and
[espflash](https://github.com/esp-rs/espflash) to make the file. From `control/`:

```
cargo build --release --features motor
espflash save-image --chip esp32c5 --flash-size 8mb --flash-mode dio target/riscv32imac-unknown-none-elf/release/control update.bin
```

Without `--features motor` the motor driver stays asleep, whatever is asked for. The PWM for the ESP32-C5 and two network fixes come
from forks of esp-hal and smoltcp, named in [control/Cargo.toml](control/Cargo.toml).

`tools/door.py <door address> log` reads the log, encrypted. On a door whose key still works in plain, `log to <address>` on the
console sends it to a syslog server from the next restart on; `log off` ends it.

`tools/page_module.py` puts a change of [setup-page/](setup-page/), [noise/](noise/) or the setup page's script into the door page
and the C++ firmware.

## Tests

`cargo test` runs all of these in about half a minute:

- **Against the C++:** both on the same random inputs, and the detector on the recorded doorway captures.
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
