//! The time of day, for the log: asking a time server (SNTP, RFC 4330), and writing it down.

use alloc::{format, string::String};

/// From 1900, where the servers count from, to 1970.
const TO_1970_S: u64 = 2_208_988_800;

/// cookie: any number; the answer has to repeat it.
pub fn question(cookie: u64) -> [u8; 48] {
    let mut packet = [0; 48];
    packet[0] = 0x23; // version 4, from a client
    packet[40..].copy_from_slice(&cookie.to_be_bytes());
    packet
}

/// Milliseconds since 1970. `None` = not an answer to this question, or from a server that doesn't know the time.
pub fn answer(packet: &[u8], cookie: u64) -> Option<u64> {
    let word = |at: usize| packet.get(at..at + 4)?.try_into().ok().map(|b| u32::from_be_bytes(b) as u64);
    let first = *packet.first()?;
    let knows = first >> 6 != 3 && (1..16).contains(packet.get(1)?);
    if first & 7 != 4 || !knows || packet.get(24..32)? != cookie.to_be_bytes() {
        return None;
    }
    let (s, fraction) = (word(40)?, word(44)?);
    // The count starts again from 0 in 2036.
    let s = if s < 1 << 31 { s + (1 << 32) } else { s };
    Some(s.checked_sub(TO_1970_S)? * 1000 + ((fraction * 1000) >> 32))
}

/// As the log wants it: 2026-12-22T22:39:05.120Z.
pub fn text(unix_ms: u64) -> String {
    let (s, ms) = (unix_ms / 1000, unix_ms % 1000);
    let (days, s) = (s / 86400, s % 86400);
    // Years from March, so that a leap day is the last of its year; 400 years have 146,097 days.
    let z = days + 719_468;
    let day = z % 146_097;
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let d = day - (153 * month + 2) / 5 + 1;
    let (m, next) = if month < 10 { (month + 3, 0) } else { (month - 9, 1) };
    let y = z / 146_097 * 400 + year + next;
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{ms:03}Z", s / 3600, s / 60 % 60, s % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(cookie: u64, s: u32, fraction: u32) -> [u8; 48] {
        let mut p = [0; 48];
        (p[0], p[1]) = (0x24, 2);
        p[24..32].copy_from_slice(&cookie.to_be_bytes());
        p[40..44].copy_from_slice(&s.to_be_bytes());
        p[44..].copy_from_slice(&fraction.to_be_bytes());
        p
    }

    #[test]
    fn dates() {
        assert_eq!(text(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(text(951_782_400_000), "2000-02-29T00:00:00.000Z");
        assert_eq!(text(1_735_689_599_999), "2024-12-31T23:59:59.999Z");
        assert_eq!(text(1_709_251_199_000), "2024-02-29T23:59:59.000Z");
        assert_eq!(text(1_709_251_200_000), "2024-03-01T00:00:00.000Z");
        assert_eq!(text(4_107_542_400_000), "2100-03-01T00:00:00.000Z");
    }

    #[test]
    fn the_time_in_an_answer() {
        let s = (TO_1970_S + 1_700_000_000) as u32;
        assert_eq!(answer(&reply(7, s, 1 << 31), 7), Some(1_700_000_000_500));
        // After the count has started again.
        assert_eq!(answer(&reply(7, 0, 0), 7).map(text).as_deref(), Some("2036-02-07T06:28:16.000Z"));
    }

    #[test]
    fn not_an_answer() {
        let good = reply(7, 3_900_000_000, 0);
        assert!(answer(&good, 7).is_some());
        assert_eq!(answer(&good, 8), None);
        assert_eq!(answer(&good[..47], 7), None);
        assert_eq!(answer(&[], 7), None);
        // Its own question back, a server without the time, and one that refuses.
        assert_eq!(answer(&question(7), 7), None);
        for (at, value) in [(0, 0xE4), (1, 0), (1, 16)] {
            let mut p = good;
            p[at] = value;
            assert_eq!(answer(&p, 7), None);
        }
        assert_eq!(answer(&reply(7, 1 << 31, 0), 7), None, "1968");
        assert_eq!(answer(&reply(7, TO_1970_S as u32, 0), 7), Some(0));
    }
}

#[cfg(kani)]
mod proofs {
    use super::*;

    /// Whatever arrives: no crash, and a time only from the server that was asked.
    #[kani::proof]
    #[kani::unwind(50)]
    fn any_answer() {
        let (packet, cookie): ([u8; 48], u64) = kani::any();
        let len = kani::any();
        kani::assume(len <= 48);
        if let Some(ms) = answer(&packet[..len], cookie) {
            assert!(len == 48 && packet[24..32] == cookie.to_be_bytes());
            assert!(ms / 1000 < 1 << 33);
        }
    }
}
