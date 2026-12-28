//! Receives an update: encrypted, over the console's connection (`tools/door.py update`) or from a web page, or, on a door whose key still
//! works in plain, as the C++ firmware does (ArduinoOTA's protocol, sent by `espota.py`).
//!
//! It goes into the program slot that isn't running, and overwrites what was there. So only a program that has confirmed
//! itself may receive one: otherwise a broken update could leave nothing to start. The new program has to confirm
//! itself too, or the board comes back to this one.

use alloc::{format, string::String, vec};
use core::{cell::RefCell, sync::atomic::Ordering::Relaxed};

use critical_section::Mutex;
use door_logic::{
    http::for_this_chip,
    key::{hex, reply_to, same},
};
use embassy_futures::select::{Either, select};
use embassy_net::{
    IpEndpoint, Stack,
    tcp::TcpSocket,
    udp::{PacketMetadata, UdpSocket},
};
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, signal::Signal};
use embassy_time::{Duration, Instant, Timer, with_timeout};
use esp_bootloader_esp_idf::{
    ota::OtaImageState,
    ota_updater::OtaUpdater,
    partitions::{PARTITION_TABLE_MAX_LEN, PartitionType, read_partition_table},
};
use esp_hal::{flash::Flash, rng::Rng};
use md5::{Digest, Md5};

use crate::{
    claim, report,
    shared::{self, net, shared},
    storage::{self, PART},
};

const PORT: u16 = 3232;
const SECTOR: usize = 4096;

type Failed = &'static str;

struct Invite {
    from: IpEndpoint,
    size: usize,
    md5: String,
}

/// Waits for an invitation from somebody who knows the password.
async fn invited(socket: &UdpSocket<'_>, password: &str) -> Result<Invite, Failed> {
    let mut packet = [0; 256];
    let mut asked: Option<(Invite, String)> = None;
    loop {
        let (n, sender) = socket.recv_from(&mut packet).await.map_err(|_| "a packet too long")?;
        let Ok(text) = core::str::from_utf8(&packet[..n]) else { continue };
        let words: vec::Vec<&str> = text.split_ascii_whitespace().collect();
        let reply = match (words[..].as_ref(), asked.take()) {
            // 0: a program. 100 would be a file system.
            (["0", port, size, md5], _) if md5.len() == 32 => {
                let (Ok(port), Ok(size)) = (port.parse(), size.parse()) else { continue };
                let mut nonce = [0; 32];
                Rng::new().read(&mut nonce);
                let nonce = hex(&nonce);
                let reply = format!("AUTH {nonce}");
                let from = IpEndpoint::new(sender.endpoint.addr, port);
                asked = Some((Invite { from, size, md5: (*md5).into() }, nonce));
                reply
            }
            // The answer comes from the same address, but from another port.
            (["200", cnonce, given], Some((invite, nonce))) if invite.from.addr == sender.endpoint.addr => {
                let start = Instant::now();
                let right = same(reply_to(password, &nonce, cnonce).as_bytes(), given.as_bytes());
                shared::log(format!("update: password checked in {} ms, right: {right}", start.elapsed().as_millis()));
                if right {
                    socket.send_to(b"OK", sender).await.map_err(|_| "no reply possible")?;
                    return Ok(invite);
                }
                "Authentication Failed".into()
            }
            _ => continue,
        };
        socket.send_to(reply.as_bytes(), sender).await.map_err(|_| "no reply possible")?;
    }
}

/// The program slot that isn't running, and its size.
fn spare(flash: &mut Flash<'_, esp_hal::Blocking>) -> Option<(u32, usize)> {
    let mut table = [0; PARTITION_TABLE_MAX_LEN];
    let next = OtaUpdater::new(flash, &mut table).ok()?.next_partition().ok()?.1;
    let mut table = [0; PARTITION_TABLE_MAX_LEN];
    let table = read_partition_table(flash, &mut table).ok()?;
    let running = table.booted_partition().ok()??.offset();
    let slot = table.find_partition(PartitionType::App(next)).ok()??;
    (slot.offset() != running).then(|| (slot.offset(), slot.len() as usize))
}

/// Starts the other slot's program from the next restart on; it has to confirm itself.
fn switch() -> bool {
    report::with_flash(|flash| {
        let mut table = [0; PARTITION_TABLE_MAX_LEN];
        let mut ota = OtaUpdater::new(flash, &mut table).ok()?;
        ota.activate_next_partition().ok()?;
        ota.set_current_ota_state(OtaImageState::New).ok()
    })
    .is_some()
}

/// Whether this program has confirmed itself, and so is started again after a restart.
pub fn confirmed() -> bool {
    let state = report::with_flash(|flash| {
        let mut table = [0; PARTITION_TABLE_MAX_LEN];
        OtaUpdater::new(flash, &mut table).ok()?.current_ota_state().ok()
    });
    !matches!(state, Some(OtaImageState::New | OtaImageState::PendingVerify | OtaImageState::Invalid))
}

pub fn confirm() -> bool {
    report::with_flash(|flash| {
        let mut table = [0; PARTITION_TABLE_MAX_LEN];
        OtaUpdater::new(flash, &mut table).ok()?.set_current_ota_state(OtaImageState::Valid).ok()
    })
    .is_some()
}

/// Goes back to the program in the other slot, if there is one: only returns if not.
pub async fn go_back() -> Failed {
    let Some((at, _)) = report::with_flash(spare) else { return "no other slot" };
    let mut first = [0u32; 1];
    if report::with_flash(|flash| flash.read(at, &mut first)).is_err() || first[0] & 0xFF != 0xE9 {
        return "no program in the other slot";
    }
    if !hold_still().await {
        return "the door is moving";
    }
    if !switch() {
        return "the other slot can't be selected";
    }
    report::restart()
}

/// No move starts from now on; waits for the one that is running. False = it doesn't end.
async fn hold_still() -> bool {
    net::UPDATING.store(true, Relaxed);
    for _ in 0..600 {
        // A move about to start shows within a few ms.
        Timer::after_millis(50).await;
        if shared(|s| s.panel.is_none_or(|p| p.moving.is_none())) {
            return true;
        }
    }
    net::UPDATING.store(false, Relaxed);
    false
}

fn write_sector(at: u32, bytes: &[u8]) -> bool {
    // SAFETY: inside the program slot that isn't running (see `spare`).
    let erased = report::with_flash(|flash| unsafe { flash.erase(at, at + SECTOR as u32) }.is_ok());
    erased
        && (at..).step_by(PART * 4).zip(bytes.chunks(PART * 4)).all(|(at, part)| {
            let mut words = [u32::MAX; PART];
            for (word, b) in words.iter_mut().zip(part.chunks(4)) {
                let mut whole = [0xFF; 4];
                whole[..b.len()].copy_from_slice(b);
                *word = u32::from_le_bytes(whole);
            }
            // SAFETY: as above.
            report::with_flash(|flash| unsafe { flash.write(at, &words[..part.len().div_ceil(4)]) }.is_ok())
        })
}

/// The MD5 of what is in flash now.
fn read_back(at: u32, size: usize) -> Option<String> {
    let mut md5 = Md5::new();
    for from in (0..size).step_by(PART * 4) {
        let mut words = [0u32; PART];
        report::with_flash(|flash| flash.read(at + from as u32, &mut words)).ok()?;
        let bytes: [[u8; 4]; PART] = words.map(u32::to_le_bytes);
        md5.update(&bytes.as_flattened()[..(PART * 4).min(size - from)]);
    }
    Some(hex(&md5.finalize()))
}

/// A program on its way into the spare slot. Nothing moves until this is gone, or the board restarts.
pub struct Incoming {
    at: u32,
    size: usize,
    done: usize,
    sector: vec::Vec<u8>,
    start: Instant,
}

impl Drop for Incoming {
    fn drop(&mut self) {
        net::UPDATING.store(false, Relaxed);
    }
}

impl Incoming {
    pub async fn begin(size: usize) -> Result<Self, Failed> {
        if !confirmed() {
            return Err("the running firmware is still on trial");
        }
        if net::UPDATING.load(Relaxed) {
            return Err("another update is coming in");
        }
        let (at, room) = report::with_flash(spare).ok_or("no spare flash")?;
        if size == 0 || size > room {
            return Err("too big");
        }
        if !hold_still().await {
            return Err("the door is moving");
        }
        Ok(Self { at, size, done: 0, sector: vec::Vec::with_capacity(SECTOR), start: Instant::now() })
    }

    /// How much is still to come.
    pub fn left(&self) -> usize {
        self.size - self.done - self.sector.len()
    }

    pub fn take(&mut self, mut bytes: &[u8]) -> Result<(), Failed> {
        if bytes.len() > self.left() {
            return Err("more came than was said");
        }
        while !bytes.is_empty() {
            let (now, later) = bytes.split_at(bytes.len().min(SECTOR - self.sector.len()));
            self.sector.extend_from_slice(now);
            bytes = later;
            if self.sector.len() == SECTOR || self.left() == 0 {
                if !write_sector(self.at + self.done as u32, &self.sector) {
                    return Err("flash can't be written");
                }
                self.done += self.sector.len();
                self.sector.clear();
            }
        }
        Ok(())
    }

    /// The next start is with the new program, if flash holds what was sent.
    pub fn finish(&self, md5: &str) -> Result<(), Failed> {
        let ms = self.start.elapsed().as_millis();
        if self.left() > 0 || !read_back(self.at, self.size).is_some_and(|is| is == md5) {
            return Err("what is in flash is not what was sent");
        }
        if !switch() {
            return Err("the other slot can't be selected");
        }
        shared::log(format!("update: {} bytes in {ms} ms, {} kB/s", self.size, self.size as u64 / ms.max(1)));
        Ok(())
    }
}

async fn send(socket: &mut TcpSocket<'_>, mut bytes: &[u8]) -> Result<(), Failed> {
    while !bytes.is_empty() {
        bytes = &bytes[socket.write(bytes).await.map_err(|_| "the connection broke")?..];
    }
    Ok(())
}

/// Waits for an update and receives it: its size.
async fn receive(stack: Stack<'static>, password: &str) -> Result<usize, Failed> {
    let (mut rx_meta, mut tx_meta) = ([PacketMetadata::EMPTY; 4], [PacketMetadata::EMPTY; 4]);
    let (mut rx, mut tx) = ([0; 512], [0; 512]);
    let mut udp = UdpSocket::new(stack, &mut rx_meta, &mut rx, &mut tx_meta, &mut tx);
    udp.bind(PORT).map_err(|_| "the port is taken")?;
    let invite = invited(&udp, password).await?;

    let mut incoming = Incoming::begin(invite.size).await?;
    let (mut rx, mut tx) = (vec![0; 4 * 1460], [0; 256]);
    let mut tcp = TcpSocket::new(stack, &mut rx, &mut tx);
    tcp.set_timeout(Some(Duration::from_secs(15)));
    tcp.set_nagle_enabled(false);
    with_timeout(Duration::from_secs(5), tcp.connect(invite.from))
        .await
        .map_err(|_| "the sender doesn't answer")?
        .map_err(|_| "the sender refuses")?;

    let mut part = vec![0; 1024];
    while incoming.left() > 0 {
        let Ok(n) = tcp.read(&mut part).await else {
            let (came, waiting) = (invite.size - incoming.left(), tcp.send_queue());
            shared::log(format!("update: {came} of {} bytes came; {waiting} of ours not confirmed", invite.size));
            return Err("the connection broke");
        };
        if n == 0 {
            return Err("the sender stopped early");
        }
        incoming.take(&part[..n])?;
        // The sender waits for an answer after every 1024 bytes.
        send(&mut tcp, format!("{n}").as_bytes()).await?;
    }
    let result = incoming.finish(&invite.md5);
    send(&mut tcp, if result.is_ok() { b"OK" } else { b"MD5 Check Failed" }).await?;
    tcp.close();
    let _ = with_timeout(Duration::from_secs(1), tcp.flush()).await;
    result.map(|()| invite.size)
}

/// From a web page, over the encrypted requests (docs/API.md): each part is a request of its own.
struct FromPage {
    incoming: Incoming,
    md5: String,
    heard: Instant,
}

/// Of the program, in one request.
pub const PAGE_PART: usize = 2048;
/// Without a part for this long, whoever sent it is gone.
const PATIENCE: Duration = Duration::from_secs(20);
/// While a request works on it, it isn't here: another one then finds none.
static FROM_PAGE: Mutex<RefCell<Option<FromPage>>> = Mutex::new(RefCell::new(None));
static RECEIVED: Signal<CriticalSectionRawMutex, ()> = Signal::new();

fn from_page<T>(f: impl FnOnce(&mut Option<FromPage>) -> T) -> T {
    critical_section::with(|cs| f(&mut FROM_PAGE.borrow_ref_mut(cs)))
}

impl FromPage {
    fn at(&self) -> usize {
        self.incoming.size - self.incoming.left()
    }
}

/// Where it is to go on. The same one again goes on where it was; another one takes its place.
pub async fn page_begins(size: usize, md5: String) -> Result<usize, Failed> {
    let same = from_page(|p| {
        let p = p.as_mut().filter(|p| p.incoming.size == size && p.md5 == md5)?;
        p.heard = Instant::now();
        Some(p.at())
    });
    if let Some(at) = same {
        return Ok(at);
    }
    drop(from_page(Option::take));
    if shared(|s| s.panel.is_some_and(|p| p.moving.is_some())) {
        return Err("the door is moving");
    }
    let incoming = Incoming::begin(size).await?;
    shared::log("update: coming in from a web page".into());
    from_page(|p| *p = Some(FromPage { incoming, md5, heard: Instant::now() }));
    Ok(0)
}

/// One part: how far it is now, and whether that was all. An error with a place = go on there.
pub fn page_part(at: usize, bytes: &[u8]) -> Result<(usize, bool), (Option<usize>, Failed)> {
    let Some(mut p) = from_page(Option::take) else { return Err((None, "no update is coming in")) };
    p.heard = Instant::now();
    if p.at() != at {
        let at = p.at();
        from_page(|there| *there = Some(p));
        return Err((Some(at), "not the next part"));
    }
    if at == 0 && !for_this_chip(bytes) {
        return Err((None, "this firmware isn't for this board"));
    }
    p.incoming.take(bytes).map_err(|why| (None, why))?;
    let at = p.at();
    if p.incoming.left() == 0 {
        p.incoming.finish(&p.md5).map_err(|why| (None, why))?;
        shared::log("update: received from a web page, restarting".into());
        RECEIVED.signal(());
        // Nothing moves until the restart.
        core::mem::forget(p);
        return Ok((at, true));
    }
    from_page(|there| *there = Some(p));
    Ok((at, false))
}

/// Restarts with what a page has sent, and gives up on a page that has gone.
#[embassy_executor::task]
pub async fn page_updates() {
    loop {
        if with_timeout(Duration::from_secs(1), RECEIVED.wait()).await.is_ok() {
            Timer::after_millis(500).await; // the answer goes out first
            report::restart()
        }
        let gone = from_page(|p| p.take_if(|p| p.heard.elapsed() > PATIENCE));
        if gone.is_some() {
            shared::log("update: the web page has gone: over, not installed".into());
        }
    }
}

/// The way in plain. No updates until the door is claimed: never one without a password.
#[embassy_executor::task]
pub async fn updates(stack: Stack<'static>) {
    loop {
        let plain = net::CLAIMED.load(Relaxed) && !claim::only_encrypted();
        let Some(password) = storage::get::<String>("setup", "tmd5").filter(|_| plain) else {
            shared::NEW_KEY.wait().await;
            continue;
        };
        match select(receive(stack, &password), shared::NEW_KEY.wait()).await {
            Either::First(Ok(_)) => {
                shared::log("update: received, restarting".into());
                Timer::after_millis(300).await;
                report::restart()
            }
            Either::First(Err(why)) => shared::log(format!("update: {why}")),
            Either::Second(()) => {}
        }
        Timer::after_millis(200).await;
    }
}
