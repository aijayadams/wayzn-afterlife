//! The door's key. Only its hashes are stored: SHA-256 for the API and the console, MD5 for updates (what the update
//! tool's protocol starts from). Both are where the C++ firmware keeps them.

use alloc::{format, string::String};
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

use embassy_time::Instant;
use esp_hal::rng::Trng;
use md5::Md5;
use sha2::{Digest, Sha256};

use crate::{
    shared::{self, log, net, shared},
    storage,
};

const WINDOW_S: u32 = 120;
pub const CLAIMED: &str = "claimed: hold the door's button 5 s to claim it again";

/// Until when a claimed door may be claimed again, seconds from the start.
static UNTIL_S: AtomicU32 = AtomicU32::new(0);

pub fn load() {
    let hash = storage::get::<alloc::vec::Vec<u8>>("setup", "tsha").and_then(|b| b.try_into().ok());
    let updates = storage::get::<String>("setup", "tmd5").is_some_and(|m| m.len() == 32);
    let hash = hash.filter(|_| updates);
    net::CLAIMED.store(hash.is_some(), Relaxed);
    shared(|s| s.key = hash);
}

/// The button was held for 5 s.
pub fn open_again() {
    UNTIL_S.store(Instant::now().as_secs() as u32 + WINDOW_S, Relaxed);
    log("setup: button held 5 s: the door can be claimed again for 2 minutes".into());
}

/// Is this the door's key? The same time for every wrong one.
pub fn right(key: Option<&str>) -> bool {
    let (Some(key), Some(hash)) = (key, shared(|s| s.key)) else { return false };
    let given = Sha256::digest(key.as_bytes());
    !key.is_empty() && given.iter().zip(hash).fold(0, |d, (a, b)| d | (a ^ b)) == 0
}

/// 32 random bytes in base32, without padding: 52 characters.
fn new_key() -> Option<String> {
    const LETTERS: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
    let mut bytes = [0; 32];
    Trng::try_new().ok()?.read(&mut bytes);
    let bit = |i: usize| bytes.get(i / 8).map_or(0, |b| b >> (7 - i % 8) & 1);
    Some((0..52).map(|c| LETTERS[(0..5).fold(0, |v, b| v << 1 | bit(c * 5 + b)) as usize] as char).collect())
}

/// The new key, told once and stored nowhere.
pub fn claim() -> Result<String, &'static str> {
    let again = net::CLAIMED.load(Relaxed);
    if again && Instant::now().as_secs() as u32 >= UNTIL_S.load(Relaxed) {
        return Err(CLAIMED);
    }
    // Storing it stops everything for a moment.
    if shared(|s| s.panel.is_some_and(|p| p.moving.is_some())) {
        return Err("the door is moving: try again");
    }
    let key = new_key().ok_or("no random numbers yet: try again")?;
    let hash: [u8; 32] = Sha256::digest(key.as_bytes()).into();
    let md5: String = Md5::digest(key.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    if !storage::save_key(&hash, &md5) {
        return Err("the key can't be stored");
    }
    UNTIL_S.store(0, Relaxed);
    load();
    shared::NEW_KEY.signal(());
    log(format!("setup: door claimed{}", if again { " again; the old key no longer works" } else { "" }));
    Ok(key)
}
