#!/usr/bin/env python3
"""Matter pairing and recovery tests for the control board's H2, through the C5's console.

    h2test.py reset             factory-reset the H2 (forgets its fabrics and Thread network), wait until it
                                advertises for pairing, print the pairing codes
    h2test.py pair              follow a pairing done from a phone or controller: log each step with its time,
                                pass on "Commissioning complete", fail on the fail-safe expiring (15 min max)
    h2test.py reboot --cmd CMD  reboot the H2, then run CMD every few seconds until the H2 logs that a command
                                arrived; report how long control was lost
    h2test.py watch [SECONDS]   print the H2's log lines
    h2test.py flash BUILD_DIR [--erase-nvs]
                                flash an ESP-IDF build to the H2 through the C5's bridge (about 2 minutes);
                                --erase-nvs also forgets its pairings and Thread network

CMD is any shell command that sends one command to the device through your controller, e.g. a Home Assistant
service call. Keep it out of this repo: it names your own hosts and tokens.

The door key comes from WAYZN_DOOR_KEY (Home Assistant shows it under Configure -> Show the door key) or, for a
developer, secrets.ini at the top of the repo (api_token); --host defaults to the C5's mDNS name. Each door makes its
own pairing code (docs/PAIRING.md).
"""
import argparse, configparser, os, re, socket, subprocess, sys, time

HERE = os.path.dirname(os.path.abspath(__file__))
SECRETS = os.path.join(HERE, '..', '..', 'secrets.ini')
TEST_QR, TEST_MANUAL = 'MT:Y.K9042C00KA0648G00', '3497-011-2332'

# Pairing milestones: (label, pattern). Logged once each, in the order they happen.
STEPS = [
    ('bluetooth connected', r'BLE GAP connection established'),
    ('pairing session (PASE) up', r'Commissioning session started|SecureSessionEstablished|PASE session established'),
    ('fail-safe armed', r'Received ArmFailSafe'),
    ('credentials installed', r'ACL entry created|AddNOC'),
    ('thread: attached', r'Role detached -> (child|router|leader)'),
    ('thread: router', r'Role child -> router'),
    ('secure session (CASE) up', r'CASE Session established'),
    ('fabric committed', r'Fabric is committed|was committed to storage'),
]
PASS = r'Commissioning complete|Commissioning completed successfully'
FAIL = r'fail safe timer expired|Commissioning failed'
TROUBLE = r'error:NoAck|Retransmission .* failure'


class Console:
    def __init__(self, host):
        self.token = os.environ.get('WAYZN_DOOR_KEY', '').strip()
        if not self.token:
            c = configparser.ConfigParser()
            c.read(SECRETS)
            if not c.has_option('secrets', 'api_token'):
                sys.exit('no door key: set WAYZN_DOOR_KEY (Home Assistant: Configure -> Show the door key)')
            self.token = c['secrets']['api_token'].strip()
        self.s = socket.create_connection((host, 23), timeout=5)
        self.buf = b''
        self.send('auth ' + self.token)

    def send(self, line):
        self.s.sendall((line + '\n').encode())

    def lines(self, seconds):
        """Yield console lines for up to `seconds`."""
        end = time.time() + seconds
        self.s.settimeout(0.5)
        while time.time() < end:
            while b'\n' in self.buf:
                ln, self.buf = self.buf.split(b'\n', 1)
                yield ln.decode(errors='replace').replace(self.token, '<token>').rstrip()
            try:
                d = self.s.recv(4096)
            except socket.timeout:
                continue
            if not d:
                return
            self.buf += d


def stamp(t0, msg):
    print(f'{time.time() - t0:7.1f} s  {msg}', flush=True)


def cmd_reset(con, args):
    con.send('h2 mon on')
    con.send('h2 send matter device factoryreset')
    t0 = time.time()
    for ln in con.lines(60):
        if 'Commissioning window opened' in ln:
            stamp(t0, 'H2 reset and advertising for pairing (open 15 minutes)')
            print(f'QR {TEST_QR}   manual code {TEST_MANUAL}')
            return 0
    print('FAIL: no "Commissioning window opened" within 60 s')
    return 1


def cmd_pair(con, args):
    con.send('h2 mon on')
    t0, seen, trouble = time.time(), set(), 0
    print('waiting for a pairing attempt (start it now)...', flush=True)
    for ln in con.lines(args.timeout):
        for label, pat in STEPS:
            if label not in seen and re.search(pat, ln):
                seen.add(label)
                stamp(t0, label)
        if re.search(TROUBLE, ln):
            trouble += 1
            if trouble <= 5:
                stamp(t0, 'trouble: ' + ln.split('| ', 1)[-1][:110])
        if re.search(PASS, ln):
            stamp(t0, f'PASS: paired ({trouble} delivery failures on the way)')
            return 0
        if re.search(FAIL, ln):
            stamp(t0, 'FAIL: ' + ln.split('| ', 1)[-1][:110])
            return 1
    print(f'FAIL: nothing conclusive in {args.timeout} s; steps seen: {sorted(seen)}')
    return 1


def cmd_reboot(con, args):
    con.send('h2 mon on')
    con.send('h2 reset')
    t0, attached, last_try, tries = time.time(), None, 0.0, 0
    for ln in con.lines(args.timeout):
        if attached is None and re.search(r'Role detached -> (child|router|leader)', ln):
            attached = time.time() - t0
            stamp(t0, 'thread: attached')
        if re.search(args.marker, ln) and tries:
            stamp(t0, f'PASS: command arrived, control back after {time.time() - t0:.1f} s ({tries} tries)')
            return 0
        if time.time() - last_try >= args.every:
            last_try = time.time()
            tries += 1
            r = subprocess.run(args.cmd, shell=True, capture_output=True, text=True)
            stamp(t0, f'try {tries}: controller command exit {r.returncode}')
    stamp(t0, f'FAIL: no command arrived in {args.timeout} s')
    return 1


def cmd_watch(con, args):
    con.send('h2 mon on')
    for ln in con.lines(args.seconds):
        print(ln, flush=True)
    return 0


def cmd_flash(con, args):
    import json
    fa = json.load(open(os.path.join(args.build, 'flasher_args.json')))
    s = fa['flash_settings']
    files = [x for off, f in sorted(fa['flash_files'].items(), key=lambda kv: int(kv[0], 16))
             for x in (off, os.path.join(args.build, f))]
    con.send('h2 bridge on')
    time.sleep(1)
    port = f'socket://{args.host}:3334'
    # Run with ESP-IDF's environment active (". $IDF_PATH/export.sh"): its Python has esptool.
    base = [sys.executable, '-m', 'esptool', '--chip', fa['extra_esptool_args']['chip'], '--port', port, '--baud', '115200',
            '--before', 'no_reset', '--after', 'no_reset']
    try:
        if args.erase_nvs:
            subprocess.run(base + ['erase_region', '0x10000', '0xC000'], check=True)
        subprocess.run(base + ['write_flash', '--flash_mode', s['flash_mode'], '--flash_freq', s['flash_freq'],
                               '--flash_size', s['flash_size']] + files, check=True)
    finally:
        con.send('h2 bridge off')  # resets the H2 into its new firmware
    for ln in con.lines(5):
        print(ln)
    return 0


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument('--host', default='wayzn-control.local')
    sub = ap.add_subparsers(dest='what', required=True)
    sub.add_parser('reset')
    p = sub.add_parser('pair')
    p.add_argument('--timeout', type=float, default=900)
    p = sub.add_parser('reboot')
    p.add_argument('--cmd', required=True, help='shell command that sends one command via the controller')
    p.add_argument('--marker', default=r'door: move to|LED set power',
                   help='regex for the H2 log line that shows the command arrived')
    p.add_argument('--every', type=float, default=5)
    p.add_argument('--timeout', type=float, default=300)
    p = sub.add_parser('flash')
    p.add_argument('build')
    p.add_argument('--erase-nvs', action='store_true')
    p = sub.add_parser('watch')
    p.add_argument('seconds', nargs='?', type=float, default=60)
    args = ap.parse_args()
    con = Console(args.host)
    try:
        return {'reset': cmd_reset, 'pair': cmd_pair, 'reboot': cmd_reboot, 'watch': cmd_watch, 'flash': cmd_flash}[args.what](con, args)
    finally:
        con.send('h2 mon off')


if __name__ == '__main__':
    sys.exit(main())
