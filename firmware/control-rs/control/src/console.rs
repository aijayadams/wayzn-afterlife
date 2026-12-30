//! The console: port 23. The log as it happens, and a few commands.
//!
//! Encrypted (`tools/door.py`; the protocol is in docs/API.md) it also takes updates and gives the log to be stored. In
//! plain the first line is `auth <the door key>`: only for a key that still works in plain.

use alloc::{boxed::Box, format, string::String, vec, vec::Vec};
use core::sync::atomic::Ordering::Relaxed;

use door_logic::{board::Command, status::About};
use door_noise::{SEAL, Talk};
use embassy_futures::select::{Either, select};
use embassy_net::{
    Stack,
    tcp::{TcpReader, TcpSocket, TcpWriter},
};
use embassy_time::{Duration, Instant, Timer, with_timeout};

use crate::{
    claim, memory, report,
    shared::{self, ForThread, net, now_ms, shared},
    storage, syslog, talks,
    update::{self, Incoming},
    web,
};

/// The longest line, and the longest encrypted message: an update comes in these.
const LINE_MAX: usize = 200;
const MESSAGE_MAX: usize = 2048 + SEAL;
/// What goes out in one.
const PART: usize = 1024;

struct Line<'a, 'b> {
    from: &'a mut TcpReader<'b>,
    to: &'a mut TcpWriter<'b>,
    kept: Vec<u8>,
    /// `None` = in plain.
    talk: Option<Box<Talk>>,
}

/// The next line, or the next message still encrypted. `None` = the connection is gone, or makes no sense. Can be
/// dropped and called again: what has come so far is in `kept`.
async fn hear(from: &mut TcpReader<'_>, kept: &mut Vec<u8>, encrypted: bool) -> Option<Vec<u8>> {
    loop {
        if encrypted {
            if let Some((length, rest)) = kept.split_first_chunk() {
                let length = u16::from_be_bytes(*length) as usize;
                if length > MESSAGE_MAX {
                    return None;
                }
                if rest.len() >= length {
                    let message = rest[..length].into();
                    kept.drain(..2 + length);
                    return Some(message);
                }
            }
        } else if let Some(end) = kept.iter().position(|b| *b == b'\n') {
            let line = kept[..end].into();
            kept.drain(..=end);
            return Some(line);
        } else if kept.len() > LINE_MAX {
            return None;
        }
        let mut part = [0; 512];
        let n = from.read(&mut part).await.ok().filter(|n| *n > 0)?;
        kept.extend_from_slice(&part[..n]);
    }
}

fn line(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim().into()
}

impl Line<'_, '_> {
    /// `None` = the connection is gone.
    async fn write(&mut self, mut rest: &[u8]) -> Option<()> {
        while !rest.is_empty() {
            // A client that stops reading loses its connection, and holds up nobody.
            let n = with_timeout(Duration::from_secs(3), self.to.write(rest)).await.ok()?.ok().filter(|n| *n > 0)?;
            rest = &rest[n..];
        }
        Some(())
    }

    async fn say(&mut self, text: &str) -> Option<()> {
        if self.talk.is_none() {
            return self.write(text.as_bytes()).await;
        }
        for part in text.as_bytes().chunks(PART) {
            let sealed = self.talk.as_mut()?.seal(part)?;
            let mut message = Vec::with_capacity(2 + sealed.len());
            message.extend_from_slice(&(sealed.len() as u16).to_be_bytes());
            message.extend_from_slice(&sealed);
            self.write(&message).await?;
        }
        Some(())
    }

    /// `None` = also when it wasn't encrypted by the other side.
    fn open(&mut self, message: Vec<u8>) -> Option<Vec<u8>> {
        match &mut self.talk {
            Some(talk) => talk.open(&message),
            None => Some(message),
        }
    }

    async fn next(&mut self) -> Option<Vec<u8>> {
        let message = hear(self.from, &mut self.kept, self.talk.is_some()).await?;
        self.open(message)
    }

    /// The first line says who it is. False = not somebody with the key.
    async fn begin(&mut self) -> Option<bool> {
        let first = line(&with_timeout(Duration::from_secs(30), self.next()).await.ok()??);
        let Some(hello) = first.strip_prefix("noise ") else { return Some(claim::right(first.strip_prefix("auth "))) };
        let Some((talk, answer)) = claim::secret().and_then(|key| talks::line(key, hello)) else { return Some(false) };
        self.write(format!("{answer}\n").as_bytes()).await?;
        self.talk = Some(Box::new(talk));
        // Only who has the key can write this; an old first message sent once more ends here.
        let known = with_timeout(Duration::from_secs(10), self.next()).await.ok()??;
        Some(known == b"hello")
    }

    /// What was said is on its way: `update <size> <MD5>`, and the program in the messages after that.
    async fn update(&mut self, said: &str) -> Result<(), &'static str> {
        const GONE: &str = "the connection broke";
        let (size, md5) = said.split_once(' ').ok_or("update <size> <MD5>")?;
        let mut incoming = Incoming::begin(size.parse().map_err(|_| "update <size> <MD5>")?).await?;
        self.say("update: go\n").await.ok_or(GONE)?;
        while incoming.left() > 0 {
            let part = with_timeout(Duration::from_secs(15), self.next()).await.ok().flatten().ok_or(GONE)?;
            incoming.take(&part)?;
        }
        incoming.finish(md5)?;
        shared::log("update: received encrypted, restarting".into());
        self.say("update: ok\n").await;
        let _ = with_timeout(Duration::from_secs(1), self.to.flush()).await;
        Timer::after_millis(300).await;
        report::restart()
    }

    /// The log, for whoever stores it, until the connection ends.
    async fn log(&mut self) -> Option<()> {
        let Some(mut log) = syslog::read() else { return self.say("log: somebody else reads it\n").await };
        self.say("log: go\n").await?;
        let key = claim::secret();
        loop {
            let heard = select(log.next(), hear(self.from, &mut self.kept, true)).await;
            if claim::secret() != key {
                return None;
            }
            match heard {
                Either::First(packet) => self.say(&format!("{packet}\n")).await?,
                Either::Second(message) => {
                    self.open(message?)?;
                }
            }
        }
    }
}

fn status() -> String {
    let uptime_s = Instant::now().as_secs() as u32;
    let about = About { version: web::VERSION, built: env!("BUILT"), uptime_s };
    let door = shared(|s| s.status.clone()).map(|s| s.json(about, now_ms()));
    let confirmed =
        if update::confirmed() { "confirmed" } else { "on trial: the next restart brings back the last one" };
    let crash = shared(|s| s.crash.clone());
    let crash = if crash.is_empty() { crash } else { format!("CRASHED before this start, {crash}\n") };
    format!(
        "fw {} (Rust, built {}), {confirmed}\n{crash}up {uptime_s} s, {} bytes free (at least {} so far), {} of PSRAM, {} of the stack never used, network up {}\n{}\n",
        web::VERSION,
        env!("BUILT"),
        memory::free(),
        memory::least(),
        memory::free_psram(),
        memory::stack_never_used(),
        net::UP.load(Relaxed),
        door.as_deref().unwrap_or("the door's loop hasn't said anything yet"),
    )
}

/// The doorway as the sensor sees it, C.
fn picture() -> String {
    let (frame, seen) = shared(|s| (s.frame, s.seen));
    let Some(frame) = frame else { return "ge: the sensor doesn't answer\n".into() };
    let mut text = format!("ge: {}\n", seen.map_or("", |s| s.state.text()));
    for row in frame.chunks(8) {
        for c in row {
            text += &format!(" {c:5.2}");
        }
        text.push('\n');
    }
    text
}

/// new: set the arm's normal place to how it hangs now (true), or to none.
pub fn arm(new: Option<bool>) -> String {
    let (tilt, ok, moving) =
        shared(|s| (s.arm.clone(), s.accelerometer_ok, s.panel.is_some_and(|p| p.moving.is_some())));
    let mut reference = tilt.reference;
    if let Some(set) = new {
        if moving {
            return "the door is moving\n".into();
        } else if !set && tilt.up {
            return "the arm is swung up: put it back first\n".into();
        } else if set && (!ok || tilt.g.is_none()) {
            return "the accelerometer doesn't answer\n".into();
        }
        reference = tilt.g.filter(|_| set).map(|g| g.map(|v| (v + if v < 0.0 { -0.5 } else { 0.5 }) as i32 as f32));
        if !storage::save_arm(reference) {
            return "NOT stored\n".into();
        }
        shared(|s| s.new_arm = Some(reference));
    }
    let place = match reference {
        None => "no reference: set it with the arm on the panel (arm ref)".into(),
        Some(r) if new.is_some() => format!("reference stored: {r:?} mg"),
        Some(r) => {
            let place = if tilt.up { "swung up" } else { "on the panel" };
            format!("{place}, {:.0} degrees from the reference {r:?} mg", tilt.angle)
        }
    };
    let bad = if ok { "" } else { "; ACCELEROMETER NOT ANSWERING" };
    format!("arm: {place}; now {:.0?} mg{bad}\n", tilt.g.unwrap_or_default())
}

/// For the Thread radio. What comes of it is said by its own task.
fn thread(what: &str) -> String {
    let ask = match what {
        // `mon` and `watch` are the same: tools/h2-pairing/h2test.py says `mon`.
        "mon on" | "watch on" => ForThread::Watch(true),
        "mon off" | "watch off" => ForThread::Watch(false),
        "reset" => ForThread::Restart,
        "bridge on" if net::UPDATING.load(Relaxed) => return "an update is coming in\n".into(),
        "bridge on" => ForThread::Bridge(true),
        "forget" => ForThread::Forget,
        "bridge off" => ForThread::Bridge(false),
        _ => match what.strip_prefix("send ") {
            Some(line) => ForThread::Line(line.into()),
            None => return "h2 watch on|off | h2 send <line> | h2 reset | h2 forget | h2 bridge on|off\n".into(),
        },
    };
    let taken = shared::FOR_THREAD.try_send(ask).is_ok();
    if taken { String::new() } else { "the radio's task is busy\n".into() }
}

async fn command(line: &str) -> String {
    if let Some(ms) = line.strip_prefix("setup hold ") {
        return match ms.parse() {
            Ok(ms) => {
                shared::HOLD_MS.store(ms, Relaxed);
                String::new()
            }
            Err(_) => "setup hold <ms>\n".into(),
        };
    }
    if let Some(to) = line.strip_prefix("log ") {
        let to = to.strip_prefix("to ").unwrap_or(to);
        if to != "off" && claim::only_encrypted() {
            return "this door doesn't send its log in plain: read it with tools/door.py\n".into();
        } else if to != "off" && syslog::place(to).is_none() {
            return "log to <IPv4 address>[:<port>] | log off\n".into();
        } else if shared(|s| s.panel.is_some_and(|p| p.moving.is_some())) {
            return "the door is moving\n".into();
        }
        let stored = storage::save_log(to);
        return if stored { "stored: from the next restart on (reboot)\n" } else { "NOT stored\n" }.into();
    }
    if let Some(what) = line.strip_prefix("h2 ") {
        return thread(what);
    }
    let ask = match line {
        "" => return String::new(),
        "?" | "help" => {
            return "status | door open|close|stop | door clear | door auto on|off | door on|off | calibrate | relearn\n\
                    a new door: door measure (the arm off the panel), then door set up (the panel on it; both move it)\n\
                    ge (what the doorway's sensor sees) | arm | arm ref | arm ref clear (how the arm hangs with the panel on it)\n\
                    go back (to the firmware before this one) | reboot\n\
                    log to <address>[:<port>] | log off (syslog, over UDP; port 5514 if not said)\n\
                    h2 watch on|off | h2 send <line> | h2 reset | h2 forget | h2 bridge on|off (the Thread radio: its log, its shell, its pairings, to flash it)\n\
                    wifi drop (for 40 s) | setup hold <ms> (as the button: 5000 claim, 15000 factory reset) | web (the last connections)\n"
                .into();
        }
        "status" => return status(),
        "web" => return web::last(),
        "wifi drop" => {
            net::STAY_OFF_S.store(40, Relaxed);
            return String::new();
        }
        "go back" => return format!("not going back: {}\n", update::go_back().await),
        "reboot" => {
            // Never in the middle of a move.
            if shared(|s| s.panel.is_some_and(|p| p.moving.is_some())) {
                return "the door is moving\n".into();
            }
            // For a test of what is kept of a crash.
            assert!(option_env!("CRASH").is_none(), "asked to");
            report::restart()
        }
        "memory test" => {
            let (right, wrong) = memory::test_psram().await;
            return format!("PSRAM: {right} bytes right, {wrong} wrong\n");
        }
        "ge" => return picture(),
        "arm" => return arm(None),
        "arm ref" => return arm(Some(true)),
        "arm ref clear" => return arm(Some(false)),
        "door on" => Command::On(true),
        "door off" => Command::On(false),
        "door measure" => Command::Measure,
        "door set up" => Command::SetUp,
        "door open" => Command::Open,
        "door close" => Command::Close,
        "door stop" => Command::Stop,
        "door clear" => Command::ClearFault,
        "door auto on" => Command::Auto(true),
        "door auto off" => Command::Auto(false),
        "calibrate" => Command::Calibrate,
        "relearn" => Command::Relearn,
        _ => return format!("unknown: {line} (? for commands)\n"),
    };
    // The log says what became of it.
    match shared::ask(shared::CONSOLE_ASKER, ask).await {
        Some(_) => String::new(),
        None => "the door's loop doesn't answer\n".into(),
    }
}

async fn talk(line: &mut Line<'_, '_>, n: usize) -> Option<()> {
    if !line.begin().await? {
        line.say("auth required\n").await?;
        return line.to.flush().await.ok();
    }
    line.say("ok, wayzn-control (Rust)\n").await?;
    let key = claim::secret();
    loop {
        let heard = select(shared::next_console(n), hear(line.from, &mut line.kept, line.talk.is_some())).await;
        if claim::secret() != key {
            return line.say("the door has a new key\n").await;
        }
        match heard {
            Either::First(text) => line.say(&format!("{text}\n")).await?,
            Either::Second(message) => {
                let said = self::line(&line.open(message?)?);
                if line.talk.is_none() {
                    line.say(&command(&said).await).await?;
                } else if let Some(update) = said.strip_prefix("update ") {
                    if let Err(why) = line.update(update).await {
                        shared::log(format!("update: {why}"));
                        line.say(&format!("update: failed: {why}\n")).await?;
                        return line.to.flush().await.ok();
                    }
                } else if said == "log" {
                    line.log().await?;
                } else {
                    line.say(&command(&said).await).await?;
                }
            }
        }
    }
}

#[embassy_executor::task(pool_size = shared::CONSOLES)]
pub async fn console(stack: Stack<'static>, n: usize) {
    let (mut rx, mut tx) = (vec![0; 4 * 1460], vec![0; 2048]);
    loop {
        let mut socket = TcpSocket::new(stack, &mut rx, &mut tx);
        socket.set_keep_alive(Some(Duration::from_secs(20)));
        socket.set_timeout(Some(Duration::from_secs(60)));
        if socket.accept(23).await.is_ok() {
            let (mut from, mut to) = socket.split();
            let mut line = Line { from: &mut from, to: &mut to, kept: Vec::new(), talk: None };
            let _ = talk(&mut line, n).await;
            socket.close();
            Timer::after_millis(50).await;
        }
    }
}
