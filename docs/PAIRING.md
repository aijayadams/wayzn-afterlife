# Set up your dog door

Put the door on your Wi-Fi, then claim it: about five minutes. A new Board swap then learns your door, about five more. Steps
1 and 2 are the same for the ESP32 Add-on and the Board swap, and nothing personal goes into the firmware.

**You need:** the door powered up with the firmware flashed ([how](../README.md)), a phone, and either Home Assistant
or a web browser.

<details>
<summary><b>Using Home Assistant? Install the <code>wayzn</code> integration first</b></summary>

It isn't built into Home Assistant: it comes from [github.com/aijayadams/wayzn](https://github.com/aijayadams/wayzn).
It needs Home Assistant 2024.11 or later.

**With [HACS](https://hacs.xyz)** (easiest, and it tells you about updates):

1. In Home Assistant open **HACS**, press **⋮** at the top right and choose **Custom repositories**.
2. Paste `https://github.com/aijayadams/wayzn`, set the type to **Integration**, and press **Add**.
3. Search HACS for **Wayzn**, open it and press **Download**.
4. Restart Home Assistant (**Settings → System →** the power icon **→ Restart Home Assistant**).

**Or by hand:**

1. On [github.com/aijayadams/wayzn](https://github.com/aijayadams/wayzn) press **Code → Download ZIP**, and unzip it.
2. Copy its `custom_components/wayzn` folder into the `custom_components` folder of your Home Assistant
   configuration (make `custom_components` if it isn't there). The **File editor** or **Samba share** add-on is an
   easy way to reach that folder.
3. Restart Home Assistant. To update later, copy the folder again and restart.

</details>

## Step 1: put it on your Wi-Fi

<img src="images/setup/1-phone-setup.png" width="320" align="right" alt="The door's setup page on a phone: a list of Wi-Fi networks, a box to type a network name, a password box and a Connect button">

1. On your phone, open the Wi-Fi settings and join **`wayzn-door-`…** (the door's own network, no password). It appears
   about 10 seconds after the door starts.
2. The setup page opens by itself. If it doesn't, go to `http://192.168.4.1`.
3. Pick your Wi-Fi, type its password, press **Connect**. The password goes to the door encrypted.

If the page says it can't encrypt your password, finish in your normal browser: close the window (on an iPhone the **X** or
**Cancel**), choose the red button to continue **without internet**, and open `http://192.168.4.1` in Safari or Chrome.

That's it: the door joins your Wi-Fi and its own network disappears. Your phone goes back to your normal Wi-Fi.

Typed the password wrong? The door's network comes back after about a minute. Join it again and retry.

<br clear="right">

## Step 2: claim it

Claiming gives the door a **key**: a long password only you have. Home Assistant and the door page use it, and it's
also what lets you update the firmware. A new door gives its key to the first one that asks, so do this straight
after step 1.

### With Home Assistant

1. Go to **Settings → Devices & services**. Your door shows up under **Discovered**:

   <img src="images/setup/ha-discovered.png" width="640" alt="Home Assistant's Discovered list, showing two doors, wayzn-control and wayzn-esp, each with an Add button">

2. Press **Add**, then **Submit**. Leave the token box empty: Home Assistant gets the key from the door and keeps it.

Not listed? Check the integration is installed (above), then press **Add integration**, pick **Wayzn**, choose
local mode, type the door's address and leave the token empty.

### Or with a web browser

<img src="images/setup/2-page-connect.png" width="340" align="right" alt="The door page's Connect to your door card: the address wayzn-esp.local filled in and the key box left empty">

1. Open the [door page](https://aijayadams.github.io/wayzn-afterlife/door/) on a computer or phone on your Wi-Fi.
2. Type the door's address: `wayzn-esp.local` (ESP32 Add-on) or `wayzn-control.local` (Board swap).
3. Leave **Door key** empty and press **Connect**.

<br clear="right">

<img src="images/setup/3-page-claimed.png" width="340" align="right" alt="The page says This door is yours and shows a 52-character key, with a Copy the key button">

The page claims the door and shows its key. It's saved in that browser, so next time the page connects by itself.
Press **Copy the key** if you'll also add the door to Home Assistant.

<br clear="right">

## Step 3: teach it your door (Board swap)

A new Board swap door doesn't move until it knows your door. The [door page](https://aijayadams.github.io/wayzn-afterlife/door/)
shows **Set up this door**, with two buttons. If you claimed the door with Home Assistant, connect the page with the
[door key](#finding-your-key-later).

**The motor is strong enough to hurt.** Keep hands, people and pets clear while it moves. **Stop** on the page, or the door's
button, stops it.

1. **Swing the arm up, off the panel,** until it points straight up, and press **Measure the arm**, twice. The arm slides all
   the way out and back in, in under 2 minutes.

   <img src="images/setup/arm-up.svg" width="150" alt="The arm turned up about its motor end, pointing straight up">

2. **Swing the arm back down onto the panel,** clear the doorway, and press **Learn the door**, twice. The door closes and opens a few times,
   for about 3 minutes.

   <img src="images/setup/arm-down.svg" width="150" alt="The arm level again, lying on the panel">

3. Try **Open** and **Close**. A new door opens 16 inches, or all the way if it has less; **Open width** on the door page changes that.
4. **Check that it sees a dog:** walk up to the door from inside, and **Doorway** has to say "Not clear". A new door ignores the
   half of the sensor's view that sees the door itself. If it doesn't notice you, open **What the thermal sensor sees** and
   press **Use the whole view**.
5. Turn on **Auto open**. It is off on a new door.

Moved the board to a different door, or changed something about it? On the door page, open **Maintenance** and press **Teach
the door again**, twice. Until you finish or press **Cancel**, the door doesn't move, not even for a dog.

Each button works once the door sees that the arm is in the right place. **The door doesn't watch for dogs during these steps:
you do.** If a step fails, the page says why; put it right
and press the button again. Still stuck? The [console](../firmware/control-rs/README.md#console) shows every detail.

## Done

<img src="images/setup/4-page-door.png" width="340" align="right" alt="The door page showing the door Closed, with Open, Stop and Close buttons, the Auto open switch and the doorway sensor readings">

The door is yours. Open and close it from Home Assistant or the door page, and it opens for your dog by itself.

<br clear="right">

## Optional: Apple Home, Google Home and other Matter apps (Board swap)

The Board swap also speaks Matter over Thread, so any Matter app can open and close it, alongside Home Assistant.
Each door has its own pairing code, made by the door itself.

<img src="images/setup/6-page-matter.png" width="360" align="right" alt="The door page's Matter pairing card: a QR code, an 11-digit code, Pairing open now, paired with 1 controller, and an Open for 15 minutes button">

1. **Get the code and open pairing:**
   - Door page: open **Matter pairing** and press **Open for 15 minutes**.
   - Home Assistant: the gear on your door → **Show the Matter pairing code**, tick **Open pairing for 15 minutes**,
     submit.
   - Or hold the door's button for 5 seconds.
2. In your app, add a **Matter** device and scan the QR code on the door page, or choose to **enter the code**
   (often under "more options") and type the 11 digits.

Your app may warn that the device isn't certified: it's home-built. Choose to add it anyway.

**Apple Home calls it "Matter Accessory".** It only knows the names of certified products. Rename it in Home, from the
door's settings there.

**Adding it again after removing it?** Open pairing first, as in step 1. The door can still count itself as paired,
because Apple keeps a second pairing of its own, and then the code does nothing until pairing is open.

**Pairing gets stuck, or an old app still holds the door?** Make it forget every Matter pairing. It then pairs over
Bluetooth again, like a new door, with the same code. Every Matter app loses the door and has to add it again; the
Wayzn integration in Home Assistant isn't affected.

- Door page: open **Matter pairing** and press **Forget all pairings**, twice.
- Home Assistant: the gear on your door → **Show the Matter pairing code**, tick **Forget every Matter pairing**, submit.

Remove the old "Matter Accessory" from the app as well.

**Pairing starts, then fails at the end?** The last step goes over your home network. Restart your Thread border router
(an Apple TV or HomePod, for Apple Home), wait until your app shows it connected, and try again. If it still fails, try with
your phone on another of your Wi-Fi networks, if you have one.

<br clear="right">

## Finding your key later

You need the key to add the door somewhere else, or to update its firmware.

- **Home Assistant:** in **Settings → Devices & services → Wayzn**, press the gear on your door, then **Show the door
  key**.

  <img src="images/setup/ha-gear.png" width="640" alt="The Wayzn integration's entry for the Dog Door, with a gear icon on the right">

  <img src="images/setup/ha-options.png" width="400" alt="The Dog door options dialog: Show the door key, and Change the door key">

- **Door page:** press **Door key** at the top.

**A door set up with firmware from before encryption** still accepts its old key unencrypted. Replace it once: in Home Assistant
choose **Replace the door key with a new one** in the same menu, or on the door page **Door key → Replace this key**. From
then on the door only takes encrypted requests. In Home Assistant, **Connection** on the door's page shows which it is.

## More

<details>
<summary><b>Claiming it again</b> (a lost key, a new Home Assistant, a new browser)</summary>

Once a door is claimed, it won't give out a new key unless you say so at the door:

1. **Hold the setup button for 5 seconds,** then let go.
   - **Board swap:** the door's own button. The light turns cyan at 5 seconds.
   - **ESP32 Add-on:** the **BOOT** button on the ESP32 board inside the case, with the door running. (Held while the
     door powers up, it starts the ESP32's flash loader instead: power it off and on to get out of that.) There's no
     light, so count.
2. Within **2 minutes**, claim it again from Home Assistant or the door page, as in step 2.

The old key stops working straight away, so anything still using it asks for the new one. Here is what you'll see
if you claim without pressing the button first: Home Assistant (left) and the door page (right).

<img src="images/setup/ha-claim-again.png" width="400" alt="Home Assistant: the door is already set up, so hold the door's setup button for 5 seconds, then submit within 2 minutes">
<img src="images/setup/5-page-refused.png" width="380" alt="The door page: The door didn't give out a key, with Try again and Claim buttons">

</details>

<details>
<summary><b>A new router or Wi-Fi password</b></summary>

If your Wi-Fi just goes down for a while, do nothing: the door keeps trying and rejoins by itself. (It never opens
its own network by itself after it has been on your Wi-Fi once, so nobody nearby can move it to theirs.)

To give it a different network: while it can't reach the old one, hold the setup button for 5 seconds. Its own
network comes back, and you do step 1 again.

</details>

<details>
<summary><b>Starting over (factory reset)</b></summary>

Hold the setup button for **15 seconds**, then let go (Board swap: the light turns red). The door forgets its Wi-Fi
and key and starts again from step 1. A Board swap also forgets every Matter pairing and makes a new Matter code. It keeps what it learned about your door (how far it travels, how hard the
motor normally works), so it doesn't need calibrating again. A reset is refused while the door is moving.

</details>

<details>
<summary><b>Button and light</b></summary>

| Do this | Board swap light | What happens |
|---|---|---|
| Press (under 3 s) | | Open, close or stop: see the [firmware README](../firmware/control-rs/README.md#the-button) |
| Hold 5 s, let go | Cyan while held | Claiming opens for 2 minutes, and Matter pairing for 15. If the door can't reach its Wi-Fi, its own network comes up too |
| Hold 15 s, let go | Red while held | Factory reset: Wi-Fi, key and Matter pairings forgotten |
| | Blinks yellow | On your Wi-Fi but not claimed yet |
| | Blinks blue | Waiting to be set up, or connecting to your Wi-Fi |
| | Red | No Wi-Fi for a minute (it keeps trying) |
| | Green | All is well |
| | Steady blue | All is well, but opening for dogs is off |

The light shows more than this: see [all its colours](../firmware/control-rs/README.md#the-light).

Holds between 3 and 5 seconds do nothing. The ESP32 Add-on has no setup light.

</details>

<details>
<summary><b>Updating the firmware</b></summary>

Updates over Wi-Fi keep the Wi-Fi and the key. They need the key, and are refused until the door is claimed.
[How to send one](../firmware/README.md#ready-made-firmware).

Lost the key? Claim the door again (above) to get a new one.

</details>

<details>
<summary><b>Good to know</b></summary>

- Each Board swap door makes its own random Matter code the first time it starts, and shows it only to someone with
  the key.
- The door makes its key from its hardware random number generator when it is claimed. It isn't in the firmware or
  this repository, and the door stores only a scrambled copy (a hash).
- Everything between the door and Home Assistant, the door page or your computer is encrypted, also on your own network. While a
  door is being set up or claimed nobody can listen in either, but somebody already on your network could pretend to be
  the door; that takes them being there in that minute.
- The door keeps working without Wi-Fi or a claim: it still opens for a dog by itself.
- Developers: a `secrets.ini` at the top of the repo (see `secrets.ini.example`) is still read if it's there. Its
  Wi-Fi and token are copied into the door once, so an existing door keeps working through the update.

</details>
