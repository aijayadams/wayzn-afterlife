# Firmware

Two separate firmwares, one for each way of doing it. The names are short, so to be explicit:

- **brain** (`firmware/brain/`) is the **ESP32 Add-on**: the ESP32 you add to Wayzn's existing
  board. It replaces the cloud "brain" (the imp) and leaves the motor to Wayzn's STM32.
- **control** (`firmware/control/`) is the **Board swap**: the firmware for our own control
  board's ESP32-C5, which replaces Wayzn's whole board and drives the motor itself.
  It runs a real door since 2026-12-19, with the same local API as the ESP32 Add-on over Wi-Fi.
  Matter over Thread through the board's ESP32-H2, for everyday open and close, is next
  ([why both](../docs/CONTROL-BOARD.md#control-paths-matter-over-thread-and-the-local-api)).

They run on different boards and don't share a build. The Board swap's board also has an ESP32-H2 (the
Thread radio), with its own test firmware:

- **h2-door** (`firmware/h2-door/`) is **Board swap, test only**: a simulated door (no motor) that
  the H2 exposes over Thread as a Matter door, to settle how the door looks in Home Assistant
  and how pairing behaves. It is not connected to the real door yet.

| Folder | For | Runs on | Drives the motor? | Status |
|---|---|---|---|---|
| [brain/](brain/) | Add-on | A classic ESP32 dev board (`esp32dev`) wired to **Wayzn's own control board**, in place of the imp | No: it sends commands to Wayzn's STM32, which runs the motor | Works: ran a door every day until the Board swap replaced it. The one to use with Wayzn's board |
| [control/](control/) | Board swap | The ESP32-C5 on **our replacement control board** ([hardware/control-board](../hardware/control-board/)) | Yes, directly through the DRV8876 | Works: runs a door since 2026-12-19 ([progress](../docs/CONTROL-BOARD-BRINGUP.md)) |
| [h2-door/](h2-door/) | Board swap | The ESP32-H2 on our board (ESP-IDF + esp-matter, not PlatformIO) | No: the door is a timer | Test: Matter Closure over Thread ([results](../docs/CONTROL-BOARD-BRINGUP.md#matter-door-a-simulated-door-in-home-assistant)) |

```mermaid
flowchart LR
  subgraph A["ESP32 Add-on: brain"]
    direction TB
    EA["ESP32 dev board<br/>door logic, detector, API"] -- serial commands --> STM["Wayzn's STM32<br/>motor control"]
  end
  subgraph B["Board swap: control"]
    direction TB
    C5["ESP32-C5 on our board<br/>door logic + motor control"] --> DRV["DRV8876"]
  end
```

**What carried over.** The Board swap uses the ESP32 Add-on's Grid-EYE detector unchanged (`presence2.h`,
`drift.h`) and serves the same API. What the ESP32 Add-on delegates to the STM32 (the motor loop,
stall and force limits) the Board swap does itself; see
[docs/CONTROL-BOARD.md](../docs/CONTROL-BOARD.md).

Neither needs settings built in: after the first flash over USB, each door gets your Wi-Fi from your phone and its key
by a claim ([setup guide](../docs/PAIRING.md)), and updates over Wi-Fi with that key. A developer's optional
`secrets.ini` at the top of the repo (gitignored; copy the `.example`) is still read if it's there.
