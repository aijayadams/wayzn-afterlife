# h2-door: a simulated door on the H2, as a Matter Closure

**Board swap, test only.** Runs on the control board's ESP32-H2 and moves no motor: the door is a timer.
It exists to settle how the dog door should look to Matter and Home Assistant, and to test pairing and
recovery, apart from the real door logic (which now runs on the C5: [../control](../control/)). Results: [bring-up page](../../docs/CONTROL-BOARD-BRINGUP.md#matter-door-a-simulated-door-in-home-assistant).

What it exposes over Thread:

| Endpoint | Matter device type | Home Assistant shows |
|---|---|---|
| 1 | Closure (Matter 1.5), features Positioning + Calibration, semantic tag Closure.Door | a cover, device class `door`: open, close, stop |
| 2 | Occupancy Sensor | a binary sensor, device class `occupancy` ("dog in the doorway") |
| 3 | Window Covering (type Shutter, product Sliding shutter; Lift + PositionAwareLift): the same door again, for controllers that don't know Closure yet (Apple Home in 2026) | a second cover (blinds) |

The device calls itself **Pet Door** by **WAL** (Basic Information names, set in `main/CHIPProjectConfig.h`; the vendor and product IDs are
still Matter's test IDs). On the window covering, 0 % is open and 100 % closed; only fully open or fully closed is a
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

The simulated door takes 6 s for a full stroke. On its console (the H2's UART; from the C5:
`h2 send matter esp door ...`):

```
door status | dog on|off | fault stall|clear | travel <seconds> | forget
```

Every change is logged as one line, which the C5 shows on the status LED:
`door: pos=<closed|open|partial|unknown> pct=<0-100|-> main=<stopped|moving|waiting|calibrating|error> dog=<0|1>`.

**Pairing code:** each door makes its own on first start (`main/pairing.h`: a random passcode and discriminator,
the SPAKE2+ verifier, kept in NVS namespace `doorpair`), not Matter's public test code. The C5 asks for it with
`matter esp door pairing` and shows it, behind the door's key, as `GET /api/matter` (docs/API.md), in Home
Assistant and on the door page. `matter esp door pairing open` opens pairing for 15 minutes; `... pairing reset`
forgets the code and every pairing (the door's 15 s factory reset sends it). It still uses Matter's test vendor and
product IDs (0xFFF1, 0x8000) and test attestation, so apps call it uncertified.

**Pairing diagnostics** (also `matter esp door ...`): `fabrics` lists the controllers it is paired with, and
`fabrics remove <index>` drops one a controller left behind; `net` lists the IPv6 addresses Matter's IP stack holds;
`coex <idle> <txrx> <txrx_at>` sets how Thread shares the radio with Bluetooth (1 high, 2 middle, 3 low, 4 idle). The
H2 starts with Thread listening at LOW rather than ESP-IDF's IDLE: at IDLE, a phone's open Bluetooth link during
pairing made Apple's final connection over Thread get lost (docs/LOG.md, 2026-12-21). `matter esp ot_cli <command>`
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

Then pair from a phone (Home Assistant app: Add device, Add Matter device) and follow it with
`h2test.py pair`; see [tools/h2-pairing/h2test.py](../../tools/h2-pairing/h2test.py).

Started from esp-matter's light example (public domain / CC0).
