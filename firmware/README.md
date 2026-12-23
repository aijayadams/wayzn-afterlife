# Firmware

| Folder | For | Runs on | What it does |
|---|---|---|---|
| [brain/](brain/) | ESP32 Add-on | A classic ESP32 dev board wired to Wayzn's control board | Door logic, dog detection, Wi-Fi API. Sends commands to Wayzn's STM32, which runs the motor |
| [control/](control/) | Board swap | The ESP32-C5 on [our control board](../hardware/control-board/) | The same, and drives the motor itself |
| [control-rs/](control-rs/) | Board swap | The same ESP32-C5 | The same as control/, written in Rust |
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

## Ready-made firmware

Every [release](https://github.com/aijayadams/wayzn-afterlife/releases/latest) has every firmware, built and ready to flash.
`status` on the console and `/api/status` show which release a door runs.

**A new ESP32 Add-on or Board swap C5:** connect it to your computer and write the `factory` file at address `0x0`. Either use
[Espressif's web page](https://espressif.github.io/esptool-js/) in Chrome or Edge, or:

```
pip install esptool
esptool --port <port> write-flash 0x0 wayzn-esp32-addon-<version>-factory.bin
```

The Add-on connects by USB, before it is wired to the door. The Board swap connects through a
[serial adapter on J1](../docs/CONTROL-BOARD.md#first-flash). **A `factory` file erases a door's settings and key.**

**A door that is already set up:** send it the `update` file over Wi-Fi, with the door still. It keeps its settings and key. The sender is
[espota.py](https://github.com/espressif/arduino-esp32/blob/4.0.0/tools/espota.py), one Python file with nothing to install:

```
python3 espota.py -i wayzn-esp.local -a <the door key> -f wayzn-esp32-addon-<version>-update.bin
python3 espota.py -i wayzn-control.local -a <the door key> -f wayzn-board-swap-c5-<version>-update.bin
```

The `rust` file is the same firmware [written in Rust](control-rs/README.md); it is sent the same way.

**The Board swap's H2:** unzip its file into a folder, then from a copy of this repo (about 2 minutes, through the C5):

```
pip install esptool pyserial
WAYZN_DOOR_KEY=<the door key> python3 tools/h2-pairing/h2test.py flash <folder>
```

## Cutting a release

Each push runs the tests and builds every firmware ([ci.yml](../.github/workflows/ci.yml)). To release what is on `main`:

```
gh workflow run release.yml -f version=2026.12.21 -f notes="What changed"
```

or on GitHub: **Actions → Release → Run workflow**. The version is the date, with `.1` added for a second release that day. It
tests and builds everything again with the version in it, then tags `main` and publishes the files
([release.yml](../.github/workflows/release.yml)). If anything fails, nothing is tagged or published.
