# Encryption

Everything that goes between a door and your phone, your browser, your computer or Home Assistant over Wi-Fi is encrypted with
[Noise](https://noiseprotocol.org), the family of handshakes that WireGuard and WhatsApp use too. This page explains where the
door's key comes from, what it is used for, and what this does and doesn't protect. The exact messages are in the
[API](API.md#encrypted).

There are no certificates, no accounts and no cloud. Each door has **one key**, 52 letters and digits, that it makes itself.
Whoever has the key can use the door.

## From a new door to a private line

<img src="encryption-steps.svg#gh-light-mode-only" alt="From a new door to a private line. New door, no Wi-Fi and no key. Then, encrypted but with nobody proving who they are: 1, set up, your phone gives it the Wi-Fi password; 2, claim, the door makes a key and tells you once. Then, with the key, both prove who they are: 3, use, for open, close, settings, log and updates. Somebody listening learns nothing in any of them. Somebody in between isn't noticed while there is no key, if they are there in that very minute; with the key they get nowhere.">
<img src="encryption-steps-dark.svg#gh-dark-mode-only" alt="From a new door to a private line. New door, no Wi-Fi and no key. Then, encrypted but with nobody proving who they are: 1, set up, your phone gives it the Wi-Fi password; 2, claim, the door makes a key and tells you once. Then, with the key, both prove who they are: 3, use, for open, close, settings, log and updates. Somebody listening learns nothing in any of them. Somebody in between isn't noticed while there is no key, if they are there in that very minute; with the key they get nowhere.">

All three steps are encrypted. The first two use Noise's `NN` handshake, where neither side knows the other yet, and the third
`NNpsk0`, which only works between two that have the same key.

## A handshake

Both sides make a new pair of numbers for every conversation, a private one and a public one, and send each other only the
public ones. Each mixes its own private number with the other's public one (X25519) and gets the same secret, which was never
sent. With `NNpsk0` the door's key is mixed in as well.

<img src="encryption-handshake.svg#gh-light-mode-only" alt="The handshake. Both sides already have the door's key; P is its SHA-256 and is never sent. Your side makes a private a and a public A and sends A, sealed with P. The door opens it with P; with another key the answer is 401. The door makes a private b and a public B and sends B, sealed with P and the shared secret. Both work out the same two keys, one for each direction, and a and b are thrown away. Then come request 0, answer 0, request 1 and so on, encrypted; one that is changed, repeated or out of order doesn't open.">
<img src="encryption-handshake-dark.svg#gh-dark-mode-only" alt="The handshake. Both sides already have the door's key; P is its SHA-256 and is never sent. Your side makes a private a and a public A and sends A, sealed with P. The door opens it with P; with another key the answer is 401. The door makes a private b and a public B and sends B, sealed with P and the shared secret. Both work out the same two keys, one for each direction, and a and b are thrown away. Then come request 0, answer 0, request 1 and so on, encrypted; one that is changed, repeated or out of order doesn't open.">

- **The door's key itself is never sent.** Each side shows that it has it by sealing something that only opens with the same key.
- **Every message is numbered.** One that was changed, repeated, left out or put in another order doesn't open, so nobody can
  record "open" and send it again later.
- **Old recordings stay closed.** The private numbers exist only during the conversation. Somebody who recorded your network
  and gets hold of the door's key later still can't read what they recorded.
- **Each purpose has its own label** (Noise's prologue: `wayzn door setup 1`, `claim`, `key`, `line`), which both sides mix in.
  A message made for one can't be used for another.

## Where the key comes from

### Setting up the Wi-Fi

A new door opens its own Wi-Fi network, and your phone gets the setup page from it, with the encryption in it (as WebAssembly).
The page and the door shake hands as above, only without `P`, and your Wi-Fi's name and password go over encrypted.

The door's own network is open, so without this anybody nearby could read your Wi-Fi password. Some phones' sign-in windows
can't run the encryption. The page then says so and doesn't send the password: finish in the normal browser
([how](PAIRING.md)).

### Claiming the door

<img src="encryption-claim.svg#gh-light-mode-only" alt="Claiming. Home Assistant or the door page asks for a key. If the door has none yet, it makes one from 32 random bytes of its hardware, tells you once, encrypted, and keeps a hash. If it has one, it does the same only if its button was held for 5 seconds in the last 2 minutes; otherwise it refuses with 403, already claimed.">
<img src="encryption-claim-dark.svg#gh-dark-mode-only" alt="Claiming. Home Assistant or the door page asks for a key. If the door has none yet, it makes one from 32 random bytes of its hardware, tells you once, encrypted, and keeps a hash. If it has one, it does the same only if its button was held for 5 seconds in the last 2 minutes; otherwise it refuses with 403, already claimed.">

The key is 256 random bits, written as 52 characters, so it can't be guessed.

### Replacing the key

Home Assistant and the door page can ask for a new key with the present one. The door doesn't switch until the new key has
arrived and been used, so a network that drops out halfway can't lock you out.

<img src="encryption-replace.svg#gh-light-mode-only" alt="Replacing the key, over time. The old key works until the new key is used for the first time; from then on it opens nothing. The new key waits from when you ask for it, 2 minutes at most, and after its first use is the only one that works. Not used in time, it is forgotten and the old one goes on working.">
<img src="encryption-replace-dark.svg#gh-dark-mode-only" alt="Replacing the key, over time. The old key works until the new key is used for the first time; from then on it opens nothing. The new key waits from when you ask for it, 2 minutes at most, and after its first use is the only one that works. Not used in time, it is forgotten and the old one goes on working.">

The switch ends every open conversation. The door stores a key only while it is standing still, so during a move the switch
waits until the door has stopped.

## What goes over it

<img src="encryption-lines.svg#gh-light-mode-only" alt="What goes over it. Without a key yet: your phone, on the door's own network, gives the Wi-Fi's name and password through /setup/hello; Home Assistant or the door page claims the door's key through /noise/claim. With the key: Home Assistant, the door page and tools/door.py send requests through /noise/key, for open, close, status, settings, a new key and the Matter code; tools/door.py uses one long line on port 23 for the console, the log and firmware updates.">
<img src="encryption-lines-dark.svg#gh-dark-mode-only" alt="What goes over it. Without a key yet: your phone, on the door's own network, gives the Wi-Fi's name and password through /setup/hello; Home Assistant or the door page claims the door's key through /noise/claim. With the key: Home Assistant, the door page and tools/door.py send requests through /noise/key, for open, close, status, settings, a new key and the Matter code; tools/door.py uses one long line on port 23 for the console, the log and firmware updates.">

The requests are the body of ordinary web requests, because a web page can't open any other connection to a door. The console,
the log and updates share one long connection instead. The door remembers its last 10 conversations; a client whose conversation
is gone (the door restarted, say) just shakes hands again.

Matter doesn't use any of this: it brings its own encryption, over Thread.

## Doors from before encryption

Firmware up to 2026.12.23 sent the key unencrypted. After an update such a door does both, so nothing stops working, until its
key is replaced:

<img src="encryption-old-doors.svg#gh-light-mode-only" alt="Firmware 2026.12.23 or older: nothing is encrypted. After the update, with the old key: encrypted for those who can, still accepted unencrypted. After replacing the key: only encrypted. New doors start there.">
<img src="encryption-old-doors-dark.svg#gh-dark-mode-only" alt="Firmware 2026.12.23 or older: nothing is encrypted. After the update, with the old key: encrypted for those who can, still accepted unencrypted. After replacing the key: only encrypted. New doors start there.">

The rule is simple: **a key that was given out encrypted is only accepted encrypted.** Once Home Assistant or the door page has
talked to a door encrypted, it never sends that door its key unencrypted again, so something that pretends to be an old door
doesn't get it. Home Assistant shows which it is under **Connection** on the door's page.

## What it doesn't do

- **Hide that something is sent.** Somebody on your network sees that there is a door, when it is talked to and how much, and what
  it announces to be found (its name, its kind, whether it is claimed).
- **Notice somebody in between while there is no key,** in the minutes of setting up and claiming. Afterwards they would have the
  key, so claim the door again if you suspect it.
- **Protect against somebody with the door in their hands.** They can hold its button and claim it, or read its memory.
- **Protect a key that you gave away.** Replace it, and the old one is worth nothing.
- **Sign updates.** The key is what allows one. The door checks that the file arrived whole, not who made it.

## In the code

| | |
|---|---|
| Board swap firmware (Rust), and the module for browsers | [`firmware/control-rs/noise`](../firmware/control-rs/noise), with [`snow`](https://github.com/mcginty/snow); [`setup-page`](../firmware/control-rs/setup-page) makes the WebAssembly from it |
| ESP32 Add-on firmware (C++) | [`firmware/noise`](../firmware/noise): the two handshakes on top of libsodium, with its own X25519, which is faster on this chip |
| Home Assistant and `tools/door.py` | [`noiseprotocol`](https://pypi.org/project/noiseprotocol/) for Python |

The tests check that the versions understand each other, that changed, repeated and mixed-up messages are refused, and the C++ X25519
against libsodium and the published test values.
