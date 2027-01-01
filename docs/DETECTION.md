# Doorway detection

How the door's 8x8 thermal sensor (Grid-EYE, [details](hardware/ir-sensor-board.md)) is turned into "a dog wants out" and
"the doorway isn't clear". Both boards use the same detector,
[`presence2.h`](../firmware/brain/src/presence2.h).

<img src="presence.svg#gh-light-mode-only" alt="An 8x8 thermal view with a dog shows up as a few warm pixels. &quot;Presence&quot; opens the door; the more sensitive &quot;occupied&quot; level means the door never closes on anything in the doorway.">
<img src="presence-dark.svg#gh-dark-mode-only" alt="An 8x8 thermal view with a dog shows up as a few warm pixels. &quot;Presence&quot; opens the door; the more sensitive &quot;occupied&quot; level means the door never closes on anything in the doorway.">

## The two levels

| Level | What it does | Turns on | Turns off |
|---|---|---|---|
| **Presence** | Opens the door (with auto-open on) | Summed warmth of 1.0 or more for 0.2 s | Below half of that |
| **Occupied** | Holds back a close, and reverses one | Any one pixel 0.6 °C warmer, or a summed score of 0.4 | Below 3/4 of that for 3 s |

Presence always counts as occupied. The presence threshold can be set either way; the occupied threshold can only be made
more sensitive than the default (0.4 to 0.6), because at 0.8 the detector loses about 1,760 of 6,000 recorded dog frames.
Settings: [API.md](API.md).

## How it works

Frames arrive 10 times a second. For each pixel, the detector:

1. **Smooths** it, which lowers the noise from about 0.26 to 0.09 °C, so a dog that warms a single pixel still shows.
2. **Compares it with its own background,** which it learns slowly while the doorway is clear, and much more slowly while
   the pixel is warm (about 8 minutes).
3. **Scales the difference by that pixel's own noise.** Corner pixels are noisier than the centre.

It also handles:

- **An open door:** outside air cools the doorway by 1 °C or more. The background follows it down, so a dog in the cold
  doorway still stands out, and recovers after the door closes.
- **The room warming as a whole:** when three quarters of the pixels have drifted at least 0.25 °C warmer for 60 s, it
  relearns the background. This only happens with the door still, and closed or in an unknown position.
- **Warmth a dog leaves behind:** see below.
- **A cold start:** the sensor drifts by up to 3 °C in its first minutes. For 90 s after power-up the doorway counts as
  occupied, but never as a dog.
- **A sensor that stops or freezes:** counts as not clear.

## Muted cells

If something keeps warming one part of the view (a chair, a heater, a sunny spot), that part can be muted. The view is split
into 4 x 4 cells of 2 x 2 pixels, and the [door page](https://aijayadams.github.io/wayzn-afterlife/door/) shows them live: walk
around to see which cell is where, and press one to mute it. Heat in a muted cell neither opens the door nor keeps it open.

**If the door fills half of the view,** put all 16 cells on the other half (**Put all 16 cells on the other half** on the door
page). A new door starts that way. The cells are then half as wide, so muting is finer, and the half that only sees the door is ignored. In the recordings
below every dog showed in the half away from the door: ignoring the other half loses none of the 5,993 dog frames caught.

**Mute only cells that no dog uses.** The door doesn't see a dog there: it may not open, and only the motor's force limit
stops it closing on one. The page counts how often each cell was warm when the door noticed a dog, and warns before muting one
of those.

Often the cells that see something far away are the ones dogs use, because the sensor can't tell distance: it sees whatever
is along the same line. In the recordings below, muting the two busiest cells cuts the dog frames caught from 88 % to 35 %.
Aim the sensor lower instead, so that it sees the floor at the door and not the room behind.

## Warmth a dog leaves behind

A dog lying by the door leaves a patch on the floor 0.4 to 0.7 °C warm. To this sensor it looks the same as a dog holding
still, by level, shape and flicker. Only time separates them: a pixel that stays faintly warm and unchanged for **90 s** is
let go.

<img src="left-behind-heat.svg#gh-light-mode-only" alt="Two charts of one pixel's warmth over time. Left, the dog has gone: a faint warm patch stays just above the occupied level, unchanged for 90 s, then is let go and counts for nothing; when a dog steps back onto the spot the warmth jumps above the body level and it is occupied at once. Right, a dog lying perfectly still: its warmth reached the body level, so it is kept for 3 to 4 minutes without any change.">
<img src="left-behind-heat-dark.svg#gh-dark-mode-only" alt="Two charts of one pixel's warmth over time. Left, the dog has gone: a faint warm patch stays just above the occupied level, unchanged for 90 s, then is let go and counts for nothing; when a dog steps back onto the spot the warmth jumps above the body level and it is occupied at once. Right, a dog lying perfectly still: its warmth reached the body level, so it is kept for 3 to 4 minutes without any change.">

- A pixel that ever read 1.1 °C or more was a body, so it is kept for longer: **3 to 4 minutes** without any change. After
  that it is let go too, because the view itself can change for good (a sunny patch, something moved).
- Any new warming starts the 90 s again, and a dog stepping onto a released spot counts within about 0.3 s.
- 90 s is the shortest time tested that loses no recorded dog frames; 60 s loses 45 of 5,997. The longest a recorded dog
  sat without any new warming was about 65 s.

## What the sensor sees

Measured in one doorway, indoors at 14-18 °C.

| | Warmest pixel above background | Pixels |
|---|---|---|
| Empty doorway | under 0.45 °C once smoothed | |
| Dog, close | 2.5-3.1 °C | 3-6 |
| Dog at the edge of the view | 1.2-1.9 °C | 1-2 |
| Dog beside the closing panel | 1.1-1.6 °C | 1 |
| Person at the door | 2.0-2.9 °C | about 10 |
| Panel moving, nobody there | under 0.1 °C change in the average view | |

## Accuracy

On 21 recordings from one door (42,000 frames), labelled from a camera:

- It catches 5,997 of 6,806 frames labelled as a dog. The rest are dogs at the far edge of the view.
- The two recordings of an empty doorway have no false alarms.
- A dog arriving on a clean pixel is caught in about 0.4 s.

## Limits

- **People and distant warmth can open the door.** Nothing tells a person from a dog yet.
- **A heater, a sun patch or something moved into view** can hold the door open for 3 to 4 minutes, until it is let go. One that keeps
  getting warmer holds it for longer.
- **A dog that lies perfectly still in the doorway for more than 3 minutes** can be let go. A close then stops only when
  the panel touches it. The longest any recorded dog kept still is about 65 s.
- **A faint dog that holds perfectly still for 90 s** can be let go. None of the recordings contains one.
- **While closing after a cold open,** the arriving panel is warmer than the view it covers. From 60 % open the Board swap
  allows for up to 0.4 °C of that. On 113 recorded closes the door turned back 12 times instead of 32. After a very cold
  open it can still happen, and three times in 2 minutes is a fault that keeps the door open. A dog that reads under 1 °C
  beside the closing panel can be missed by this; the motor current still stops the door.
- **When the door opens again within 3 minutes of closing** on a cold day, the closed panel hasn't warmed back yet. After
  the next close, the detector follows warming of up to 0.02 °C a second for 3 minutes, so that the panel isn't taken for
  a dog. A dog that warms only one pixel, by about 1.2 °C, may not open the door in that time; the door still doesn't
  close on it.
- **In the first close after a power cut** the Board swap doesn't use the sensor to stop either: it learned the doorway
  with the door fully open, and the panel sliding into view reads up to 1 °C warmer. Only the motor current stops that
  close. It still starts only once the sensor is warm and the doorway clear, and a dog standing there when the door is
  shut gets a full open.
- **In the last 5 cm of a close** the Board swap doesn't use the sensor: the panel fills its view. Only the motor current
  stops the door there. If a dog is at the door once it is shut, it opens fully again.
- **On a warm day** a dog stands out less. All recordings were made below 18 °C.

## Testing and tuning

- `firmware/brain/test/detector_test.cpp` replays the
  [labelled recordings](../firmware/brain/test/data/README.md) and fails if a dog frame is lost. Run it before every
  flash ([how](../firmware/brain/README.md#tests)).
- `firmware/brain/tools/close_frames.py` turns the Board swap's recordings from syslog into files the tests can replay.
- `firmware/brain/research/` has the tools used to compare detectors: a Python version, a parameter sweep and a replay
  tool.
