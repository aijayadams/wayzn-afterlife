//! Being found on the network (mDNS, RFC 6762 and 6763): the door's name, and its services for Home Assistant.
//! Reading questions and writing answers only; the sockets are the firmware's.

use alloc::{format, string::String, vec::Vec};

const A: u16 = 1;
const PTR: u16 = 12;
const TXT: u16 = 16;
const SRV: u16 = 33;
const ANY: u16 = 255;
/// Class IN; in an answer the top bit says "forget what you knew", in a question "answer me directly".
const IN: u16 = 1;
const TOP: u16 = 0x8000;
const TTL_S: u32 = 120;

pub struct Service {
    pub kind: &'static str,
    pub port: u16,
    pub txt: Vec<String>,
}

pub struct Host {
    /// Without `.local`; also the name of each service.
    pub name: String,
    pub address: [u8; 4],
    pub services: Vec<Service>,
}

/// A name as text, lower case, and where the packet goes on after it.
fn read_name(packet: &[u8], mut at: usize) -> Option<(String, usize)> {
    let mut name = String::new();
    let mut end = None;
    // Every jump goes back in the packet, so this ends; the limit is for packets that lie.
    for _ in 0..64 {
        let n = *packet.get(at)? as usize;
        match n {
            0 => return Some((name, end.unwrap_or(at + 1))),
            1..=63 => {
                if !name.is_empty() {
                    name.push('.');
                }
                // No name is longer; pointers could make it say the same over and over.
                if name.len() + n > 255 {
                    return None;
                }
                for b in packet.get(at + 1..at + 1 + n)? {
                    name.push(b.to_ascii_lowercase() as char);
                }
                at += 1 + n;
            }
            0xC0.. => {
                end.get_or_insert(at + 2);
                at = (n & 0x3F) << 8 | *packet.get(at + 1)? as usize;
            }
            _ => return None,
        }
    }
    None
}

fn u16_at(packet: &[u8], at: usize) -> Option<u16> {
    packet.get(at..at + 2)?.try_into().ok().map(u16::from_be_bytes)
}

fn put_name(to: &mut Vec<u8>, name: &str) {
    for part in name.split('.') {
        let part = &part.as_bytes()[..part.len().min(63)];
        to.push(part.len() as u8);
        to.extend_from_slice(part);
    }
    to.push(0);
}

fn put_record(to: &mut Vec<u8>, name: &str, kind: u16, ttl: u32, data: &[u8]) {
    put_name(to, name);
    to.extend_from_slice(&kind.to_be_bytes());
    // Many may share a kind of service; the rest is this door's alone.
    let class = if kind == PTR { IN } else { IN | TOP };
    to.extend_from_slice(&class.to_be_bytes());
    to.extend_from_slice(&ttl.to_be_bytes());
    to.extend_from_slice(&(data.len() as u16).to_be_bytes());
    to.extend_from_slice(data);
}

fn header(id: u16, answer: bool, questions: u16, answers: u16) -> Vec<u8> {
    let flags = if answer { 0x8400 } else { 0u16 };
    [id, flags, questions, answers, 0, 0].iter().flat_map(|v| v.to_be_bytes()).collect()
}

/// Asks who has this name.
pub fn question(name: &str) -> Vec<u8> {
    let mut to = header(0, false, 1, 0);
    put_name(&mut to, &format!("{name}.local"));
    to.extend_from_slice(&A.to_be_bytes());
    to.extend_from_slice(&IN.to_be_bytes());
    to
}

/// Whether the packet says that this name has another address than `mine`.
pub fn taken(packet: &[u8], name: &str, mine: [u8; 4]) -> bool {
    let look = || {
        if u16_at(packet, 2)? & 0x8000 == 0 {
            return None;
        }
        let mut at = 12;
        for _ in 0..u16_at(packet, 4)? {
            at = read_name(packet, at)?.1 + 4;
        }
        let records = u16_at(packet, 6)? as u32 + u16_at(packet, 8)? as u32 + u16_at(packet, 10)? as u32;
        for _ in 0..records {
            let (owner, next) = read_name(packet, at)?;
            let (kind, len) = (u16_at(packet, next)?, u16_at(packet, next + 8)? as usize);
            let data = packet.get(next + 10..next + 10 + len)?;
            if kind == A && owner.eq_ignore_ascii_case(&format!("{name}.local")) && data != mine {
                return Some(());
            }
            at = next + 10 + len;
        }
        None
    };
    look().is_some()
}

pub struct Answer {
    pub packet: Vec<u8>,
    /// To the one who asked, not to everybody.
    pub direct: bool,
}

impl Host {
    /// Everything there is to say, for everybody. ttl 0 = goodbye.
    pub fn announce(&self, goodbye: bool) -> Vec<u8> {
        self.records(0, if goodbye { 0 } else { TTL_S }, |_, _| true).unwrap_or_default()
    }

    /// The answer to a packet, if it asks for anything here. `plain`: it came from an ordinary DNS client, not from
    /// port 5353, which wants its own number back.
    pub fn answer(&self, packet: &[u8], plain: bool) -> Option<Answer> {
        if u16_at(packet, 2)? & 0x8000 != 0 {
            return None;
        }
        let mut asked = Vec::new();
        let mut direct = plain;
        let mut at = 12;
        for _ in 0..u16_at(packet, 4)?.min(32) {
            let (name, next) = read_name(packet, at)?;
            direct |= u16_at(packet, next + 2)? & TOP != 0;
            asked.push((name, u16_at(packet, next)?));
            at = next + 4;
        }
        let id = if plain { u16_at(packet, 0)? } else { 0 };
        let wanted = |name: &str, kind: u16| {
            asked.iter().any(|(n, k)| n.eq_ignore_ascii_case(name) && (*k == kind || *k == ANY))
        };
        let packet = self.records(id, TTL_S, wanted)?;
        Some(Answer { packet, direct })
    }

    /// `None` = nothing of it is wanted. A service that is wanted comes complete, with the address.
    fn records(&self, id: u16, ttl: u32, wanted: impl Fn(&str, u16) -> bool) -> Option<Vec<u8>> {
        let host = format!("{}.local", self.name);
        let (mut to, mut n) = (Vec::new(), 0);
        for s in &self.services {
            let kind = format!("{}.local", s.kind);
            let full = format!("{}.{kind}", self.name);
            let mut data = Vec::new();
            if wanted("_services._dns-sd._udp.local", PTR) {
                put_name(&mut data, &kind);
                put_record(&mut to, "_services._dns-sd._udp.local", PTR, ttl, &data);
                n += 1;
            }
            if !(wanted(&kind, PTR) || wanted(&full, SRV) || wanted(&full, TXT)) {
                continue;
            }
            data.clear();
            put_name(&mut data, &full);
            put_record(&mut to, &kind, PTR, ttl, &data);
            data = [0, 0, 0, 0].into();
            data.extend_from_slice(&s.port.to_be_bytes());
            put_name(&mut data, &host);
            put_record(&mut to, &full, SRV, ttl, &data);
            data.clear();
            for t in &s.txt {
                data.push(t.len() as u8);
                data.extend_from_slice(t.as_bytes());
            }
            if data.is_empty() {
                data.push(0);
            }
            put_record(&mut to, &full, TXT, ttl, &data);
            n += 3;
        }
        if n > 0 || wanted(&host, A) {
            put_record(&mut to, &host, A, ttl, &self.address);
            n += 1;
        }
        (n > 0).then(|| [header(id, true, 0, n), to].concat())
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::*;

    fn host() -> Host {
        let s = |kind, port, txt| Service { kind, port, txt };
        Host {
            name: "wayzn-control".into(),
            address: [192, 0, 2, 7],
            services: vec![
                s("_wayzn._tcp", 80, vec!["model=boardswap".into(), "claimed=1".into()]),
                s("_telnet._tcp", 23, vec![]),
            ],
        }
    }

    fn ask(name: &str, kind: u16, class: u16) -> Vec<u8> {
        let mut q = header(77, false, 1, 0);
        put_name(&mut q, name);
        q.extend_from_slice(&kind.to_be_bytes());
        q.extend_from_slice(&class.to_be_bytes());
        q
    }

    #[test]
    fn answers_only_what_is_asked() {
        let h = host();
        let n = |name: &str, kind| h.answer(&ask(name, kind, IN), false).map(|a| u16_at(&a.packet, 6).unwrap());
        assert_eq!(n("WAYZN-control.local", A), Some(1));
        assert_eq!(n("_wayzn._tcp.local", PTR), Some(4));
        assert_eq!(n("wayzn-control._telnet._tcp.local", SRV), Some(4));
        assert_eq!(n("_services._dns-sd._udp.local", PTR), Some(3));
        assert_eq!(n("another.local", A), None);
        assert_eq!(n("_hap._tcp.local", PTR), None);
        assert!(h.answer(&h.announce(false), false).is_none(), "answers aren't questions");
    }

    #[test]
    fn who_gets_the_answer() {
        let h = host();
        let a = |class, plain| h.answer(&ask("wayzn-control.local", A, class), plain).unwrap();
        assert!(!a(IN, false).direct && a(IN | TOP, false).direct && a(IN, true).direct);
        assert_eq!((u16_at(&a(IN, false).packet, 0), u16_at(&a(IN, true).packet, 0)), (Some(0), Some(77)));
    }

    /// One record of an answer: its name, kind, class, how long it is true, and what it says.
    type Record = (String, u16, u16, u32, Vec<u8>);

    fn records(packet: &[u8]) -> Vec<Record> {
        assert_eq!(u16_at(packet, 2), Some(0x8400));
        assert_eq!((u16_at(packet, 4), u16_at(packet, 8), u16_at(packet, 10)), (Some(0), Some(0), Some(0)));
        let (mut at, mut all) = (12, Vec::new());
        for _ in 0..u16_at(packet, 6).unwrap() {
            let (name, next) = read_name(packet, at).unwrap();
            let len = u16_at(packet, next + 8).unwrap() as usize;
            let ttl = u32::from_be_bytes(packet[next + 4..next + 8].try_into().unwrap());
            let (kind, class) = (u16_at(packet, next).unwrap(), u16_at(packet, next + 2).unwrap());
            at = next + 10 + len;
            all.push((name, kind, class, ttl, packet[next + 10..at].into()));
        }
        assert_eq!(at, packet.len(), "nothing after the last");
        all
    }

    #[test]
    fn what_it_says() {
        let all = records(&host().announce(false));
        let of = |name: &str, kind| {
            let mut found = all.iter().filter(|r| r.0 == name && r.1 == kind);
            let r = found.next().unwrap();
            assert!(found.next().is_none() || name.starts_with("_services"));
            // Many doors may offer the same kind of service; the rest is only this one's.
            assert_eq!((r.2, r.3), (if kind == PTR { 1 } else { 0x8001 }, 120));
            r.4.clone()
        };
        assert_eq!(all.len(), 9);
        assert_eq!(of("wayzn-control.local", A), [192, 0, 2, 7]);
        assert_eq!(of("wayzn-control._wayzn._tcp.local", TXT), b"\x0Fmodel=boardswap\x09claimed=1");
        assert_eq!(of("wayzn-control._telnet._tcp.local", TXT), [0], "never quite empty");
        let srv = of("wayzn-control._telnet._tcp.local", SRV);
        assert_eq!(
            (&srv[..6], read_name(&srv, 6).unwrap().0.as_str()),
            (&[0, 0, 0, 0, 0, 23][..], "wayzn-control.local")
        );
        assert_eq!(read_name(&of("_wayzn._tcp.local", PTR), 0).unwrap().0, "wayzn-control._wayzn._tcp.local");
        assert!(records(&host().announce(true)).iter().all(|r| r.3 == 0), "a goodbye");
    }

    #[test]
    fn several_questions_at_once() {
        let mut q = ask("another.local", A, IN);
        q.extend_from_slice(&ask("wayzn-control.local", ANY, IN | TOP)[12..]);
        q[5] = 2;
        let a = host().answer(&q, false).unwrap();
        assert!(a.direct && records(&a.packet).len() == 1);
        q[5] = 3;
        assert!(host().answer(&q, false).is_none(), "one is missing");
    }

    #[test]
    fn a_name_too_long() {
        let mut to = Vec::new();
        put_name(&mut to, &"x".repeat(200));
        assert_eq!((to[0], to.len()), (63, 65));
        // 63 letters, and then the same again.
        let mut q = header(0, false, 1, 0);
        q.push(63);
        q.resize(12 + 64, b'x');
        q.extend_from_slice(&[0xC0, 12, 0, 1, 0, 1]);
        assert!(read_name(&q, 12).is_none());
    }

    /// Theirs may come after others, and among the extras at the end.
    #[test]
    fn taken_among_others() {
        let mut p = header(0, true, 1, 0);
        put_name(&mut p, "a.local");
        p.extend_from_slice(&[0, 1, 0, 1]);
        put_record(&mut p, "b.local", A, 9, &[1, 1, 1, 1]);
        put_record(&mut p, "door.local", TXT, 9, &[0]);
        put_record(&mut p, "Door.local", A, 9, &[2, 2, 2, 2]);
        (p[7], p[9], p[11]) = (1, 1, 1);
        assert!(taken(&p, "door", [3, 3, 3, 3]) && !taken(&p, "door", [2, 2, 2, 2]));
        p[11] = 0;
        assert!(!taken(&p, "door", [3, 3, 3, 3]), "it says there are only two");
    }

    #[test]
    fn a_name_that_is_taken() {
        let theirs = host().announce(false);
        assert!(taken(&theirs, "wayzn-control", [192, 0, 2, 8]));
        assert!(!taken(&theirs, "wayzn-control", [192, 0, 2, 7]), "that is this door");
        assert!(!taken(&theirs, "wayzn-control-2", [192, 0, 2, 8]));
        assert!(!taken(&question("wayzn-control"), "wayzn-control", [192, 0, 2, 8]));
    }

    #[test]
    fn broken_packets() {
        let h = host();
        let good = ask("_wayzn._tcp.local", PTR, IN);
        for n in 0..good.len() {
            assert!(h.answer(&good[..n], false).is_none());
        }
        let all = h.announce(false);
        for n in 0..all.len() {
            let _ = taken(&all[..n], "x", [0; 4]);
        }
        // A name that points at itself.
        let mut looped = header(0, false, 1, 0);
        looped.extend_from_slice(&[0xC0, 12, 0, 1, 0, 1]);
        assert!(h.answer(&looped, false).is_none());
    }
}
