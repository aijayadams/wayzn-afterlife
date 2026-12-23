//! Whatever comes in from outside, nothing crashes: not from garbage, and not from a good packet with something wrong
//! in it, which gets further.

use door_logic::{
    clock, http,
    matter::{self, Lines},
    mdns::{self, Host, Service},
    settings::{Learned, Settings},
    setup::{self, Leases},
};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn bytes(&mut self, most: usize) -> Vec<u8> {
        (0..self.below(most + 1)).map(|_| self.next() as u8).collect()
    }

    /// Garbage now and then; mostly one of these with a few things wrong.
    fn packet(&mut self, good: &[Vec<u8>]) -> Vec<u8> {
        if self.below(10) == 0 {
            return self.bytes(300);
        }
        let mut p = good[self.below(good.len())].clone();
        for _ in 0..=self.below(4) {
            let at = self.below(p.len().max(1));
            match self.below(8) {
                _ if p.is_empty() => p = self.bytes(20),
                0 => p.truncate(at),
                1 => p[at] = self.next() as u8,
                2 => p[at] = [0, 1, 63, 64, 127, 128, 192, 255][self.below(8)],
                3 => p[at] ^= 1 << self.below(8),
                7 if p[at].is_ascii_digit() => p[at] = b'0' + self.below(10) as u8,
                4 => drop(p.remove(at)),
                5 => p.insert(at, self.next() as u8),
                _ => {
                    // A piece of another one, or of itself.
                    let other = &good[self.below(good.len())];
                    let from = self.below(other.len());
                    let to = (from + self.below(40)).min(other.len());
                    p.splice(at..at, other[from..to].iter().copied());
                }
            }
        }
        p
    }
}

fn try_all(seed: u64, good: &[Vec<u8>], mut each: impl FnMut(&[u8])) {
    let mut rng = Rng(seed);
    for p in good {
        each(p);
        (0..p.len()).for_each(|n| each(&p[..n]));
    }
    for _ in 0..100_000 {
        each(&rng.packet(good));
    }
}

fn texts(all: &[&str]) -> Vec<Vec<u8>> {
    all.iter().map(|t| t.as_bytes().to_vec()).collect()
}

#[test]
fn addresses_for_phones() {
    let ask = |kind, options: &[u8]| {
        let mut p = vec![0; 236];
        p[..3].copy_from_slice(&[1, 1, 6]);
        p.extend_from_slice(&[99, 130, 83, 99, 53, 1, kind]);
        p.extend_from_slice(options);
        p.push(255);
        p
    };
    let good = [ask(1, &[]), ask(3, &[50, 4, 192, 168, 4, 2, 54, 4, 192, 168, 4, 1]), ask(3, &[12, 2, b'a', b'b'])];
    let mut leases = Leases::default();
    let mut answers = 0;
    try_all(1, &good, |p| {
        if let Some(a) = leases.answer(p) {
            answers += 1;
            assert!(a.len() >= 300 && a[..3] == [2, 1, 6] && a[4..8] == p[4..8] && a[28..34] == p[28..34]);
            let address = &a[16..20];
            assert!(a[242] == 6 || address[..3] == [192, 168, 4] && (2..10).contains(&address[3]), "{address:?}");
        }
    });
    assert!(answers > 10_000, "mostly packets that get somewhere: {answers}");
}

#[test]
fn names_on_the_setup_network() {
    let good = [
        b"\x05\x06\x01\0\0\x01\0\0\0\0\0\0\x02ab\x01c\0\0\x01\0\x01".to_vec(),
        b"\x05\x06\x01\0\0\x01\0\0\0\0\0\0\x07example\x03com\0\0\x1C\0\x01".to_vec(),
    ];
    try_all(2, &good, |p| {
        if let Some(a) = setup::name_answer(p) {
            assert!(a[..2] == p[..2] && a[2] & 0x80 != 0 && a.len() <= p.len() + 16);
        }
    });
}

#[test]
fn names_at_home() {
    let service = |kind, txt| Service { kind, port: 80, txt };
    let host = Host {
        name: "door".into(),
        address: [192, 0, 2, 7],
        services: vec![service("_wayzn._tcp", vec!["claimed=1".into()]), service("_telnet._tcp", vec![])],
    };
    let ask = |name: &[u8], kind| [b"\0\0\0\0\0\x01\0\0\0\0\0\0", name, &[0, kind, 0, 1]].concat();
    let good = [
        ask(b"\x04door\x05local\0", 1),
        ask(b"\x06_wayzn\x04_tcp\x05local\0", 12),
        ask(b"\x04door\x07_telnet\x04_tcp\x05local\0", 33),
        mdns::question("door"),
        host.announce(false),
    ];
    let all = host.announce(false).len();
    try_all(3, &good, |p| {
        for plain in [false, true] {
            if let Some(a) = host.answer(p, plain) {
                assert!(p[2] & 0x80 == 0 && a.packet.len() <= all, "never an answer to an answer");
            }
        }
        mdns::taken(p, "door", [192, 0, 2, 8]);
    });
}

#[test]
fn the_time() {
    let mut good = clock::question(7).to_vec();
    (good[0], good[1], good[40]) = (0x24, 2, 0xEA);
    good[24..32].copy_from_slice(&7u64.to_be_bytes());
    try_all(4, &[good], |p| {
        if let Some(ms) = clock::answer(p, 7) {
            assert_eq!(clock::text(ms).len(), 24);
        }
    });
}

#[test]
fn forms_and_requests() {
    let forms = texts(&["ssid=My+Home&other=&psk=p%26ss%3Dw%2Brd", "ssid=a&other=Caf%C3%A9&psk="]);
    try_all(5, &forms, |p| {
        if let Some((name, password)) = setup::chosen(&String::from_utf8_lossy(p)) {
            assert!((1..=32).contains(&name.len()) && (password.is_empty() || (8..=63).contains(&password.len())));
        }
    });
    let requests = texts(&[
        "GET /api/status HTTP/1.1\r\nHost: door\r\nAuthorization: Bearer abc",
        "POST /api/settings?a=b HTTP/1.1\r\nContent-Length: 12\r\nauthorization:Bearer abc",
    ]);
    try_all(6, &requests, |p| {
        let text = String::from_utf8_lossy(p);
        if let Some((request, _)) = http::parse(&text) {
            assert!(http::wanted(&request, &text, false, true).is_err(), "not without the key");
        }
        let json: serde_json::Value = serde_json::from_str(&http::refusal(&text)).unwrap();
        assert_eq!(json["ok"], false);
    });
}

#[test]
fn settings() {
    let good = texts(&[
        "{\"auto_open\":true,\"hold_s\":15,\"open_percent\":45.2,\"presence_threshold\":1.00}",
        "{\"open_inches\":8.0,\"expected_travel_inches\":17.5,\"occupied_threshold\":0.6,\"stall_allowance\":9}",
        "{\"open_counts\":-6136,\"expected_travel\":0,\"obstruction_detection\":false}",
    ]);
    let mut changed = 0;
    try_all(7, &good, |p| {
        let Ok(s) = Settings::default().changed(&String::from_utf8_lossy(p), Some(13_424)) else { return };
        changed += 1;
        assert!((3..=600).contains(&s.hold_s) && (-13_424..=0).contains(&s.open_counts), "{s:?}");
        assert!(s.open_counts == 0 || s.open_counts <= -2013, "too narrow for a dog: {s:?}");
        assert!((0.5..=10.0).contains(&s.presence) && (0.4..=0.6).contains(&s.occupied), "{s:?}");
        assert!(s.expected_travel == 0 || (2000..=40_000).contains(&s.expected_travel), "{s:?}");
    });
    assert!(changed > 200, "{changed}");
}

#[test]
fn what_the_thread_chip_says() {
    let good = texts(&[
        "\x1b[0;32mI (12) a: b\x1b[0m\r\ndoor cmd: open\r\n",
        "door: pairing qr=MT:EXAMPLE manual=12345678901 window=open fabrics=2\r\n",
        "> matter esp door set pos=open main=stopped dir=- dog=0 acc=ock err=-\ndoor: hello\n",
    ]);
    let mut lines = Lines::default();
    try_all(8, &good, |p| {
        for line in p.iter().filter_map(|b| lines.add(*b)) {
            assert!(!line.is_empty() && line.len() <= 160 && line.bytes().all(|b| (b' '..=b'~').contains(&b)));
            matter::understand(&line);
        }
    });
}

#[test]
fn what_is_stored() {
    let good = [Learned([[[300; 32]; 2]; 2]).to_bytes().to_vec()];
    try_all(9, &good, |p| {
        if let Some(l) = Learned::from_bytes(p) {
            for x in [-1, 0, 6000, 13_424, 99_999] {
                assert!(l.normal_ma(true, x, 13_424, 800.0).is_none_or(|ma| (0.0..=200_000.0).contains(&ma)));
            }
        }
    });
}
