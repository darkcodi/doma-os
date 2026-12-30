//! The key of the vault is random and never changes. Each password that opens it has a slot: the same key, locked with what
//! Argon2 makes of that password.
//!
//! There are two slots for a while when the password changes. `passwd` changes the list of accounts in memory, and the disk has
//! it a moment later (`nix/modules/keep-password.sh`). If the power fails in between, the old password signs in again, and it
//! has to open the vault, too. The old slot goes with the first sign-in after a restart, because only then is it certain which
//! password the disk has.

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{Key as Cipher, XChaCha20Poly1305, XNonce};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

pub type Key = Zeroizing<[u8; 32]>;

/// 64 MiB, in KiB. It is what a graphics card has to have for each guess.
const MEMORY: u32 = 64 * 1024;
/// How long one try should take on this computer.
const AIM: Duration = Duration::from_millis(400);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Slot {
    memory: u32,
    rounds: u32,
    salt: String,
    sealed: String,
    /// During which start of the computer it was made.
    boot: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Slots {
    /// The newest one first.
    pub slots: Vec<Slot>,
}

pub fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    let mut filled = 0;
    while filled < N {
        // Only while the computer starts can it have to wait, and it never gives less than nothing.
        match rustix::rand::getrandom(&mut bytes[filled..], rustix::rand::GetRandomFlags::empty()) {
            Ok(more) => filled += more,
            Err(rustix::io::Errno::INTR) => {}
            Err(e) => panic!("The kernel has no random numbers: {e}"),
        }
    }
    bytes
}

fn stretch(password: &[u8], salt: &[u8], memory: u32, rounds: u32) -> Option<Key> {
    let params = Params::new(memory, rounds, 1, Some(32)).ok()?;
    let mut key = Key::default();
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(password, salt, &mut *key)
        .ok()?;
    Some(key)
}

/// How many rounds this computer does in about [`AIM`].
fn rounds() -> u32 {
    let begun = Instant::now();
    let _ = stretch(b"how long", b"does this take??", MEMORY, 2);
    let one = begun.elapsed() / 2;
    let rounds = AIM.as_micros() / one.as_micros().max(1);
    // RFC 9106 wants at least 3 with this much memory.
    rounds.clamp(3, 12) as u32
}

pub fn seal(key: &Key, about: &[u8], plain: &[u8]) -> Vec<u8> {
    let nonce = random::<24>();
    let sealed = XChaCha20Poly1305::new(&Cipher::from(**key))
        .encrypt(
            &XNonce::from(nonce),
            Payload {
                msg: plain,
                aad: about,
            },
        )
        .expect("it is shorter than 256 GB");
    [nonce.as_slice(), &sealed].concat()
}

pub fn unseal(key: &Key, about: &[u8], sealed: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    let (nonce, sealed) = sealed.split_first_chunk::<24>()?;
    XChaCha20Poly1305::new(&Cipher::from(**key))
        .decrypt(
            &XNonce::from(*nonce),
            Payload {
                msg: sealed,
                aad: about,
            },
        )
        .ok()
        .map(Zeroizing::new)
}

const ABOUT: &[u8] = b"doma-keys slot 1";

impl Slots {
    /// The key, and which slot had it. Takes [`AIM`] for each slot that doesn't fit.
    pub fn open(&self, password: &[u8]) -> Option<(Key, usize)> {
        self.slots.iter().enumerate().find_map(|(place, slot)| {
            let salt = hex::decode(&slot.salt).ok()?;
            let sealed = hex::decode(&slot.sealed).ok()?;
            // Whoever can change the file could ask for all of the memory.
            let memory = slot.memory.min(1024 * 1024);
            let with = stretch(password, &salt, memory, slot.rounds.min(64))?;
            let key = unseal(&with, ABOUT, &sealed)?;
            Some((Zeroizing::new(key.as_slice().try_into().ok()?), place))
        })
    }

    /// From now on, `password` opens it, too. The one before still does.
    pub fn add(&mut self, password: &[u8], key: &Key, boot: &str) {
        let salt = random::<16>();
        let rounds = rounds();
        let with = stretch(password, &salt, MEMORY, rounds).expect("the numbers are allowed");
        self.slots.insert(
            0,
            Slot {
                memory: MEMORY,
                rounds,
                salt: hex::encode(salt),
                sealed: hex::encode(seal(&with, ABOUT, key.as_slice())),
                boot: boot.into(),
            },
        );
        self.slots.truncate(2);
    }

    /// The slot at `place` has just signed somebody in. `true` if others are gone now.
    pub fn settle(&mut self, place: usize, boot: &str) -> bool {
        if self.slots.len() < 2 || self.slots.iter().any(|slot| slot.boot == boot) {
            return false;
        }
        self.slots = vec![self.slots.swap_remove(place)];
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_password_opens_it_and_the_old_one_does_until_a_restart_has_settled_it() {
        let key = Key::new(random());
        let mut slots = Slots::default();
        slots.add(b"amber", &key, "monday");
        slots.add(b"correct horse", &key, "monday");
        assert_eq!(slots.open(b"amber").unwrap(), (key.clone(), 1));
        assert_eq!(slots.open(b"correct horse").unwrap(), (key.clone(), 0));
        assert!(slots.open(b"ember").is_none());

        assert!(!slots.settle(0, "monday"), "the disk may not have it yet");
        // The power failed, and the old one signs in.
        assert!(slots.settle(1, "tuesday"));
        assert_eq!(slots.open(b"amber").unwrap().0, key);
        assert!(slots.open(b"correct horse").is_none());
    }

    #[test]
    fn a_changed_byte_opens_nothing() {
        let key = Key::new(random());
        let sealed = seal(&key, b"mail", b"sesame");
        assert_eq!(*unseal(&key, b"mail", &sealed).unwrap(), b"sesame");
        assert!(unseal(&key, b"chat", &sealed).is_none());
        for place in 0..sealed.len() {
            let mut broken = sealed.clone();
            broken[place] ^= 1;
            assert!(unseal(&key, b"mail", &broken).is_none());
        }
        assert!(unseal(&key, b"mail", b"").is_none());
    }
}
