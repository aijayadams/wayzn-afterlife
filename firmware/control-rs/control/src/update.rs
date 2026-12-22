//! Receives an update as the C++ firmware does (ArduinoOTA's protocol, sent by `espota.py`).
//!
//! It goes into the program slot that isn't running, and overwrites what was there. So only a program that has confirmed
//! itself may receive one: otherwise a broken update could leave nothing to start. The new program has to confirm
//! itself too, or the board comes back to this one.

use alloc::{format, string::String, vec};
use core::{fmt::Write, sync::atomic::Ordering::Relaxed};

use embassy_futures::select::{Either, select};
use embassy_net::{
    IpEndpoint, Stack,
    tcp::TcpSocket,
    udp::{PacketMetadata, UdpSocket},
};
use embassy_time::{Duration, Instant, Timer, with_timeout};
use esp_bootloader_esp_idf::{
    ota::OtaImageState,
    ota_updater::OtaUpdater,
    partitions::{PARTITION_TABLE_MAX_LEN, PartitionType, read_partition_table},
};
use esp_hal::{flash::Flash, rng::Rng};
use hmac::Hmac;
use md5::Md5;
use sha2::{Digest, Sha256};

use crate::{
    report,
    shared::{self, net, shared},
    storage,
};

const PORT: u16 = 3232;
const SECTOR: usize = 4096;
/// As in ArduinoOTA.
const ROUNDS: u32 = 10_000;

type Failed = &'static str;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// What `espota.py` must answer to `nonce`. password: as stored, already hashed.
fn reply_to(password: &str, nonce: &str, cnonce: &str) -> String {
    let mut key = [0; 32];
    let salt = format!("{nonce}:{cnonce}");
    let _ = pbkdf2::pbkdf2::<Hmac<Sha256>>(password.as_bytes(), salt.as_bytes(), ROUNDS, &mut key);
    hex(&Sha256::digest(format!("{}:{nonce}:{cnonce}", hex(&key))))
}

/// The same time for every wrong answer.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (a, b)| d | (a ^ b)) == 0
}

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
                let right = same(&reply_to(password, &nonce, cnonce), given);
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
    let mut words = vec![u32::MAX; SECTOR / 4];
    for (word, b) in words.iter_mut().zip(bytes.chunks(4)) {
        let mut whole = [0xFF; 4];
        whole[..b.len()].copy_from_slice(b);
        *word = u32::from_le_bytes(whole);
    }
    report::with_flash(|flash| {
        // SAFETY: inside the program slot that isn't running (see `spare`).
        unsafe { flash.erase(at, at + SECTOR as u32).and_then(|()| flash.write(at, &words)) }.is_ok()
    })
}

/// The MD5 of what is in flash now.
fn read_back(at: u32, size: usize) -> Option<String> {
    let mut md5 = Md5::new();
    let mut words = vec![0u32; SECTOR / 4];
    for from in (0..size).step_by(SECTOR) {
        report::with_flash(|flash| flash.read(at + from as u32, &mut words)).ok()?;
        let bytes: vec::Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        md5.update(&bytes[..SECTOR.min(size - from)]);
    }
    Some(hex(&md5.finalize()))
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

    let (start_at, room) = report::with_flash(spare).ok_or("no spare flash")?;
    if invite.size == 0 || invite.size > room {
        return Err("too big");
    }
    if !hold_still().await {
        return Err("the door is moving");
    }
    let (mut rx, mut tx) = (vec![0; 4 * 1460], [0; 256]);
    let mut tcp = TcpSocket::new(stack, &mut rx, &mut tx);
    tcp.set_timeout(Some(Duration::from_secs(8)));
    tcp.set_nagle_enabled(false);
    with_timeout(Duration::from_secs(5), tcp.connect(invite.from))
        .await
        .map_err(|_| "the sender doesn't answer")?
        .map_err(|_| "the sender refuses")?;

    let start = Instant::now();
    let mut sector = vec![0; SECTOR];
    let (mut done, mut filled) = (0, 0);
    while done + filled < invite.size {
        let most = SECTOR.min(invite.size - done);
        let n = tcp.read(&mut sector[filled..most]).await.map_err(|_| "the connection broke")?;
        if n == 0 {
            return Err("the sender stopped early");
        }
        filled += n;
        if filled == most {
            if !write_sector(start_at + done as u32, &sector[..filled]) {
                return Err("flash can't be written");
            }
            (done, filled) = (done + filled, 0);
        }
        // The sender waits for an answer after every 1024 bytes.
        send(&mut tcp, format!("{n}").as_bytes()).await?;
    }
    let ms = start.elapsed().as_millis();
    let good = read_back(start_at, invite.size).is_some_and(|md5| md5 == invite.md5);
    let good = good && switch();
    send(&mut tcp, if good { b"OK" } else { b"MD5 Check Failed" }).await?;
    tcp.close();
    let _ = with_timeout(Duration::from_secs(1), tcp.flush()).await;
    shared::log(format!("update: {} bytes in {ms} ms, {} kB/s", invite.size, invite.size as u64 / ms.max(1)));
    if good { Ok(invite.size) } else { Err("what is in flash is not what was sent") }
}

/// No updates until the door is claimed: never one without a password.
#[embassy_executor::task]
pub async fn updates(stack: Stack<'static>) {
    loop {
        let Some(password) = storage::get::<String>("setup", "tmd5").filter(|_| net::CLAIMED.load(Relaxed)) else {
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
        net::UPDATING.store(false, Relaxed);
        Timer::after_millis(200).await;
    }
}
