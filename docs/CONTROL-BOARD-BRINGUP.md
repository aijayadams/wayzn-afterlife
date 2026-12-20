# Control board bring-up

Bring-up record for the Board swap's control board ([design notes](CONTROL-BOARD.md),
[KiCad project](../hardware/control-board/)), one block of the board at a time. It follows the
[bring-up plan](CONTROL-BOARD.md#bring-up-plan); every session's detail is in the [lab log](LOG.md).

Confidence tags as everywhere in `docs/`: **verified** (measured or read), **marking** (read off the part or
its datasheet), **inferred** (educated guess).

## Status

**2026-12-19, evening: the board runs the door.** Panel on, case closed, driven by the button, the thermal sensor and Home
Assistant. Still open: the 1.10 A hardware cap, and Matter on the real door.

<p align="center"><img src="images/board-swap-in-door.jpg" width="760" alt="The control board in the door unit, cover off, with the motor, thermal sensor, encoder and antennas connected"></p>

**🎉 2026-12-19: first full end-to-end run on real door hardware.** The board's own motor driver, encoder input,
thermal sensor input and button all work in the door, and the travel it measured is within 0.3 % of Wayzn's. The
hardware design is proven in its essentials.

<img src="bringup-status.svg#gh-light-mode-only" alt="The control board drawn as blocks, roughly where they sit, all marked working: 12 V input, motor output and motor driver (running the door's motor both ways, reading its current), 3.3 V supply, status LED, door button, ESP32-C5 (Wi-Fi, OTA updates), ESP32-H2 (Thread and Matter test), programming header and buttons, accelerometer, thermal sensor and encoder. The board runs a real door.">
<img src="bringup-status-dark.svg#gh-dark-mode-only" alt="The control board drawn as blocks, roughly where they sit, all marked working: 12 V input, motor output and motor driver (running the door's motor both ways, reading its current), 3.3 V supply, status LED, door button, ESP32-C5 (Wi-Fi, OTA updates), ESP32-H2 (Thread and Matter test), programming header and buttons, accelerometer, thermal sensor and encoder. The board runs a real door.">

Board v1, unit 1, hand-assembled (stencil, hotplate, iron for the through-hole parts). Since
2026-12-19 it is mounted in the door with the motor, encoder and Grid-EYE connected, and since
that afternoon the panel. That evening it took over the door ([door logic](#door-logic-position-button-doorway-sensor)).

| Block | Status | Result | Tag |
|---|---|---|---|
| 3V3 rail (TPS54202) | ✅ | Healthy on the meter | verified |
| 12 V sense (VM_ADC) | ✅ | 11.47 V on a ~12 V supply, after the SS54 reverse-polarity diode | verified |
| ESP32-C5 (U1) | ✅ | ESP32-C5HR8 rev v1.2, 48 MHz crystal, 8 MB flash (0x20/0x4017), 8 MB PSRAM | verified |
| C5 programming (J1, BOOT/RESET) | ✅ | `boot:0x2f (DOWNLOAD(UART0/USB))` with BOOT held: the GPIO27 strap fix works | verified |
| Wi-Fi and OTA | ✅ | Joins at -39 dBm on the bench; OTA updates (~50 s) every time | verified |
| Status LED (D3, WS2812B-2020) | ✅ | Works with a 300 ns "0" pulse; Arduino's `rgbLedWrite()` (400 ns) makes it flash wrong colours. [Below](#status-led-timing) | verified |
| ESP32-H2 (U2) | ✅ | ESP32-H2FH4S rev v1.2, 32 MHz crystal, 4 MB flash (0xc8/0x4016). Reset, download mode and UART from the C5; flashed over Wi-Fi through the C5. Joins Thread and pairs into Home Assistant as a Matter test light, which the C5 mirrors on the status LED ([below](#thread-and-matter-a-test-light)) | verified |
| Accelerometer (U3, LIS2DH12) | ✅ | Answers at 0x19, WHO_AM_I 0x33, ~1 g on Z with the board flat | verified |
| I2C bus | ✅ | Both lines idle high (4.7k pull-ups); only U3 on the bus without the Grid-EYE | verified |
| Door button (SW3) | ✅ | Presses and releases read; starts and stops a motor run | verified |
| Motor driver (U5, DRV8876) idle | ✅ | nFAULT high, nSLEEP/EN/PH held low from boot, IPROPI 0 mV | verified |
| Motor driver driving a test load (J6) | ✅ | 1 kΩ across J6: wakes with nFAULT high, drives both ways, IPROPI reads 8–10 mA against 11.5 mA expected; the firmware limit cuts the drive ([below](#motor-driver-into-a-1-kω-test-load)) | verified |
| Grid-EYE connector (J2) | ✅ | Sensor answers at 0x69; 64 pixels at 17.75–19.75 °C facing a room, its own thermistor 22.25 °C. Response to a warm hand not checked | verified |
| Encoder (J5, PCNT) | ✅ | Counts up opening, down closing; full travel 13,557 counts ([below](#the-real-motor-both-ends-of-the-drive)) | verified |
| Motor (J6), panel off | ✅ | Runs both ways at 20–40 % duty; ~350 counts/s and ~220 mA at 30 % ([below](#the-real-motor-both-ends-of-the-drive)) | verified |
| Motor with the panel on | ✅ | Closes and opens at 800 counts/s; the travel to the closed door is 13,424 counts | verified |
| Stopping on a blocked move | ✅ | A pillow in the doorway: stops and opens again on a sudden rise of about 90 mA | verified |
| 1.10 A hardware cap | ⬜ | The firmware stops well below it, so nothing has tested it yet | |

## Photos

**The bare boards** from JLCPCB: the power end (12 V and motor connectors, buck, motor driver, J1 holes) and the
other end (encoder and Grid-EYE connectors, BOOT/RESET, the H2's footprint).

<p>
<img src="images/bringup/01-bare-board-power-end.jpg" width="320" alt="Bare control board held in hand, power end: 12 V input, buck converter and motor driver footprints, J1 programming holes">
<img src="images/bringup/02-bare-board-other-end.jpg" width="320" alt="Bare control board held in hand, the other end: ENCODER and IR connector footprints, BOOT and RESET, the H2 module footprint">
</p>

**Assembly**, by hand: solder paste through the stencil, parts placed with tweezers under a magnifier, reflowed on
a hotplate, through-hole parts by iron.

<p>
<img src="images/bringup/04-bench-setup-another-angle.jpg" width="320" alt="The same bench setup from another angle">
</p>
<p>
<img src="images/bringup/05-board-1-populated.jpg" width="320" alt="Board 1 with paste and parts placed: both ESP32 modules, the buck inductor and the connectors">
<img src="images/bringup/06-board-1-on-hotplate.jpg" width="240" alt="Board 1 on the hotplate for reflow">
<img src="images/bringup/07-board-1-assembled.jpg" width="240" alt="Board 1 assembled after reflow">
</p>

**First power-up and programming:** 12 V from a bench supply, J1 wired to an Arduino UNO Q as the serial bridge
for the first flash ([below](#first-flash-without-a-usb-serial-adapter)), then both antennas fitted. The status LED
is the one under the shell's light pipe.

<p>
<img src="images/bringup/08-uno-q-on-j1-led-blue.jpg" width="320" alt="Board 1 wired to an Arduino UNO Q through J1, status LED blue">
<img src="images/bringup/09-uno-q-on-j1-led-red.jpg" width="320" alt="The same setup with the status LED red">
<img src="images/bringup/10-antennas-fitted.jpg" width="320" alt="Board 1 with both antennas fitted, status LED blue">
</p>

## How each check is run

Everything runs from the bring-up firmware, [firmware/control](../firmware/control/), over Wi-Fi once it's
on the board.

- **First flash:** any 3.3 V serial link on J1 (GND, TXO, RXI): hold BOOT, tap RESET, release BOOT, then
  `pio run -e control -t upload --upload-port <port>`. After that: `pio run -e control-ota -t upload`.
- **Console:** `nc wayzn-control.local 23`, first line `auth <api_token>`, then:

  | Command | Checks |
  |---|---|
  | `status` | Firmware, Wi-Fi, PSRAM, 12 V, button, motor current, driver fault and control lines |
  | `led <r> <g> <b>` / `led auto` | The status LED |
  | `i2c scan`, `acc` | The I2C bus, the accelerometer's ID and one X/Y/Z reading |
  | `ge`, `ge mon on\|off` | One Grid-EYE frame in °C, or a summary line a second |
  | `enc`, `enc zero`, `enc mon on\|off` | The encoder count since boot (not a door position) and the A/B levels |
  | `h2 reset`, `h2 boot` | Resets the H2 (normally or into download mode) and prints 1.5 s of its UART |
  | `h2 pins`, `h2 probe` | Line levels; `probe` shows whether the H2 is driving its TX line at all |
  | `h2 bridge on` | TCP port 3334 to the H2's UART for 10 minutes: `esptool --chip esp32h2 --port socket://wayzn-control.local:3334 --before no-reset ...` |
  | `h2 log [n]`, `h2 mon on\|off` | The H2's last log lines (the C5 keeps 64), or every new line as it arrives |
  | `h2 send <line>` | Types one line into the H2's console, e.g. `h2 send matter esp ot_cli state` |
  | `motor arm`, then `motor pulse <a\|b> <ms> [limit mA]` | **A resistor on J6 only, never the motor.** One full-duty pulse, at most 1000 ms, one per `arm` (valid 30 s); stops early on nFAULT or the current limit (default 50 mA, at most 300); prints the current, VM and nFAULT |
  | `motor arm`, then `motor jog <a\|b> <duty %> <ms> [max counts] [limit mA]` | **Panel off the drive.** One short ramped move (`a` opens, `b` closes), at most 60 %, 1 s and 1500 counts; stops on time, distance, current, nFAULT, low 12 V or an encoder that isn't advancing |
  | `measure [speed]` | **Panel off the drive, like the next two.** Finds both ends of the drive and keeps the travel in flash |
  | `home <a\|b> [speed]`, `pos` | After a restart: touches the open (`a`) or extended (`b`) end twice, and works out the position from the stored travel |
  | `closed [mA]` | **Panel on.** Finds the closed door: touches the frame twice, pressing up to that current, and keeps the position |
  | `learn`, `margin [open close]`, `prof` | Records the normal current along the travel; how far above it means blocked; the current seen since boot |
  | `limit [mA]` | The fixed current limit, over everything |
  | `start` | In place of the button, only with someone watching the door |
  | `go <0-100 % closed> [speed]` | Goes to a position, once homed. The door button starts `measure`, `home` and `go`, and stops them; so does losing the console (it must hear something every 1.5 s) |

  Otherwise the firmware holds the motor driver asleep with EN and PH low.

## Findings

### Status LED timing

Dim colours flashed bright on some frames, regularly, in step with each LED update; Wi-Fi and the pin's
drive strength made no difference. With a 400 ns "0" high time (what `rgbLedWrite()` sends) the LED read
some 0 bits as 1; at 300 ns it's solid (verified). The WS2812B-2020 datasheet gives T0H as 220-380 ns
(marking), so 400 ns is out of spec for this part. The firmware sends its own RMT frames at 300/800/1250 ns.

### Board definition: flash size and PSRAM

pioarduino's `esp32-c5-devkitc-1` is a 4 MB, no-PSRAM board: its bootloader rejects an 8 MB partition table
and boot-loops. `esp32-c5-devkitc1-n8r4` with 8 MB flash and DIO mode works with the -N8R8 module and finds
all 8 MB of PSRAM (verified). The C5 logs `psram_mspi: Failed to allocate dummy cacheline` at boot anyway;
PSRAM works.

### The C5's UART to the H2

`Serial1.begin()` on GPIO13/14 (also the C5's USB pins) in `setup()` left the UART unattached; the same call
later works, so the firmware starts it on first use (verified; the cause isn't known). The USB PHY pads were
already off.

### First flash without a USB-serial adapter

The first flash went through an Arduino UNO Q: a small sketch on its STM32 passes bytes between the router's
monitor (USB or TCP) and D0/D1. The router drops RPC replies bigger than its 256-byte buffer, so the sketch
moves 128 bytes at a time; esptool runs in ROM mode (`--no-stub`) at about 39 kbit/s (1.3 MB in 4.5
minutes). Any 3.3 V USB-serial adapter is simpler, if you have one.

### Motor driver into a 1 kΩ test load

The first drive of the DRV8876, with a 1 kΩ resistor across J6 instead of the motor (2026-12-15; 11.5 V on the
rail, so 11.5 mA and 0.13 W expected). `motor pulse` wakes the driver, sets PH, holds EN high and samples IPROPI
(about 27 000 readings a second) until the time is up, nFAULT drops or the current stays over the limit for 4
readings; then everything goes low again.

| Pulse | Current min / avg / max | VM before / lowest | nFAULT |
|---|---|---|---|
| A, 50 ms | 3 / 8 / 10 mA | 11.49 / 11.47 V | high |
| B, 50 ms | 4 / 10 / 11 mA | 11.52 / 11.47 V | high |
| A, 500 ms | 3 / 8 / 10 mA | 11.48 / 11.46 V | high |
| B, 500 ms | 5 / 10 / 15 mA | 11.51 / 11.46 V | high |
| A, 500 ms, limit 5 mA | stopped after 5 readings (<1 ms) | 11.48 V | high |

- **The driver wakes and drives both directions; nFAULT stays high (verified).** No fault on wake, during or after.
- **The firmware current limit cuts the drive within a millisecond (verified)** with the limit set below the load.
- **IPROPI reads 15–30 % low at this level (verified):** 8–10 mA for 11.5 mA. At 3.0 V/A that's 25–30 mV,
  the bottom of the ADC's range, where the ESP32's calibration is weakest, and the idle reading clips at 0 mV
  so any offset is hidden (inferred). A real motor draws 400–750 mA (1.2–2.3 V on IPROPI), well inside the
  accurate range; check the scale there against a meter before trusting the limits.
- Not tested here: the 1.10 A hardware cap. The motor and PWM came next.

### The real motor: both ends of the drive

Board 1 in the door on 2026-12-19, with the panel off the drive (raw log:
[captures/2026-12-19_control_seek-ends.log](../captures/2026-12-19_control_seek-ends.log)). PWM is 20 kHz on EN.

| At 30 % duty | Count, from the open end | At the stop |
|---|---|---|
| Open end (retracted) | 0 | Encoder stopped advancing, current down to 7 mA |
| Closed end (extended) | -13,557 | Encoder stopped advancing, current down to 10 mA |

- **Full travel is 13,557 counts (verified),** against Wayzn's 13,588 with the panel on. So the closed door may sit
  very near the drive's own extended end (inferred; to check with the panel).
- **Direction `a` (PH low, J6 OUT_A high) opens and counts up; `b` closes and counts down (verified).** Wayzn's
  STM32 counts the other way.
- **At both ends the current falls to almost nothing instead of rising (verified).** Wayzn's controller saw the
  same at the open end (idle 27 mA in `captures/2026-11-21_P1_bench-open-close.log`). The drive probably has a
  switch at each end that cuts the motor, with the way back left open (inferred). A loose motor wire looks the
  same, so firmware may only call it an end when the position agrees.
- **No-load baseline (verified):** about 350 counts/s and 220–235 mA at 30 %, about 500 counts/s and 250 mA at 40 %.
  It coasts 6 counts at most after a stop.
- **Current needs averaging (verified):** single readings swing from about 100 to 480 mA at a steady speed; a 50 ms
  average holds within about 10 mA.
- **Stops seen working (verified):** distance, time, a current limit (set to 100 mA, cut after 43 ms), the encoder
  not advancing, and the door button.
- Not tested yet: a blocked move, the 1.10 A cap, anything with the panel on.

### Speed control, and remembering the travel

[`firmware/control/src/motion.h`](../firmware/control/src/motion.h) runs one move at a set speed and decides when to
stop; it has a host test against a simulated drive. The first runs, on 2026-12-19 with the panel off (raw log:
[captures/2026-12-19_control_speed-control.log](../captures/2026-12-19_control_speed-control.log)):

- **It holds its speed (verified):** 484-518 counts/s in the samples when asked for 500, about 800 when asked for 800 (56 % duty, 270 mA).
- **The ends repeat (verified):** each end touched twice, within 5 counts (open) and 2 counts (extended). Travel 13,558
  counts, against 13,557 from the earlier fixed-power runs.
- **The travel survives a restart (verified);** the position doesn't, and reads unknown. `home` found it again in 2.9 s,
  starting from the end. From elsewhere it has to travel there first.
- **Go to a position (verified):** half way from the extended end, 6,775 counts in 8.9 s, stopping 4 counts short.
- **A loose motor wire** looks like an end (no current, no movement), so `home` backs off and touches again: with no
  movement away it refuses (host-tested, not tried on the board).
- A blocked move works on the bare arm, and the door has since run with the panel on: see the [lab log](LOG.md).

### Door logic: position, button, doorway sensor

[`door.h`](../firmware/control/src/door.h) decides and [`doorway.h`](../firmware/control/src/doorway.h) watches the
doorway; both have a host test. Console: `door`, `door on|off`, `door open|close`, `doorway`. `door on` only works once the
travel, the closed door and the normal current are stored.

- **Power-up:** touches the open end at 400 counts/s to find its position, so a power cut ends with the door open. After a
  software restart the position is kept instead (a screw drive can't be pushed). Both verified.
- **Button:** opens, or closes once the doorway has been clear for 3 s (verified); a press during a move stops it.
- **Doorway:** no closing while it's warm, while the sensor warms up (90 s after a power cut) or if it stops answering.
  If that happens during a close, the door opens fully again and stays open. Waiting and reopening are both verified.
- **The panel coming home:** the sensor knows where the panel is. In the last 30 % of a close it expects the scene it saw
  when the door was closed, less however much the room has cooled since, so the panel itself isn't taken for a dog. A
  dog there is warmer than that and still counts. On today's captures this removes three false "occupied" stretches after
  a long cold open and loses no labelled dog (inferred from replays; not yet seen live).
- **After a software restart** the learned doorway is kept, but the whole view can come back shifted by about 0.4 °C.
  Twice on 2026-12-20 that read as a dog and opened the door. The first frame now takes the shift out (the median of the
  64 pixels, which a dog can't move), and the log says how big it was (verified: closed and clear after the next update).
- **Something in the way:** while closing, a rise of 90 mA above what this move has been taking opens it again; a door
  that is just stiffer does not ([lab log](LOG.md)).
- **A dog pushing while it opens:** an open keeps going through a rise in current, because opening can't squeeze a dog.
  One of the dogs shoves the panel to get out faster (seen on the deck camera, 2026-12-20), and the old rule stopped the
  open and waited 10 s. A real jam still stops it: the 850 mA limit, a 1.05 A peak, no movement for 0.2 s, or a push that
  lasts more than 2 s. The log says `pushed while opening for ... s`. Host-tested; not yet seen on the door.
- **Home Assistant:** the same local API as the ESP32 Add-on ([API.md](API.md)). Verified with the integration's own code.
- **For a dog:** opens when the detector says one wants out, closes once clear for 15 s. Off until `door auto on` or Home
  Assistant's auto-open switch. Host-tested only.
- **Status light and button:** every colour and press is listed in the
  [firmware README](../firmware/control/README.md#the-button). The light shows through the closed case (verified).
- **Swinging the arm up:** the accelerometer sees it, the arm retracts and stays stowed, and nothing extends it until it is
  down again and the button is pressed. Stowing verified on the door; waiting for the button was added after that.

### Thread and Matter: a test light

A radio check before the H2 gets its real job (the C5's Thread radio): Espressif's esp-matter light example
(esp-matter 1.6.1, `examples/managed_component_light`, ESP-IDF v5.5.5) on the H2, paired into Home
Assistant over Thread through an Apple TV border router. ESP-IDF 6 doesn't build the example's LED
components; the example's own IDF version does. Changes to its `sdkconfig.defaults.esp32h2`:
`CONFIG_BSP_LEDS_NUM=0` (no LED on our H2, and the driver then logs every change as `LED set ...`),
`CONFIG_OPENTHREAD_CLI=y` and `CONFIG_MBEDTLS_CMAC_C=y` (the CLI links against CMAC). It uses Matter's test
identity (vendor 0xFFF1, product 0x8000, discriminator 3840, passcode 20202021): fine on a bench, never for a
door in service.

- **The light works end to end (verified).** Home Assistant on/off, brightness and colour temperature reach
  the H2 in about a second; the C5 reads the H2's `LED set ...` log lines and shows the light on the status
  LED (warm to cool white, scaled to the LED's 0-64 range), and goes back to status colours when it's off.
- **The H2's radio is healthy (verified).** Transmit power 20 dBm; the Apple TV at about -55 dBm, link
  quality 3 of 3 both ways; 36 of 36 frames acknowledged with no retries; 500-byte pings to Home Assistant
  with no loss at about 130 ms.
- **Pairing from the iPhone failed twice; pairing from Home Assistant's Matter server worked (verified).**
  Both phone attempts got through Bluetooth, the H2 joined Thread, then the H2's large replies went to one
  sleepy Thread neighbour (very probably the phone's own Thread radio) and were never acknowledged, until
  the fail-safe ran out. With the H2 put on the Thread network by hand (the network's dataset sent field by
  field with `h2 send matter esp ot_cli dataset ...`, since the H2's console takes 256 characters a line),
  the Matter server's `commission_on_network` paired it in 3 s. Why the phone path fails is not known yet.
- **The H2 never answers pings from outside Thread (verified),** though UDP from the LAN reaches it. Test
  the path into Thread with UDP (`ot_cli udp open`, `udp bind :: 9999`), not ping.
- **After the border router restarts, its link-local address changes (verified),** and a host that learned
  the Thread route from its router advertisements keeps sending to the old address until that route
  expires (up to 30 min here). Matter controllers lose their Thread devices until then.
- The commissioning window closes 15 minutes after the H2 boots; `h2 reset` opens it again. Once paired,
  the H2 keeps its fabric and Thread network across resets.

### Matter door: a simulated door in Home Assistant

[firmware/h2-door](../firmware/h2-door/) puts a simulated door (a timer, no motor) on the H2 as a Matter 1.5
**Closure** tagged Door, plus an **occupancy sensor** for "dog in the doorway". It was paired from the
iPhone's Home Assistant app, the normal way, with nothing loaded by hand.
[tools/h2-pairing/h2test.py](../tools/h2-pairing/h2test.py) flashes the H2 through the C5, follows a pairing
and times control after a reboot.

- **Home Assistant 2026.12 shows it as a door (verified):** a cover with device class `door` (open, close,
  stop), an occupancy binary sensor, two Identify buttons and a firmware entity. Older Home Assistant
  versions and other controllers may not know the Closure type; Window Covering is the fallback every
  controller supports, without the door's states (inferred).
- **"Unknown" works (verified).** After power-up, and after a stall, the cover shows `unknown`, not a guess.
  The position must be null inside a present OverallCurrentState: the cluster refuses every command while
  the whole state is null.
- **Commands arrive in about 0.5 s (verified)** from a Home Assistant service call to the H2.
- **A dog arriving mid-close reverses the door within 0.2 s (verified);** Home Assistant goes from closing
  to opening to open. **A close asked while a dog is in the doorway waits** (WaitingForMotion) and goes ahead
  once the doorway clears (verified).
- **Pairing from the phone worked twice, the light and the door (verified),** after failing twice earlier. In
  both failures the H2 had already become a Thread router when the phone's secure session started, and its
  replies to a sleepy neighbour (very probably the phone) went unacknowledged; in the successes it was still
  a child (inferred cause, not proven). Home Assistant's own Matter node appears a minute or so after the
  phone says done.
- **After an H2 reboot, control came back in about 36 s (door) and 1-3 minutes (light) (verified).** The H2
  comes back with a different Thread address and the controller takes that long to find it. Too long for a
  door; to fix in the firmware and measure with `h2test.py reboot`.

Open questions for the real door:

- **Matter refuses every move in the Error state (verified), and that's accepted** (decision, 2026-12-15): the
  never-refuse-open rule is promised on the integration path, which automations use, not on Matter. See
  [Control paths](CONTROL-BOARD.md#control-paths-matter-over-thread-and-the-local-api).
- **While a close waits for the dog, Home Assistant shows "closing"** with the door standing open: not
  honest. Possibly better to refuse the close (or accept it and stay Stopped) and say why.
- Calibration, settings (travel, stall allowance) and the detector's levels have no Closure attribute; they
  stay on the HTTP API.
- Whether Apple Home and Google Home show a Closure is not known yet.
- The C5's live view of the H2's log (`h2 mon`) drops lines during busy Matter traffic, so `h2test.py pair`
  sees only some of the steps; the ring buffer (`h2 log`) has them. The C5's console takes one client at a
  time.

