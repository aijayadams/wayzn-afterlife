//! The console: port 23, first line `auth <the door key>`, then the log as it happens, and a few commands.

use alloc::{format, string::String, vec, vec::Vec};
use core::sync::atomic::Ordering::Relaxed;

use door_logic::{board::Command, status::About};
use embassy_futures::select::{Either, select};
use embassy_net::{
    Stack,
    tcp::{TcpReader, TcpSocket, TcpWriter},
};
use embassy_time::{Duration, Instant, Timer, with_timeout};

use crate::{
    claim, memory, report,
    shared::{self, net, now_ms, shared},
    storage, syslog, update, web,
};

const LINE_MAX: usize = 200;

/// `None` = the connection is gone.
async fn say(to: &mut TcpWriter<'_>, text: &str) -> Option<()> {
    let mut rest = text.as_bytes();
    while !rest.is_empty() {
        // A client that stops reading loses its connection, and holds up nobody.
        let n = with_timeout(Duration::from_secs(3), to.write(rest)).await.ok()?.ok().filter(|n| *n > 0)?;
        rest = &rest[n..];
    }
    Some(())
}

async fn line(from: &mut TcpReader<'_>, kept: &mut Vec<u8>) -> Option<String> {
    loop {
        if let Some(end) = kept.iter().position(|b| *b == b'\n') {
            let line = String::from_utf8_lossy(&kept[..end]).trim().into();
            kept.drain(..=end);
            return Some(line);
        }
        if kept.len() > LINE_MAX {
            return None;
        }
        let mut part = [0; 64];
        let n = from.read(&mut part).await.ok().filter(|n| *n > 0)?;
        kept.extend_from_slice(&part[..n]);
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
fn arm(new: Option<bool>) -> String {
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
        if to != "off" && syslog::place(to).is_none() {
            return "log to <IPv4 address>[:<port>] | log off\n".into();
        } else if shared(|s| s.panel.is_some_and(|p| p.moving.is_some())) {
            return "the door is moving\n".into();
        }
        let stored = storage::save_log(to);
        return if stored { "stored: from the next restart on (reboot)\n" } else { "NOT stored\n" }.into();
    }
    let ask = match line {
        "" => return String::new(),
        "?" | "help" => {
            return "status | door open|close|stop | door clear | door auto on|off | door on|off | calibrate | relearn\n\
                    a new door: door measure (the arm off the panel), then door set up (the panel on it; both move it)\n\
                    ge (what the doorway's sensor sees) | arm | arm ref | arm ref clear (how the arm hangs with the panel on it)\n\
                    go back (to the firmware before this one) | reboot\n\
                    log to <address>[:<port>] | log off (syslog, over UDP; port 5514 if not said)\n\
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

async fn talk(from: &mut TcpReader<'_>, to: &mut TcpWriter<'_>) -> Option<()> {
    let mut kept = Vec::new();
    let first = with_timeout(Duration::from_secs(30), line(from, &mut kept)).await.ok()??;
    if !claim::right(first.strip_prefix("auth ")) {
        say(to, "auth required\n").await?;
        return to.flush().await.ok();
    }
    say(to, "ok, wayzn-control (Rust)\n").await?;
    loop {
        match select(shared::next_console(), line(from, &mut kept)).await {
            Either::First(text) => say(to, &format!("{text}\n")).await?,
            Either::Second(line) => say(to, &command(&line?).await).await?,
        }
    }
}

#[embassy_executor::task]
pub async fn console(stack: Stack<'static>) {
    let (mut rx, mut tx) = (vec![0; 512], vec![0; 2048]);
    loop {
        let mut socket = TcpSocket::new(stack, &mut rx, &mut tx);
        socket.set_keep_alive(Some(Duration::from_secs(20)));
        socket.set_timeout(Some(Duration::from_secs(60)));
        if socket.accept(23).await.is_ok() {
            let (mut from, mut to) = socket.split();
            let _ = talk(&mut from, &mut to).await;
            socket.close();
            Timer::after_millis(50).await;
        }
    }
}
