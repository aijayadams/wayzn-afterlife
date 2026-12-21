# Setting up and pairing your door

One page for getting a new or reset door onto your network and into your smart home. It works the same for the
ESP32 Add-on and the Board swap. Nothing personal is built into the firmware: every door makes its own secrets the
first time it starts.

## What you need

- The door, powered, with the firmware flashed (the same release build for everyone).
- A phone or computer with Wi-Fi.
- Home Assistant with the `wayzn` integration, or just a web browser. Either works for every step below.

## 1. Put it on your Wi-Fi

A door that doesn't know your Wi-Fi starts its own small network, named `wayzn-door-` and four characters
(the light blinks blue and white).

1. On your phone, join that network.
2. A setup page opens (if it doesn't, browse to `http://192.168.4.1`).
3. Pick your home network, type its password, and press **Connect**.

The door joins your network, its own network goes away, and the light turns steady green. If the password was
wrong, the door's network comes back after about a minute: join it and try again.

## 2. Claim the door

Claiming gives the door a key (a long random token) that only you hold. Home Assistant uses it for every request.

**A new door, or one that's been reset, can be claimed right away.** No button press is needed for this first claim.
Do it soon after step 1: until the door is claimed, anyone on your home network could claim it.

- **In Home Assistant:** go to **Settings → Devices & services**. The door appears under **Discovered**. Press
  **Add**, and the integration claims it and keeps the key for you.
- **In a browser:** open `http://wayzn-door-XXXX.local` (the name is on the setup page and in your router's device
  list) and press **Claim this door**. The key is shown **once**: copy it somewhere safe. You'll need it to sign in
  to the door's page later, or to add it to Home Assistant by hand.

**Claiming again** (a new phone, a lost key, a new Home Assistant): hold the door's button for **5 seconds** until
the light blinks cyan, then let go. On the ESP32 Add-on, hold the **BOOT** button on the ESP32 board inside the case
instead, with the door running (see the note under the table). For the next 2 minutes the door can be claimed again, the same way. The old key
stops working.

## 3. Pair it with Matter (Board swap; optional)

Matter lets Apple Home, Google Home, Home Assistant and others open and close the door over Thread. Each door has its
own pairing code; the door never broadcasts it.

1. **Get the code:**
   - In Home Assistant: open the door's device page and press **Show Matter pairing code**.
   - Or on the door's page in a browser: sign in with the key and open **Matter**.

   Either shows a QR code and an 11-digit number.
2. **Open pairing:** a door that has never been paired is ready for 15 minutes after it starts. Otherwise hold the
   button for 5 seconds until the light blinks cyan. Pairing then stays open for 15 minutes.
3. In your smart-home app, add a Matter device and scan the QR code (or type the number).

Your app may warn that the device isn't certified: this is a home-built device. Choose to add it anyway.

## Starting over

To start over, hold the button (ESP32 Add-on: the **BOOT** button) for **15 seconds** until the light flashes red
and white quickly, then let go. This
forgets the Wi-Fi, the key and all Matter pairings, and the door goes back to step 1. It keeps what it has learned
about the door itself (the travel and the motor's normal effort), so it doesn't need calibrating again.

## Button and light, for setup

| Do this | Light | What happens |
|---|---|---|
| Hold 5 s, let go | Blinks cyan | Claiming opens for 2 minutes; Matter pairing opens for 15 minutes |
| Hold 15 s, let go | Flashes red and white | Back to a new door: Wi-Fi, key and Matter pairings forgotten |
| (nothing) | Blinks blue and white | The door's own setup network is on (step 1) |
| (nothing) | Blinks yellow, slowly | On your Wi-Fi but not claimed yet (step 2) |

**ESP32 Add-on:** the holds use the **BOOT** button on the ESP32 board inside the case, not the door's own button. Press
it only while the door is running: held while the door powers up, it starts the ESP32's flash loader instead (power
the door off and on again to get out of that). The Add-on has no setup light; Home Assistant and the door's page show
when claiming or a reset has happened.

The everyday presses (open, close, stop) are listed in the [firmware README](../firmware/control/README.md#the-button).

## Good to know

- The key and the Matter code are made by the door itself, from its hardware random number generator, the first
  time it starts. They aren't in the firmware or in this repository.
- The door's page and API are plain HTTP on your home network. Anyone who can watch traffic on your network could
  read the key, so keep your Wi-Fi password private.
- Updating the firmware keeps the Wi-Fi, the key and the Matter pairings. Updates over Wi-Fi need the key, and are
  refused until the door is claimed.
