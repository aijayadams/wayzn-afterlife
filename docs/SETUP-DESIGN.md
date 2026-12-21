# First-time setup and pairing: design

Status: **design, not built.** Released together with the ESP32 Add-on, the Board swap, the `wayzn` integration and
[PAIRING.md](PAIRING.md) (the user guide), not before. Trialled first on the ESP32 Add-on on the bench.

## Why

Today every build carries the home's secrets: the Wi-Fi name and password and the API token come from `secrets.ini`,
and the H2 pairs with Matter's public test passcode (20202021), which must never be used on a door in service. Other
owners would have to edit files and build their own firmware, and every Board swap would share one pairing code.

Goal: one release build for everyone. Every door makes its own secrets on first start, and an owner sets it up from
Home Assistant or a browser, never a compiler.

## State a door keeps (NVS, survives updates)

| Item | Made | Forgotten by |
|---|---|---|
| Wi-Fi network and password | entered on the setup page | factory reset |
| Token hash (SHA-256 of the token) | at claim time | factory reset; a new claim replaces it |
| Claimed flag | at claim time | factory reset |
| Matter passcode, discriminator (Board swap) | first boot, hardware RNG | factory reset |
| Matter fabrics (Board swap, on the H2) | at pairing | factory reset |
| Door data (travel, learned profile, open position, settings) | calibration, settings | **kept** by a factory reset |

The token itself is not kept, only its hash: reading out the flash doesn't give a working token.

## Wi-Fi: a setup network

- With no Wi-Fi stored, or after 60 s failing to join the stored one, the door starts an open access point
  `wayzn-door-XXXX` (the last 4 hex digits of its MAC) with a captive setup page at 192.168.4.1. It lists the
  networks it can see; the owner picks one and types the password. While the access point is up, the door keeps
  trying the stored network, and drops the access point once it joins.
- The door keeps working without Wi-Fi: button, doorway sensor and (Board swap) Matter over Thread don't need it.
- Why an access point and not Bluetooth provisioning: it works the same on the classic ESP32 (Add-on) and the C5, from
  any phone, with no app. Matter on the Board swap runs over Thread on the H2, so it can't hand the C5 its Wi-Fi.
- Existing doors: a build with `secrets.ini` still compiles its Wi-Fi in as the first stored network if NVS has none,
  so an update never takes a working door off the network. Release builds have no `secrets.ini`.

## Token: claim

- `POST /api/claim` (no auth) returns `{"token": "..."}`: 32 bytes from `esp_fill_random` with the radio on (true
  random), 52 characters of base32. The door keeps its hash, and answers 403 with a reason when claiming isn't open.
- **Claiming is open whenever the door is unclaimed** (new, or after a factory reset): no button press. Once claimed it
  is open only for 2 minutes after a 5 s button hold; a new claim replaces the old token.
- While unclaimed: the light blinks yellow, and every other `/api` request answers 401 with
  `{"reason": "not claimed"}` (additive to docs/API.md), so the integration can tell "unclaimed" from "wrong token".
- Risk accepted: anyone on the home network can claim an unclaimed door first. The owner sees it (Home Assistant shows
  the door as claimed by someone else; the light stops blinking yellow) and can take it back with a 5 s hold. That is
  the same trust as Home Assistant's own first-run onboarding.
- The console (port 23) authenticates with the same token. `auth` against an unclaimed door says so.
- Existing doors: a build with `secrets.ini` makes its `api_token` the claimed token if NVS has none, so Home
  Assistant keeps working across the update.

## Matter pairing code (Board swap)

- First boot: the C5 draws a passcode (27 bits, 1..99999998, not one Matter forbids: 00000000, 11111111 ... 99999999,
  12345678, 87654321) and a 12-bit discriminator, keeps them, and sends them to the H2 over their link. The H2 makes
  the SPAKE2+ verifier and keeps only that (the passcode stays on the C5, which shows it to the owner).
- A board flashed with an Espressif factory partition (`esp-matter-mfg-tool`, for anyone building several) uses that
  instead, and the C5 reads the passcode from it.
- The QR payload (`MT:...`) and the 11-digit manual code are made from the passcode, discriminator, vendor and product
  ID. `GET /api/matter` (token) returns `{"qr": "MT:...", "manual": "...", "paired": n, "window_open_s": s}`.
- The commissioning window is never open on its own, except for a door with no fabrics (first 15 min after a start).
  A 5 s hold opens it for 15 min.
- Development attestation (test vendor ID 0xFFF1): controllers warn about an uncertified device. Check how Apple Home,
  Google Home and Home Assistant's Matter server handle it before release.

## The door's page

A single page served by the door at `/`, plain HTML and JavaScript in the firmware, no external files: setup (when on
the access point), claim, sign-in with the token (kept in the browser), door status and the buttons Home Assistant has
(open, close, stop), settings, and Matter (QR code drawn in the page). It uses only the documented API.

## Home Assistant integration

- Zeroconf discovery of `_wayzn._tcp` (TXT: model `addon`/`boardswap`, firmware, `claimed=0|1`).
- Unclaimed: "Add" claims it and stores the token. Claimed: the flow asks the owner to hold the button 5 s, then
  claims. A 401 with "not claimed" after a factory reset starts the same flow (reauth).
- Device page: a **Show Matter pairing code** button (Board swap), shown as a QR code.

## Button

| Hold | Board swap | ESP32 Add-on |
|---|---|---|
| under 3 s | everyday presses (unchanged) | Wayzn's button, handled by the STM (unchanged) |
| 5 s, let go | claim window 2 min, Matter window 15 min (blinks cyan) | **open question**, below |
| 15 s, let go | factory reset (flashes red and white) | **open question** |

Open question for the Add-on: its button is Wayzn's, wired to the STM, which reports only some events (one of them
wipes the STM's calibration). Options: the ESP32 module's own BOOT button (inside the case), a long press if the STM
reports one distinctly, or the tilt (arm up and down three times within 10 s). To try on the bench Add-on.

## Order of work

1. Add-on on the bench: NVS Wi-Fi with the access point, claim, the unclaimed 401, `secrets.ini` migration.
2. The door's page (shared by both firmwares).
3. Integration: discovery, claim flow, reauth.
4. Board swap: the same, plus the Matter passcode on the C5 and the verifier on the H2, `/api/matter`.
5. PAIRING.md checked step by step on a reset Add-on and a reset Board swap; then one release of all of it.
