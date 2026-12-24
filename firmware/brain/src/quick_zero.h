// Quick re-zero after a power cut: touch the open end once instead of running Wayzn's full calibration.
// Pure C++: also built on the host (test/host_test.cpp).
//
// After a power cut the STM has no position. The full calibration (`auto_zero`, ~90 s) retracts the arm to
// its open end stop, then pushes the door into the closed end to measure the travel. The closed end is where
// it has gone wrong before (a pass pushing for 7 min at the stall; a false alarm mid-pass that measured the
// door 3 in short). The travel doesn't change between power cuts, so once a calibration has measured it the
// brain keeps it (NVS) and, after the next power cut, only finds the open end:
//
//   1. `disengage`: an STM with no position drives to the end stop at low current (state 1B) and rests there.
//      That's the end stop auto_zero starts from, where its count is 0: position -K.
//   2. `set_dooroffset K`, `zero -K 15`: the STM is told it's open, at the open end. Nothing moves until a status line
//      confirms it.
//   3. The next close is checked: it must end on the seal inside the STM's "stall near closed counts as
//      closed" window, as a close after a calibration does (-68..-71). Arriving at the -50 target without
//      a stall means the door stops short of the seal; stalling before the window, or a reversal on effort,
//      means the seal is nearer than declared. Either way the position is dropped and the full calibration
//      runs.
//
// The full calibration still runs when no travel is stored, when the STM's button wiped its calibration,
// when the end-seek doesn't end as expected, after a failed check, and on request (`cal`, HA Recalibrate).
#pragma once
#include <stdint.h>
#include <stdlib.h>

namespace qz {

static constexpr int32_t kMinTravel = 2000;     // a stored travel below this isn't a real one
static constexpr int kCloseLo = -100;           // the STM's "stall near closed counts as closed" window (p > -100)
static constexpr int kCloseHi = -61;            // a close that stalled on the seal; -50 is the target, reached unstalled from -60 on
static constexpr float kSeekSlack = 0.05f;      // the seek may run this much past one full travel ...
static constexpr int32_t kSeekSlackCounts = 500; // ... plus this

// Can the quick re-zero be used? travel: measured by a calibration and stored; profile: the learned one is
// stored (the STM's margins are wide without it); wiped: the STM's button reset its calibration since the last
// calibration; failed: a quick re-zero failed its check since the last calibration.
inline bool usable(int32_t travel, bool profile, bool wiped, bool failed) {
  return travel >= kMinTravel && profile && !wiped && !failed;
}

// The end-seek has come to rest. moved: counts it moved (the STM's own count, from wherever it started).
// A door can't open by more than its travel; much more means the count slipped or it wasn't the end stop.
inline bool seekOk(int32_t moved, int32_t travel) {
  return labs(moved) <= (int32_t)(travel * (1 + kSeekSlack)) + kSeekSlackCounts;
}

// The position to declare at the open end stop.
inline int openEnd(int32_t travel) { return -(int)travel; }

// The first close after a quick re-zero has ended. closed: the STM came to rest closed; p: where;
// reversed: it reversed on its own effort limit (not a thermal obstruction the brain sent).
inline bool firstCloseOk(bool closed, int p, bool reversed) {
  return closed && !reversed && p > kCloseLo && p <= kCloseHi;
}

}  // namespace qz
