//! Encryption for a door that has no key yet: Noise's NN pattern. Both sides make a secret for this one conversation, so
//! somebody who only listens learns nothing. Neither knows who the other is: somebody in between isn't noticed.
//!
//! The door's firmware and the module in its setup page (`setup-page`) are both built from this.

#![no_std]

extern crate alloc;

use alloc::{boxed::Box, vec, vec::Vec};

use snow::{
    Builder, HandshakeState, TransportState,
    params::{CipherChoice, DHChoice, HashChoice},
    resolvers::{CryptoResolver, DefaultResolver},
    types::{Cipher, Dh, Hash, Random},
};

const PATTERN: &str = "Noise_NN_25519_ChaChaPoly_SHA256";
/// Both sides have to mean the same thing.
const PROLOGUE: &[u8] = b"wayzn door setup 1";

/// The phone's first message, and the door's answer.
pub const HELLO: usize = 32;
pub const ANSWER: usize = 48;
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

fn builder(seed: Seed) -> Option<Builder<'static>> {
    Builder::with_resolver(PATTERN.parse().ok()?, Box::new(Resolver(seed))).prologue(PROLOGUE).ok()
}

/// The phone, waiting for the door's answer.
pub struct Phone(HandshakeState);

impl Phone {
    pub fn start(seed: Seed) -> Option<(Self, [u8; HELLO])> {
        let mut state = builder(seed)?.build_initiator().ok()?;
        let mut hello = [0; HELLO];
        (state.write_message(&[], &mut hello).ok()? == HELLO).then_some((Self(state), hello))
    }

    pub fn finish(mut self, answer: &[u8]) -> Option<Talk> {
        self.0.read_message(answer, &mut []).ok()?;
        self.0.into_transport_mode().ok().map(Talk)
    }
}

/// The door's answer to a phone's first message.
pub fn answer(seed: Seed, hello: &[u8]) -> Option<(Talk, [u8; ANSWER])> {
    let mut state = builder(seed)?.build_responder().ok()?;
    state.read_message(hello, &mut []).ok()?;
    let mut answer = [0; ANSWER];
    let n = state.write_message(&[], &mut answer).ok()?;
    let talk = state.into_transport_mode().ok()?;
    (n == ANSWER).then_some((Talk(talk), answer))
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

    fn pair() -> (Talk, Talk) {
        let (phone, hello) = Phone::start([1; 32]).unwrap();
        let (door, answer) = answer([2; 32], &hello).unwrap();
        (phone.finish(&answer).unwrap(), door)
    }

    #[test]
    fn both_ways() {
        let (mut phone, mut door) = pair();
        let sealed = phone.seal(b"a name\0a password").unwrap();
        assert!(!sealed.windows(4).any(|w| w == b"pass"));
        assert_eq!(door.open(&sealed).unwrap(), b"a name\0a password");
        let back = door.seal(b"ok").unwrap();
        assert_eq!(phone.open(&back).unwrap(), b"ok");
        assert_eq!(door.open(&phone.seal(b"").unwrap()).unwrap(), b"");
    }

    #[test]
    fn changed_repeated_or_somebody_elses() {
        let (mut phone, mut door) = pair();
        let sealed = phone.seal(b"text").unwrap();
        for i in 0..sealed.len() {
            let mut other = sealed.clone();
            other[i] ^= 1;
            assert!(door.open(&other).is_none());
        }
        assert!(door.open(&sealed[..sealed.len() - 1]).is_none() && door.open(&[]).is_none());
        assert!(door.open(&sealed).is_some());
        assert!(door.open(&sealed).is_none(), "the same again");
        let (_, hello) = Phone::start([3; 32]).unwrap();
        let (mut other, _) = answer([4; 32], &hello).unwrap();
        assert!(other.open(&sealed).is_none());
    }

    #[test]
    fn broken_beginnings() {
        assert!(answer([2; 32], &[]).is_none() && answer([2; 32], &[7; 31]).is_none());
        let (phone, hello) = Phone::start([1; 32]).unwrap();
        let (_, mut a) = answer([2; 32], &hello).unwrap();
        a[40] ^= 1;
        assert!(phone.finish(&a).is_none());
        let (phone, _) = Phone::start([1; 32]).unwrap();
        assert!(phone.finish(&a[..20]).is_none());
    }

    /// Its public key as Node's `crypto` (OpenSSL) works it out.
    #[test]
    fn the_first_message_is_the_public_key() {
        let hello = Phone::start(core::array::from_fn(|i| i as u8 + 1)).unwrap().1;
        assert_eq!(hello[..8], [0x07, 0xa3, 0x7c, 0xbc, 0x14, 0x20, 0x93, 0xc8]);
        assert_eq!(hello[24..], [0x0b, 0xdf, 0xc0, 0xb2, 0xb8, 0x6d, 0x1c, 0x7c]);
    }
}
