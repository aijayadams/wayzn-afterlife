# wayzn-control firmware (Phase B, bring-up)

**Phase B.** This runs on the ESP32-C5 of our replacement control board
([hardware/control-board](../../hardware/control-board/)). It is not the Phase A firmware: for an
ESP32 added to Wayzn's existing board, see [../brain](../brain/) ([which is which](../README.md)).

For now it is bring-up firmware with the first door logic: Wi-Fi, OTA updates, a network console, hardware
checks, finding its position after a power-up, the door button, not closing on a warm doorway, and the
same local API as Phase A ([docs/API.md](../../docs/API.md)), so the `wayzn` Home Assistant integration drives
it. The door logic is off until `door on`, and opening for a dog until `door auto on`. The commands, every check and its result are in
[docs/CONTROL-BOARD-BRINGUP.md](../../docs/CONTROL-BOARD-BRINGUP.md).

Before flashing, run the host tests (from this folder): the motion against a simulated drive, the door logic, and Phase
A's detector test against our copy of its detector (`src/presence2.h` and `src/drift.h` stay identical to `../brain/src`):

```
c++ -std=c++17 -O2 -Wall -I src test/motion_test.cpp -o /tmp/motion_test && /tmp/motion_test
c++ -std=c++17 -O2 -Wall -I src test/door_test.cpp -o /tmp/door_test && /tmp/door_test
c++ -std=c++17 -O2 -I src ../brain/test/detector_test.cpp -o /tmp/det && (cd ../brain && /tmp/det)
```

Build: `pio run -e control`; over Wi-Fi: `pio run -e control-ota -t upload`. Wi-Fi and passwords
come from `secrets.ini` at the top of the repo (gitignored; copy the `.example`).
