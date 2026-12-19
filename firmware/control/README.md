# wayzn-control firmware (Phase B, bring-up)

**Phase B.** This runs on the ESP32-C5 of our replacement control board
([hardware/control-board](../../hardware/control-board/)). It is not the Phase A firmware: for an
ESP32 added to Wayzn's existing board, see [../brain](../brain/) ([which is which](../README.md)).

For now it is bring-up firmware: Wi-Fi, OTA updates, a network console and hardware checks, with
the motor driver held off except for the short, guarded test moves asked for on the console. The commands, every check and its result are in
[docs/CONTROL-BOARD-BRINGUP.md](../../docs/CONTROL-BOARD-BRINGUP.md).

Before flashing, run the motion test against a simulated drive (from this folder):
`c++ -std=c++17 -O2 -Wall -I src test/motion_test.cpp -o /tmp/motion_test && /tmp/motion_test`

Build: `pio run -e control`; over Wi-Fi: `pio run -e control-ota -t upload`. Wi-Fi and passwords
come from `secrets.ini` at the top of the repo (gitignored; copy the `.example`).
