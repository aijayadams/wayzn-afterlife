# Grid-EYE captures with camera labels

Real 10 Hz Grid-EYE recordings from the door, the data behind the residue rule
(`src/presence2.h` section 6, docs/DETECTION-RESEARCH.md). `test/detector_test.cpp` replays
them and checks the detector against the labels; `research/replay2.cpp` and
`test/host_test.cpp` read the same files once gunzipped.

21 captures (`eNN.log.gz`, 42k frames, 71 min): every open or close period the door recorded
on one day in which the live detector read the doorway occupied at some point, plus two
periods (`e09`, `e14`) in which it never did, as empty-doorway controls. One more quiet period
(2.8 min, no detector episode) was left out to keep the set small. Indoor ambient 14-18 C;
one door, one household of dogs.

## Format

Gzipped text, one line per event, the brain's console replay format with the capture-relative
time where the console logger writes the clock:

```
<t> # door: <old> -> <new>        door phase from here: closed | open | opening | closing | reversing
<t> # F <t> <v0> <v1> ... <v63>   one frame: 64 pixels, row-major (AMG88xx register 0x80 order), in
                                  0.25 C steps (divide by 4 for C)
```

`t` is ms from the capture trigger (the door starting to move); the recorder keeps the 10 s
before it, so the first frames are negative. Exported from the door's syslog `frame e=...`
lines with `tools/close_frames.py --export`.

## Labels

`labels.txt`: `capture start_ms duration_ms label [note]`, offsets in the same `t`. The labels
come from a camera viewing the doorway (about +-1 s). The label kinds are explained at the top
of the file. What the test asserts is in `test/detector_test.cpp`.

What the captures do not cover: no capture exercises the residue rule's `res_max` guard (a dog
that holds perfectly still for 90 s while reading over 1.1; in this set every still dog re-warmed
within ~65 s, or was never faint enough to be a candidate). Only the synthetic tests cover it.
Likewise, all 52 intervals were found by the detector reading occupied; a dog it never saw at all
would not be in the labels.
