# ESP32 Add-on: wiring and design

An ESP32 dev board wired to Wayzn's own control board. It takes over from the cloud module (the imp), which is held in
reset. Wayzn's motor controller (the STM32) stays, with its firmware, and still runs the motor.

- Wayzn's board: [WYP-BC-100](hardware/WYP-BC-100.md) · Motor controller: [firmware](STM-FIRMWARE.md), [protocol](STM-PROTOCOL.md)
- What the ESP32 firmware does: [firmware/brain](../firmware/brain/README.md)

## Wiring the ESP32

<img src="wiring.svg#gh-light-mode-only" alt="Wiring the ESP32 to the Wayzn board">
<img src="wiring-dark.svg#gh-dark-mode-only" alt="Wiring the ESP32 to the Wayzn board">

| ESP32 | Board | Why |
|---|---|---|
| 3V3 | STM+IMP header **3V3** (square pad) | power from the board (into 3V3, not VIN) |
| GND | STM+IMP header **GND** | |
| GPIO26 | STM+IMP header **TX** (STM32 TX) | ESP32 receives the STM32's status and replies |
| GPIO25 | STM+IMP header **RX** (STM32 RX) | ESP32 sends shell commands |
| GPIO21 | **TP1** (I2C SCL) | Grid-EYE and accelerometer bus |
| GPIO22 | **TP2** (I2C SDA) | |
| GPIO27 | **SW300 (EXP RST), top-right pad** (STM32 NRST) | open-drain reset pulse at boot and if the STM32 goes silent |
| (jumper) | **IMP_RST (SW1): top-right pad to bottom-left pad** | holds the imp004m in reset so it never drives the UART or I2C |

Roughly to scale; [tools/wiring/gen_wiring.py](../tools/wiring/gen_wiring.py) draws it. Photo of the connection points:
[bench_stm-imp-connectors](../photos/2026-11-20_bench_stm-imp-connectors.jpeg).

- **Never connect the ESP32's USB while its 3V3 wire is connected.**
- The wires run next to the motor and the pads are small: keep them short and glue or tape them near the joints.
- The board's 3.3 V supply runs the ESP32 at full Wi-Fi load without brownouts.

## Who does what

| | ESP32 | Wayzn's STM32 |
|---|---|---|
| Decides when to move | Yes | Only for the door's button |
| Drives the motor | No: it sends commands such as `open` and `close` | Yes |
| Force limit | | Yes: stops and reverses on too much current |
| Thermal sensor | Reads it and decides if the doorway is clear | |
| Position | Keeps the travel, and restores the position after a restart | Counts the encoder, but forgets everything when it restarts |
| Settings, API, Wi-Fi | Yes | |

## Inside the ESP32 firmware

```mermaid
flowchart TB
  subgraph core1["core 1: door loop"]
    P["STM link<br/>parser + paced queue"] --> SUP["supervisor<br/>state, position, faults"]
    GE["Grid-EYE detector<br/>presence / occupied"] --> SAFE["safety<br/>obstruction, oscillation,<br/>timeouts → fail open"]
    SUP --> ACT["motion()<br/>one command, deduped"]
    SAFE --> ACT
    AUTO["auto-open<br/>(schedulable)"] --> ACT
  end
  subgraph core0["core 0: network"]
    WIFI["Wi-Fi, OTA"]
    TEL["telnet console"]
    API["HTTP API"]
  end
  API -- "queue" --> ACT
  SUP -- "snapshot" --> API
```
