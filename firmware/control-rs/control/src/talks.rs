//! The encrypted conversations going on (`door-noise`): each has a number, and its messages come as ordinary requests to
//! the web server, as hexadecimal text. What each answer says to do is in `web`.

use alloc::{format, string::String, vec::Vec};
use core::cell::RefCell;

use critical_section::Mutex;
use door_logic::{key, setup::unhex};
use door_noise::{Kind, Talk};
use embassy_time::Instant;
use esp_hal::rng::Trng;

/// The digits of a number.
const ID: usize = 8;
/// Home Assistant, a few browsers, and phones setting it up.
const MOST: usize = 10;

pub struct Conversation {
    id: u32,
    pub kind: Kind,
    talk: Talk,
    /// It has said something, so it isn't somebody else's first message sent once more.
    proven: bool,
    used: Instant,
}

static ALL: Mutex<RefCell<Vec<Conversation>>> = Mutex::new(RefCell::new(Vec::new()));

fn all<T>(f: impl FnOnce(&mut Vec<Conversation>) -> T) -> T {
    critical_section::with(|cs| f(&mut ALL.borrow_ref_mut(cs)))
}

fn random<const N: usize>() -> Option<[u8; N]> {
    let mut bytes = [0; N];
    Trng::try_new().ok()?.read(&mut bytes);
    Some(bytes)
}

fn keep(c: Conversation) {
    all(|all| {
        if all.len() >= MOST {
            // The unproven first, then the one unused for the longest.
            let oldest = all.iter().enumerate().min_by_key(|(_, c)| (c.proven, c.used)).map(|(i, _)| i);
            all.swap_remove(oldest.unwrap_or(0));
        }
        all.push(c);
    });
}

/// Starts one: its number and the door's answer. `None` = the first message is broken, or made with another key.
pub fn hello(kind: Kind, body: &str) -> Option<String> {
    let (talk, answer) = door_noise::answer(random()?, kind, &unhex(body)?)?;
    let id = u32::from_be_bytes(random()?);
    keep(Conversation { id, kind, talk, proven: false, used: Instant::now() });
    Some(format!("{id:08x}{}", key::hex(&answer)))
}

/// For a connection of its own: what it is encrypted with, and the door's answer.
pub fn line(key: [u8; 32], hello: &str) -> Option<(Talk, String)> {
    let (talk, answer) = door_noise::answer(random()?, Kind::Line(key), &unhex(hello)?)?;
    Some((talk, key::hex(&answer)))
}

/// What came in one, and the conversation to answer in: nothing else can use it meanwhile. What can't be
/// opened changes nothing: anybody could have sent it.
pub fn open(body: &str) -> Option<(Conversation, Vec<u8>)> {
    let (id, message) = body.split_at_checked(ID)?;
    let id = u32::from_str_radix(id, 16).ok()?;
    let mut c = all(|all| all.iter().position(|c| c.id == id).map(|at| all.swap_remove(at)))?;
    let Some(text) = unhex(message).and_then(|m| c.talk.open(&m)) else {
        keep(c);
        return None;
    };
    (c.proven, c.used) = (true, Instant::now());
    Some((c, text))
}

impl Conversation {
    pub fn seal(&mut self, text: &[u8]) -> String {
        self.talk.seal(text).map(|b| key::hex(&b)).unwrap_or_default()
    }

    /// There will be more.
    pub fn go_on(self) {
        keep(self);
    }
}

/// The key has changed: whoever had the old one is out.
pub fn end_all() {
    all(Vec::clear);
}
