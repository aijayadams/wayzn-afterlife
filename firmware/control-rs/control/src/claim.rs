//! The door's key. Only its hashes are stored: SHA-256 for the API and the console, MD5 for updates in plain (what that
//! protocol starts from). Both keep their place in flash, so that an update finds them.
//!
//! Keys are only given out encrypted, and such a key is only taken encrypted. One from older firmware goes on working in
//! plain until it is replaced.

use alloc::{format, string::String};
use core::{
    cell::RefCell,
    sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
};

use critical_section::Mutex;
use door_logic::key;
use embassy_time::{Duration, Instant};
use esp_hal::rng::Trng;
use md5::{Digest, Md5};

use crate::{
    shared::{self, log, net, shared},
    storage, talks,
};

const WINDOW_S: u32 = 120;
pub const CLAIMED: &str = "claimed: hold the door's button 5 s to claim it again";

/// Until when a claimed door may be claimed again, seconds from the start.
static UNTIL_S: AtomicU32 = AtomicU32::new(0);

static ONLY_ENCRYPTED: AtomicBool = AtomicBool::new(false);

struct Next {
    hash: [u8; 32],
    md5: String,
    until: Instant,
}

/// A key to replace the present one, from when it is given out until it is first used: if it got lost on the way, the
/// old one still works.
static NEXT: Mutex<RefCell<Option<Next>>> = Mutex::new(RefCell::new(None));

/// The door takes its key only encrypted.
pub fn only_encrypted() -> bool {
    ONLY_ENCRYPTED.load(Relaxed)
}

pub fn load() {
    let hash = storage::get::<alloc::vec::Vec<u8>>("setup", "tsha").and_then(|b| b.try_into().ok());
    let updates = storage::get::<String>("setup", "tmd5").is_some_and(|m| m.len() == 32);
    let hash = hash.filter(|_| updates);
    net::CLAIMED.store(hash.is_some(), Relaxed);
    ONLY_ENCRYPTED.store(storage::get::<bool>("setup", "enc") == Some(true), Relaxed);
    shared(|s| s.key = hash);
}

/// The button was held for 5 s.
pub fn open_again() {
    UNTIL_S.store(Instant::now().as_secs() as u32 + WINDOW_S, Relaxed);
    log("setup: button held 5 s: the door can be claimed again for 2 minutes".into());
}

/// For a key that came in plain.
pub fn right(given: Option<&str>) -> bool {
    !only_encrypted() && key::right(given, shared(|s| s.key))
}

/// What a conversation with the key is encrypted with, if it has one.
pub fn secret() -> Option<[u8; 32]> {
    shared(|s| s.key)
}

fn new_key() -> Option<String> {
    let mut bytes = [0; 32];
    Trng::try_new().ok()?.read(&mut bytes);
    Some(key::text(&bytes))
}

fn moving() -> bool {
    shared(|s| s.panel.is_some_and(|p| p.moving.is_some()))
}

fn hashes(new: &str) -> ([u8; 32], String) {
    (key::hash(new), key::hex(&Md5::digest(new.as_bytes())))
}

/// From now on this is the only key. Storing it stops everything for a moment.
fn take(hash: &[u8; 32], md5: &str) -> Result<(), &'static str> {
    if moving() {
        return Err("the door is moving: try again");
    }
    if !storage::save_key(hash, md5) {
        return Err("the key can't be stored");
    }
    UNTIL_S.store(0, Relaxed);
    critical_section::with(|cs| NEXT.borrow_ref_mut(cs).take());
    load();
    talks::end_all();
    shared::NEW_KEY.signal(());
    Ok(())
}

/// The new key, told once and stored nowhere.
pub fn claim() -> Result<String, &'static str> {
    let again = net::CLAIMED.load(Relaxed);
    if again && Instant::now().as_secs() as u32 >= UNTIL_S.load(Relaxed) {
        return Err(CLAIMED);
    }
    let new = new_key().ok_or("no random numbers yet: try again")?;
    let (hash, md5) = hashes(&new);
    take(&hash, &md5)?;
    log(format!("setup: door claimed{}", if again { " again; the old key no longer works" } else { "" }));
    Ok(new)
}

/// Another key for somebody who has the present one, which goes on working until the new one is used.
pub fn replace() -> Result<String, &'static str> {
    let new = new_key().ok_or("no random numbers yet: try again")?;
    let (hash, md5) = hashes(&new);
    let next = Next { hash, md5, until: Instant::now() + Duration::from_secs(WINDOW_S as u64) };
    critical_section::with(|cs| NEXT.replace(cs, Some(next)));
    log("setup: a new key was asked for: it counts from its first use, within 2 minutes".into());
    Ok(new)
}

/// The key that waits for its first use.
pub fn next() -> Option<[u8; 32]> {
    critical_section::with(|cs| {
        let mut next = NEXT.borrow_ref_mut(cs);
        if next.as_ref().is_some_and(|n| Instant::now() > n.until) {
            *next = None;
        }
        next.as_ref().map(|n| n.hash)
    })
}

/// Somebody has proven to have this key: if it is the new one, it replaces the old one now.
pub fn used(hash: &[u8; 32]) -> Result<(), &'static str> {
    if secret() == Some(*hash) {
        return Ok(());
    }
    if next() != Some(*hash) {
        return Err("this key no longer works");
    }
    let md5 = critical_section::with(|cs| NEXT.borrow_ref(cs).as_ref().map(|n| n.md5.clone())).unwrap_or_default();
    take(hash, &md5)?;
    log("setup: the new key is in use; the old one no longer works".into());
    Ok(())
}
