# Control board bring-up

Bring-up record for the Phase B control board ([design notes](CONTROL-BOARD.md),
[KiCad project](../hardware/control-board/)), one block of the board at a time. It follows the
[bring-up plan](CONTROL-BOARD.md#bring-up-plan); every session's detail is in the [lab log](LOG.md).

Confidence tags as everywhere in `docs/`: **verified** (measured or read), **marking** (read off the part or
its datasheet), **inferred** (educated guess).

## Status

Board v1, unit 1, hand-assembled (stencil, hotplate, iron for the through-hole parts). Bench only: 12 V
from a bench supply, **motor unplugged**, no daughterboards (encoder, Grid-EYE) connected.

| Block | Status | Result | Tag |
|---|---|---|---|
| 3V3 rail (TPS54202) | ✅ | Healthy on the meter | verified |
| 12 V sense (VM_ADC) | ✅ | 11.47 V on a ~12 V supply, after the SS54 reverse-polarity diode | verified |
| ESP32-C5 (U1) | ✅ | ESP32-C5HR8 rev v1.2, 48 MHz crystal, 8 MB flash (0x20/0x4017), 8 MB PSRAM | verified |
| C5 programming (J1, BOOT/RESET) | ✅ | `boot:0x2f (DOWNLOAD(UART0/USB))` with BOOT held: the GPIO27 strap fix works | verified |
| Wi-Fi and OTA | ✅ | Joins at -39 dBm on the bench; OTA updates (~50 s) every time | verified |
| Status LED (D3, WS2812B-2020) | ✅ | Works with a 300 ns "0" pulse; Arduino's `rgbLedWrite()` (400 ns) makes it flash wrong colours. [Below](#status-led-timing) | verified |
| ESP32-H2 (U2) | ✅ | ESP32-H2FH4S rev v1.2, 32 MHz crystal, 4 MB flash (0xc8/0x4016). Reset, download mode and UART from the C5; flashed over Wi-Fi through the C5; a test program ran | verified |
| Accelerometer (U3, LIS2DH12) | ✅ | Answers at 0x19, WHO_AM_I 0x33, ~1 g on Z with the board flat | verified |
| I2C bus | ✅ | Both lines idle high (4.7k pull-ups); only U3 on the bus without the Grid-EYE | verified |
| Door button (SW3) | ⬜ | Reads released; pressed state not yet checked | |
| Motor driver (U5, DRV8876) idle | ✅ | nFAULT high, nSLEEP/EN/PH held low from boot, IPROPI 0 mV | verified |
| Grid-EYE connector (J2) | ⬜ | Needs the sensor board | |
| Encoder (J5, PCNT) | ⬜ | Needs the encoder board; then count by turning the drive by hand | |
| Motor drive, current cap | ⬜ | Plan step 2: belt or drive disengaged, low supply current limit | |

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
  | `h2 reset`, `h2 boot` | Resets the H2 (normally or into download mode) and prints 1.5 s of its UART |
  | `h2 pins`, `h2 probe` | Line levels; `probe` shows whether the H2 is driving its TX line at all |
  | `h2 bridge on` | TCP port 3334 to the H2's UART for 10 minutes: `esptool --chip esp32h2 --port socket://wayzn-control.local:3334 --before no-reset ...` |

  The firmware holds the motor driver asleep with EN and PH low, and has no command that changes that.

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
