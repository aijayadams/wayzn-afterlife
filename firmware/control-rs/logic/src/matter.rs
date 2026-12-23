//! What this board and the Thread chip (firmware/h2-door) tell each other, one line of text at a time. The chip owns no
//! door logic: it gets the door's state on every change and every 5 s, and asks for moves like anybody else.

use alloc::{format, string::String, vec::Vec};

use crate::{
    board::{Command, Dir},
    door::Fault,
    status::Status,
};

pub const ASK_PAIRING: &str = "matter esp door pairing";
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
