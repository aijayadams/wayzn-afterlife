# Finding out what's wrong

Start with the light and the [door page](https://aijayadams.github.io/wayzn-afterlife/door/): they name most problems. The
console shows the rest: what the board, the motor and each sensor are doing right now.

| Look at | For |
|---|---|
| [The light](../firmware/control-rs/README.md#the-light) (Board swap) | Faults, no Wi-Fi, waiting for a clear doorway |
| The door page | The fault in words, whether the sensor works, what each part of its view sees |
| The [console](#connect-to-the-console) | Each part on its own, and the log of every move, refusal and fault |

## Connect to the console

It works over Wi-Fi, from a computer with Python on the same network. You need the door's key
([where to find it](PAIRING.md#finding-your-key-later)). In a copy of this repository:

```
pip install noiseprotocol
export WAYZN_DOOR_KEY=<the door key>
tools/door.py wayzn-control.local          # Board swap
tools/door.py wayzn-esp.local              # ESP32 Add-on
```

Then type a command and press Enter; `?` lists them all, Ctrl-C leaves. The Board swap first shows its latest log lines. For a
single command, add it: `tools/door.py wayzn-control.local run status`.

| It says | Do this |
|---|---|
| The name can't be found | Use the door's address from your router instead of the name |
| `Connection refused` | A Board swap has room for two connections: close other consoles and log readers. Or the door is restarting |
| No answer at all | It isn't on the network. A Board swap's light is steady red then. [Put it back on your Wi-Fi](PAIRING.md) |
| `the door doesn't accept this key` | [Find the right one](PAIRING.md#finding-your-key-later), or claim the door again |

## Look around

These only read. None of them moves the door.

| To check | Board swap | ESP32 Add-on |
|---|---|---|
| Everything at once | `status` | `status` |
| The thermal sensor | `ge` | `ge` |
| The accelerometer (is the arm up?) | `arm` | Not used: there is one on Wayzn's board, but the firmware doesn't read it |
| The motor current it learned | In the log of each move | `profile` |
| What just happened | The log | The log |

These change something, but don't move the door:

| To | Board swap | ESP32 Add-on |
|---|---|---|
| Learn the empty doorway again (keep it clear) | `relearn` | `gebg` |
| Clear a fault. It comes back if the cause is still there | `door clear` | `fault clear` |
| Restart | `reboot` | Unplug it |
| Go back to the firmware before this one | `go back` | Install the older release |

**These move the door at once,** so keep the doorway clear: `door open`, `door close`, `calibrate`, `door measure` and
`door set up` (Board swap); `open`, `close`, `cal` and `quick` (ESP32 Add-on). `door stop` or `stop` stops it. `raw` on the Add-on
sends a line straight to Wayzn's motor controller: only for those who know [its protocol](STM-PROTOCOL.md).

## Read the log

```
tools/door.py wayzn-control.local log
```

It prints everything as it happens until you press Ctrl-C. Only one reader at a time.

## Check each part (Board swap)

### The thermal sensor

`ge` prints its 8 x 8 picture in °C, after one word for the doorway:

```
ge: clear
 17.25 17.75 17.75 17.75 17.75 18.00 17.00 17.50
 17.75 17.25 18.00 17.75 18.25 16.75 17.25 16.75
 ...
```

The right half (columns 5 to 8) sees the door itself, and a new door ignores it. Hold a hand in front of the sensor and run `ge`
again: some numbers have to rise by several degrees.

- **`the sensor doesn't answer`:** check its cable. The door doesn't close by itself without it.
- **Warming up:** normal for 90 seconds after power-up.
- **Never clear:** run `ge` with the doorway empty. A warm patch is something the sensor really sees; if nothing is there, `relearn`.

### The accelerometer

```
arm: on the panel, 0 degrees from the reference [-1007.0, -8.0, -83.0] mg; now [-1006, -11, -85] mg
```

Swing the arm up and run it again: it has to say `swung up`, about 90 degrees. The three numbers are gravity in thousandths, so one
of them is always near 1000. `ACCELEROMETER NOT ANSWERING` is a fault on the board. If the angle is wrong with the arm down, store
how it hangs now with `arm ref`.

### The motor and the position sensor

There is no way to test them without moving. Open the console, keep clear, run `door open`, and read the log:

```
   0.5 s  moved   170  speed  718/ 800  duty 67%  720 mA
   1.0 s  moved   570  speed  791/ 800  duty 66%  648 mA
   ...
go: opened 5365 counts in 7.1 s, arrived; +0 after the stop, 455 mA at the stop, peak 997 mA
  against the learned normal: baseline -58 mA, highest rise above it 108 mA
```

- **moved:** counts from the position sensor, 767 to an inch. It has to grow steadily.
- **speed:** counts per second, real / wanted. The two should stay close.
- **duty, mA:** how hard the motor is driven, and its current. On our door about 600 mA is normal, with a peak near 1000 as it starts.

| You see | Likely cause |
|---|---|
| `no movement away from the end: check the motor wire` | The motor's plug |
| `the motor cut out away from an end` | The motor's plug or wire lost contact during a move |
| Current flows, but `moved` stays near 0 | The door is jammed, or the position sensor's cable is off **(inferred)** |
| `refused (update, encoder, supply ... mV or driver fault)` | An update is running, or the position sensor, the 12 V supply or the motor driver has a problem. The line gives the supply in mV |
| `current over the limit` | Something in the way, a stiff track, or the panel at its frame |

### The radio for Matter

`h2 watch on` shows the Thread radio's own log, `h2 watch off` ends it. `h2 reset` restarts it and keeps its pairings. If pairing is
stuck, `h2 forget` removes **every** Matter pairing.

### The board itself

`status` begins with the firmware, the memory and, after a crash, a line that starts with `CRASHED`: please include it when you
ask for help. The rest is what [`GET /api/status`](API.md) gives.

## Check each part (ESP32 Add-on)

- **The thermal sensor:** `ge` prints the picture twice, in °C and as the rise over the empty doorway. In `status`, `grideye=` is
  `ok` or `NOT READING`.
- **Wayzn's motor controller:** in `status`, `heard=1` means that its messages arrive. `heard=0`: check the
  [wiring](ADD-ON.md#wiring-the-esp32). `boots=` going up during moves means that it restarts: look at the power supply
  **(inferred)**.
- **Position:** `position=UNKNOWN` is normal after a power cut, until the doorway has been clear for a moment.

## What a failed setup step says (Board swap)

The door page says it in short. The log has the reason:

| In the log | Meaning |
|---|---|
| `measure: failed (... counts; expected 10000 to 16000)` | The arm met something, or has an unusual length. Is there room for it to slide all the way out? |
| `closed: not found, something in the way` | The panel stopped long before the arm's end |
| `closed: not saved, the two disagree or it's too far from the end` | It met something twice, but not in the same place, or too early to be the door frame |
| `closed: not saved, ... off the expected travel` | **Expected travel** is set to something else. 0 turns the check off |
| `learn: stopped, nothing saved` | Something stopped it while it learned the normal current |

## Ask for help

Bring what `status` says and the log of the move that went wrong to [Discord](https://discord.gg/PcHCGrkvbK). **Never post the door
key,** and leave out Matter pairing codes.
