# Setting up and pairing your door

One page for getting a new or reset door onto your network and into your smart home. It works the same for the
ESP32 Add-on and the Board swap. Nothing personal is built into the firmware: you give the door your Wi-Fi from your
phone, and the door makes its own key the first time someone claims it.

## What you need

- The door, powered, with the firmware flashed. The [README](../README.md) says how; you don't need to put any
  settings in the firmware.
- A phone or computer with Wi-Fi.
- Home Assistant with the [`wayzn` integration](https://github.com/aijayadams/wayzn), or just a web browser.
  Either one works for every step below.

## 1. Put it on your Wi-Fi

A door that doesn't know any Wi-Fi starts its own small open network, named `wayzn-door-` and four characters.

A door that has been on your Wi-Fi before never starts it by itself: if your Wi-Fi goes down, the door keeps trying
it and rejoins when it's back. To give it a different network (a new router, a new password), hold the setup button
for 5 seconds while the door can't reach its old one: the setup network comes up until the door is on Wi-Fi again.

1. On your phone, join that network.
2. A setup page opens. If it doesn't, browse to `http://192.168.4.1`.
3. Pick your home network (or type its name), type its password, and press **Connect**.

The door joins your network and its own network goes away. If the password was wrong, the door's network comes
back after about a minute (only until the door has joined a network once): join it and try again.

## 2. Claim the door

Claiming gives the door a key (a long random password, 52 letters and digits) that only you hold. Home Assistant
and the door's page use it for everything, and it is also the password for updating the firmware over Wi-Fi.

**A new door, or one that's been reset, can be claimed right away.** No button press is needed for this first claim.
Do it soon after step 1: until the door is claimed, anyone on your home network could claim it. While it is
unclaimed, the Board swap's light blinks yellow.

- **In Home Assistant:** go to **Settings → Devices & services**. The door appears under **Discovered**. Press
  **Add** and then **Submit**: the integration claims the door and keeps the key. Or add the **Wayzn** integration
  by hand, choose local mode, type the door's address and leave the token empty.
- **In a browser:** open the [door page](https://aijayadams.github.io/wayzn-afterlife/door/), type the door's
  address (`wayzn-esp.local` for the ESP32 Add-on, `wayzn-control.local` for the Board swap, or its IP address from
  your router) and leave the key empty. Press **Connect**: the page claims the door and keeps the key in that
  browser.

**Seeing the key later.** You need it to add the door somewhere else, or to update the firmware over Wi-Fi.
- In Home Assistant: **Settings → Devices & services → Wayzn → Configure → Show the door key**.
- On the door page: press **Door key** at the top.

**Claiming again** (a lost key, a new Home Assistant, a new browser): hold the setup button for **5 seconds**, then
let go. For the next 2 minutes the door can be claimed again, the same way as above. The old key stops working at
once, so anything that used it (Home Assistant, the door page) asks for the new one.
- **Board swap:** the setup button is the door's own button. After 5 seconds the light turns cyan; let go then.
- **ESP32 Add-on:** the setup button is the **BOOT** button on the ESP32 board inside the case. Press it only while
  the door is running: held while the door powers up, it starts the ESP32's flash loader instead (power the door
  off and on again to get out of that). The Add-on has no setup light: count the seconds.

## 3. Pair it with Matter (Board swap; optional)

Matter lets Apple Home, Google Home, Home Assistant and others open and close the door over Thread.

**Not finished yet.** The plan is for each door to make its own pairing code, shown in Home Assistant and on the door
page. Until then the Thread radio uses the fixed code in the [h2-door README](../firmware/h2-door/README.md).

## Starting over

Hold the setup button for **15 seconds**, then let go (Board swap: the light turns red after 15 seconds). This
forgets the Wi-Fi and the key, and the door goes back to step 1. It keeps what it has learned about the door itself
(the travel and the motor's normal effort), so it doesn't need calibrating again. A reset is refused while the door
is moving.

## Button and light, for setup

| Do this | Board swap light | What happens |
|---|---|---|
| Hold 5 s, let go | Cyan while held | Claiming opens for 2 minutes; if the door can't reach its Wi-Fi, the setup network comes up too |
| Hold 15 s, let go | Red while held | Back to a new door: Wi-Fi and key forgotten |
| (nothing) | Blinks yellow | On your Wi-Fi but not claimed yet (step 2) |
| (nothing) | Red | No Wi-Fi for a minute (still trying it) |

A press shorter than 3 seconds is the everyday open, close and stop: see the
[firmware README](../firmware/control/README.md#the-button). Holds between 3 and 5 seconds do nothing.

## Updating the firmware

Updates over Wi-Fi keep the Wi-Fi and the key. They need the key, and are refused until the door is claimed. From
`firmware/brain` (ESP32 Add-on) or `firmware/control` (Board swap):

```
WAYZN_DOOR_KEY=<the door key> pio run -e brain-ota -t upload --upload-port <door address>
```

(`control-ota` for the Board swap.) If you lose the key, claim the door again (above) to get a new one.

## Good to know

- The key is made by the door from its hardware random number generator when it is claimed. It isn't in the
  firmware or in this repository, and the door keeps only a hash of it.
- The door's page and API are plain HTTP on your home network. Anyone who can watch traffic on your network could
  read the key, so keep your Wi-Fi password private.
- The door keeps working while it has no Wi-Fi or isn't claimed: it still opens for a dog by itself.
- Developers: a `secrets.ini` at the top of the repo (see `secrets.ini.example`) is still read if it's there. Its
  Wi-Fi and token are copied into the door once, the first time this firmware starts, so an existing door keeps
  working through the update.
