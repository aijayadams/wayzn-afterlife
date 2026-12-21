// Matter over Wi-Fi for the ESP32 Add-on (env brain-matter): the door as the shared firmware/matter-door device.
// Built only with WAYZN_MATTER; the plain build has none of it.
#pragma once
#include <stddef.h>

namespace mglue {

// Once, from setup(): Matter starts on its own task once the door is on your Wi-Fi (never during Wi-Fi setup: Matter
// manages the Wi-Fi station itself, which would take the radio from the setup network).
void begin();


// From the door loop: the next line Matter said (for the console and log), or false.
bool said(char *line, size_t n);

// From the door loop: the door's state line ("set pos=.. main=.. dir=.. dog=.. acc=.. err=.."), as often as it likes;
// handed to the Matter thread. Ignored until Matter is running.
void set(const char *line);

// From the door loop: the next Matter command (open, close, stop, calibrate), or false.
bool next(char *what, size_t n);

// From any task (the HTTP API): this door's pairing code. False until Matter has said it.
bool pairing(char *qr, size_t qn, char *manual, size_t mn, bool *window, int *fabrics);
// From any task: open pairing for 15 minutes; "pairing reset" forgets the code and every pairing, and restarts.
void command(const char *line);

}  // namespace mglue
