| File | For | Target | Use it to |
|---|---|---|---|
| `wayzn-esp32-addon-VERSION-factory.bin` | ESP32 Add-on | `esp32` | Set up a new ESP32 dev board over USB. **Erases a door's settings and key** |
| `wayzn-esp32-addon-VERSION-update.bin` | ESP32 Add-on | `esp32` | Update a door that is already set up; keeps everything |
| `wayzn-board-swap-c5-VERSION-factory.bin` | Board swap | `esp32c5` | Set up a new board over J1. **Erases a door's settings and key** |
| `wayzn-board-swap-c5-VERSION-update.bin` | Board swap | `esp32c5` | Update a door that is already set up; keeps everything |
| `wayzn-board-swap-c5-rust-VERSION-factory.bin` | Board swap | `esp32c5` | Set up a new board over J1 with the [firmware in Rust](https://github.com/aijayadams/wayzn-afterlife/blob/VERSION/firmware/control-rs/README.md). **Erases a door's settings and key** |
| `wayzn-board-swap-c5-rust-VERSION-update.bin` | Board swap | `esp32c5` | Update a door that is already set up to the [firmware in Rust](https://github.com/aijayadams/wayzn-afterlife/blob/VERSION/firmware/control-rs/README.md); keeps everything, and can go back |
| `wayzn-board-swap-h2-VERSION.zip` | Board swap | `esp32h2` | Set up or update the Matter radio, through the C5; keeps its pairings |

Target is the chip each file is built for, as PlatformIO, ESP-IDF and esptool (`--chip`) name it.

[How to flash them](https://github.com/aijayadams/wayzn-afterlife/blob/VERSION/firmware/README.md#ready-made-firmware) ·
[Setting up a door](https://github.com/aijayadams/wayzn-afterlife/blob/VERSION/docs/PAIRING.md)

The files hold no Wi-Fi name, password or key: each door gets its own when you set it up.
