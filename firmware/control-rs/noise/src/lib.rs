//! What goes between a door and a phone, a browser or Home Assistant, encrypted with [Noise](https://noiseprotocol.org).
//! Both sides make a secret for one conversation, so somebody who only listens learns nothing, not even with the door's
//! key later on. With the key ([`Kind::Key`]) both also prove that they have it, without sending it. A door without a
//! key knows nobody yet: somebody in between isn't noticed then.
//!
//! The door's firmware and the module for browsers (`setup-page`) are both built from this.

#![no_std]

extern crate alloc;

use alloc::{boxed::Box, vec, vec::Vec};

use snow::{
    Builder, HandshakeState, TransportState,
    params::{CipherChoice, DHChoice, HashChoice},
    resolvers::{CryptoResolver, DefaultResolver},
    types::{Cipher, Dh, Hash, Random},
};

/// What a conversation is for. A message of one kind means nothing in another.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// The home network's password, on the door's own network.
    Setup,
    /// The door gives out its key.
    Claim,
    /// Requests to the door. The SHA-256 of the door's key, which is all the door has of it.
    Key([u8; 32]),
    /// One long connection: the console, the log, updates.
    Line([u8; 32]),
}

impl Kind {
    const fn pattern(self) -> &'static str {
        match self {
            Kind::Setup | Kind::Claim => "Noise_NN_25519_ChaChaPoly_SHA256",
            Kind::Key(_) | Kind::Line(_) => "Noise_NNpsk0_25519_ChaChaPoly_SHA256",
        }
    }

    /// Both sides have to mean the same thing.
    const fn prologue(self) -> &'static [u8] {
        match self {
            Kind::Setup => b"wayzn door setup 1",
            Kind::Claim => b"wayzn door claim 1",
            Kind::Key(_) => b"wayzn door key 1",
            Kind::Line(_) => b"wayzn door line 1",
        }
    }
}

/// The longest first message, and the door's answer.
const HELLO_MAX: usize = 48;
const ANSWER: usize = 48;
/// How much longer a message gets.
pub const SEAL: usize = 16;

/// Random bytes, for one conversation only.
pub type Seed = [u8; 32];

/// Gives its bytes out once.
struct Once(Option<Seed>);

impl Random for Once {
    fn try_fill_bytes(&mut self, to: &mut [u8]) -> Result<(), snow::Error> {
        let seed = self.0.take().filter(|s| s.len() == to.len()).ok_or(snow::Error::Rng)?;
        to.copy_from_slice(&seed);
        Ok(())
    }
}

struct Resolver(Seed);

impl CryptoResolver for Resolver {
    fn resolve_rng(&self) -> Option<Box<dyn Random>> {
        Some(Box::new(Once(Some(self.0))))
    }
    fn resolve_dh(&self, choice: &DHChoice) -> Option<Box<dyn Dh>> {
        DefaultResolver.resolve_dh(choice)
    }
    fn resolve_hash(&self, choice: &HashChoice) -> Option<Box<dyn Hash>> {
        DefaultResolver.resolve_hash(choice)
    }
    fn resolve_cipher(&self, choice: &CipherChoice) -> Option<Box<dyn Cipher>> {
        DefaultResolver.resolve_cipher(choice)
    }
}

fn builder(seed: Seed, kind: &Kind) -> Option<Builder<'_>> {
    let to = Builder::with_resolver(kind.pattern().parse().ok()?, Box::new(Resolver(seed)));
    let to = to.prologue(kind.prologue()).ok()?;
    match kind {
        Kind::Key(key) | Kind::Line(key) => to.psk(0, key).ok(),
        _ => Some(to),
    }
}

/// The one who calls, waiting for the door's answer.
pub struct Phone(HandshakeState);

impl Phone {
    pub fn start(seed: Seed, kind: Kind) -> Option<(Self, Vec<u8>)> {
        let mut state = builder(seed, &kind)?.build_initiator().ok()?;
        let mut hello = vec![0; HELLO_MAX];
        let n = state.write_message(&[], &mut hello).ok()?;
        hello.truncate(n);
        Some((Self(state), hello))
    }

    pub fn finish(mut self, answer: &[u8]) -> Option<Talk> {
        self.0.read_message(answer, &mut []).ok()?;
        self.0.into_transport_mode().ok().map(Talk)
    }
}

/// The door's answer to a first message. `None` = broken, of another kind, or from somebody with another key.
pub fn answer(seed: Seed, kind: Kind, hello: &[u8]) -> Option<(Talk, Vec<u8>)> {
    let mut state = builder(seed, &kind)?.build_responder().ok()?;
    state.read_message(hello, &mut []).ok()?;
    let mut answer = vec![0; ANSWER];
    let n = state.write_message(&[], &mut answer).ok()?;
    answer.truncate(n);
    Some((Talk(state.into_transport_mode().ok()?), answer))
}

/// Both sides have the same secret now. Each message can be opened once, and only in order.
pub struct Talk(TransportState);

impl Talk {
    pub fn seal(&mut self, text: &[u8]) -> Option<Vec<u8>> {
        let mut to = vec![0; text.len() + SEAL];
        let n = self.0.write_message(text, &mut to).ok()?;
        to.truncate(n);
        Some(to)
    }

    pub fn open(&mut self, message: &[u8]) -> Option<Vec<u8>> {
        let mut to = vec![0; message.len()];
        let n = self.0.read_message(message, &mut to).ok()?;
        to.truncate(n);
        Some(to)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KINDS: [Kind; 4] = [Kind::Setup, Kind::Claim, Kind::Key([9; 32]), Kind::Line([9; 32])];

    fn pair(kind: Kind) -> (Talk, Talk) {
        let (phone, hello) = Phone::start([1; 32], kind).unwrap();
        let (door, answer) = answer([2; 32], kind, &hello).unwrap();
        (phone.finish(&answer).unwrap(), door)
    }

    #[test]
    fn both_ways() {
        for kind in KINDS {
            let (mut phone, mut door) = pair(kind);
            let sealed = phone.seal(b"a name\0a password").unwrap();
            assert!(!sealed.windows(4).any(|w| w == b"pass"));
            assert_eq!(door.open(&sealed).unwrap(), b"a name\0a password");
            let back = door.seal(b"ok").unwrap();
            assert_eq!(phone.open(&back).unwrap(), b"ok");
            assert_eq!(door.open(&phone.seal(b"").unwrap()).unwrap(), b"");
        }
    }

    #[test]
    fn changed_repeated_or_somebody_elses() {
        let (mut phone, mut door) = pair(Kind::Setup);
        let sealed = phone.seal(b"text").unwrap();
        for i in 0..sealed.len() {
            let mut other = sealed.clone();
            other[i] ^= 1;
            assert!(door.open(&other).is_none());
        }
        assert!(door.open(&sealed[..sealed.len() - 1]).is_none() && door.open(&[]).is_none());
        assert!(door.open(&sealed).is_some());
        assert!(door.open(&sealed).is_none(), "the same again");
        let (_, hello) = Phone::start([3; 32], Kind::Setup).unwrap();
        let (mut other, _) = answer([4; 32], Kind::Setup, &hello).unwrap();
        assert!(other.open(&sealed).is_none());
    }

    #[test]
    fn broken_beginnings() {
        for kind in KINDS {
            assert!(answer([2; 32], kind, &[]).is_none() && answer([2; 32], kind, &[7; 31]).is_none());
            let (phone, hello) = Phone::start([1; 32], kind).unwrap();
            let (_, mut a) = answer([2; 32], kind, &hello).unwrap();
            a[40] ^= 1;
            assert!(phone.finish(&a).is_none());
            let (phone, _) = Phone::start([1; 32], kind).unwrap();
            assert!(phone.finish(&a[..20]).is_none());
        }
    }

    /// The door hears it in the first message already.
    #[test]
    fn another_key() {
        let hello = Phone::start([1; 32], Kind::Key([8; 32])).unwrap().1;
        assert!(answer([2; 32], Kind::Key([9; 32]), &hello).is_none());
        // And the other way round: a door that hasn't the key can't answer.
        let (phone, _) = Phone::start([1; 32], Kind::Key([8; 32])).unwrap();
        let hello = Phone::start([1; 32], Kind::Key([9; 32])).unwrap().1;
        assert!(phone.finish(&answer([2; 32], Kind::Key([9; 32]), &hello).unwrap().1).is_none());
    }

    #[test]
    fn one_kind_for_another() {
        for (i, a) in KINDS.into_iter().enumerate() {
            for (j, b) in KINDS.into_iter().enumerate().filter(|(j, _)| *j != i) {
                let (phone, hello) = Phone::start([1; 32], a).unwrap();
                let through = answer([2; 32], b, &hello).and_then(|(_, answer)| phone.finish(&answer));
                assert!(through.is_none(), "{i} as {j}");
            }
        }
    }

    /// Its public key as Node's `crypto` (OpenSSL) works it out.
    #[test]
    fn the_first_message_is_the_public_key() {
        let hello = Phone::start(core::array::from_fn(|i| i as u8 + 1), Kind::Setup).unwrap().1;
        assert_eq!(hello.len(), 32);
        assert_eq!(hello[..8], [0x07, 0xa3, 0x7c, 0xbc, 0x14, 0x20, 0x93, 0xc8]);
        assert_eq!(hello[24..], [0x0b, 0xdf, 0xc0, 0xb2, 0xb8, 0x6d, 0x1c, 0x7c]);
    }
}
