# Firmware

| Folder | For | Runs on | What it does |
|---|---|---|---|
| [brain/](brain/) | ESP32 Add-on | A classic ESP32 dev board wired to Wayzn's control board | Door logic, dog detection, Wi-Fi API. Sends commands to Wayzn's STM32, which runs the motor |
| [control/](control/) | Board swap | The ESP32-C5 on [our control board](../hardware/control-board/) | The same, and drives the motor itself |
| [h2-door/](h2-door/) | Board swap | The ESP32-H2 on the same board | Matter over Thread. Passes commands to the C5 and reports the door's state |
| [matter-door/](matter-door/) | Both | | The Matter pairing code, shared with h2-door, and the Matter door used by the Add-on's experimental build |

```mermaid
flowchart LR
  subgraph A["ESP32 Add-on"]
    direction TB
    EA["ESP32 dev board (brain)<br/>door logic, detector, API"] -- serial commands --> STM["Wayzn's STM32<br/>motor control"]
  end
  subgraph B["Board swap"]
    direction TB
    H2["ESP32-H2 (h2-door)<br/>Matter over Thread"] <-- serial --> C5["ESP32-C5 (control)<br/>door logic, detector, API,<br/>motor control"] --> DRV["DRV8876<br/>motor driver"]
  end
```

- Both use the same dog detector ([Detection](../docs/DETECTION.md)) and serve the same [API](../docs/API.md).
- No build needs settings. Each door gets its Wi-Fi from a phone and makes its own key ([setup guide](../docs/PAIRING.md)).
- For development, an optional `secrets.ini` at the top of the repo (copy [`secrets.ini.example`](../secrets.ini.example);
  never committed) can preset the Wi-Fi, key, update password and a syslog host.
