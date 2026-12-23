//! Records what the doorway's sensor saw around every move and every visit, for the log, in the ESP32 Add-on's format
//! (`../brain/tools/close_frames.py`).
//!
//! The last 15 s are always there. A recording begins 10 s before the door moves, or before the doorway stops being
//! clear while it is closed, and ends once the door has been closed, still and the doorway clear for 3 s.

use alloc::{format, string::String, vec::Vec};

use crate::{
    Pixels,
    board::{Dir, PanelNow},
    doorway::State,
    since,
};

const KEPT: u32 = 150;
const BEFORE: u32 = 100;
const QUIET_MS: u32 = 3000;
const LONGEST_MS: u32 = 20 * 60 * 1000;
/// At most so many frames at once.
const AT_ONCE: usize = 4;

#[derive(Clone, Copy)]
struct Frame {
    px: [u8; 64],
    ms: u32,
    p: i16,
    phase: char,
    seen: u8,
}

/// What the door and the doorway are doing now.
#[derive(Clone, Copy)]
pub struct Now {
    pub ms: u32,
    pub panel: Option<PanelNow>,
    pub state: State,
    pub present: bool,
}

impl Now {
    /// C closed, O open, o opening, c closing.
    fn phase(&self) -> char {
        match self.panel {
            Some(PanelNow { moving: Some(Dir::Open), .. }) => 'o',
            Some(PanelNow { moving: Some(Dir::Close), .. }) => 'c',
            Some(PanelNow { p: Some(_), closed: true, .. }) => 'C',
            Some(PanelNow { p: Some(_), .. }) => 'O',
            _ => '?',
        }
    }
}

struct Recording {
    number: u32,
    from_ms: u32,
    quiet_ms: Option<u32>,
    next: u32,
    sent: u32,
    lost: u32,
}

pub struct Recorder {
    frames: Vec<Frame>,
    /// Since the start; the newest is at `(total - 1) % KEPT`.
    total: u32,
    /// Recordings are numbered <start> * 1000 + n, so two never share a number.
    starts: u32,
    n: u32,
    on: Option<Recording>,
    was_clear: bool,
}

fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for part in bytes.chunks(3) {
        let v = (0..3).fold(0, |v, i| v << 8 | *part.get(i).unwrap_or(&0) as usize);
        for i in 0..4 {
            text.push(if i <= part.len() { LETTERS[v >> (18 - 6 * i) & 63] as char } else { '=' });
        }
    }
    text
}

impl Recorder {
    /// starts: how often the board has started.
    pub fn new(starts: u32) -> Self {
        Self { frames: Vec::with_capacity(KEPT as usize), total: 0, starts, n: 0, on: None, was_clear: true }
    }

    pub fn frame(&mut self, t: &Pixels, now: &Now) {
        let p = now.panel.and_then(|p| p.p).unwrap_or(0).clamp(-32000, 32000) as i16;
        let seen = now.present as u8 | ((now.state == State::Occupied) as u8) << 1;
        // The cast stops at 0 and 255 by itself.
        let px = t.map(|c| libm::roundf((c + 16.0) * 4.0) as u8);
        let frame = Frame { px, ms: now.ms, p, phase: now.phase(), seen };
        match self.frames.get_mut((self.total % KEPT) as usize) {
            Some(old) => *old = frame,
            None => self.frames.push(frame),
        }
        self.total += 1;
    }

    /// Ten times a second. ship: takes a frame's line; false = no room now. log: what is said about it.
    pub fn poll(&mut self, now: &Now, mut ship: impl FnMut(String) -> bool, mut log: impl FnMut(String)) {
        let phase = now.phase();
        let clear = now.state == State::Clear;
        let reading = now.state != State::NotReading;
        let why = match phase {
            'o' => Some("opening"),
            'c' => Some("closing"),
            'C' if !clear && self.was_clear && reading => {
                Some(if now.present { "presence" } else { "doorway not clear" })
            }
            _ => None,
        };
        self.was_clear = clear || !reading;
        if let (Some(why), None) = (why, &self.on) {
            self.n += 1;
            let number = self.starts.wrapping_mul(1000).wrapping_add(self.n % 1000);
            let next = self.total.saturating_sub(BEFORE);
            self.on = Some(Recording { number, from_ms: now.ms, quiet_ms: None, next, sent: 0, lost: 0 });
            log(format!("capture e={number} started ({why})"));
        }
        let Some(r) = &mut self.on else { return };
        let quiet = phase == 'C' && clear && !now.present;
        r.quiet_ms = if quiet { r.quiet_ms.or(Some(now.ms)) } else { None };
        for _ in 0..AT_ONCE {
            // Fell behind: those are overwritten.
            let oldest = self.total.saturating_sub(KEPT);
            if r.next < oldest {
                r.lost += oldest - r.next;
                r.next = oldest;
            }
            if r.next >= self.total {
                break;
            }
            let f = &self.frames[(r.next % KEPT) as usize];
            let t = f.ms.wrapping_sub(r.from_ms) as i32;
            let px = base64(&f.px);
            if !ship(format!("frame e={} t={t} ph={} p={} o={} {px}", r.number, f.phase, f.p, f.seen)) {
                break;
            }
            r.next += 1;
            r.sent += 1;
        }
        let long = since(now.ms, r.from_ms) > LONGEST_MS;
        let done = long || r.quiet_ms.is_some_and(|t| since(now.ms, t) >= QUIET_MS);
        if done && r.next >= self.total {
            let limit = if long { " (20 min limit)" } else { "" };
            log(format!("capture e={} done: {} frames sent, {} lost{limit}", r.number, r.sent, r.lost));
            self.on = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Test {
        r: Recorder,
        now: Now,
        sent: Vec<String>,
        said: Vec<String>,
        room: bool,
    }

    impl Test {
        fn new() -> Self {
            let panel = Some(PanelNow { moving: None, p: Some(-3), closed: true, open_frac: Some(0.0) });
            let now = Now { ms: 0, panel, state: State::Clear, present: false };
            Self { r: Recorder::new(7), now, sent: Vec::new(), said: Vec::new(), room: true }
        }
        fn go(&mut self, ticks: u32) {
            for _ in 0..ticks {
                self.now.ms += 100;
                self.r.frame(&[20.0; 64], &self.now);
                let room = self.room;
                let (sent, said) = (&mut self.sent, &mut self.said);
                self.r.poll(
                    &self.now,
                    |l| {
                        room && {
                            sent.push(l);
                            true
                        }
                    },
                    |l| said.push(l),
                );
            }
        }
        fn moving(&mut self, dir: Option<Dir>, closed: bool) {
            let panel = self.now.panel.as_mut().unwrap();
            (panel.moving, panel.closed) = (dir, closed);
        }
    }

    #[test]
    fn letters() {
        assert_eq!(base64(b"M"), "TQ==");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(&[255, 239, 190]), "/+++");
    }

    #[test]
    fn a_visit_with_an_open() {
        let mut t = Test::new();
        t.go(200);
        assert!(t.sent.is_empty() && t.said.is_empty());
        (t.now.state, t.now.present) = (State::Occupied, true);
        t.go(5);
        assert_eq!(t.said, ["capture e=7001 started (presence)"]);
        t.moving(Some(Dir::Open), false);
        t.go(30);
        t.moving(None, false);
        (t.now.state, t.now.present) = (State::Clear, false);
        t.go(100);
        t.moving(Some(Dir::Close), false);
        t.go(30);
        t.moving(None, true);
        t.go(100);
        // 99 before it, the one it began with, 164 until closed, 31 for the 3 s.
        assert_eq!(t.said[1], "capture e=7001 done: 295 frames sent, 0 lost");
        assert_eq!(t.said.len(), 2);
        assert_eq!(t.sent.len(), 295);
        assert!(t.sent[0].starts_with("frame e=7001 t=-9900 ph=C p=-3 o=0 kJCQkJCQ"), "{}", t.sent[0]);
        assert!(t.sent[0].ends_with("kA=="));
        assert!(t.sent[99].starts_with("frame e=7001 t=0 ph=C p=-3 o=3 "));
        assert!(t.sent[104].starts_with("frame e=7001 t=500 ph=o "));
        assert!(t.sent[294].contains(" ph=C "));
    }

    #[test]
    fn no_room_loses_the_oldest() {
        let mut t = Test::new();
        t.go(200);
        t.moving(Some(Dir::Close), false);
        t.room = false;
        t.go(101);
        t.room = true;
        t.moving(None, true);
        t.go(100);
        // Catching up, four at a time, takes longer than the 3 s.
        assert_eq!(t.said[1], "capture e=7001 done: 199 frames sent, 51 lost");
        assert_eq!(t.sent.len(), 199);
    }

    #[test]
    fn a_sensor_that_stops_begins_nothing() {
        let mut t = Test::new();
        t.now.state = State::NotReading;
        t.go(50);
        t.now.state = State::Clear;
        t.go(50);
        assert!(t.said.is_empty());
    }

    #[test]
    fn it_ends_after_20_minutes() {
        let mut t = Test::new();
        t.moving(Some(Dir::Open), false);
        t.go(1);
        t.moving(None, false);
        t.go(12_001);
        assert_eq!(t.said.len(), 2);
        assert!(t.said[1].ends_with(" 0 lost (20 min limit)"));
        t.go(100);
        assert_eq!(t.said.len(), 2);
    }
}
