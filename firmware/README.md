# Firmware

Two separate firmwares, one for each phase. The names are short, so to be explicit:

- **brain** (`firmware/brain/`) is **Phase A**: the ESP32 you add to Wayzn's existing
  board. It replaces the cloud "brain" (the imp) and leaves the motor to Wayzn's STM32.
  This is the one to flash into a door today.
- **control** (`firmware/control/`) is **Phase B**: the firmware for our own control
  board's ESP32-C5, which replaces Wayzn's whole board and will drive the motor itself.
  Today it's bring-up firmware. It will offer the same local API as Phase A over Wi-Fi,
  and Matter over Thread through the board's ESP32-H2 for everyday open and close
  ([why both](../docs/CONTROL-BOARD.md#control-paths-matter-over-thread-and-the-local-api)).

They run on different boards and don't share a build. Phase B's board also has an ESP32-H2 (the
Thread radio), with its own test firmware:

- **h2-door** (`firmware/h2-door/`) is **Phase B, test only**: a simulated door (no motor) that
  the H2 exposes over Thread as a Matter door, to settle how the door looks in Home Assistant
  and how pairing behaves before the real door logic is written.

| Folder | Phase | Runs on | Drives the motor? | Status |
|---|---|---|---|---|
| [brain/](brain/) | A | A classic ESP32 dev board (`esp32dev`) wired to **Wayzn's own control board**, in place of the imp | No: it sends commands to Wayzn's STM32, which runs the motor | In service: the one to flash into a door today |
| [control/](control/) | B | The ESP32-C5 on **our replacement control board** ([hardware/control-board](../hardware/control-board/)) | Yes, directly through the DRV8876, once written; the bring-up firmware holds it off | Bring-up only ([progress](../docs/CONTROL-BOARD-BRINGUP.md)) |
| [h2-door/](h2-door/) | B | The ESP32-H2 on our board (ESP-IDF + esp-matter, not PlatformIO) | No: the door is a timer | Test: Matter Closure over Thread ([results](../docs/CONTROL-BOARD-BRINGUP.md#matter-door-a-simulated-door-in-home-assistant)) |

```mermaid
flowchart LR
  subgraph A["Phase A: brain"]
    direction TB
    EA["ESP32 dev board<br/>door logic, detector, API"] -- serial commands --> STM["Wayzn's STM32<br/>motor control"]
  end
  subgraph B["Phase B: control"]
    direction TB
    C5["ESP32-C5 on our board<br/>door logic + motor control"] --> DRV["DRV8876"]
  end
```

**What will carry over.** Phase B's door logic will come from Phase A: the Grid-EYE
detector (`brain/src/presence2.h`) and the parts that don't talk to the STM32 are
host-buildable headers on purpose. What Phase A delegates to the STM32 (the motor loop,
stall and force limits) Phase B has to do itself; see
[docs/CONTROL-BOARD.md](../docs/CONTROL-BOARD.md).

Both read Wi-Fi and passwords from `secrets.ini` at the top of the repo (gitignored; copy the
`.example`), and both update over Wi-Fi after the first flash.
