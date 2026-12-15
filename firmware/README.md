# Firmware

Two separate firmwares, one for each phase. The names are short, so to be explicit:

- **brain** (`firmware/brain/`) is **Phase A**: the ESP32 you add to Wayzn's existing
  board. It replaces the cloud "brain" (the imp) and leaves the motor to Wayzn's STM32.
  This is the one to flash into a door today.
- **control** (`firmware/control/`) is **Phase B**: the firmware for our own control
  board's ESP32-C5, which replaces Wayzn's whole board and will drive the motor itself.
  Today it's bring-up firmware.

They run on different boards and don't share a build.

| Folder | Phase | Runs on | Drives the motor? | Status |
|---|---|---|---|---|
| [brain/](brain/) | A | A classic ESP32 dev board (`esp32dev`) wired to **Wayzn's own control board**, in place of the imp | No: it sends commands to Wayzn's STM32, which runs the motor | In service: the one to flash into a door today |
| [control/](control/) | B | The ESP32-C5 on **our replacement control board** ([hardware/control-board](../hardware/control-board/)) | Yes, directly through the DRV8876, once written; the bring-up firmware holds it off | Bring-up only ([progress](../docs/CONTROL-BOARD-BRINGUP.md)) |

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

Both read Wi-Fi and passwords from `tools/uart-sniffer/secrets.ini` (gitignored; copy the
`.example`), and both update over Wi-Fi after the first flash.
