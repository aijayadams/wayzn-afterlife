#!/usr/bin/env python3
"""Makes vectors.h: conversations as another implementation (pip install noiseprotocol) has them, with fixed secrets."""
import hashlib
from pathlib import Path
from noise.connection import Keypair, NoiseConnection

rows = []
for i, kind in enumerate(["setup", "claim", "key", "line"]):
    keyed, sides = i >= 2, []
    for side in range(2):
        n = NoiseConnection.from_name(b"Noise_NNpsk0_25519_ChaChaPoly_SHA256" if keyed else b"Noise_NN_25519_ChaChaPoly_SHA256")
        n.set_as_responder() if side else n.set_as_initiator()
        n.set_prologue(b"wayzn door %s 1" % kind.encode())
        if keyed:
            n.set_psks(psk=hashlib.sha256(b"the key").digest())
        n.set_keypair_from_private_bytes(Keypair.EPHEMERAL, bytes(range(1 + i + side * 40, 33 + i + side * 40)))
        n.start_handshake()
        sides.append(n)
    phone, door = sides
    hello = bytes(phone.write_message())
    door.read_message(hello)
    answer = bytes(door.write_message())
    phone.read_message(answer)
    rows.append([hello, answer] + [bytes(a.encrypt(t)) for t, a in [(b"first", phone), (b"second", phone), (b"reply", door)]])
text = "// Made by vectors.py.\n#pragma once\nstatic const char *const VECTORS[4][5] = {\n"
for r in rows:
    text += "    {" + ",\n     ".join(f'"{b.hex()}"' for b in r) + "},\n"
Path(__file__).with_name("vectors.h").write_text(text + "};\n")
