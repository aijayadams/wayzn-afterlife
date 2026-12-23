//! Every event also goes to syslog (RFC 5424): encrypted, to whoever asks for it on the console's connection
//! (`tools/door.py HOST log`), or in plain over UDP if the console was told where (`log to`), or a build with `SYSLOG_HOST`
//! (an IPv4 address) and `SYSLOG_PORT` set. Not in plain from a door that only takes its key encrypted.
//! Until the clock is set, the receiver's time counts.

use alloc::{format, string::String};
use core::{
    net::SocketAddrV4,
    sync::atomic::{AtomicBool, Ordering::Relaxed},
};

use embassy_futures::select::{Either, select};
use embassy_net::{
    IpEndpoint, Stack,
    udp::{PacketMetadata, UdpSocket},
};
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, channel::Channel};
use embassy_time::{Duration, Instant, Timer, with_timeout};

use crate::{
    claim, clock,
    shared::{address, shared},
    storage,
};

const HOST: Option<&str> = option_env!("SYSLOG_HOST");
const PORT: Option<&str> = option_env!("SYSLOG_PORT");
/// The log's sign of life, which an alert watches for.
const BEAT_S: u64 = 30;

static LINES: Channel<CriticalSectionRawMutex, String, 48> = Channel::new();

/// Indented lines are details: not sent. With nobody reading, the newest are kept.
pub fn send(line: &str) {
    if line.starts_with(' ') {
        return;
    }
    if LINES.is_full() {
        let _ = LINES.try_receive();
    }
    let _ = LINES.try_send(packet(line));
}

/// Over UDP.
static ON: AtomicBool = AtomicBool::new(false);
/// Somebody is reading it encrypted.
static READ: AtomicBool = AtomicBool::new(false);

/// Somebody gets it, so it is worth recording what the sensor sees.
pub fn on() -> bool {
    READ.load(Relaxed) || ON.load(Relaxed) && !claim::only_encrypted()
}

/// For the one who reads it encrypted, until this is dropped.
pub struct Reader(Instant);

pub fn read() -> Option<Reader> {
    (!READ.swap(true, Relaxed)).then(|| Reader(Instant::now()))
}

impl Drop for Reader {
    fn drop(&mut self) {
        READ.store(false, Relaxed);
    }
}

impl Reader {
    pub async fn next(&mut self) -> String {
        next(&mut self.0).await
    }
}

async fn next(beat_at: &mut Instant) -> String {
    match select(LINES.receive(), Timer::at(*beat_at)).await {
        Either::First(line) => line,
        Either::Second(()) => {
            *beat_at = Instant::now() + Duration::from_secs(BEAT_S);
            packet(&beat())
        }
    }
}

fn packet(line: &str) -> String {
    let priority = 16 * 8 + severity(line);
    let time = clock::now().map_or("-".into(), door_logic::clock::text);
    format!("<{priority}>1 {time} wayzn-control wayzn-control - - - {line}")
}

/// `192.0.2.1` or `192.0.2.1:514`.
pub fn place(text: &str) -> Option<SocketAddrV4> {
    text.parse().ok().or_else(|| Some(SocketAddrV4::new(text.parse().ok()?, 5514)))
}

/// Once the store can be read, and before anything asks whether it is `on`.
pub fn start() {
    ON.store(wanted().is_some(), Relaxed);
}

fn wanted() -> Option<SocketAddrV4> {
    if let Some(stored) = storage::get::<String>("setup", "log") {
        return place(&stored); // "off" is no place
    }
    let host = HOST?.parse().ok()?;
    Some(SocketAddrV4::new(host, PORT.and_then(|p| p.parse().ok()).unwrap_or(5514)))
}

/// A frame of a recording. Leaves room for everything else; false = not now.
pub fn frame(line: String) -> bool {
    on() && LINES.free_capacity() > 16 && LINES.try_send(packet(&line)).is_ok()
}

fn severity(line: &str) -> u8 {
    if line.contains("FAULT") {
        3
    } else if line.contains("refused") || line.contains("not reading") {
        4
    } else if ["door", "api", "go"].iter().any(|s| line.starts_with(s)) {
        5
    } else {
        6
    }
}

fn beat() -> String {
    let (status, seen) = shared(|s| (s.status.clone(), s.seen));
    let up = Instant::now().as_secs();
    let doorway = seen.map_or("sensor task not running", |s| s.state.text());
    match status {
        None => format!("hb door=unknown x=-1 doorway={doorway} up={up}"),
        Some(s) => format!(
            "hb door={} x={} doorway={doorway} presence={} auto={} hold={} fault={} arm={} up={up} heap={}",
            if s.engaged { s.state } else { "stowed" },
            s.p.map_or(-1, |p| p + s.closed_at.unwrap_or(0)),
            s.presence as u8,
            s.settings.auto_open as u8,
            s.hold as u8,
            s.fault.map_or("none", |f| f.text()),
            if seen.and_then(|s| s.arm_up) == Some(true) { "up" } else { "down" },
            crate::memory::free(),
        ),
    }
}

#[embassy_executor::task]
pub async fn syslog(stack: Stack<'static>) {
    let Some(to) = wanted() else { return };
    let to = IpEndpoint::new((*to.ip()).into(), to.port());
    let (mut rx_meta, mut tx_meta) = ([PacketMetadata::EMPTY; 1], [PacketMetadata::EMPTY; 8]);
    let (mut rx, mut tx) = ([0; 64], [0; 1536]);
    let mut socket = UdpSocket::new(stack, &mut rx_meta, &mut rx, &mut tx_meta, &mut tx);
    if socket.bind(5514).is_err() {
        return;
    }
    let mut beat_at = Instant::from_secs(BEAT_S);
    loop {
        address(stack).await;
        if READ.load(Relaxed) || !on() {
            Timer::after_secs(1).await;
            continue;
        }
        // Not for long, so a reader gets its turn.
        if let Ok(packet) = with_timeout(Duration::from_secs(1), next(&mut beat_at)).await {
            let _ = socket.send_to(packet.as_bytes(), to).await;
        }
    }
}
