<p align="center"><img src="docs/images/logo.svg#gh-light-mode-only" height="150" alt="Wayzn Afterlife logo: a sliding dog door with a gold paw print and a halo above it"><img src="docs/images/logo-dark.svg#gh-dark-mode-only" height="150" alt="Wayzn Afterlife logo: a sliding dog door with a gold paw print and a halo above it"></p>

# Wayzn Afterlife

Wayzn's cloud shuts down in March 2027, and a Wayzn sliding dog door needs it to decide when to open. This project gives the
door a brain of its own: open firmware and hardware that run it on your own network, with no cloud and no account.

<p align="center"><a href="https://aijayadams.github.io/wayzn-afterlife/"><img src="docs/images/intro.webp" width="640" alt="From the cartoon: a sad white schnauzer with its nose against the glass door, a circuit board with wings and a halo landing in the door's case, and the door opening for the dog"></a><br>
<a href="https://aijayadams.github.io/wayzn-afterlife/"><b>Watch the cartoon and see how it works</b></a></p>

- **It opens for your dog,** using the door's own thermal sensor, and stays open while a dog is in the way. This needs no network.
- **You control it from a web page or Home Assistant,** over your Wi-Fi, encrypted.
- **Apple Home and other Matter apps** work too, over Thread (Board swap only; tested with Apple Home and Home Assistant).

**[Set up a door](docs/PAIRING.md)** · **[Door page](https://aijayadams.github.io/wayzn-afterlife/door/)** ·
**[Something's wrong](docs/DEBUGGING.md)** · **[Under the hood](https://aijayadams.github.io/wayzn-afterlife/tech/)** · **[Discord](https://discord.gg/PcHCGrkvbK)** ·
**[Report a bug](https://github.com/aijayadams/wayzn-afterlife/issues)**

## Two ways to do it

Both keep the door, its motor and its sensor. Pick one; neither needs the other.

| | ESP32 Add-on | Board swap |
|---|---|---|
| **What you do** | Wire an ESP32 dev board to Wayzn's control board | Replace Wayzn's control board with ours: same size, same plugs |
| **Pick it if** | Your Wayzn board works and you can solder a few wires | Your Wayzn board is dead, or you want Matter |
| **You need** | An ESP32 dev board (a few dollars), seven wires and a jumper | Our circuit board, ordered and assembled |
| **Works with** | Home Assistant, the web page, anything that uses the [API](docs/API.md) | The same, plus Matter apps over Thread |
| **Who runs the motor** | Wayzn's motor controller, with its own force limit | Our board, with a force limit in firmware and a current cap in hardware |
| **Arm swung up** | Not noticed | Retracts the arm and leaves the door alone until you press the button |
| **Tested** | Ran a real door every day | Runs a real door every day ([known limits](docs/CONTROL-BOARD.md#known-limits)) |

<img src="docs/before-after.svg#gh-light-mode-only" alt="Original, ESP32 Add-on and Board swap, one row per layer of the door. Original: the Wayzn app, the Wayzn and Electric Imp clouds, and on Wayzn's control board the imp module, the STM32 motor controller and the DRV8828 motor driver. ESP32 Add-on, works today: your home automation over local Wi-Fi with no cloud, and an ESP32 dev board, separate from Wayzn's control board and wired to it, as the brain; Wayzn's board stays, with its STM32 and DRV8828 working and its imp module held off. Board swap, works in a door: your home automation over Matter on Thread, or Home Assistant and the local API over Wi-Fi; our own control board, where an ESP32-C5 (with an ESP32-H2 radio for Thread) is the brain and runs the motor itself through a DRV8876 with a 1.1 A cap; the STM32 is gone. The door itself (motor, encoder, 8×8 thermal sensor, case) is kept either way.">
<img src="docs/before-after-dark.svg#gh-dark-mode-only" alt="Original, ESP32 Add-on and Board swap, one row per layer of the door. Original: the Wayzn app, the Wayzn and Electric Imp clouds, and on Wayzn's control board the imp module, the STM32 motor controller and the DRV8828 motor driver. ESP32 Add-on, works today: your home automation over local Wi-Fi with no cloud, and an ESP32 dev board, separate from Wayzn's control board and wired to it, as the brain; Wayzn's board stays, with its STM32 and DRV8828 working and its imp module held off. Board swap, works in a door: your home automation over Matter on Thread, or Home Assistant and the local API over Wi-Fi; our own control board, where an ESP32-C5 (with an ESP32-H2 radio for Thread) is the brain and runs the motor itself through a DRV8876 with a 1.1 A cap; the STM32 is gone. The door itself (motor, encoder, 8×8 thermal sensor, case) is kept either way.">

## Getting started with the ESP32 Add-on

**You need:**

- an ESP32 dev board, the classic kind sold as "DevKitC" or "WROOM-32"
- a soldering iron, thin wire, and some practice soldering to small pads
- a computer with a USB port

Allow an evening. Some doors' cases come apart by hand; others are glued and take patience and a prying tool.

1. **Load the firmware over USB, on the bench,** before the ESP32 is wired to anything: put the
   [ready-made firmware](firmware/README.md#ready-made-firmware) on it, or [build it yourself](firmware/brain/README.md).
   Then unplug the USB.
2. **Wire it to the door's control board,** following the [wiring diagram](docs/ADD-ON.md#wiring-the-esp32). It takes its
   power from that board, so from here on **never plug in its USB while it is wired to the door.** Leave the case open for now.
3. **Power the door and stand clear.** The sensor warms up for 90 seconds. Once the doorway has been empty for 10 seconds, the
   door opens fully and closes to find its ends, which takes about 90 seconds.
4. **[Set it up](docs/PAIRING.md):** your phone gives it your Wi-Fi, then you claim it from Home Assistant or the door page.
   About five minutes.
5. **Open and close it once, then close the case.** The ESP32's BOOT button ends up inside. You only need it if the door loses
   your Wi-Fi for good.

If the door hasn't closed properly after a few minutes, or stays open with a fault, do step 4 anyway. Then measure how far the
panel slides from fully closed to fully open, enter it as **Expected travel**, and press **Clear fault**: it finds its ends
again. Wayzn's motor controller can't always do that without it.

## Getting started with the Board swap

<p align="center"><img src="docs/images/board-swap-in-door.jpg" width="760" alt="A Wayzn door unit with its cover off, mounted on a sliding door. Our green control board sits where Wayzn's was, next to the motor: the 12 V and motor cables plug in on its left, the thermal sensor and encoder cables on its right, and two thin antenna cables run from its two radio modules"></p>

**You need:**

- [our control board](hardware/control-board/): [have it assembled](hardware/control-board/fab/ORDER.md#have-it-assembled), or build it yourself
- a 3.3 V USB-serial adapter, for the very first load
- a 12 V bench supply

1. **Load the firmware over serial, on the bench,** with nothing else plugged in ([how](docs/CONTROL-BOARD.md#first-flash)): the
   [ready-made firmware](firmware/README.md#ready-made-firmware), or [build it yourself](firmware/control-rs/README.md#build-it).
   Everything after this goes over Wi-Fi.
2. **Still on the bench, put it on your Wi-Fi and claim it,** with steps 1 and 2 of the [setup guide](docs/PAIRING.md).
3. **For Matter, load the Thread radio's firmware** through the board, over Wi-Fi
   ([how](firmware/README.md#ready-made-firmware)).
4. **Power off, take out Wayzn's board and fit ours,** with the same cables: 12 V, motor, thermal sensor, encoder.
5. **Power the door, stand clear and [teach it your door](docs/PAIRING.md#step-3-teach-it-your-door-board-swap)** with two
   buttons on the door page. It does this once. After a power cut it only touches the open end.
6. **Optional: [add it to Apple Home or another Matter app](docs/PAIRING.md#optional-apple-home-google-home-and-other-matter-apps-board-swap).**

## Updating

When a newer release is out, the [door page](https://aijayadams.github.io/wayzn-afterlife/door/) shows **Update firmware**. It
takes about 2 minutes, and the door keeps its settings. The Thread radio, older firmware and updating from a computer are
in [firmware/README.md](firmware/README.md#ready-made-firmware).

## Documentation

| About | Pages |
|---|---|
| **Using it** | [Pairing guide](docs/PAIRING.md) · [Finding out what's wrong](docs/DEBUGGING.md) · [Button and light (Board swap)](firmware/control-rs/README.md#the-button) · [API and settings](docs/API.md) · [Encryption](docs/ENCRYPTION.md) |
| **ESP32 Add-on** | [Wiring and design](docs/ADD-ON.md) · [Firmware](firmware/brain/README.md) |
| **Board swap** | [The control board](docs/CONTROL-BOARD.md) · [Parts, pins and ordering](hardware/control-board/README.md) · [Firmware](firmware/control-rs/README.md) · [Matter firmware](firmware/h2-door/README.md) |
| **Both** | [Dog detection](docs/DETECTION.md) · [Firmware overview](firmware/README.md) |
| **Wayzn's hardware** | [Control board](docs/hardware/WYP-BC-100.md) · [Dimensions](docs/hardware/WYP-BC-100-MECHANICAL.md) · [Pin map](docs/hardware/STM32-PINMAP.md) · [Thermal sensor board](docs/hardware/ir-sensor-board.md) · [Motor controller firmware](docs/STM-FIRMWARE.md) · [Its protocol](docs/STM-PROTOCOL.md) |

### Tools and data

| Folder | What it's for |
|---|---|
| [tools/door-app](tools/door-app/) | The door control web page |
| [tools/uart-sniffer](tools/uart-sniffer/), [tools/i2c-sniffer](tools/i2c-sniffer/) | Listen to Wayzn's board, or drive its motor controller, from an ESP32 |
| [tools/swd-dump](tools/swd-dump/), [tools/ghidra](tools/ghidra/) | Read your own board's motor controller firmware, and decompile it |
| [tools/h2-pairing](tools/h2-pairing/) | Flash and test the Board swap's Thread radio |
| [tools/power-test](tools/power-test/) | Check that a 3.3 V supply can run an ESP32 |
| [tools/diagrams](tools/diagrams/), [tools/wiring](tools/wiring/) | Generate the diagrams in these docs |
| [captures](captures/), [door-config](door-config/), [photos](photos/) | Raw recordings, one door's calibration, board photos |
| [hardware/carrier](hardware/carrier/) | An earlier plug-in board for the ESP32 Add-on, never built |

## Licence

- **Software** (firmware, tools, the door page) and documentation: [MIT](LICENSE).
- **Hardware** (everything in [hardware/](hardware/): schematics, board layouts, the carrier, fab outputs):
  [CERN-OHL-P v2](hardware/LICENSE), the permissive CERN Open Hardware Licence.

Both let you use, change and build what's here, as long as you keep the notice. Wayzn's own firmware isn't
part of this repo and isn't covered: it is never published here.
