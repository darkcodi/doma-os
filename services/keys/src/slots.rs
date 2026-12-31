//! The main key is random and never changes. Each password that opens it has a slot: the same key, sealed with what Argon2 makes of that
//! password.
//!
//! There are two slots for a while when the password changes. `passwd` changes the list of accounts in memory, and the disk has it a moment
//! later (`nix/modules/keep-password.sh`). If the power fails in between, the old password signs in again, and it has to open this, too. The
//! old slot goes with the first sign-in after a restart, because only then is it certain which password the disk has.

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{Key as Cipher, XChaCha20Poly1305, XNonce};
use hkdf::Hkdf;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::fmt;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

pub type Key = Zeroizing<[u8; 32]>;

/// 64 MiB, in KiB. It is what a graphics card has to have for each guess.
const MEMORY: u32 = 64 * 1024;
/// Whoever could change the file could ask for all of the memory, or for a year.
const MOST_MEMORY: u32 = 1024 * 1024;
const MOST_ROUNDS: u32 = 64;
/// How long one try should take on this computer.
const AIM: Duration = Duration::from_millis(400);
const VERSION: u32 = 1;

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

/// What the main key opens. Each half has a key of its own, because a locked screen closes only one of them.
#[derive(Clone)]
pub struct Halves {
    /// The entries of the owner.
    pub people: Key,
    /// The passwords of apps.
    pub apps: Key,
}

impl Halves {
    pub fn of(main: &Key) -> Halves {
        let from = Hkdf::<Sha256>::new(None, main.as_slice());
        let half = |what: &str| {
            let mut key = Key::default();
            from.expand(what.as_bytes(), key.as_mut_slice())
                .expect("32 bytes are few enough");
            key
        };
        Halves {
            people: half("os.doma keys, entries, 1"),
            apps: half("os.doma keys, passwords of apps, 1"),
        }
    }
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

/// What Argon2 takes for one password.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Cost {
    memory: u32,
    rounds: u32,
    /// 16 bytes, as digits.
    salt: String,
}

impl Cost {
    fn new() -> Cost {
        let mut cost = Cost {
            memory: MEMORY,
            rounds: 2,
            salt: hex::encode(random::<16>()),
        };
        let begun = Instant::now();
        let _ = cost.stretch(b"how long");
        let one = begun.elapsed() / 2;
        // RFC 9106 wants at least 3 with this much memory.
        let rounds = AIM.as_micros() / one.as_micros().max(1);
        cost.rounds = rounds.clamp(3, 12) as u32;
        cost
    }

    fn stretch(&self, password: &[u8]) -> Option<Key> {
        let (memory, rounds) = (self.memory.min(MOST_MEMORY), self.rounds.min(MOST_ROUNDS));
        let params = Params::new(memory, rounds, 1, Some(32)).ok()?;
        let salt = hex::decode(&self.salt).ok()?;
        let mut key = Key::default();
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_into(password, &salt, &mut *key)
            .ok()?;
        Some(key)
    }

    /// Signed along, so nobody can make the next guess cheaper.
    fn about(&self) -> Vec<u8> {
        let Cost {
            memory,
            rounds,
            salt,
        } = self;
        format!("doma-keys slot 1\n{memory} {rounds} {salt}").into_bytes()
    }
}

/// What Argon2 has made of a password. It opens a slot, and it can become one later. The password itself is gone.
#[derive(Clone)]
pub struct Stretched {
    cost: Cost,
    key: Key,
}

impl fmt::Debug for Stretched {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Stretched")
    }
}

/// For the shelf of systemd, which keeps bytes.
#[derive(Serialize, Deserialize)]
struct Kept {
    #[serde(flatten)]
    cost: Cost,
    key: Zeroizing<String>,
}

impl Stretched {
    /// Takes [`AIM`], and a part of that to measure this computer.
    pub fn new(password: &[u8]) -> Stretched {
        let cost = Cost::new();
        let key = cost.stretch(password).expect("the numbers are allowed");
        Stretched { cost, key }
    }

    pub fn to_bytes(&self) -> Zeroizing<Vec<u8>> {
        let kept = Kept {
            cost: self.cost.clone(),
            key: Zeroizing::new(hex::encode(self.key.as_slice())),
        };
        // Enough for all of it, so that it never moves.
        let mut bytes = Zeroizing::new(Vec::with_capacity(512));
        let _ = serde_json::to_writer(&mut *bytes, &kept);
        bytes
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Stretched> {
        let kept: Kept = serde_json::from_slice(bytes).ok()?;
        let mut key = Key::default();
        hex::decode_to_slice(kept.key.as_bytes(), key.as_mut_slice()).ok()?;
        Some(Stretched {
            cost: kept.cost,
            key,
        })
    }

    /// Whether this is the same password.
    pub fn is(&self, password: &[u8]) -> bool {
        self.cost
            .stretch(password)
            .is_some_and(|key| key == self.key)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Slot {
    #[serde(flatten)]
    cost: Cost,
    sealed: String,
    /// During which start of the computer it was made.
    boot: String,
}

impl Slot {
    fn open(&self, with: &Key) -> Option<Key> {
        let sealed = hex::decode(&self.sealed).ok()?;
        let key = unseal(with, &self.cost.about(), &sealed)?;
        Some(Zeroizing::new(key.as_slice().try_into().ok()?))
    }
}

/// Why a file with slots opens nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unusable {
    /// It is empty, cut off, or something else.
    Damaged,
    /// A newer Doma has written it. It stays as it is.
    Newer,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Slots {
    version: u32,
    /// The newest one first.
    slots: Vec<Slot>,
}

impl Default for Slots {
    fn default() -> Slots {
        Slots {
            version: VERSION,
            slots: Vec::new(),
        }
    }
}

impl Slots {
    pub fn read(bytes: &[u8]) -> Result<Slots, Unusable> {
        #[derive(Deserialize)]
        struct Version {
            version: u32,
        }
        let version: Version = serde_json::from_slice(bytes).map_err(|_| Unusable::Damaged)?;
        if version.version > VERSION {
            return Err(Unusable::Newer);
        }
        let slots: Slots = serde_json::from_slice(bytes).map_err(|_| Unusable::Damaged)?;
        // A file without any would open for nobody.
        (!slots.slots.is_empty())
            .then_some(slots)
            .ok_or(Unusable::Damaged)
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        serde_json::to_vec_pretty(self).expect("it is only text and numbers")
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    /// The key, and which slot had it. Takes [`AIM`] for each slot that doesn't fit.
    pub fn open(&self, password: &[u8]) -> Option<(Key, usize)> {
        self.slots.iter().enumerate().find_map(|(place, slot)| {
            let key = slot.open(&slot.cost.stretch(password)?)?;
            Some((key, place))
        })
    }

    /// From now on, this password opens it, too. The one before still does.
    pub fn add(&mut self, with: &Stretched, main: &Key, boot: &str) {
        let slot = Slot {
            cost: with.cost.clone(),
            sealed: hex::encode(seal(&with.key, &with.cost.about(), main.as_slice())),
            boot: boot.into(),
        };
        // The same one again, because the disk was full. A second place for it would push out the one before.
        self.slots.retain(|other| other.cost != with.cost);
        self.slots.insert(0, slot);
        self.slots.truncate(2);
    }

    /// The slot at `place` has just signed somebody in. Others go, unless one of them was made since the computer has started.
    pub fn settle(&mut self, place: usize, boot: &str) {
        if !self.slots.iter().any(|slot| slot.boot == boot) {
            self.slots = vec![self.slots.swap_remove(place)];
        }
    }

    /// Puts the slot at `place` of an earlier file in front. The account has that password again, so this one has to have it, too.
    pub fn take_over(&mut self, earlier: &Slots, place: usize) {
        self.slots.insert(0, earlier.slots[place].clone());
        self.slots.truncate(2);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slots(main: &Key, passwords: &[(&str, &str)]) -> Slots {
        let mut slots = Slots::default();
        for (password, boot) in passwords {
            slots.add(&Stretched::new(password.as_bytes()), main, boot);
        }
        slots
    }

    #[test]
    fn a_new_password_opens_it_and_the_old_one_does_until_a_restart_has_settled_it() {
        let key = Key::new(random());
        let mut slots = slots(&key, &[("amber", "monday"), ("correct horse", "monday")]);
        assert_eq!(slots.open(b"amber").unwrap(), (key.clone(), 1));
        assert_eq!(slots.open(b"correct horse").unwrap(), (key.clone(), 0));
        assert!(slots.open(b"ember").is_none());

        slots.settle(0, "monday");
        assert!(
            slots.open(b"amber").is_some(),
            "the disk may not have it yet"
        );
        // The power failed, and the old one signs in.
        slots.settle(1, "tuesday");
        assert_eq!(slots.open(b"amber").unwrap().0, key);
        assert!(slots.open(b"correct horse").is_none());
    }

    #[test]
    fn a_password_that_was_typed_while_it_was_closed_opens_it_later() {
        let key = Key::new(random());
        let typed = Stretched::new(b"new");
        let again = Stretched::from_bytes(&typed.to_bytes()).unwrap();
        assert!(again.is(b"new") && !again.is(b"old"));
        let mut slots = slots(&key, &[("old", "monday")]);
        slots.add(&again, &key, "monday");
        // Written down at the second try, after the disk was full. The one before still opens it.
        slots.add(&again, &key, "monday");
        assert!(slots.open(b"old").is_some(), "it takes no second place");
        assert_eq!(slots.open(b"new").unwrap(), (key, 0));
        assert!(!format!("{typed:?}").contains(&hex::encode(typed.key.as_slice())));
        assert!(Stretched::from_bytes(b"{}").is_none());
    }

    #[test]
    fn nobody_makes_a_guess_cheaper() {
        let key = Key::new(random());
        let slots = slots(&key, &[("amber", "monday")]);
        for (memory, rounds) in [(8, slots.slots[0].cost.rounds), (MEMORY, 1)] {
            let mut cheaper = slots.clone();
            cheaper.slots[0].cost.memory = memory;
            cheaper.slots[0].cost.rounds = rounds;
            // Also with what the cheaper one would need.
            let with = cheaper.slots[0].cost.stretch(b"amber").unwrap();
            let sealed = hex::decode(&cheaper.slots[0].sealed).unwrap();
            assert!(unseal(&with, &cheaper.slots[0].cost.about(), &sealed).is_none());
            let right = slots.slots[0].cost.stretch(b"amber").unwrap();
            assert!(unseal(&right, &cheaper.slots[0].cost.about(), &sealed).is_none());
        }
    }

    #[test]
    fn what_isnt_whole_opens_nothing_and_what_is_newer_says_so() {
        let slots = slots(&Key::new(random()), &[("amber", "monday")]);
        let bytes = slots.to_bytes();
        assert_eq!(Slots::read(&bytes).as_ref(), Ok(&slots));
        for broken in [&b""[..], b"{}", &bytes[..bytes.len() / 2], b"\0\0\0"] {
            assert_eq!(Slots::read(broken), Err(Unusable::Damaged));
        }
        let none = Slots::default().to_bytes();
        assert_eq!(Slots::read(&none), Err(Unusable::Damaged));
        let newer = br#"{"version": 2, "slots": "somewhere else"}"#;
        assert_eq!(Slots::read(newer), Err(Unusable::Newer));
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

    #[test]
    fn the_two_halves_say_nothing_about_each_other() {
        let main = Key::new([7; 32]);
        let halves = Halves::of(&main);
        assert_ne!(halves.people, halves.apps);
        assert_ne!(halves.people, main);
        // Another number here would close every vault.
        let start = |key: &Key| hex::encode(&key.as_slice()[..4]);
        assert_eq!(
            (start(&halves.people), start(&halves.apps)),
            ("7cdd6150".into(), "2654ac30".into())
        );
    }
}
