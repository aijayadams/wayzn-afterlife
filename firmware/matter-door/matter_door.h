// The dog door as a Matter device, taken from the Board swap's ESP32-H2 firmware (Matter over Thread, firmware/h2-door).
// Used by the ESP32 Add-on's experimental Matter build (Matter over Wi-Fi, firmware/brain, env brain-matter). The H2
// shares pairing.h but still has its own copy of the rest (its app_main.cpp).
//
// Endpoints: 1 a Closure (Matter 1.5, tagged Door), 2 an occupancy sensor ("dog in the doorway"), 3 the same door as
// a Window Covering (a sliding shutter) for controllers that don't know Closure yet (Apple Home in 2026). Names: "Pet
// Door" by "WAL" (the Node Label is set once; vendor and product names come from the build, CHIPProjectConfig.h).
//
// This module owns no door logic and moves nothing. The board's door code sends it the door's state as a text line on
// every change and every 5 s ("set pos=.. main=.. dir=.. dog=.. acc=.. err=..", see command()); each Matter command
// goes back as one word ("open", "close", "stop", "calibrate") through Hooks::cmd, which the door code checks and
// carries out like an API command. If the door code goes quiet for 15 s the position becomes unknown: nothing is
// reported that can't be proven fresh, and an open is never refused on a guess.
#pragma once
#include <esp_matter.h>
#include <platform/CHIPDeviceEvent.h>

namespace matter_door {

struct Hooks {
    void (*out)(const char *line);  // one line of output, without the newline ("door: ...")
    void (*cmd)(const char *what);  // a Matter command for the door code: open, close, stop, calibrate
};

// Before esp_matter::start(): make the three endpoints on the node and install this door's own pairing code.
// ble: advertise over Bluetooth for pairing when not yet paired (the H2: a phone hands it the Thread network that
// way); without it, pairing is over the network the device is already on (the Add-on's Wi-Fi).
bool create(esp_matter::node_t *node, const Hooks &hooks, bool ble);

// esp_matter::start()'s event callback calls this.
void on_event(const chip::DeviceLayer::ChipDeviceEvent *event);

// On the Matter thread, once after esp_matter::start(): delegates, the name, the first state, the staleness watch.
void started();

// On the Matter thread: "set ...", "status", "pairing [open|reset]", "fabrics [remove <index>]". Returns false for a
// command it doesn't know (the caller may have its own).
bool command(int argc, char **argv);

// This door's pairing code and state, safe from any thread. qr/manual are empty until known.
struct PairingInfo {
    char qr[64];
    char manual[24];
    bool window;
    int fabrics;
};
PairingInfo pairing_info();

}  // namespace matter_door
