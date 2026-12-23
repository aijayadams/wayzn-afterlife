# Encryption

Everything that goes between a door and your phone, your browser, your computer or Home Assistant over Wi-Fi is encrypted with
[Noise](https://noiseprotocol.org), the family of handshakes that WireGuard and WhatsApp use too. This page explains where the
door's key comes from, what it is used for, and what this does and doesn't protect. The exact messages are in the
[API](API.md#encrypted).

There are no certificates, no accounts and no cloud. Each door has **one key**, 52 letters and digits, that it makes itself.
Whoever has the key can use the door.

## From a new door to a private line

```mermaid
flowchart LR
    A(["New door<br/>no Wi-Fi, no key"])
    B["<b>1. Set up</b><br/>your phone gives it<br/>the Wi-Fi password"]
    C["<b>2. Claim</b><br/>the door makes a key<br/>and gives it to you"]
    D["<b>3. Use</b><br/>both sides prove<br/>they have the key"]
    E(["Open, close, settings,<br/>console, log, updates"])
    A --> B --> C --> D --> E
    D -. "replace the key<br/>whenever you like" .-> D

    classDef end1 fill:#ccfbf1,stroke:#0f766e,color:#134e4a
    classDef nokey fill:#fef3c7,stroke:#b45309,color:#78350f
    classDef key fill:#e0e7ff,stroke:#4f46e5,color:#312e81
    class A,E end1
    class B,C nokey
    class D key
```

All three steps are encrypted. The difference is what each side knows about the other:

| | Noise handshake | Somebody listening | Somebody in between, pretending to be the door |
|---|---|---|---|
| **1. Set up** and **2. Claim** (yellow): there is no key yet | `NN` | Learns nothing | Isn't noticed. They have to be there in that very minute |
| **3. Use** (blue): both have the key | `NNpsk0` | Learns nothing | Can't: without the key the handshake fails |

## A handshake

Both sides make a new pair of numbers for every conversation, a private one and a public one, and send each other only the
public ones. Each mixes its own private number with the other's public one (X25519) and gets the same secret, which was never
sent. With `NNpsk0` the door's key is mixed in as well.

```mermaid
sequenceDiagram
    autonumber
    participant H as Home Assistant,<br/>a browser or door.py
    participant D as The door
    Note over H,D: Both already have: P = SHA-256 of the door's key
    H->>H: make private a, public A
    H->>D: A, sealed with P
    alt sealed with another key
        D-->>H: 401, nothing else
    else the right key
        D->>D: make private b, public B
        D->>H: B, sealed with P and the shared secret of a and b
        Note over H,D: Both work out the same two keys from P, A, B and the shared secret:<br/>one for each direction. a and b are thrown away.
        H->>D: request no. 0, encrypted (ChaCha20-Poly1305)
        D->>H: answer no. 0, encrypted
        H->>D: request no. 1 ...
    end
```

- **The door's key itself is never sent.** Each side shows that it has it by sealing something that only opens with the same key.
- **Every message is numbered.** One that was changed, repeated, left out or put in another order doesn't open, so nobody can
  record "open" and send it again later.
- **Old recordings stay closed.** The private numbers exist only during the conversation. Somebody who recorded your network
  and gets hold of the door's key later still can't read what they recorded.
- **Each purpose has its own label** (Noise's prologue: `wayzn door setup 1`, `claim`, `key`, `line`), which both sides mix in.
  A message made for one can't be used for another.

## Where the key comes from

### Setting up the Wi-Fi

```mermaid
sequenceDiagram
    participant P as Your phone
    participant D as New door<br/>(its own Wi-Fi network)
    P->>D: join the door's network, open the setup page
    D->>P: the page, with the encryption in it (WebAssembly)
    P->>D: public A
    D->>P: public B
    Note over P,D: NN: one secret, no key yet
    P->>D: your Wi-Fi's name and password, encrypted
    D->>D: join your Wi-Fi, close its own network
```

The door's own network is open, so without this anybody nearby could read your Wi-Fi password. Some phones' sign-in windows
can't run the encryption. The page then says so and doesn't send the password: finish in the normal browser
([how](PAIRING.md)).

### Claiming the door

```mermaid
flowchart TD
    Q["Home Assistant or the door page<br/>asks for a key, encrypted (NN)"] --> U{"Does the door<br/>have a key?"}
    U -- "no: new, or factory reset" --> M["The door makes 32 random bytes<br/>with its hardware generator"]
    U -- yes --> B{"Setup button held 5 s<br/>in the last 2 minutes?"}
    B -- yes --> M
    B -- no --> R["403: already claimed"]
    M --> S["It keeps only a hash of it"]
    S --> G["It tells you the key, once, encrypted"]
    G --> O["From now on this key opens<br/>everything, and any older one nothing"]

    classDef q fill:#fef3c7,stroke:#b45309,color:#78350f
    classDef ok fill:#ccfbf1,stroke:#0f766e,color:#134e4a
    classDef no fill:#fee2e2,stroke:#b91c1c,color:#7f1d1d
    classDef step fill:#e0e7ff,stroke:#4f46e5,color:#312e81
    class U,B q
    class O ok
    class R no
    class Q,M,S,G step
```

The key is 256 random bits, written as 52 characters, so it can't be guessed.

### Replacing the key

Home Assistant and the door page can ask for a new key with the present one. The door doesn't switch until the new key has
arrived and been used, so a network that drops out halfway can't lock you out.

```mermaid
stateDiagram-v2
    direction LR
    state "Old key works" as Old
    state "Old key works,<br/>new key waits" as Both
    state "Only the new key works" as New
    [*] --> Old
    Old --> Both: asked for a new key
    Both --> New: first use of the new key
    Both --> Old: 2 minutes without it
    New --> [*]: every open conversation ends
```

The door stores a key only while it is standing still, so during a move the switch waits until the door has stopped.

## What goes over it

```mermaid
flowchart LR
    HA["Home Assistant"]
    PG["Door page<br/>in a browser"]
    PY["tools/door.py"]
    PH["Phone, setting it up"]
    subgraph door ["The door"]
        T["/noise/key<br/>/noise/talk"] --> API["Open, close, status,<br/>settings, new key,<br/>Matter pairing code"]
        L["port 23,<br/>one long line"] --> CON["Console, log,<br/>firmware updates"]
        C["/noise/claim"] --> CL["The key, once"]
        S["/setup/hello<br/>/setup/join"] --> W["Wi-Fi name<br/>and password"]
    end
    HA == key ==> T
    PG == key ==> T
    PY == key ==> T
    PY == key ==> L
    HA -. claim .-> C
    PG -. claim .-> C
    PH -. set up .-> S

    classDef who fill:#ccfbf1,stroke:#0f766e,color:#134e4a
    classDef key fill:#e0e7ff,stroke:#4f46e5,color:#312e81
    classDef nokey fill:#fef3c7,stroke:#b45309,color:#78350f
    class HA,PG,PY,PH who
    class T,API,L,CON key
    class C,CL,S,W nokey
```

The requests are the body of ordinary web requests, because a web page can't open any other connection to a door. The console,
the log and updates share one long connection instead. The door remembers its last 10 conversations; a client whose conversation
is gone (the door restarted, say) just shakes hands again.

Matter doesn't use any of this: it brings its own encryption, over Thread.

## Doors from before encryption

Firmware up to 2026.12.23 sent the key unencrypted. After an update such a door does both, so nothing stops working, until its
key is replaced:

```mermaid
flowchart LR
    A["Firmware up to 2026.12.23<br/><b>nothing encrypted</b>"] -- "update" --> B["Old key<br/><b>encrypted for those who can,</b><br/>also accepted unencrypted"]
    B -- "replace the key,<br/>or claim it again" --> C["New key<br/><b>only encrypted</b>"]
    N(["New door"]) -- claim --> C

    classDef no fill:#fee2e2,stroke:#b91c1c,color:#7f1d1d
    classDef half fill:#fef3c7,stroke:#b45309,color:#78350f
    classDef ok fill:#ccfbf1,stroke:#0f766e,color:#134e4a
    class A no
    class B half
    class C,N ok
```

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
| Rust firmware, and the module for browsers | [`firmware/control-rs/noise`](../firmware/control-rs/noise), with [`snow`](https://github.com/mcginty/snow); [`setup-page`](../firmware/control-rs/setup-page) makes the WebAssembly from it |
| C++ firmware, both doors | [`firmware/noise`](../firmware/noise): the two handshakes on top of libsodium, with its own X25519, which is faster on these chips |
| Home Assistant and `tools/door.py` | [`noiseprotocol`](https://pypi.org/project/noiseprotocol/) for Python |

The tests check that the versions understand each other, that changed, repeated and mixed-up messages are refused, and the C++ X25519
against libsodium and the published test values.
