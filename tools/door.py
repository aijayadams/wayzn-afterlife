#!/usr/bin/env python3
"""Talk to a door encrypted: its console, updates, its log, and single requests (docs/API.md, "Encrypted").

    pip install noiseprotocol
    export WAYZN_DOOR_KEY=<the door's key>      (or put it in a file and give --key-file)

    tools/door.py wayzn-control.local                       the console; ? shows its commands
    tools/door.py wayzn-control.local run status            one console command
    tools/door.py wayzn-control.local update firmware.bin   put this firmware on the door
    tools/door.py wayzn-control.local log                   its log, as it happens
    tools/door.py wayzn-control.local log --to 127.0.0.1:514    ... passed on to a syslog server (UDP), for as long as it runs
    tools/door.py wayzn-control.local ask GET /api/status   one request
"""

import argparse
import hashlib
import json
import os
import select
import socket
import sys
import time
import urllib.error
import urllib.request

try:
    from noise.connection import NoiseConnection
except ImportError:
    sys.exit("This needs a library: pip install noiseprotocol")

PART = 1024  # of an update, in one message


class Refused(Exception):
    pass


def handshake(key, prologue):
    noise = NoiseConnection.from_name(b"Noise_NNpsk0_25519_ChaChaPoly_SHA256")
    noise.set_as_initiator()
    noise.set_prologue(prologue)
    noise.set_psks(psk=hashlib.sha256(key.encode()).digest())
    noise.start_handshake()
    return noise


class Line:
    """The one long connection."""

    def __init__(self, host, key, timeout=15):
        self.socket = socket.create_connection((host, 23), timeout)
        self.socket.settimeout(timeout)
        self.noise = handshake(key, b"wayzn door line 1")
        self.socket.sendall(b"noise " + bytes(self.noise.write_message()).hex().encode() + b"\n")
        first = b""
        while not first.endswith(b"\n"):
            got = self.socket.recv(1)
            if not got:
                raise Refused("the door closed the connection")
            first += got
        try:
            self.noise.read_message(bytes.fromhex(first.decode().strip()))
        except Exception as e:
            raise Refused("the door doesn't accept this key, or its firmware can't speak encrypted") from e
        self.kept = b""
        self.text = ""
        self.send("hello")
        self.line()  # its greeting

    def send(self, data):
        sealed = bytes(self.noise.encrypt(data.encode() if isinstance(data, str) else data))
        self.socket.sendall(len(sealed).to_bytes(2, "big") + sealed)

    def feed(self):
        """Reads what is there. False = the door has hung up."""
        got = self.socket.recv(4096)
        self.kept += got
        while len(self.kept) >= 2 and len(self.kept) >= 2 + (n := int.from_bytes(self.kept[:2], "big")):
            self.text += bytes(self.noise.decrypt(self.kept[2 : 2 + n])).decode(errors="replace")
            self.kept = self.kept[2 + n :]
        return bool(got)

    def lines(self):
        """The whole lines that have come."""
        *whole, self.text = self.text.split("\n")
        return whole

    def line(self):
        while "\n" not in self.text:
            if not self.feed():
                raise Refused("the door closed the connection")
        line, self.text = self.text.split("\n", 1)
        return line


def console(host, key):
    line = Line(host, key)
    print(f"Connected to {host}, encrypted. ? shows the commands, Ctrl-C ends.")
    while True:
        ready, _, _ = select.select([line.socket, sys.stdin], [], [])
        if line.socket in ready:
            open_ = line.feed()
            sys.stdout.write(line.text)
            sys.stdout.flush()
            line.text = ""
            if not open_:
                return print("The door closed the connection.")
        if sys.stdin in ready:
            typed = sys.stdin.readline()
            if not typed:
                return None
            if typed.split(" ")[0].strip() in ("update", "log") and typed.strip() not in ("log off",) \
                    and not typed.startswith("log to"):
                print("Use this tool's own 'update' and 'log' for that.")
            else:
                line.send(typed)


def run(host, key, command, wait=1.0):
    """What the door says in the second after a command. The log goes on meanwhile, so that may be in it too."""
    line = Line(host, key)
    line.send(command)
    end = time.time() + wait
    while (left := end - time.time()) > 0:
        if select.select([line.socket], [], [], left)[0] and not line.feed():
            break
    line.socket.close()
    return line.text


def update(host, key, image, say=print):
    if image[:1] != b"\xe9":
        raise Refused("this isn't an update: take the .bin made for this door, not the factory one or a .elf")
    line = Line(host, key, 40)  # it waits for a move to end
    line.send(f"update {len(image)} {hashlib.md5(image).hexdigest()}")

    def answer():
        while not (said := line.line()).startswith("update: "):
            pass  # the log
        if said.startswith("update: failed"):
            raise Refused(said[8:])
        return said

    answer()
    start = shown = time.time()
    for at in range(0, len(image), PART):
        try:
            line.send(image[at : at + PART])
        except OSError:
            answer()  # it says why
            raise
        if time.time() - shown > 2:
            shown = time.time()
            say(f"{at * 100 // len(image)} %")
    answer()
    say(f"Sent and checked in {time.time() - start:.0f} s. The door restarts with it now, and goes back to the firmware "
        "before it should this one not work.")


def log(host, key, to):
    out = None
    if to:
        name, _, port = to.rpartition(":")
        out = (name or to, int(port) if name else 514)
        udp = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    while True:
        line = None
        try:
            line = Line(host, key)
            line.socket.settimeout(75)  # it says something every 30 s
            line.send("log")
            while not (said := line.line()).startswith("log: "):
                pass
            if said != "log: go":
                raise Refused(said)
            print(f"reading the log of {host}, encrypted", file=sys.stderr, flush=True)
            while True:
                said = line.line()
                if out:
                    udp.sendto(said.encode(), out)
                else:
                    print(said, flush=True)
        except (OSError, Refused) as e:  # it restarts, or the network is away
            print(f"{e}; again in 5 s", file=sys.stderr, flush=True)
            if line:  # the door has room for two: one kept open here would keep the next try out
                line.socket.close()
            time.sleep(5)


def ask(host, key, method, path, body=None):
    """The code and the answer."""
    def post(where, data):
        """The code and the answer."""
        try:
            r = urllib.request.Request(f"http://{host}{where}", data.encode(), {"Content-Type": "text/plain"})
            with urllib.request.urlopen(r, timeout=10) as r:
                return r.status, r.read().decode()
        except urllib.error.HTTPError as e:
            return e.code, e.read().decode()

    text = f"{method} {path}" + (f"\n{body}" if body else "")
    for _ in range(3):
        noise = handshake(key, b"wayzn door key 1")
        code, answer = post("/noise/key", bytes(noise.write_message()).hex())
        if code == 200:
            noise.read_message(bytes.fromhex(answer[8:]))
            code, answer = post("/noise/talk", answer[:8] + bytes(noise.encrypt(text.encode())).hex())
        if code != 410:  # 410 = the door has dropped the conversation, without doing anything: start again
            break
    if code != 200:
        raise Refused(answer)
    code, _, rest = bytes(noise.decrypt(bytes.fromhex(answer))).decode().partition("\n")
    return int(code), rest


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("host")
    p.add_argument("--key-file", help="a file with the door's key in it (instead of WAYZN_DOOR_KEY)")
    what = p.add_subparsers(dest="what")
    what.add_parser("console")
    what.add_parser("run").add_argument("command", nargs="+")
    what.add_parser("update").add_argument("image")
    what.add_parser("log").add_argument("--to", help="host[:port] of a syslog server")
    a = what.add_parser("ask")
    a.add_argument("method", choices=["GET", "POST"])
    a.add_argument("path")
    a.add_argument("body", nargs="?")
    o = p.parse_args()
    key = open(o.key_file).read().strip() if o.key_file else os.environ.get("WAYZN_DOOR_KEY", "").strip()
    if not key:
        sys.exit("The door's key is missing: put it in WAYZN_DOOR_KEY, or give --key-file")
    try:
        if o.what in (None, "console"):
            console(o.host, key)
        elif o.what == "run":
            print(run(o.host, key, " ".join(o.command)), end="")
        elif o.what == "update":
            update(o.host, key, open(o.image, "rb").read())
        elif o.what == "log":
            log(o.host, key, o.to)
        else:
            code, body = ask(o.host, key, o.method, o.path, o.body)
            try:
                body = json.dumps(json.loads(body), indent=1)
            except ValueError:
                pass
            print(body)
            sys.exit(0 if code == 200 else f"the door answered {code}")
    except KeyboardInterrupt:
        pass
    except (OSError, Refused) as e:
        sys.exit(f"{o.host}: {e}")


if __name__ == "__main__":
    main()
