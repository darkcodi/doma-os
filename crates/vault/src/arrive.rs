//! A vault that was made in the setup of a new computer, on its way to the first sign-in.
//!
//! The owner types the 24 words once, in the setup. At that moment there is no `doma-keys-service` yet, and nothing that could keep a key.
//! So the setup comes in with the words ([`Vault::enter`]), packs what came of it, and seals that with the password of the account. The first
//! sign-in opens it with the same password. The words themselves are in none of it.

use crate::disk::json;
use crate::seal::{VaultKey, random};
use crate::{Drawer, Error, Files, Result, Vault};
use argon2::{Algorithm, Argon2, Params, Version};
use doma_keys::Bytes;
use doma_secrets::{COMPUTER, TRUSTS};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

const NAME: &str = "arrive";
/// As for the slots of the service: a password of a sign-in can be short. Memory in KiB, and rounds.
const COST: (u32, u32) = (64 * 1024, 4);
/// Nobody else writes this file, and still nobody can make the service work on it for hours.
const MOST: (u32, u32) = (256 * 1024, 16);

#[derive(Serialize, Deserialize)]
struct Packed {
    version: u32,
    memory: u32,
    rounds: u32,
    salt: String,
    sealed: Bytes,
}

/// What the password opens.
#[derive(Serialize, Deserialize)]
pub(crate) struct Inside {
    /// The key of this computer, and whom it trusts, as they are in a [`Drawer`].
    computer: Zeroizing<String>,
    trusts: Zeroizing<String>,
    set: doma_keys::Files,
}

fn key_of(password: &[u8], memory: u32, rounds: u32, salt: &str) -> Result<VaultKey> {
    let wrong = || Error::Other("What came from the setup is damaged.".into());
    if memory > MOST.0 || rounds > MOST.1 || salt.len() != 32 {
        return Err(wrong());
    }
    let params = Params::new(memory, rounds, 1, Some(32)).map_err(|_| wrong())?;
    let mut key = Zeroizing::new([0; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(password, salt.as_bytes(), key.as_mut_slice())
        .map_err(|_| wrong())?;
    Ok(VaultKey::from_bytes(key))
}

impl Vault {
    /// All of this vault in one file, for [`Vault::unpack`] on the new computer. `own` is where this one has its small files.
    pub fn pack(&self, own: &dyn Drawer, password: &[u8], now: u64) -> Result<Vec<u8>> {
        let salt = hex::encode(random::<16>()?.as_slice());
        let key = key_of(password, COST.0, COST.1, &salt)?;
        let packed = Packed {
            version: 1,
            memory: COST.0,
            rounds: COST.1,
            salt,
            sealed: Bytes(key.seal(NAME, &json(&self.leaves(own, now)?)?)?),
        };
        Ok(json(&packed)?.to_vec())
    }

    pub(crate) fn leaves(&self, own: &dyn Drawer, now: u64) -> Result<Inside> {
        let text = |name: &str| -> Result<Zeroizing<String>> {
            let content = own
                .read(name)
                .map_err(|error| Error::Other(error.to_string()))?;
            let content = content.ok_or(Error::NothingThere)?;
            let content = std::str::from_utf8(&content).map_err(|_| Error::Damaged)?;
            Ok(Zeroizing::new(content.to_owned()))
        };
        let set = self.whole(now)?.ok_or(Error::NothingThere)?.into_iter();
        Ok(Inside {
            computer: text(COMPUTER)?,
            trusts: text(TRUSTS)?,
            set: doma_keys::Files(set.map(|(path, file)| (path, Bytes(file))).collect()),
        })
    }

    /// Takes in what the setup has packed. This vault is a new one, and what is in it already stays.
    ///
    /// Can be done twice, if the power has failed in the middle. **`Err` leaves everything as it was,** and the owner types the words then.
    pub fn unpack(&mut self, file: &[u8], password: &[u8], now: u64) -> Result<()> {
        let damaged = || Error::Other("What came from the setup is damaged.".into());
        let packed: Packed = serde_json::from_slice(file).map_err(|_| damaged())?;
        if packed.version != 1 {
            return Err(damaged());
        }
        let key = key_of(password, packed.memory, packed.rounds, &packed.salt)?;
        let inside = key.open(NAME, &packed.sealed.0).map_err(|_| {
            Error::Other("Your password was another one in the setup, so it doesn't open what came from there.".into())
        })?;
        let inside: Inside = serde_json::from_slice(&inside).map_err(|_| damaged())?;
        self.arrives(inside, now)
    }

    pub(crate) fn arrives(&mut self, inside: Inside, now: u64) -> Result<()> {
        let set = inside.set.0.into_iter();
        let set: Files = set.map(|(path, file)| (path, file.0)).collect();
        self.becomes_another(&inside.computer, &inside.trusts)?;
        self.enter(None, &set, now)?;
        // The repository doesn't know this computer yet.
        self.seen.keys.clear();
        self.seen.there.clear();
        self.seen.together.clear();
        self.remember()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Access, Entry, InMemory, RecoveryKey, Stamp};
    use std::sync::Arc;

    fn at(time: u64, by: &str) -> Stamp {
        Stamp {
            time,
            by: by.into(),
        }
    }

    fn add(vault: &mut Vault, title: &str) {
        let mut entry = Entry::new("login", at(1, "pc"));
        entry.set("title", Some(title), at(1, "pc"));
        entry.set("password", Some("sesame"), at(1, "pc"));
        vault.add(entry).unwrap();
    }

    fn titles(vault: &Vault) -> Vec<String> {
        let mut titles: Vec<String> = vault
            .entries()
            .filter_map(|(_, entry)| Some(entry.get("title")?.to_owned()))
            .collect();
        titles.sort();
        titles
    }

    #[test]
    fn the_first_sign_in_has_what_the_setup_has_opened() {
        let dir = tempfile::tempdir().unwrap();
        let words = RecoveryKey::generate();
        let begin = |name: &str, computer: &str| {
            let own = Arc::<InMemory>::default();
            let vault = Vault::begin(&dir.path().join(name), own.clone(), computer).unwrap();
            (vault, own)
        };
        let (mut pc, _) = begin("pc", "pc");
        pc.set_words(&words, 1).unwrap();
        add(&mut pc, "GitHub");
        let there = pc.to_send(&Files::new(), 2).unwrap().unwrap();
        pc.sent(&there).unwrap();

        // The setup, in the memory of the live system.
        let (mut setup, own) = begin("setup", "laptop");
        setup.enter(Some(&words), &there, 3).unwrap();
        let file = setup.pack(&*own, b"amber", 3).unwrap();
        for part in [&b"GitHub"[..], b"sesame", b"AGE-SECRET-KEY", b"laptop"] {
            assert!(!file.windows(part.len()).any(|own| own == part));
        }
        drop((setup, own));

        // The first sign-in has made an empty vault already, and somebody was quick.
        let (mut laptop, own) = begin("laptop", "laptop");
        add(&mut laptop, "Router");
        assert!(laptop.unpack(&file, b"ember", 4).is_err());
        for end in [0, 10, file.len() / 2] {
            assert!(laptop.unpack(&file[..end], b"amber", 4).is_err());
        }
        assert_eq!(laptop.access().unwrap(), Access::NotSetUp);
        assert_eq!(titles(&laptop), ["Router"]);
        laptop.unpack(&file, b"amber", 4).unwrap();
        assert_eq!(titles(&laptop), ["GitHub", "Router"]);
        // The power has failed before the file was gone.
        laptop.unpack(&file, b"amber", 5).unwrap();
        drop(laptop);
        let folder = dir.path().join("laptop");
        let mut laptop = Vault::open(&folder, own, "laptop").unwrap();
        assert_eq!(titles(&laptop), ["GitHub", "Router"]);

        // Both come together, although the repository has never heard of this computer.
        let mut there = there;
        for _ in 0..3 {
            for vault in [&mut laptop, &mut pc] {
                assert_eq!(vault.take_in(&there, 6).unwrap(), []);
                if let Some(files) = vault.to_send(&there, 6).unwrap() {
                    vault.sent(&files).unwrap();
                    there = files;
                }
            }
        }
        assert_eq!(titles(&pc), ["GitHub", "Router"]);
        assert_eq!(pc.computers().unwrap(), ["laptop", "pc"]);
        assert!(pc.is_together().unwrap() && laptop.is_together().unwrap());
    }

    /// The same setup on a new disk. The computer has the name that is in the list already.
    #[test]
    fn a_computer_that_was_installed_again_takes_its_own_place() {
        let dir = tempfile::tempdir().unwrap();
        let words = RecoveryKey::generate();
        let own = Arc::<InMemory>::default();
        let mut before = Vault::begin(&dir.path().join("before"), own, "pc").unwrap();
        before.set_words(&words, 1).unwrap();
        add(&mut before, "GitHub");
        let there = before.to_send(&Files::new(), 2).unwrap().unwrap();
        let own = Arc::<InMemory>::default();
        let mut setup = Vault::begin(&dir.path().join("setup"), own.clone(), "pc").unwrap();
        setup.enter(Some(&words), &there, 3).unwrap();
        let file = setup.pack(&*own, b"amber", 3).unwrap();
        let own = Arc::<InMemory>::default();
        let mut pc = Vault::begin(&dir.path().join("pc"), own, "pc").unwrap();
        pc.unpack(&file, b"amber", 4).unwrap();
        assert_eq!(titles(&pc), ["GitHub"]);
        assert_eq!(pc.take_in(&there, 5).unwrap(), []);
        let files = pc.to_send(&there, 5).unwrap().unwrap();
        pc.sent(&files).unwrap();
        assert_eq!(pc.take_in(&files, 6).unwrap(), []);
        assert_eq!(pc.computers().unwrap(), ["pc"]);
        assert!(pc.is_together().unwrap());
    }
}
