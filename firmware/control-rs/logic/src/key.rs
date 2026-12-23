//! The door's key: writing down a new one, checking the one that is given, and what an update has to prove
//! (ArduinoOTA's protocol, as in `espota.py`).

use alloc::{format, string::String};
use core::fmt::Write;

use hmac::Hmac;
use sha2::{Digest, Sha256};

/// As in ArduinoOTA.
const ROUNDS: u32 = 10_000;

/// 32 random bytes in base32, without padding: 52 characters.
pub fn text(bytes: &[u8; 32]) -> String {
    const LETTERS: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
    let bit = |i: usize| bytes.get(i / 8).map_or(0, |b| b >> (7 - i % 8) & 1);
    (0..52).map(|c| LETTERS[(0..5).fold(0, |v, b| v << 1 | bit(c * 5 + b)) as usize] as char).collect()
}

pub fn hash(key: &str) -> [u8; 32] {
    Sha256::digest(key.as_bytes()).into()
}

/// Is this the key with this hash? A door without one has no right key.
pub fn right(given: Option<&str>, stored: Option<[u8; 32]>) -> bool {
    let (Some(given), Some(stored)) = (given, stored) else { return false };
    !given.is_empty() && same(&hash(given), &stored)
}

/// Takes the same time for every wrong one.
pub fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |d, (a, b)| d | (a ^ b)) == 0
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// What `espota.py` must answer to `nonce`. password: as stored, already hashed.
pub fn reply_to(password: &str, nonce: &str, cnonce: &str) -> String {
    let mut key = [0; 32];
    let salt = format!("{nonce}:{cnonce}");
    let _ = pbkdf2::pbkdf2::<Hmac<Sha256>>(password.as_bytes(), salt.as_bytes(), ROUNDS, &mut key);
    hex(&Sha256::digest(format!("{}:{nonce}:{cnonce}", hex(&key))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base32() {
        assert_eq!(text(&[0; 32]), "a".repeat(52));
        assert_eq!(text(&[0xFF; 32]), "7".repeat(51) + "q");
        // As Python's base64.b32encode writes it.
        assert_eq!(text(&core::array::from_fn(|i| i as u8)), "aaaqeayeaudaocajbifqydiob4ibceqtcqkrmfyydenbwha5dypq");
    }

    #[test]
    fn only_the_right_key() {
        let stored = Some(hash("secret"));
        assert!(right(Some("secret"), stored));
        for wrong in ["", "Secret", "secret ", "secre"] {
            assert!(!right(Some(wrong), stored), "{wrong}");
        }
        assert!(!right(None, stored) && !right(Some("secret"), None) && !right(None, None));
        assert!(!right(Some(""), Some(hash(""))), "an empty key is none");
    }

    #[test]
    fn every_byte_is_compared() {
        let good = hash("secret");
        for bit in 0..256 {
            let mut other = good;
            other[bit / 8] ^= 1 << (bit % 8);
            assert!(!same(&good, &other));
        }
        assert!(same(&good, &good) && !same(&good, &good[..31]) && !same(b"", b"a"));
    }

    /// Worked out with Python's hashlib, the way `espota.py` does.
    #[test]
    fn what_an_update_must_answer() {
        let (nonce, cnonce) = ("0f".repeat(32), "a1".repeat(32));
        assert_eq!(
            reply_to("5ebe2294ecd0e0f08eab7690d2a6ee69", &nonce, &cnonce),
            "c5e7c106e3f7006f2e0b908afb70dfd869af1b55661ff9914795d31aa19bbd09"
        );
    }
}
