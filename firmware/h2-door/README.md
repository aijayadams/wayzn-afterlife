# Board swap Matter firmware

Runs on the control board's ESP32-H2 and presents the door over Thread as a Matter device. It owns no door logic and
moves nothing: the C5 runs the door ([../control-rs](../control-rs/)) and sends its state here on every change and every
5 s, and each Matter command goes back to the C5 as one line, which the C5 checks and carries out like an API
command. It works with Home Assistant and Apple Home.

What it exposes over Thread:

| Endpoint | Matter device type | Home Assistant shows |
|---|---|---|
| 1 | Closure (Matter 1.5), features Positioning + Calibration, semantic tag Closure.Door | a cover, device class `door`: open, close, stop |
| 2 | Occupancy Sensor | a binary sensor, device class `occupancy` ("dog in the doorway") |
| 3 | Window Covering (type Shutter, product Sliding shutter; Lift + PositionAwareLift): the same door again, for controllers that don't know Closure, such as Apple Home | a second cover (blinds) |

The device calls itself **Pet Door** by **WAL** (`main/CHIPProjectConfig.h`). Apple Home shows it as "Matter Accessory",
because it takes names from Matter's registry of certified products. On the window covering, 0 % is open and 100 % closed; only fully open or fully closed is a
known position, anything else (part way, unknown, or no word from the C5 for 15 s) is null. A move to any position up to
half way opens the door (the bias is open), past half way closes it. SafetyStatus carries ObstacleDetected (blocked),
HardwareFailure (another fault), ManualOperation (arm swung up) and FailedCommunication (no word from the C5).

How the door states map:

| Door | Closure |
|---|---|
| Position not known (after power-up, after a stall) | OverallCurrentState present, position null: Home Assistant shows `unknown` |
| Open, closed, part way | position FullyOpened, FullyClosed, PartiallyOpened |
| Moving, calibrating | MainState Moving, Calibrating |
| Close asked while a dog is in the doorway | MainState WaitingForMotion until the doorway is clear |
| Dog arrives while closing | reverses to open |
| Stall | MainState Error, error list PhysicallyBlocked, position unknown |

Between the H2 and the C5 (the H2's UART; from the C5's console, `h2 send matter esp door ...`), as in the comment at
the top of `main/app_main.cpp`: the C5 sends `door set pos=.. main=.. dir=.. dog=.. acc=.. err=..`; the H2 prints
`door cmd: open|close|stop|calibrate` for a Matter command and `door: pos=.. main=.. dog=..` on each change. If the
C5 goes quiet for 15 s the position becomes unknown, since nothing is reported that can't be proven fresh.

**Pairing code:** each door makes its own on first start (`../matter-door/pairing.h`: a random passcode and discriminator,
the SPAKE2+ verifier, kept in NVS namespace `doorpair`), not Matter's public test code. The C5 asks for it with
`matter esp door pairing` and shows it, behind the door's key, as `GET /api/matter` (docs/API.md), in Home
Assistant and on the door page. `matter esp door pairing open` opens pairing for 15 minutes; `... pairing reset`
forgets the code and every pairing (the door's 15 s factory reset sends it). It still uses Matter's test vendor and
product IDs (0xFFF1, 0x8000) and test attestation, so apps call it uncertified.

**Pairing diagnostics** (also `matter esp door ...`): `fabrics` lists the controllers it is paired with, and
`fabrics remove <index>` drops one a controller left behind (`POST /api/matter/forget` has the C5 drop them all); `net` lists the IPv6 addresses Matter's IP stack holds;
`coex <idle> <txrx> <txrx_at>` sets how Thread shares the radio with Bluetooth (1 high, 2 middle, 3 low, 4 idle). The
H2 starts with Thread listening at LOW rather than ESP-IDF's IDLE: at IDLE, a phone's open Bluetooth link during
pairing makes Thread lose frames, and Apple's final connection never arrives (inferred). `matter esp ot_cli <command>`
is OpenThread's own CLI (`state`, `neighbor table`, `srp client host`, `ping <address>`).

## Build and flash

ESP-IDF v5.5.5 (the version esp-matter 1.6 lists; ESP-IDF 6 doesn't build its components) and the
esp-matter component, which `idf.py` fetches:

```
. $IDF_PATH/export.sh
idf.py set-target esp32h2 && idf.py build
python ../../tools/h2-pairing/h2test.py flash build              # through the C5, about 2 minutes
python ../../tools/h2-pairing/h2test.py flash build --erase-nvs  # also forget pairings and Thread
```

The way through the C5 is for flashing. Reading long pieces of the H2's flash back through it (`esptool read_flash`) loses
bytes and fails; short answers and the checksum after flashing come through.

Then pair it with the [setup guide](../../docs/PAIRING.md). `h2test.py pair` follows a pairing step by step.

## Good to know

- **Apple Home makes two pairings.** Removing the door there can leave one behind, and the door then stays closed to new
  pairings until pairing is opened again.
- **After the H2 restarts,** a controller can take about 36 s to reach it again.
- **While a close waits for a clear doorway,** Home Assistant's Matter door shows "closing" although the door is open.
- **In the Error state** Matter itself refuses every move, including open.
- **The H2 doesn't answer pings from outside Thread.** Test with UDP (`matter esp ot_cli udp ...`) instead.
- **After a Thread border router restarts,** other machines can keep an old route to the door for up to 30 minutes.

Based on esp-matter's light example (public domain / CC0).
