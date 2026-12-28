//! What this board and the Thread chip (firmware/h2-door) tell each other, one line of text at a time. The chip owns no
//! door logic: it gets the door's state on every change and every 5 s, and asks for moves like anybody else.

use alloc::{format, string::String, vec::Vec};

use crate::{
    board::{Command, Dir},
    door::Fault,
    status::Status,
};

pub const ASK_PAIRING: &str = "matter esp door pairing";
const LIST_PAIRINGS: &str = "matter esp door fabrics";
pub const OPEN_PAIRING: &str = "matter esp door pairing open";
/// Forgets everybody it is paired with.
pub const RESET_PAIRING: &str = "matter esp door pairing reset";

/// The chip's own pairing code, and whether it can be paired now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pairing {
    pub qr: String,
    pub manual: String,
    pub open: bool,
    pub fabrics: i32,
}

#[derive(Debug, PartialEq)]
pub enum Said {
    /// It has just started, and knows nothing about the door.
    Hello,
    Command(Command),
    Unknown(String),
    /// `None` = it has no code yet.
    Pairing(Option<Pairing>),
}

/// Leaves the Thread network, and tells it so. While the chip is on it a phone also tries to pair over the network, and that
/// keeps Bluetooth out: the chip takes one at a time. It restarts from the second one, and keeps its code.
pub const LEAVE_THREAD: [&str; 2] = ["matter esp ot_cli srp client host remove 1", "matter esp ot_cli factoryreset"];

/// What to do next to forget every pairing.
#[derive(Debug, PartialEq)]
pub enum Next {
    Ask(String),
    /// None is left. It leaves the Thread network too, and starts again like a new one.
    StartOver,
    GiveUp,
}

/// Forgets everybody the chip is paired with, one at a time, and keeps its code. Its answers can get lost, so it is asked
/// again after a while.
#[derive(Default)]
pub struct Forget {
    first: Option<u32>,
    asked_ms: u64,
    asked: u32,
}

impl Forget {
    const AGAIN_MS: u64 = 2000;
    /// It has room for far fewer.
    const ASK_MAX: u32 = 30;

    fn ask(&mut self, now_ms: u64, line: String) -> Next {
        self.first = None;
        self.asked_ms = now_ms;
        self.asked += 1;
        if self.asked > Self::ASK_MAX { Next::GiveUp } else { Next::Ask(line) }
    }

    pub fn start(&mut self, now_ms: u64) -> Next {
        self.ask(now_ms, LIST_PAIRINGS.into())
    }

    pub fn wait(&mut self, now_ms: u64) -> Option<Next> {
        (now_ms.saturating_sub(self.asked_ms) >= Self::AGAIN_MS).then(|| self.start(now_ms))
    }

    /// Each answer lists the pairings, and ends with how many there are.
    pub fn hear(&mut self, now_ms: u64, line: &str) -> Option<Next> {
        if let Some((_, fabric)) = line.split_once("door: fabric index=") {
            let index = fabric.split_whitespace().next().and_then(|n| n.parse().ok());
            self.first = self.first.or(index);
            return None;
        }
        let (_, pairing) = line.split_once("door: pairing ")?;
        match word(pairing, "fabrics=").parse() {
            Ok(0) => Some(Next::StartOver),
            Ok(1..=u32::MAX) => {
                let index = self.first?;
                Some(self.ask(now_ms, format!("{LIST_PAIRINGS} remove {index}")))
            }
            _ => None,
        }
    }
}

impl Status {
    pub fn matter_line(&self) -> String {
        let pos = match self.p {
            Some(_) if self.engaged => self.place,
            _ => "unknown",
        };
        // A close that waits for the doorway is "stopped": the door stands open.
        let main = if self.fault.is_some() {
            "error"
        } else if self.arm_up {
            "disengaged"
        } else if self.calibrating {
            "calibrating"
        } else if self.dir.is_some() {
            "moving"
        } else {
            "stopped"
        };
        let dir = match self.dir {
            Some(Dir::Open) => "open",
            Some(Dir::Close) => "close",
            None => "-",
        };
        let fault = match self.fault {
            None => "-",
            Some(Fault::InTheWay | Fault::CouldNotOpen) => "blocked",
            Some(_) => "internal",
        };
        // What it would accept now: open, close, calibrate.
        let able = self.usable && self.engaged && self.fault.is_none();
        let mut accepts = String::new();
        if self.usable && !self.arm_up {
            accepts.push('o');
        }
        if able && self.sensor_ready && !self.calibrating {
            accepts.push('c');
        }
        if able && self.dir.is_none() {
            accepts.push('k');
        }
        if accepts.is_empty() {
            accepts.push('-');
        }
        let dog = self.occupied as u8;
        format!("matter esp door set pos={pos} main={main} dir={dir} dog={dog} acc={accepts} err={fault}")
    }
}

/// The word after `name`; `-` = nothing.
fn word<'a>(line: &'a str, name: &str) -> &'a str {
    let after = line.split_once(name).map_or("", |(_, after)| after);
    let word = after.split_whitespace().next().unwrap_or("");
    if word == "-" { "" } else { word }
}

/// `None` = its log, or its shell repeating what it was sent.
pub fn understand(line: &str) -> Option<Said> {
    if line.contains("door set ") || line.starts_with("> ") {
        return None;
    }
    if let Some((_, what)) = line.split_once("door cmd: ") {
        let is = |name: &str| what.starts_with(name);
        return Some(match () {
            () if is("open") => Said::Command(Command::Open),
            () if is("close") => Said::Command(Command::Close),
            () if is("stop") => Said::Command(Command::Stop),
            () if is("calibrate") => Said::Command(Command::Calibrate),
            () => Said::Unknown(what.into()),
        });
    }
    if line.contains("door: hello") {
        return Some(Said::Hello);
    }
    let (_, pairing) = line.split_once("door: pairing ")?;
    let qr = word(pairing, "qr=");
    Some(Said::Pairing((!qr.is_empty()).then(|| Pairing {
        qr: qr.into(),
        manual: word(pairing, "manual=").into(),
        open: word(pairing, "window=") == "open",
        fabrics: word(pairing, "fabrics=").parse().unwrap_or(-1),
    })))
}

const LINE_MAX: usize = 160;

/// Puts lines together from what the serial port brings, without the log's colours.
#[derive(Default)]
pub struct Lines {
    line: Vec<u8>,
    colour: bool,
}

impl Lines {
    pub fn add(&mut self, byte: u8) -> Option<String> {
        if self.colour {
            self.colour = byte != b'm';
            return None;
        }
        match byte {
            0x1B => self.colour = true,
            b' '..=b'~' if self.line.len() < LINE_MAX => self.line.push(byte),
            b'\n' if !self.line.is_empty() => {
                let line = core::mem::take(&mut self.line);
                return String::from_utf8(line).ok();
            }
            _ => {}
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::*;

    fn lines(text: &[u8]) -> Vec<String> {
        let mut lines = Lines::default();
        text.iter().filter_map(|b| lines.add(*b)).collect()
    }

    #[test]
    fn lines_without_colours_and_noise() {
        assert_eq!(
            lines(b"\x1b[0;32mI (12) a: b\x1b[0m\r\n\r\n\xFF\x00door cmd: open\r\n"),
            ["I (12) a: b", "door cmd: open"]
        );
        let long = [b'x'; 500];
        assert_eq!(
            lines(&[&long[..], b"\ndoor: hello\n"].concat()),
            [String::from_utf8(long[..160].into()).unwrap(), "door: hello".into()]
        );
    }

    /// A chip with these pairings. This many lines of 100 get lost, by chance. Returns what is left, and how it ended.
    fn forget(mut paired: Vec<u32>, lose: u32, mut chance: u32) -> (Vec<u32>, Next) {
        let (mut forget, mut now) = (Forget::default(), 0);
        let mut next = forget.start(now);
        loop {
            let Next::Ask(line) = next else { return (paired, next) };
            assert!(line.starts_with("matter esp door fabrics"), "{line}");
            let mut answer = vec![format!("> {line}")];
            if let Some((_, index)) = line.split_once(" remove ") {
                let index: u32 = index.parse().unwrap();
                paired.retain(|p| *p != index);
                answer.push(format!("door: fabric {index}: removed"));
            }
            answer.extend(paired.iter().map(|p| format!("door: fabric index={p} id=00AB node=00CD vendor=0x1349")));
            let end = format!("door: pairing qr=MT:EXAMPLE manual=12345678901 window=open fabrics={}", paired.len());
            // It says this once more by itself after each removal.
            answer.extend([end.clone(), end]);
            let mut then = None;
            for line in answer {
                chance = chance.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                now += 5;
                if (chance >> 16) % 100 >= lose && then.is_none() {
                    then = forget.hear(now, &line);
                }
            }
            next = match then {
                Some(next) => next,
                None => {
                    assert_eq!(forget.wait(now), None);
                    now += 2000;
                    forget.wait(now).unwrap()
                }
            };
        }
    }

    #[test]
    fn forgets_every_pairing() {
        for paired in [vec![], vec![1], vec![4, 5], vec![2, 7, 19, 200, 254]] {
            for (lose, chance) in [0, 5, 20, 40].into_iter().flat_map(|lose| (0..50).map(move |c| (lose, c))) {
                assert_eq!(
                    forget(paired.clone(), lose, chance),
                    (vec![], Next::StartOver),
                    "{paired:?}, {lose} % lost"
                );
            }
        }
        // It says nothing at all: not for ever.
        assert_eq!(forget(vec![3], 100, 0), (vec![3], Next::GiveUp));
    }

    #[test]
    fn what_the_chip_says() {
        assert_eq!(understand("door cmd: open"), Some(Said::Command(Command::Open)));
        assert_eq!(understand("door cmd: close"), Some(Said::Command(Command::Close)));
        assert_eq!(understand("door cmd: stop"), Some(Said::Command(Command::Stop)));
        assert_eq!(understand("door cmd: calibrate"), Some(Said::Command(Command::Calibrate)));
        assert_eq!(understand("door cmd: dance"), Some(Said::Unknown("dance".into())));
        assert_eq!(understand("door: hello"), Some(Said::Hello));
        // Its shell repeats the line it was sent: never a command.
        assert_eq!(understand("> matter esp door set pos=open main=stopped dir=- dog=0 acc=ock err=-"), None);
        assert_eq!(understand("I (500) chip[DL]: opening something"), None);
        assert_eq!(
            understand("door: pairing qr=MT:EXAMPLE manual=12345678901 window=open fabrics=2"),
            Some(Said::Pairing(Some(Pairing {
                qr: "MT:EXAMPLE".into(),
                manual: "12345678901".into(),
                open: true,
                fabrics: 2
            })))
        );
        assert_eq!(understand("door: pairing qr=- manual=- window=closed fabrics=0"), Some(Said::Pairing(None)));
    }
}
