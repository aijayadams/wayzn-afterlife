# Grid-EYE doorway detection

The firmware's detector is `firmware/brain/src/presence2.h` ("v2"): it alone decides `present`
(auto-open) and `occupied` (the safety level). The original detector ("v1", now
`firmware/brain/research/presence.h`, kept only for replays) ran the door first, then next to v2
in shadow mode, then OR-ed with it for the safety level, and was removed once v2 had earned
presence too. Sections 1-6 are the study that produced v2 (written while v1 was live); section 7
is the residue rule added later from a camera-labelled day of captures, which are committed as
the detector's regression test. Reference implementations and the replay tool are in
`firmware/brain/research/`.

Tags: **verified** = measured on the dataset below; **inferred** = interpretation.

## In short

<img src="presence.svg#gh-light-mode-only" alt="An 8x8 thermal view with a dog shows up as a few warm pixels. &quot;Presence&quot; opens the door; the more sensitive &quot;occupied&quot; level means the door never closes on anything in the doorway.">
<img src="presence-dark.svg#gh-dark-mode-only" alt="An 8x8 thermal view with a dog shows up as a few warm pixels. &quot;Presence&quot; opens the door; the more sensitive &quot;occupied&quot; level means the door never closes on anything in the doorway.">

- **Every pixel learns its own background and noise,** so a dog shows up even when it warms one pixel at
  the edge of the view.
- **Two levels:** *presence* opens the door; *occupied* is more sensitive and stops or reverses a close. A
  false "occupied" only keeps the door open a little longer, so its setting can be made more sensitive,
  never less.
- **Warmth left behind:** a dog lying by the door leaves a warm patch on the floor that looks just like a
  dog holding still, and it kept the door open for minutes after the dog had gone. Faint warmth that hasn't
  changed for 90 s now counts for nothing, unless it ever reached the level of a body
  ([section 7](#7-residue-warmth-a-dog-leaves-behind-verified-on-21-labelled-captures)).

<img src="left-behind-heat.svg#gh-light-mode-only" alt="Two charts of one pixel's warmth over time. Left, the dog has gone: a faint warm patch stays just above the occupied level, unchanged for 90 s, then is let go and counts for nothing; when a dog steps back onto the spot the warmth jumps above the body level and it is occupied at once. Right, a dog lying perfectly still: its warmth reached the body level, so it is never let go however still it lies.">
<img src="left-behind-heat-dark.svg#gh-dark-mode-only" alt="Two charts of one pixel's warmth over time. Left, the dog has gone: a faint warm patch stays just above the occupied level, unchanged for 90 s, then is let go and counts for nothing; when a dog steps back onto the spot the warmth jumps above the body level and it is occupied at once. Right, a dog lying perfectly still: its warmth reached the body level, so it is never let go however still it lies.">

## Dataset

One in-door Grid-EYE recording at 10 Hz, made with `tools/uart-sniffer/capture.py` from the
brain's console: 53,575 frames (89 min, 5 runs separated by reboots), no dropped frames
according to the device ms counter, 13 door moves. It contains person and dog approaches,
weak dog signals at the edge of the view, dogs beside the door while it opens and closes,
door cycling with nobody present, and 25 min of empty doorway. Events are labelled by hand
to ±2 s: 11 labelled events (7 "should open" and 11 "must be occupied"). Indoor ambient was
about 17 C throughout.

## Summary

- **v1 misses weak single-pixel signals by design (verified).** `presence.h` compares each
  *raw* frame against a 0.7 C floor (2.7 σ), then sums and smooths. A dog beside the panel
  that warms a single pixel (r4c2) by 1.1-1.6 C adds only about 0.5 per frame, so v1's
  "occupied" level (0.6) is reached late and only in patches. Smoothing **each pixel first**
  (EMA, a = 0.2) lowers the noise from 0.26 C to 0.09 C; over 22 min of empty doorway no
  smoothed pixel rose above 0.45 C.
- **v2**: smooth each pixel and normalise it by its own noise, then use two levels.
  *Occupied* fires on any pixel ≥ 0.6 C or a spread-out score ≥ 0.4. *Present* fires on a
  summed score ≥ 1.0 held for 0.2 s. A cooling clamp handles the open door, and a recovery
  step handles the warm-back after it closes. Each pixel stops learning only while it is warm.
  About 2 KB of RAM and about 2k flops per frame.
- **Results on the labels:** no misses; median presence latency +0.4 s from the labelled
  start (v1: +0.6 s). For dogs beside the door during a close, occupied coverage is **1.00**
  (v1: 0.66 over the labelled 12 s, 0.18 over the surrounding 45 s). False positives in
  25 min of empty doorway: 0 (v1: 0). In 24 h of synthetic noise: 0 (v1: 0).
- **Margin:** with real dog signals scaled down and added to empty frames, v2 still marks the
  dogs-beside-the-door case *occupied* at **0.5×** amplitude (15/15). v1 catches none at 0.5×
  and 5/15 at 0.75×.
- **Cost:** *occupied* is held longer. After a visit it stays on for 25-95 s (v1: 1-6 s), and
  it fires in 14 unlabelled stretches, 443 s in total. Most of these are a step-like
  +0.5-0.9 C at the left edge (r4c0) seconds to minutes before a dog visit, most likely a dog
  waiting just beside the door (**inferred**). That holds the door open longer, which is the
  safe direction. Per-cell weights can trade it away.

## 1. What the sensor sees (verified unless tagged)

| Quantity | Value |
|---|---|
| Scene (empty, door closed) | 16.4-17.9 C. Rows 6-7 are ~0.6 C warmer |
| Pixel noise (white; frame-difference σ/√2) | 0.23 C in the centre, 0.29-0.38 C at the edges and corners (r7c7 is worst). Mean 0.26 C ≈ 1 LSB |
| Common-mode noise (frame mean) | 0.08 C |
| Drift | ~0.3 C over 30 min, uniform across the scene |
| After per-pixel EMA a = 0.2 | σ 0.087 C. Empty-doorway max 0.45 C (all 64 px, 22 min) |
| Person at the door | 2.0-2.9 C over ~10 px (rows 2-7, cols 0-3). Summed excess 9-17 |
| Dog, close | 2.5-3.1 C peak (r4c2) over 3-6 px. Summed excess 4-7 |
| Dog, weak, at the edge of the view | 1.2-1.9 C on 1-2 px (r4c0/r4c1) |
| Dogs beside the door during a close | 1.1-1.6 C on **one** px (r4c2), sometimes r4c3 +0.6 |
| Door opening | Cools the doorway column by up to **1.0 C**: col 3 rows 3-6 −0.9 to −1.0 C, rest −0.2 to −0.3 C (45 s open). It never warms anything |
| After a long open | The scene warms back over 1-2 min (col 3 +0.5 C, rest +0.2 C after a 110 s open) |
| Door motion alone (6 cycles) | No warming. Summed excess stays ≤ 0.7 above the 0.7 C floor |

Where things appear: everything lands in **rows 3-6, cols 0-3**. Of the 18 v2 presence
onsets, 13 start at col 0-1 and the warm centroid moves to col 2-3 within 1-2 s, so arrivals
come from the left. 4 don't move (something already at the edge or in the doorway), and 1
moves left (leaving). Rows 0-1 and cols 5-7 never carried a real signal. The dogs-beside-the-
door case is measured against the closed-door background (r4c2 +0.9 C mean); there the dog's
+1.2 C partly cancels the open-door cooling.

## 2. v1 (`presence.h`) on the labels

The Python port `detectors.Baseline` and the C++ header agree on 100% of frames.

| Event | Presence latency (s from label start) | Occupied coverage |
|---|---|---|
| person and dog approach | +0.9 | 0.94 |
| person | +0.4 | 0.99 |
| weak dog, edge of view | +1.3 | 1.00 |
| dog | +0.4 | 1.00 |
| dog (auto-open) | +0.7 | 0.92 |
| dogs while the door opens | +1.6 | 0.93 |
| **dogs beside the door during a close** | **miss** | **0.66** (first at +4.1 s); 0.18 over the surrounding 45 s |
| dog returning | +0.3 | 0.92 |
| dog / weaker second visit | +0.6 / +1.6 | 0.95 / 0.97 |

False positives: 0 presence and 0 occupied episodes in 25 min of empty doorway, and 0 in
5 min of door cycling. 0 events in 0.5 h only bounds the rate below about 6/h at 95%.

## 3. Alternatives compared

All variants detect all 7 "present" events and all 11 "occupied" events.

| Detector | Median presence latency | Dogs during close, occ coverage (12 s / 45 s) | Empty FP P/O | Unlabelled occ eps (time) | Noise-only 24 h O eps |
|---|---|---|---|---|---|
| B0 `presence.h` | +0.6 s | 0.66 / 0.18 | 0/0 | 6 (82 s) | 0 |
| B1 B0 with occ_on 0.4 | +0.6 | 1.00 / 0.31 | 0/0 | 10 (142 s) | - |
| B2 B0 with frame-median (common-mode) removal | +0.6 | 1.00 / 0.31 | 0/0 | 6 (78 s) | - |
| B3 B0 with doorway mask (rows 2-7, cols 0-4) | +0.6 | 0.63 / 0.17 | 0/0 | 6 (78 s) | - |
| **V2** | **+0.4** | **1.00 / 1.00** | 0/0 | 14 (443 s) | **0** |
| V2 with a fixed floor (no noise normalisation) | +0.4 | 1.00 / 1.00 | 0/1 | 14 (578 s) | **13** |
| V2 without cooling clamp | +0.4 | 1.00 / **0.48** | 0/0 | 13 (434 s) | - |
| V2 without post-close recovery | +0.4 | 1.00 / 1.00 | 0/0 | 15 (661 s) | - |
| V2 freezing all learning while door open | +0.4 | 1.00 / 1.00 | 0/0 | 15 (446 s) | - |
| V2 global (not per-pixel) learning freeze | +0.4 | 1.00 / 1.00 | 0/0 | 14 (607 s) | - |
| V2 with blob ≥ 2 px for presence | +0.4 | same as V2 | 0/0 | same | - |
| V2 with presence weights = doorway region | +0.4 | 1.00 / 1.00 | 0/0 | 14 (443 s) | - |
| V2 with occupied weight 0.5 on col 0 | +0.4 | 1.00 / 1.00 | 0/0 | **11 (260 s)** | - |

What each piece contributes (verified on this data):
- **Smoothing each pixel before the threshold** is the main gain. B1 shows that lowering the
  v1 threshold alone doesn't cover the dogs-during-close case (0.31 of the 45 s window).
- **Noise normalisation** matters for the corner pixels. With a fixed 0.6 C threshold, the
  noisier corners crossed it 13 times in 24 h of synthetic noise; normalised, 0 times.
- **Cooling clamp** (bg ≤ smoothed scene + 0.3 C): without it, dogs next to the opening door
  are half-hidden by the cold air (0.48 against 1.00).
- **Post-close recovery** (bg returns toward the pre-open background, never above it, for
  3 min): cuts the occupied time caused by warm-back after a 110 s open from 179 s to 14 s.
- **Per-pixel freeze** shortens the holds (607 s → 443 s) without costing detection.
- **Blob size, common-mode removal, doorway mask:** no measurable effect on this data. They
  are options, not defaults.
- **Approach direction / onset features:** every moving arrival entered from the left. 18
  onsets are too few to train or validate an "intends to go out" gate. **Not recommended.**
- **Learned model:** not supported by 11 labelled events (±2 s) at one temperature. See
  section 6.

### Margin (signal injection)

The rise (frames minus the pre-event median) of four real events is scaled and added to the
empty doorway every 90 s, 15 trials each. Detection rates:

| Template | Scale | v1 present / occ | v2 present / occ |
|---|---|---|---|
| dogs beside the door during a close | 0.50 | 0.00 / 0.00 | 0.00 / **1.00** |
| dogs beside the door during a close | 0.75 | 0.00 / 0.33 | 0.27 / **1.00** |
| dogs beside the door during a close | 1.00 | 0.87 / 1.00 | 1.00 / 1.00 |
| weak dog, edge of view | 0.50 | 0.00 / 0.07 | 0.00 / **1.00** |
| weak dog, edge of view | 0.75 | 1.00 / 1.00 | 1.00 / 1.00 |
| dog, close | 0.25 | 0.00 / 0.00 | 0.00 / **1.00** |
| dog, auto-open | 0.25 | 0.00 / 0.33 | 0.40 / **1.00** |

No run produced a false occupied episode between injections. Presence stays about as strict
as v1 on purpose: auto-open needs a clear signal. Occupied has about 2× margin on the weakest
real dog signal in the dataset.

### Sensitivity

With occ_peak anywhere from 0.5 to 1.0, the dogs-during-close case is fully covered and the
24 h noise test gives 0 FPs. occ_peak 0.8 cuts unlabelled occupied time from 443 s to 280 s;
0.5× injection of that case is then caught 0.93 of the time. Presence on_score 0.7-1.5
changes nothing measurable. At 2.0 the 0.75× weak dog is caught only 13% of the time and
median latency grows to +0.7 s.

## 4. Recommendation (staged)

Stages 1-3 are done (stage 3 with the residue rule of section 7); stage 4 is open.

1. **Shadow mode** (done 2026-11-21). `ge2::Detector` runs next to `ge::Detector` and logs
   its transitions (`# v2 occupied ON …`, `# v2 presence ON …`) and `v2 WOULD BLOCK` /
   `v2 WOULD REVERSE` warnings when it disagrees with v1 about a close. It acts on nothing.
   Run it over real dog traffic and long opens.
2. **Safety level: occupied = v1.occupied OR v2.occupied** (done 2026-11-22). This can only
   block more closes, never fewer. It covers the dogs-beside-the-door case with ~2× amplitude
   margin. Cost: closes wait while something warm sits at the edge of the view (holds of
   25-95 s after visits, instead of 1-6 s).
3. **Presence from v2** (latency −0.2 s, same strictness), once the shadow logs show no extra
   false opens. Done together with the removal of v1: `presence` and `occupied` both come from
   v2; the HA settings `presence_threshold` and `occupied_threshold` map onto v2's `on_score`
   (off at half) and `occ_peak` (off at 3/4, capped at `kOccPeakMax`); `noise_c` and the pixel
   mask are gone (docs/API.md).
4. **Expose the settings in section 5**, and collect labels for a learned model (section 6).

Risks and open points:
- **Long holds and possible stuck occupied** (**inferred** cause: dogs waiting at the left
  edge). Warm pixels learn with an 8 min time constant, so a heater or sun patch holds the
  door open for several minutes before it is absorbed. That is the fail-open direction
  (principles 2 and 4), but it must be logged and visible ("occupied by r4c0 for 6 min").
- **Door state is an input** to the clamp and recovery. If it is unknown, pass "not closed":
  the clamp stays on and recovery is skipped, which errs toward occupied. A wrong door state
  cannot make v2 miss a warm object.
- **Warm-back during a close.** During a 45 s close with dogs present, col 5 rows 5-7 rose
  0.6-0.75 C (warm-back or the dogs). After a very long open, warm-back during the close
  could reverse it. That is an extra open, not an oscillation: the firmware's 4 s motion
  dedupe applies and the next close comes after the hold.
- **One ambient temperature** (~17 C indoors) and one dog population. When the floor is close
  to dog temperature every margin shrinks. The noise normalisation and thresholds are
  relative; the dog's contrast is not.

## 5. User settings (replacing small/medium/large)

Wayzn's setting was a count of warm cells (1/2/4) on a 4×5 grid. v2 supports instead:

- **Auto-open sensitivity 1-5** (`applySensitivity`). It scales only the presence
  thresholds (on_score ×2.0/1.4/1.0/0.8/0.65). Level 3 is the tested default.
- **Zones on the 8×8 grid** (64 values 0-1, plus a heat-map view of the live smoothed rise so
  the user can see where the dog shows up):
  - *Presence weights:* e.g. 0 for a hallway that people walk past. This can't make the
    detector less safe.
  - *Occupied weights:* down to 0.5, or 0 only with an explicit "ignore this cell"
    confirmation, a log line and the cell shown in the status. Use case: a heater or a sun
    patch.
- **Occupied sensitivity:** not a free slider. occ_peak/occ_score can be raised to at most
  1.0/0.8 (hard caps `kOccPeakMax`/`kOccScoreMax` in the header), so a setting can't blind the
  safety level.
- **Diagnostics:** the cell holding "occupied", for how long, its rise in C, and the
  per-cell noise: the answer to "why is the door still open" (principle 1).

## 6. What a learned model would need

- **Labels:** per-frame dog/person/empty and position (in doorway vs nearby), e.g. from a
  camera classifier paired with the Grid-EYE frames. Aim for ≥ 200 dog visits, ≥ 50 "waiting
  beside the door" and ≥ 50 people, across day/night and at least two ambient temperatures.
- **Logging:** the raw `# F` frames plus door state at 10 Hz: ~250 B/frame as text, ~200 MB/day.
  Store them binary, or only for ±30 s around each v2 occupied episode.
- **Model size:** logistic regression or a tiny MLP on a few features (the 64 smoothed,
  normalised rises, door state, centroid velocity) fits in < 1 KB and runs at 10 Hz. It must
  only *add* sensitivity to occupied (OR with the rule), never remove it.

## 7. Residue: warmth a dog leaves behind (verified on 21 labelled captures)

With v2 deciding the safety level, the door stayed open for minutes with nobody there, several
times a day. The door's open/close recorder (every frame of each open period to syslog) and a
camera on the doorway gave one day of ground truth: 22 periods, 44k frames, 52 intervals in which
v2 read occupied, each labelled from the camera (`dog`, `mixed` = dog at the start then gone,
`none`, `person`, ...). The committed copy is `firmware/brain/test/data` (21 of the 22; the
labels and the format are described there).

**What the false holds are.** After a dog lies or stands by the door and leaves, the floor where
it was stays 0.4-0.7 reference-C warm on one or two pixels, under rule 4 (warm pixels learn at
~8 min) for as long as it takes to fade: 126 s and 173 s in the two long `none` intervals, 25-95 s
after ordinary visits. Everything tried to tell that patch from a dog failed on this sensor:
- *Flicker / motion:* the patch has no frame-to-frame or slow fluctuation beyond sensor noise,
  and neither has a dog that holds still (the 70 s `dog(sitting at door)` interval).
- *Level:* the patch reads 0.4-0.7; a dog in the doorway 1.0-2.0, but a dog at the edge of the
  view or settling down reads 0.5-0.8 too.
- *Shape:* one or two cells either way.
So at 8x8 and 0.25 C the only thing that can be traded is **time**: how long faint, still warmth
is believed before it is called residue.

**The rule** (presence2.h section 6): per pixel, a pixel warm on its 5 s trend, whose fast value
(the one compared with `occ_peak`) never reached `res_max` = 1.1 since it became warm, and that
has not re-warmed for `res_frames` = 900 (90 s), is residue: it counts for nothing and its
background learns at the clear rate. Re-warming is the 5 s trend rising `res_rewarm` = 0.15 above
the 50 s trend (a dog settling or shifting) or the fast value stepping `res_step` = 0.4 above the
5 s trend (a dog arriving, also on a pixel already released). Re-warming or a newly warm pixel is
a dog at once; a pixel whose fast value once read >= 1.1 is never released. A pixel that goes
cold forgets.

Why those two values. The guard is on the fast value so that a dog at 1.0 is a dog from its first
frames (its 5 s trend takes ~8 s to get there), but the fast value carries noise of ~0.09: a 0.7
patch peaks at ~1.0 over 90 s, so a guard at 0.8 never lets residue go and one at 1.0 only
sometimes (synthetic +0.7 C: released in 9 of 10 runs); at 1.1 (4.4 sigma) it is let go every
time, and a body at 1.0-2.0 crosses 1.1 within a second or two. On the captures `res_max` 0.9,
1.0, 1.1 and 1.2 give identical results; 0.8 releases nothing. `res_step` at 0.3, 0.4 or 0.5
changes nothing on the captures; 0.4 is ~4 sigma of the fast-minus-trend noise, so a still patch
does not restart its own count, while a +1.0 C arrival steps past it in 3 frames. Measured in
synthetic runs: a dog arriving on a released pixel is occupied after 2.3 frames on average (worst
3), on a clean pixel after 3.7 (worst 5); before the step rule it took 1.4 s on average, 2.3 s at
worst.

**Why 90 s.** The longest a labelled dog sat still without the detector seeing any re-warming
was ~65 s. The sweep over `res_frames` (20-120 s) with every other parameter at its default:

| still time | dog frames lost (of 5997 baseline) | lost while closing | `none` + `mixed`-tail occupied | verdict |
|---|---|---|---|---|
| none (baseline v2) | 0 | 0 | 475 s | |
| 20 s | 445 (7.4 %) | 0 | 148 s | fail |
| 30 s | 345 (5.8 %) | 0 | 180 s | fail |
| 45 s | 195 (3.3 %) | 0 | 244 s | fail |
| 60 s | 45 (0.8 %) | 0 | 303 s | marginal |
| **90 s** | **0** | **0** | **297 s** | ok |
| 120 s | 0 | 0 | 336 s | ok |

At 90 s, dropping `res_max` (never releasing a pixel that saw a body), changing `res_rewarm`
(0.10 or 0.30) or a 20 s reference trend made no difference on this data; at 30 s dropping
`res_max` lost 58 more dog frames. Both guards exist for the cases the data does not contain (a
dog lying still for many minutes, a dog that shifts without leaving); no capture exercises
`res_max`, only the synthetic tests do.

**The occupied setting.** The same replay shows what raising `occ_peak` costs: at 0.8 or 1.0
(which the API allowed until this change) 1761 of the 5997 dog frames are lost, one of them while
the door was closing; at 0.4 none are lost and the nuisance time rises from 297 s to 438 s. So the
setting is now bounded 0.4..0.6 with the default as its maximum (`kOccPeakMax` = 0.6,
`kOccScoreMax` = 0.4): a user can only make the safety level more sensitive.

**Result at 90 s** (`test/detector_test.cpp` asserts exactly this, with margin): dog-frame
coverage unchanged (5997 of 6806 labelled frames; the misses are frames the baseline misses too,
a dog at the far edge of the view); the two long false holds 126 s → 88 s and 173 s → 34 s (the
rest of each is the ~90 s itself); the dogs at the door while it was closing (`e12`, the live
reversal that was right) caught at the same frame as before, with the door log confirming the
reversal right after it (peak 0.70 against the 0.60 level at that frame); 0 occupied frames in the
two empty-doorway controls; the occupied setting at 0.6 and at 0.4 loses no dog frame against the
default; synthetic tests 1-13 pass, and with `res_frames = 0` the detector is bit-identical to v2
without the rule.

**Cost, stated.** A faint dog (fast value never >= 1.1) that holds perfectly still for 90 s is
released; the door may then close on `hold_s` after it. Nothing in 21 captures did this; the 70 s
sitting dog and the 126 s "dogs at door throughout" interval are both kept (they re-warm, or
exceed 1.1). RAM +904 B, CPU ~10 flops per pixel per frame. Each release is logged
(`v2 residue: rXcY released (rise, still s, peak)`).

## Files

- `firmware/brain/src/presence2.h`: the detector (`ge2::Detector`, header-only, host-buildable),
  the only one in `src/main.cpp`.
- `firmware/brain/test/detector_test.cpp`: the detector's tests: synthetic frames (noise, single
  warm pixel, blob, door-open dog, warm-back, cooling, weights/caps, still dog, reboot cases,
  residue) and the replay of `test/data` against the camera labels. Build and run from
  `firmware/brain`: `c++ -std=c++17 -O2 -I src test/detector_test.cpp -o /tmp/detector_test && /tmp/detector_test`.
- `firmware/brain/test/data`: 21 gzipped real captures and `labels.txt` (README there).
  `tools/close_frames.py --export` makes more from the door's `frame e=` syslog lines.
- `firmware/brain/research/presence.h`: the original detector (v1), for historical replays.
- `firmware/brain/research/replay2.cpp`: the study's unit tests and a capture replay to CSV with
  both detectors. Build: `c++ -std=c++17 -O2 -I../src replay2.cpp -o /tmp/replay2`; replay:
  `/tmp/replay2 <capture.log> [out.csv]`. The capture must contain Grid-EYE frames
  (`# F` lines) and door transitions (`# door:` lines), i.e. the brain's console recorded with
  `tools/uart-sniffer/capture.py --port socket://<door>:23`, or a gunzipped `test/data` file.
- `firmware/brain/research/gelog.py`: capture parser and time base. Frame times come from the
  device ms counter, because the log clock has Wi-Fi batching of up to 2.9 s.
- `firmware/brain/research/detectors.py`: Python reference implementations (v1 port, v2,
  ablations). The C++ replay of `presence2.h` and the Python reference agree on 100% of
  present/occupied frames (max score difference 0.02, from float32 rounding).
